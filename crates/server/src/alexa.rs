//! A skill da própria pessoa na Alexa, sem skill de terceiros.
//!
//! A pessoa cria uma skill de casa inteligente na conta dela da Amazon. A Alexa fala com
//! uma função Lambda (`alexa-lambda.mjs`), que repassa tudo para cá. São dois aparelhos:
//!
//! - o PC: "Alexa, ligar Computador" chega como `TurnOn`; a nuvem responde "já vai" e
//!   manda o `WakeUp`, e a Echo solta o Wake-on-LAN na rede de casa;
//! - o botão do celular: uma campainha de mentira. O toque no celular a "aperta", e uma
//!   rotina da Alexa liga o PC. A Amazon só documenta o `WakeUp` como resposta a um
//!   `TurnOn`, então o celular precisa dessa volta.
//!
//! Os segredos ficam cifrados com `SECRET_KEY`; da chave do Lambda fica só o SHA-256.

use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{SecondsFormat, Utc};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ai::{open, seal};
use crate::auth::{hash_token, new_id, Device};
use crate::error::{ApiError, ApiResult};
use crate::wake::{host_only, secret};
use crate::AppState;

/// Onde a Alexa recebe eventos. Este endereço atende as Américas, com o português do Brasil.
pub const EVENTS_URL: &str = "https://api.amazonalexa.com/v3/events";
pub const TOKEN_URL: &str = "https://api.amazon.com/auth/o2/token";
const LAMBDA: &str = include_str!("alexa-lambda.mjs");
const PATIENCE: Duration = Duration::from_secs(10);
/// A Amazon pede 30 segundos entre dois toques da campainha.
const PAUSE_SECONDS: i64 = 30;
const PC: &str = "gestao-pc";
const BUTTON: &str = "gestao-botao";

// -- configurar (só o PC) ------------------------------------------------------------

#[derive(Deserialize)]
pub struct Setup {
    client_id: String,
    client_secret: String,
    mac: String,
    name: String,
}

struct Checked {
    client_id: String,
    client_secret: String,
    mac: String,
    name: String,
}

fn check(body: &Setup) -> Result<Checked, &'static str> {
    let plain = |text: &str, max: usize| {
        (8..=max).contains(&text.len()) && text.chars().all(|c| c.is_ascii_graphic())
    };
    let (client_id, client_secret) = (body.client_id.trim(), body.client_secret.trim());
    if !plain(client_id, 200) || !plain(client_secret, 500) {
        return Err("Confira o Client ID e o Client Secret: copie os dois inteiros.");
    }
    let digits: String = body
        .mac
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | ' '))
        .collect::<String>()
        .to_ascii_uppercase();
    if digits.len() != 12 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("O endereço da placa de rede tem 12 letras e números, como 00-14-22-01-23-45.");
    }
    let mac = (0..12)
        .step_by(2)
        .map(|i| &digits[i..i + 2])
        .collect::<Vec<_>>()
        .join("-");
    let name = body.name.trim();
    let said = |c: char| c.is_alphanumeric() || c == ' ';
    if name.is_empty() || name.chars().count() > 60 || !name.chars().all(said) {
        return Err("O nome que você diz à Alexa tem só letras, números e espaços.");
    }
    Ok(Checked {
        client_id: client_id.into(),
        client_secret: client_secret.into(),
        mac,
        name: name.into(),
    })
}

/// Guarda a skill e devolve o código do Lambda, já com o endereço e uma chave nova.
pub async fn put(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<Setup>,
) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    let body = check(&body).map_err(|said| ApiError::Invalid(said.into()))?;
    let sealed = seal(secret(&state)?, &body.client_secret);
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let key = URL_SAFE_NO_PAD.encode(raw);
    // Skill nova pede ativar de novo no app da Alexa: a permissão antiga não vale nela.
    sqlx::query("DELETE FROM alexa_skill WHERE client_id <> ?")
        .bind(&body.client_id)
        .execute(&state.db)
        .await?;
    sqlx::query(
        "INSERT INTO alexa_skill (id, key_hash, client_id, client_secret, mac, name, updated_by, \
         updated_at) VALUES (1, ?, ?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE \
         key_hash = VALUES(key_hash), client_secret = VALUES(client_secret), mac = VALUES(mac), \
         name = VALUES(name), updated_by = VALUES(updated_by), updated_at = VALUES(updated_at)",
    )
    .bind(hash_token(&key))
    .bind(&body.client_id)
    .bind(sealed)
    .bind(&body.mac)
    .bind(&body.name)
    .bind(&device.id)
    .bind(Utc::now().naive_utc())
    .execute(&state.db)
    .await?;
    let code = LAMBDA
        .replace("__URL__", state.public_url.trim_end_matches('/'))
        .replace("__CHAVE__", &key);
    Ok(Json(json!({ "ok": true, "code": code })))
}

