//! Ligar o PC pelo celular.
//!
//! O sinal que acorda o PC (Wake-on-LAN) só vale dentro da rede de casa, e a nuvem
//! não entra nela. Quem manda é a Echo: a nuvem dispara um gatilho do Voice Monkey,
//! ele inicia uma rotina da Alexa, e a rotina liga o PC cadastrado na skill
//! RemoteRelay. O token do Voice Monkey fica cifrado com `SECRET_KEY`; só o PC troca.
//!
//! Quem tem a própria skill (alexa.rs) não passa por nenhum dos dois: ela vem primeiro.

use std::time::Duration;

use axum::extract::State;
use axum::Json;
use chrono::{NaiveDateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ai::{open, seal};
use crate::auth::Device;
use crate::error::{ApiError, ApiResult};
use crate::{alexa, values, AppState};

pub const DEFAULT_URL: &str = "https://api-v3.voicemonkey.io/trigger";
/// Quanto esperar o Voice Monkey.
const PATIENCE: Duration = Duration::from_secs(15);
/// Um pedido por vez: toques seguidos não gastam a cota do mês.
const PAUSE_SECONDS: i64 = 20;

pub(crate) fn host_only(device: &Device) -> ApiResult<()> {
    if device.host {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "Só o computador troca a ligação com a Alexa.".into(),
    ))
}

pub(crate) fn secret(state: &AppState) -> ApiResult<&[u8; 32]> {
    state
        .ai
        .secret
        .as_ref()
        .ok_or_else(|| ApiError::Unavailable(state.ai.problem.clone()))
}

#[derive(Deserialize)]
pub struct KeyBody {
    token: String,
    trigger: String,
}

/// Token sem espaço e gatilho no formato do Voice Monkey ("ligar-o-pc-3f7k2").
fn check(body: &KeyBody) -> Result<(&str, &str), &'static str> {
    let (token, trigger) = (body.token.trim(), body.trigger.trim());
    if !(8..=500).contains(&token.len()) || !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err("Token do Voice Monkey em formato estranho. Copie de novo, inteiro.");
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if trigger.is_empty() || trigger.len() > 100 || !trigger.chars().all(plain) {
        return Err("O ID do gatilho tem só letras, números e traços, como ligar-o-pc-3f7k2.");
    }
    Ok((token, trigger))
}

pub async fn put_key(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<KeyBody>,
) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    let (token, trigger) = check(&body).map_err(|said| ApiError::Invalid(said.into()))?;
    let sealed = seal(secret(&state)?, token);
    let ending = &token[token.len() - 4..];
    sqlx::query(
        "INSERT INTO pc_wake (id, sealed, ending, gatilho, updated_by, updated_at) \
         VALUES (1, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE sealed = VALUES(sealed), \
         ending = VALUES(ending), gatilho = VALUES(gatilho), updated_by = VALUES(updated_by), \
         updated_at = VALUES(updated_at), asked_at = NULL",
    )
    .bind(sealed)
    .bind(ending)
    .bind(trigger)
    .bind(&device.id)
    .bind(Utc::now().naive_utc())
    .execute(&state.db)
    .await?;
    Ok(Json(
        json!({ "ok": true, "ending": ending, "trigger": trigger }),
    ))
}

