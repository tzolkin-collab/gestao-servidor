//! Webhooks de entrada: a porta para outros sistemas mandarem dados à gestão.
//!
//! `POST /w/{token}` é público: quem tem o endereço pode mandar. A nuvem não sabe
//! para que serve cada porta nem interpreta o corpo: confere o resumo do token,
//! guarda e devolve 202. O PC busca, transforma em registro e confirma; só então o
//! evento é apagado daqui.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{hash_token, Device};
use crate::error::{ApiError, ApiResult};
use crate::AppState;

/// Tamanho máximo de um envio.
pub const BODY_LIMIT: usize = 256 * 1024;
/// Quantos envios esperam por porta com o PC desligado.
const QUEUE_LIMIT: i64 = 500;
/// Quantos eventos vão por vez para o PC.
const PAGE: i64 = 20;
const KEYS_LIMIT: usize = 50;

pub async fn receive(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let hash = hash_token(&token);
    let known: Option<(String,)> = sqlx::query_as("SELECT hash FROM hook_keys WHERE hash = ?")
        .bind(&hash)
        .fetch_optional(&state.db)
        .await?;
    if known.is_none() {
        return Err(ApiError::NotFound("Webhook desconhecido.".into()));
    }
    let (waiting,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM hook_events WHERE hash = ?")
        .bind(&hash)
        .fetch_one(&state.db)
        .await?;
    if waiting >= QUEUE_LIMIT {
        return Err(ApiError::TooMany(
            "A fila deste webhook está cheia. Tente mais tarde.".into(),
        ));
    }
    let content_type: String = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    sqlx::query(
        "INSERT INTO hook_events (hash, content_type, body, received_at) VALUES (?, ?, ?, ?)",
    )
    .bind(&hash)
    .bind(content_type)
    .bind(String::from_utf8_lossy(&body).into_owned())
    .bind(Utc::now().naive_utc())
    .execute(&state.db)
    .await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))))
}

#[derive(Deserialize)]
pub struct PullBody {
    /// O resumo de cada porta que vale agora. As que saírem da lista param de receber.
    keys: Vec<String>,
    /// Os eventos que o PC já guardou.
    #[serde(default)]
    done: Vec<String>,
}

fn check(body: &PullBody) -> Result<Vec<i64>, &'static str> {
    let hash = |k: &String| k.len() == 64 && k.chars().all(|c| c.is_ascii_hexdigit());
    if body.keys.len() > KEYS_LIMIT || !body.keys.iter().all(hash) {
        return Err("Lista de webhooks inválida.");
    }
    if body.done.len() > 1000 {
        return Err("Confirmações demais num pedido só.");
    }
    body.done
        .iter()
        .map(|id| id.parse().map_err(|_| "Confirmação inválida."))
        .collect()
}