pub async fn forget(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    sqlx::query("DELETE FROM alexa_skill")
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// (há skill guardada, já foi ativada no app da Alexa, o nome que se diz)
pub async fn state_of(state: &AppState) -> ApiResult<(bool, bool, Option<String>)> {
    let row: Option<(bool, String)> =
        sqlx::query_as("SELECT refresh_token IS NOT NULL, name FROM alexa_skill WHERE id = 1")
            .fetch_optional(&state.db)
            .await?;
    Ok(match row {
        Some((linked, name)) => (true, linked && state.ai.secret.is_some(), Some(name)),
        None => (false, false, None),
    })
}

// -- pedidos da Alexa ----------------------------------------------------------------

/// O que a função Lambda repassa. A chave dela é a única porta.
pub async fn directive(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT mac, name FROM alexa_skill WHERE id = 1 AND key_hash = ?")
            .bind(hash_token(key))
            .fetch_optional(&state.db)
            .await?;
    let Some((mac, name)) = row else {
        return Err(ApiError::Unauthorized("Chave da Alexa inválida.".into()));
    };
    let asked = &body["directive"];
    let header = &asked["header"];
    let endpoint = asked["endpoint"]["endpointId"].as_str().unwrap_or_default();
    let space = header["namespace"].as_str().unwrap_or_default();
    let verb = header["name"].as_str().unwrap_or_default();
    let on = state.relay.online();
    Ok(Json(match (space, verb) {
        ("Alexa.Discovery", "Discover") => discovery(&mac, &name),
        ("Alexa.Authorization", "AcceptGrant") => {
            let code = asked["payload"]["grant"]["code"]
                .as_str()
                .unwrap_or_default();
            match accept(&state, code).await {
                Ok(()) => event("Alexa.Authorization", "AcceptGrant.Response", json!({})),
                Err(said) => event(
                    "Alexa.Authorization",
                    "ErrorResponse",
                    json!({ "type": "ACCEPT_GRANT_FAILED", "message": said }),
                ),
            }
        }
        ("Alexa.PowerController", "TurnOn") if endpoint == PC => {
            if on {
                reply("Response", asked, None, Some(true))
            } else {
                let (state, asked) = (state.clone(), asked.clone());
                tokio::spawn(async move { wake_up(&state, &asked).await });
                let mut later = event(
                    "Alexa",
                    "DeferredResponse",
                    json!({ "estimatedDeferralInSeconds": 5 }),
                );
                later["event"]["header"]["correlationToken"] = header["correlationToken"].clone();
                later
            }
        }
        ("Alexa", "ReportState") if endpoint == PC => reply("StateReport", asked, None, Some(on)),
        ("Alexa", "ReportState") => reply("StateReport", asked, None, None),
        _ => refuse(asked, None, "INVALID_DIRECTIVE", "Esta skill só liga o PC."),
    }))
}

fn event(space: &str, name: &str, payload: Value) -> Value {
    json!({ "event": {
        "header": {
            "namespace": space,
            "name": name,
            "messageId": new_id(),
            "payloadVersion": "3",
        },
        "payload": payload,
    } })
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Uma resposta sobre um aparelho. `token`: o de acesso, só nas que vão pelo portão de
/// eventos. `power`: o PC ligado ou não; o botão não tem estado, só diz que está vivo.
fn reply(name: &str, asked: &Value, token: Option<&str>, power: Option<bool>) -> Value {
    let mut said = event("Alexa", name, json!({}));
    address(&mut said, asked, token);
    let property = |space: &str, name: &str, value: Value| {
        json!({
            "namespace": space, "name": name, "value": value,
            "timeOfSample": now(), "uncertaintyInMilliseconds": 500,
        })
    };
    let mut known = vec![property(
        "Alexa.EndpointHealth",
        "connectivity",
        json!({ "value": "OK" }),
    )];
    if let Some(on) = power {
        let value = if on { "ON" } else { "OFF" };
        known.push(property(
            "Alexa.PowerController",
            "powerState",
            json!(value),
        ));
    }
    said["context"] = json!({ "properties": known });
    said
}

fn refuse(asked: &Value, token: Option<&str>, kind: &str, message: &str) -> Value {
    let mut said = event(
        "Alexa",
        "ErrorResponse",
        json!({ "type": kind, "message": message }),
    );
    address(&mut said, asked, token);
    said
}

fn address(said: &mut Value, asked: &Value, token: Option<&str>) {
    let correlation = &asked["header"]["correlationToken"];
    if correlation.is_string() {
        said["event"]["header"]["correlationToken"] = correlation.clone();
    }
    said["event"]["endpoint"] = json!({ "endpointId": asked["endpoint"]["endpointId"] });
    if let Some(token) = token {
        said["event"]["endpoint"]["scope"] = json!({ "type": "BearerToken", "token": token });
    }
}

fn discovery(mac: &str, name: &str) -> Value {
    let able = |interface: &str| json!({ "type": "AlexaInterface", "interface": interface, "version": "3" });
    let property = |interface: &str, name: &str| {
        let mut one = able(interface);
        one["properties"] = json!({
            "supported": [{ "name": name }], "proactivelyReported": false, "retrievable": true,
        });
        one
    };
    let mut wake = able("Alexa.WakeOnLANController");
    wake["properties"] = json!({});
    wake["configuration"] = json!({ "MACAddresses": [mac] });
    let mut bell = able("Alexa.DoorbellEventSource");
    bell["proactivelyReported"] = json!(true);
    let health = || property("Alexa.EndpointHealth", "connectivity");
    let device = |id: &str, name: &str, about: &str, kind: &str, able: Vec<Value>| {
        json!({
            "endpointId": id, "manufacturerName": "Tzolkin", "friendlyName": name,
            "description": about, "displayCategories": [kind], "cookie": {},
            "capabilities": able,
        })
    };
    event(
        "Alexa.Discovery",
        "Discover.Response",
        json!({ "endpoints": [
            device(PC, name, "O PC do Tzolkin Gestão", "COMPUTER", vec![
                wake,
                property("Alexa.PowerController", "powerState"),
                health(),
                able("Alexa"),
            ]),
            device(BUTTON, "Botão do celular", "O botão Ligar o PC do Tzolkin Gestão", "DOORBELL",
                vec![bell, health(), able("Alexa")]),
        ] }),
    )
}

// -- falar com a Amazon --------------------------------------------------------------

/// Troca o código de ativação pela permissão de mandar eventos.
async fn accept(state: &AppState, code: &str) -> Result<(), String> {
    let (id, client_secret, _) = credentials(state).await?;
    let body = tokens(
        state,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &id),
            ("client_secret", &client_secret),
        ],
    )
    .await?;
    let refresh = body["refresh_token"]
        .as_str()
        .ok_or("A Amazon não devolveu a permissão.")?;
    let sealed = seal(secret(state).map_err(|e| e.to_string())?, refresh);
    sqlx::query("UPDATE alexa_skill SET refresh_token = ?, linked_at = ? WHERE id = 1")
        .bind(sealed)
        .bind(Utc::now().naive_utc())
        .execute(&state.db)
        .await
        .map_err(|_| "A nuvem não conseguiu guardar a permissão.")?;
    tracing::info!("skill da Alexa ativada");
    Ok(())
}