pub async fn forget_key(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    sqlx::query("DELETE FROM pc_wake")
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Se dá para ligar o PC daqui, e o último pedido.
pub async fn status(State(state): State<AppState>, _device: Device) -> ApiResult<Json<Value>> {
    type Row = (String, String, Option<NaiveDateTime>, Option<String>);
    let row: Option<Row> =
        sqlx::query_as("SELECT ending, gatilho, asked_at, asked_by FROM pc_wake WHERE id = 1")
            .fetch_optional(&state.db)
            .await?;
    let (skill, linked, name) = alexa::state_of(&state).await?;
    Ok(Json(json!({
        "ready": linked || (row.is_some() && state.ai.secret.is_some()),
        "skill": skill,
        "skill_linked": linked,
        "skill_name": name,
        "ending": row.as_ref().map(|r| r.0.clone()),
        "trigger": row.as_ref().map(|r| r.1.clone()),
        "asked_at": row.as_ref().and_then(|r| r.2).map(values::format_datetime),
        "asked_by": row.and_then(|r| r.3),
    })))
}

/// O botão "Ligar o PC". O PC também pode chamar, para testar a corrente até a Alexa
/// com ele ligado.
pub async fn wake(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    if !device.host && state.relay.online() {
        return Ok(Json(
            json!({ "online": true, "message": "O PC já está ligado." }),
        ));
    }
    if alexa::state_of(&state).await?.1 {
        alexa::press(&state, &device.name).await?;
        tracing::info!(aparelho = %device.name, "pedido para ligar o PC, pela skill");
        return Ok(Json(
            json!({ "online": false, "message": "Pedido entregue à Alexa." }),
        ));
    }
    let row: Option<(Vec<u8>, String)> =
        sqlx::query_as("SELECT sealed, gatilho FROM pc_wake WHERE id = 1")
            .fetch_optional(&state.db)
            .await?;
    let Some((sealed, trigger)) = row else {
        return Err(ApiError::Unavailable(
            "Falta ligar a Alexa: com o PC ligado, abra Integrações → Ambientes.".into(),
        ));
    };
    let token = open(secret(&state)?, &sealed).ok_or_else(|| {
        ApiError::Unavailable(
            "O token guardado não abre mais. Cole de novo em Integrações → Ambientes, no PC."
                .into(),
        )
    })?;
    // Num comando só: dois toques ao mesmo tempo não passam os dois.
    let now = Utc::now().naive_utc();
    let mine = sqlx::query(
        "UPDATE pc_wake SET asked_at = ?, asked_by = ? \
         WHERE id = 1 AND (asked_at IS NULL OR asked_at < ?)",
    )
    .bind(now)
    .bind(device.name.chars().take(100).collect::<String>())
    .bind(now - chrono::Duration::seconds(PAUSE_SECONDS))
    .execute(&state.db)
    .await?;
    if mine.rows_affected() == 0 {
        return Err(ApiError::TooMany(
            "O pedido acabou de sair. Espere o PC subir antes de tentar de novo.".into(),
        ));
    }
    if let Err(said) = fire(&state.ai.http, &state.ai.wake_url, &token, &trigger).await {
        // Não saiu: a próxima tentativa não precisa esperar.
        sqlx::query("UPDATE pc_wake SET asked_at = NULL WHERE id = 1")
            .execute(&state.db)
            .await?;
        return Err(ApiError::Unavailable(said));
    }
    tracing::info!(aparelho = %device.name, "pedido para ligar o PC");
    Ok(Json(
        json!({ "online": false, "message": "Pedido entregue à Alexa." }),
    ))
}

/// Dispara o gatilho. O 200 diz que o Voice Monkey aceitou, não que o PC ligou.
async fn fire(http: &reqwest::Client, url: &str, token: &str, trigger: &str) -> Result<(), String> {
    let response = http
        .post(url)
        .timeout(PATIENCE)
        .bearer_auth(token)
        .json(&json!({ "device": trigger }))
        .send()
        .await
        .map_err(|error| {
            // Sem o endereço nem o token: só o tipo da falha.
            tracing::warn!(demorou = error.is_timeout(), "Voice Monkey sem resposta");
            "O Voice Monkey não respondeu. Tente de novo em instantes.".to_string()
        })?;
    let status = response.status().as_u16();
    if response.status().is_success() {
        return Ok(());
    }
    let body: Value = response.json().await.unwrap_or(Value::Null);
    let code = body["error"].as_str().unwrap_or_default();
    tracing::warn!(status, code, "Voice Monkey recusou");
    Err(refusal(status, code))
}

fn refusal(status: u16, code: &str) -> String {
    match (status, code) {
        (401, _) => {
            "O Voice Monkey recusou o token. Cole um novo em Integrações → Ambientes, no PC.".into()
        }
        (404, _) => {
            "O Voice Monkey não achou o gatilho. Confira o ID em Integrações → Ambientes, no PC."
                .into()
        }
        (429, "MONTHLY_QUOTA_EXCEEDED") => {
            "A cota do mês do Voice Monkey acabou. Peça à Alexa por voz ou pelo app dela.".into()
        }
        (429, _) => "O Voice Monkey pediu para esperar um pouco. Tente em alguns minutos.".into(),
        _ => format!("O Voice Monkey não conseguiu falar com a Alexa (erro {status})."),
    }
}

/// Os testes no banco dividem a mesma ligação com a Alexa: um de cada vez.
#[cfg(test)]
pub(crate) static ONE_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::body::{to_bytes, Body};
    use axum::http::{header, HeaderMap, Request, StatusCode};
    use tower::ServiceExt;

    use super::*;
    use crate::ai::Config;

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// Um Voice Monkey de mentira: responde na ordem e guarda o que recebeu.
    async fn fake_monkey(answers: Vec<(u16, Value)>) -> (String, Seen) {
        let seen: Seen = Arc::default();
        let answers = Arc::new(Mutex::new(std::collections::VecDeque::from(answers)));
        let kept = seen.clone();
        let app = axum::Router::new().route(
            "/trigger",
            axum::routing::post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let auth = headers["authorization"].to_str().unwrap().to_string();
                kept.lock().unwrap().push((auth, body));
                let (status, answer) = answers.lock().unwrap().pop_front().unwrap();
                async move { (StatusCode::from_u16(status).unwrap(), Json(answer)) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/trigger", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, seen)
    }

    fn body(token: &str, trigger: &str) -> KeyBody {
        KeyBody {
            token: token.into(),
            trigger: trigger.into(),
        }
    }

    #[test]
    fn token_e_gatilho_conferidos() {
        assert_eq!(
            check(&body(" token-de-teste ", " ligar-o-pc-3f7k2 ")),
            Ok(("token-de-teste", "ligar-o-pc-3f7k2"))
        );
        assert!(check(&body("curto", "ligar")).is_err());
        assert!(check(&body("token com espaço", "ligar")).is_err());
        assert!(check(&body("token-de-teste", "../outro")).is_err());
        assert!(check(&body("token-de-teste", "")).is_err());
    }

    #[tokio::test]
    async fn dispara_e_explica_a_recusa() {
        let (url, seen) = fake_monkey(vec![
            (200, json!({ "success": true, "data": "OK" })),
            (401, json!({ "error": "INVALID_TOKEN" })),
            (404, json!({ "error": "DEVICE_NOT_FOUND" })),
            (429, json!({ "error": "MONTHLY_QUOTA_EXCEEDED" })),
            (500, json!({ "error": "ALEXA_TRIGGER_FAILED" })),
        ])
        .await;
        let http = reqwest::Client::new();
        assert_eq!(fire(&http, &url, "segredo-tok", "ligar").await, Ok(()));
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen[0].0, "Bearer segredo-tok");
            assert_eq!(seen[0].1, json!({ "device": "ligar" }));
        }
        for expected in ["recusou o token", "não achou", "cota do mês", "Alexa"] {
            let said = fire(&http, &url, "segredo-tok", "ligar").await.unwrap_err();
            assert!(said.contains(expected), "{said}");
            assert!(!said.contains("segredo-tok"));
        }
        let said = fire(&http, "http://127.0.0.1:1/trigger", "segredo-tok", "ligar")
            .await
            .unwrap_err();
        assert!(said.contains("não respondeu"), "{said}");
    }

    async fn send(
        app: &axum::Router,
        method: &str,
        uri: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    // Roda quando TEST_DATABASE_URL aponta para um banco de teste (o CI sobe um MySQL).
    #[tokio::test]
    async fn ligar_o_pc_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("ligar_o_pc_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let _alone = ONE_TEST.lock().await;
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let (monkey, seen) = fake_monkey(vec![
            (500, json!({ "error": "ALEXA_TRIGGER_FAILED" })),
            (200, json!({ "success": true })),
            (200, json!({ "success": true })),
        ])
        .await;
        let mut ai = Config::new(Some([5u8; 32]), String::new());
        ai.wake_url = monkey;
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
        let (pc, pc_token) = crate::auth::create_device(&db, "PC que dorme")
            .await
            .unwrap();
        sqlx::query("UPDATE devices SET host = 1 WHERE id = ?")
            .bind(&pc.id)
            .execute(&db)
            .await
            .unwrap();
        let (_, phone) = crate::auth::create_device(&db, "Celular que acorda")
            .await
            .unwrap();
        let ask = || send(&app, "POST", "/api/v1/pc/wake", &phone, Value::Null);

        // Sem configurar, o botão nem aparece e o pedido explica o que falta.
        let (_, body) = send(&app, "GET", "/api/v1/pc/wake", &phone, Value::Null).await;
        assert_eq!(body["ready"], false);
        assert_eq!(ask().await.0, StatusCode::SERVICE_UNAVAILABLE);

        // Só o PC guarda o token, e a nuvem nunca o devolve.
        let key = json!({ "token": "token-secreto-9876", "trigger": "ligar-o-pc-1a2b3" });
        let uri = "/api/v1/pc/wake/key";
        let (status, _) = send(&app, "POST", uri, &phone, key.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(&app, "POST", uri, &pc_token, key).await;
        assert_eq!(status, StatusCode::OK);
        let (_, body) = send(&app, "GET", "/api/v1/pc/wake", &phone, Value::Null).await;
        assert_eq!(body["ready"], true);
        assert_eq!(body["ending"], "9876");
        assert!(!body.to_string().contains("token-secreto"));

        // Falhou: pode tentar logo. Saiu: o toque seguinte espera.
        assert_eq!(ask().await.0, StatusCode::SERVICE_UNAVAILABLE);
        let (status, body) = ask().await;
        assert_eq!((status, &body["online"]), (StatusCode::OK, &json!(false)));
        assert_eq!(ask().await.0, StatusCode::TOO_MANY_REQUESTS);
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            assert_eq!(seen[1].1, json!({ "device": "ligar-o-pc-1a2b3" }));
        }

        // Com o PC no ar, o celular não dispara nada; o PC pode testar.
        state.relay.next_within(Duration::from_millis(1)).await;
        assert_eq!(ask().await.1["online"], true);
        sqlx::query("UPDATE pc_wake SET asked_at = NULL")
            .execute(&db)
            .await
            .unwrap();
        let (status, _) = send(&app, "POST", "/api/v1/pc/wake", &pc_token, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(seen.lock().unwrap().len(), 3);

        let uri = "/api/v1/pc/wake/key/forget";
        assert_eq!(
            send(&app, "POST", uri, &pc_token, Value::Null).await.0,
            StatusCode::OK
        );
        let (_, body) = send(&app, "GET", "/api/v1/pc/wake", &phone, Value::Null).await;
        assert_eq!(body["ready"], false);
    }
}