pub async fn pull(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<PullBody>,
) -> ApiResult<Json<Value>> {
    if !device.host {
        return Err(ApiError::Forbidden(
            "Só o computador busca os webhooks.".into(),
        ));
    }
    let done = check(&body).map_err(|said| ApiError::Invalid(said.into()))?;
    let mut tx = state.db.begin().await?;
    for id in done {
        sqlx::query("DELETE FROM hook_events WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    let known: Vec<(String,)> = sqlx::query_as("SELECT hash FROM hook_keys")
        .fetch_all(&mut *tx)
        .await?;
    for (hash,) in known.iter().filter(|(hash,)| !body.keys.contains(hash)) {
        for sql in [
            "DELETE FROM hook_events WHERE hash = ?",
            "DELETE FROM hook_keys WHERE hash = ?",
        ] {
            sqlx::query(sql).bind(hash).execute(&mut *tx).await?;
        }
    }
    for hash in &body.keys {
        if !known.iter().any(|(k,)| k == hash) {
            sqlx::query("INSERT IGNORE INTO hook_keys (hash, created_at) VALUES (?, ?)")
                .bind(hash)
                .bind(Utc::now().naive_utc())
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    let rows: Vec<(i64, String, String, String)> =
        sqlx::query_as("SELECT id, hash, content_type, body FROM hook_events ORDER BY id LIMIT ?")
            .bind(PAGE)
            .fetch_all(&state.db)
            .await?;
    let events: Vec<Value> = rows
        .into_iter()
        .map(|(id, key, content_type, body)| {
            json!({ "id": id.to_string(), "key": key, "content_type": content_type, "body": body })
        })
        .collect();
    Ok(Json(json!({ "events": events })))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tower::ServiceExt;

    use super::*;

    fn body(keys: &[&str], done: &[&str]) -> PullBody {
        let own = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        PullBody {
            keys: own(keys),
            done: own(done),
        }
    }

    #[test]
    fn confere_o_pedido_do_pc() {
        let hash = "a".repeat(64);
        assert_eq!(check(&body(&[&hash], &["7", "8"])), Ok(vec![7, 8]));
        assert!(check(&body(&["curto"], &[])).is_err());
        assert!(check(&body(&[], &["x"])).is_err());
        assert!(check(&body(&[hash.as_str(); 51], &[])).is_err());
    }

    async fn send(
        app: &axum::Router,
        uri: &str,
        token: Option<&str>,
        body: Vec<u8>,
    ) -> (StatusCode, Value) {
        let mut request = Request::post(uri).header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let request = request.body(Body::from(body)).unwrap();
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
    async fn webhooks_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("webhooks_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let state = AppState {
            db: db.clone(),
            failed_claims: Arc::default(),
            relay: Arc::default(),
            shell: Arc::new(b"site".to_vec()),
            public_url: "https://gestao.teste".into(),
            ai: Arc::new(crate::ai::Config::new(Some([5u8; 32]), String::new())),
        };
        let app = crate::routes::router(state, &web);
        let (pc, pc_token) = crate::auth::create_device(&db, "PC dos webhooks")
            .await
            .unwrap();
        sqlx::query("UPDATE devices SET host = 1 WHERE id = ?")
            .bind(&pc.id)
            .execute(&db)
            .await
            .unwrap();
        let (_, phone) = crate::auth::create_device(&db, "Celular dos webhooks")
            .await
            .unwrap();
        let uri = "/api/v1/hooks/pull";
        let hash = hash_token("porta-de-teste");
        let ask = |keys: Value, done: Value| {
            let body = json!({ "keys": keys, "done": done }).to_string();
            send(&app, uri, Some(&pc_token), body.into_bytes())
        };

        // Sem o PC registrar, o endereço não existe; o celular não registra.
        let door = "/w/porta-de-teste";
        assert_eq!(
            send(&app, door, None, b"{}".to_vec()).await.0,
            StatusCode::NOT_FOUND
        );
        let wanted = json!({ "keys": [hash] }).to_string().into_bytes();
        assert_eq!(
            send(&app, uri, Some(&phone), wanted.clone()).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(&app, uri, None, wanted).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (status, body) = ask(json!([hash]), json!([])).await;
        assert_eq!((status, &body["events"]), (StatusCode::OK, &json!([])));

        // Chega de fora sem login, espera o PC e só sai depois da confirmação.
        let sent = r#"{"nome":"Ana"}"#;
        assert_eq!(
            send(&app, door, None, sent.into()).await.0,
            StatusCode::ACCEPTED
        );
        let big = vec![b'x'; BODY_LIMIT + 1];
        assert_eq!(
            send(&app, door, None, big).await.0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        let (_, body) = ask(json!([hash]), json!([])).await;
        assert_eq!(body["events"][0]["body"], sent);
        assert_eq!(body["events"][0]["key"], json!(hash));
        let id = body["events"][0]["id"].clone();
        let (_, body) = ask(json!([hash]), json!([])).await;
        assert_eq!(body["events"][0]["id"], id);
        let (_, body) = ask(json!([hash]), json!([id])).await;
        assert_eq!(body["events"], json!([]));

        // Apagada no PC, a porta fecha.
        ask(json!([]), json!([])).await;
        assert_eq!(
            send(&app, door, None, b"{}".to_vec()).await.0,
            StatusCode::NOT_FOUND
        );
    }
}