async fn credentials(state: &AppState) -> Result<(String, String, Option<String>), String> {
    let row: Option<(String, Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT client_id, client_secret, refresh_token FROM alexa_skill WHERE id = 1",
    )
    .fetch_optional(&state.db)
    .await
    .map_err(|_| "A nuvem não conseguiu ler a ligação com a Alexa.")?;
    let (id, sealed, refresh) = row.ok_or("A skill da Alexa não está configurada.")?;
    let key = secret(state).map_err(|e| e.to_string())?;
    let lost = "O segredo guardado não abre mais. Configure a skill de novo, no PC.";
    Ok((
        id,
        open(key, &sealed).ok_or(lost)?,
        match refresh {
            Some(sealed) => Some(open(key, &sealed).ok_or(lost)?),
            None => None,
        },
    ))
}

async fn tokens(state: &AppState, form: &[(&str, &str)]) -> Result<Value, String> {
    let response = state
        .ai
        .http
        .post(&state.ai.alexa_token_url)
        .timeout(PATIENCE)
        .form(form)
        .send()
        .await
        .map_err(|_| "A Amazon não respondeu. Tente de novo em instantes.")?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(body);
    }
    let code = body["error"].as_str().unwrap_or_default();
    tracing::warn!(
        status = status.as_u16(),
        code,
        "a Amazon recusou o login da skill"
    );
    Err(match code {
        "invalid_grant" => {
            "A Alexa desligou a permissão. No app dela, desative e ative a skill de novo."
        }
        "invalid_client" | "unauthorized_client" => {
            "A Amazon recusou o Client ID ou o Client Secret. Confira os dois, no PC."
        }
        _ => "A Amazon recusou o login da skill. Configure de novo, no PC.",
    }
    .into())
}

async fn access(state: &AppState) -> Result<String, String> {
    let (id, client_secret, refresh) = credentials(state).await?;
    let refresh = refresh.ok_or("Falta ativar a skill no app da Alexa.")?;
    let body = tokens(
        state,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &id),
            ("client_secret", &client_secret),
        ],
    )
    .await?;
    body["access_token"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "A Amazon não devolveu o acesso.".into())
}

async fn send(state: &AppState, token: &str, said: &Value) -> Result<(), String> {
    let response = state
        .ai
        .http
        .post(&state.ai.alexa_events_url)
        .timeout(PATIENCE)
        .bearer_auth(token)
        .json(said)
        .send()
        .await
        .map_err(|_| "A Alexa não respondeu. Tente de novo em instantes.")?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let body: Value = response.json().await.unwrap_or(Value::Null);
    let code = body["payload"]["code"].as_str().unwrap_or_default();
    tracing::warn!(status = status.as_u16(), code, "a Alexa recusou o evento");
    Err(format!(
        "A Alexa recusou o pedido (erro {}).",
        status.as_u16()
    ))
}

/// Depois do "já vai": manda a Echo acordar o PC e conta à Alexa como terminou.
async fn wake_up(state: &AppState, asked: &Value) {
    let token = match access(state).await {
        Ok(token) => token,
        Err(said) => return tracing::warn!(said, "a Alexa pediu para ligar e não deu"),
    };
    let mut wake = reply("WakeUp", asked, Some(&token), Some(false));
    wake["event"]["header"]["namespace"] = json!("Alexa.WakeOnLANController");
    let end = match send(state, &token, &wake).await {
        Ok(()) => reply("Response", asked, Some(&token), Some(true)),
        Err(said) => refuse(asked, Some(&token), "ENDPOINT_UNREACHABLE", &said),
    };
    if send(state, &token, &end).await.is_ok() {
        tracing::info!("a Alexa recebeu o pedido para acordar o PC");
    }
}

/// O botão do celular: aperta a campainha, e a rotina da pessoa liga o PC.
pub async fn press(state: &AppState, who: &str) -> ApiResult<()> {
    let time = Utc::now().naive_utc();
    let mine = sqlx::query(
        "UPDATE alexa_skill SET asked_at = ?, asked_by = ? \
         WHERE id = 1 AND (asked_at IS NULL OR asked_at < ?)",
    )
    .bind(time)
    .bind(who.chars().take(100).collect::<String>())
    .bind(time - chrono::Duration::seconds(PAUSE_SECONDS))
    .execute(&state.db)
    .await?;
    if mine.rows_affected() == 0 {
        return Err(ApiError::TooMany(
            "O pedido acabou de sair. Espere o PC subir antes de tentar de novo.".into(),
        ));
    }
    let sent = async {
        let token = access(state).await?;
        let mut bell = event(
            "Alexa.DoorbellEventSource",
            "DoorbellPress",
            json!({ "cause": { "type": "PHYSICAL_INTERACTION" }, "timestamp": now() }),
        );
        bell["context"] = json!({});
        let button = json!({ "endpoint": { "endpointId": BUTTON } });
        address(&mut bell, &button, Some(&token));
        send(state, &token, &bell).await
    };
    if let Err(said) = sent.await {
        sqlx::query("UPDATE alexa_skill SET asked_at = NULL WHERE id = 1")
            .execute(&state.db)
            .await?;
        return Err(ApiError::Unavailable(said));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::*;
    use crate::ai::Config;

    fn setup(mac: &str, name: &str) -> Setup {
        Setup {
            client_id: " amzn1.application-oa2-client.teste ".into(),
            client_secret: "segredo-de-teste".into(),
            mac: mac.into(),
            name: name.into(),
        }
    }

    #[test]
    fn confere_o_que_a_pessoa_cola() {
        let good =
            check(&setup("00:14:22:ab:23:45", " Computador ")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(good.mac, "00-14-22-AB-23-45");
        assert_eq!(good.name, "Computador");
        assert_eq!(good.client_id, "amzn1.application-oa2-client.teste");
        for (mac, name) in [
            ("00:14:22", "Computador"),
            ("não achei", "PC"),
            ("001422ab2345", ""),
            ("001422ab2345", "PC; sair"),
        ] {
            assert!(check(&setup(mac, name)).is_err(), "{mac} {name}");
        }
    }

    #[test]
    fn a_descoberta_traz_o_pc_e_o_botao() {
        let said = discovery("00-14-22-AB-23-45", "Computador");
        let found = &said["event"]["payload"]["endpoints"];
        assert_eq!(found[0]["friendlyName"], "Computador");
        assert_eq!(
            found[0]["capabilities"][0]["interface"],
            "Alexa.WakeOnLANController"
        );
        assert_eq!(
            found[0]["capabilities"][0]["configuration"]["MACAddresses"],
            json!(["00-14-22-AB-23-45"])
        );
        assert_eq!(found[1]["displayCategories"], json!(["DOORBELL"]));
    }

    type Seen = Arc<Mutex<Vec<Value>>>;

    /// Uma Amazon de mentira: dá os tokens e guarda os eventos que chegam.
    async fn fake_amazon() -> (String, Seen) {
        let seen: Seen = Arc::default();
        let kept = seen.clone();
        let app = axum::Router::new()
            .route(
                "/token",
                axum::routing::post(|body: String| async move {
                    if body.contains("code=codigo-ruim") {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "error": "invalid_grant" })),
                        );
                    }
                    let known = body.contains("code=codigo-bom")
                        || body.contains("refresh_token=permissao-secreta");
                    assert!(known, "pedido inesperado");
                    let tokens =
                        json!({ "access_token": "acesso", "refresh_token": "permissao-secreta" });
                    (StatusCode::OK, Json(tokens))
                }),
            )
            .route(
                "/events",
                axum::routing::post(move |headers: HeaderMap, Json(body): Json<Value>| {
                    assert_eq!(headers["authorization"], "Bearer acesso");
                    kept.lock().unwrap().push(body);
                    async { StatusCode::ACCEPTED }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, seen)
    }

    async fn call(app: &axum::Router, uri: &str, token: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn ask(space: &str, name: &str, payload: Value) -> Value {
        json!({ "directive": {
            "header": { "namespace": space, "name": name, "messageId": "m", "payloadVersion": "3", "correlationToken": "liga-1" },
            "endpoint": { "endpointId": PC, "scope": { "type": "BearerToken", "token": "x" } },
            "payload": payload,
        } })
    }

    // Roda quando TEST_DATABASE_URL aponta para um banco de teste (o CI sobe um MySQL).
    #[tokio::test]
    async fn a_skill_inteira_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("a_skill_inteira_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let _alone = crate::wake::ONE_TEST.lock().await;
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let (amazon, seen) = fake_amazon().await;
        let mut ai = Config::new(Some([5u8; 32]), String::new());
        ai.alexa_token_url = format!("{amazon}/token");
        ai.alexa_events_url = format!("{amazon}/events");
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let state = AppState {
            db: db.clone(),
            failed_claims: Arc::default(),
            relay: Arc::default(),
            shell: Arc::new(b"site".to_vec()),
            public_url: "https://gestao.teste".into(),
            ai: Arc::new(ai),
        };
        let app = crate::routes::router(state.clone(), &web);
        let (pc, pc_token) = crate::auth::create_device(&db, "PC da skill")
            .await
            .unwrap();
        sqlx::query("UPDATE devices SET host = 1 WHERE id = ?")
            .bind(&pc.id)
            .execute(&db)
            .await
            .unwrap();
        let (_, phone) = crate::auth::create_device(&db, "Celular da skill")
            .await
            .unwrap();

        // Só o PC configura; o código do Lambda sai pronto e a chave é a única porta.
        let body = json!({ "client_id": "amzn1.cliente", "client_secret": "segredo-de-teste",
            "mac": "00:14:22:AB:23:45", "name": "Computador" });
        let (status, _) = call(&app, "/api/v1/pc/alexa", &phone, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, said) = call(&app, "/api/v1/pc/alexa", &pc_token, body).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let code = said["code"].as_str().unwrap();
        assert!(code.contains("https://gestao.teste/api/v1/alexa") && !code.contains("__"));
        let key = code
            .split("CHAVE = \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string();
        let discover = ask("Alexa.Discovery", "Discover", json!({}));
        let (status, _) = call(&app, "/api/v1/alexa", &phone, discover.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (_, said) = call(&app, "/api/v1/alexa", &key, discover).await;
        assert_eq!(
            said["event"]["payload"]["endpoints"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            state_of(&state).await.unwrap(),
            (true, false, Some("Computador".into()))
        );

        // Ativar a skill entrega a permissão de mandar eventos.
        let grant = |code: &str| {
            ask(
                "Alexa.Authorization",
                "AcceptGrant",
                json!({ "grant": { "code": code } }),
            )
        };
        let (_, said) = call(&app, "/api/v1/alexa", &key, grant("codigo-ruim")).await;
        assert_eq!(said["event"]["payload"]["type"], "ACCEPT_GRANT_FAILED");
        let (_, said) = call(&app, "/api/v1/alexa", &key, grant("codigo-bom")).await;
        assert_eq!(said["event"]["header"]["name"], "AcceptGrant.Response");
        assert!(state_of(&state).await.unwrap().1);

        // Por voz: "já vai", depois o WakeUp e o fim, com o mesmo pedido.
        let turn_on = ask("Alexa.PowerController", "TurnOn", json!({}));
        let (_, said) = call(&app, "/api/v1/alexa", &key, turn_on.clone()).await;
        assert_eq!(said["event"]["header"]["name"], "DeferredResponse");
        for _ in 0..100 {
            if seen.lock().unwrap().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        {
            let seen = seen.lock().unwrap();
            assert_eq!(
                seen[0]["event"]["header"]["namespace"],
                "Alexa.WakeOnLANController"
            );
            assert_eq!(seen[0]["event"]["header"]["name"], "WakeUp");
            assert_eq!(seen[0]["event"]["header"]["correlationToken"], "liga-1");
            assert_eq!(seen[0]["event"]["endpoint"]["scope"]["token"], "acesso");
            assert_eq!(seen[1]["event"]["header"]["name"], "Response");
        }

        // Pelo celular: a campainha toca uma vez, e o toque repetido espera.
        let (status, said) = call(&app, "/api/v1/pc/wake", &phone, Value::Null).await;
        assert_eq!(
            (status, &said["online"]),
            (StatusCode::OK, &json!(false)),
            "{said}"
        );
        let (status, _) = call(&app, "/api/v1/pc/wake", &phone, Value::Null).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            seen.lock().unwrap()[2]["event"]["header"]["name"],
            "DoorbellPress"
        );

        // Com o PC no ar, a Alexa ouve que ele já está ligado e nada é mandado.
        state.relay.next_within(Duration::from_millis(1)).await;
        let (_, said) = call(&app, "/api/v1/alexa", &key, turn_on).await;
        assert_eq!(said["event"]["header"]["name"], "Response");
        assert_eq!(seen.lock().unwrap().len(), 3);
        let (_, said) = call(
            &app,
            "/api/v1/alexa",
            &key,
            ask("Alexa.PowerController", "TurnOff", json!({})),
        )
        .await;
        assert_eq!(said["event"]["header"]["name"], "ErrorResponse");

        let (status, _) = call(&app, "/api/v1/pc/alexa/forget", &pc_token, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(state_of(&state).await.unwrap(), (false, false, None));
    }
}
