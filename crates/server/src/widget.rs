//! O widget da tela inicial do celular (no iPhone, pelo app Scriptable).
//!
//! O widget roda fora do navegador, sem o cookie do aparelho, então tem uma
//! chave própria. Ela só lê `/api/v1/widget`, um resumo pequeno do dia: não
//! entra em nenhuma outra rota, não grava nada e pode ser desligada sozinha em
//! Aparelhos. Gerar uma chave nova para o mesmo aparelho desliga a anterior.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use chrono::{Duration, NaiveDate, Utc};
use serde_json::{json, Value};
use sqlx::MySqlPool;

use crate::auth::{self, Device};
use crate::error::ApiResult;
use crate::push;
use crate::AppState;

/// Quantas tarefas vão pelo nome (o widget grande mostra até aqui).
const TASKS_MAX: i64 = 8;
/// A versão do script que a página entrega (`web/widget-scriptable.js`, a
/// constante VERSAO de lá). Script mais antigo mostra que há um novo para copiar.
const SCRIPT_VERSION: u32 = 2;

/// Cria a chave do widget deste aparelho. Ela só aparece nesta resposta.
pub async fn create_key(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    let name = format!("Widget · {}", device.name);
    let token = auth::create_widget_key(&state.db, &name).await?;
    Ok(Json(json!({ "key": token, "name": name })))
}

/// O resumo que o widget desenha.
pub async fn summary(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    auth::identify_widget(&headers, &state.db).await?;
    let now = Utc::now().with_timezone(&push::brasilia());
    Ok(Json(
        build(
            &state.db,
            now.date_naive(),
            &now.format("%H:%M").to_string(),
        )
        .await?,
    ))
}

async fn build(db: &MySqlPool, day: NaiveDate, clock: &str) -> Result<Value, sqlx::Error> {
    let digest = push::digest(db, day).await?;
    let tasks: Vec<(String, String, Option<NaiveDate>)> = sqlx::query_as(
        "SELECT id, title, due_on FROM tasks WHERE deleted_at IS NULL AND status <> 'concluida' \
         AND due_on <= ? ORDER BY due_on DESC, title LIMIT ?",
    )
    .bind(day)
    .bind(TASKS_MAX)
    .fetch_all(db)
    .await?;
    let meetings: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, `time`, title FROM meetings WHERE deleted_at IS NULL AND status <> 'cancelada' AND day = ? ORDER BY `time`",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    // O dinheiro dos próximos sete dias, contando hoje.
    let week: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT kind, COUNT(*), CAST(COALESCE(SUM(amount_cents), 0) AS SIGNED) FROM transactions \
         WHERE deleted_at IS NULL AND status = 'pendente' AND due_on BETWEEN ? AND ? GROUP BY kind",
    )
    .bind(day)
    .bind(day + Duration::days(6))
    .fetch_all(db)
    .await?;
    let of = |kind: &str| {
        week.iter()
            .find(|(k, _, _)| k == kind)
            .map_or((0, 0), |(_, n, cents)| (*n, *cents))
    };
    let (pay_n, pay_cents) = of("despesa");
    let (receive_n, receive_cents) = of("receita");
    Ok(json!({
        "script": SCRIPT_VERSION,
        "day": day.to_string(),
        "label": day.format("%d/%m").to_string(),
        "updated": clock,
        "tasks": {
            "today": digest.tasks_today,
            "late": digest.tasks_late,
            "items": tasks.iter().map(|(id, title, due)| json!({
                "id": id,
                "title": push::clip(title, 80),
                "late": due.is_some_and(|due| due < day),
            })).collect::<Vec<_>>(),
        },
        "meetings": meetings.iter().map(|(id, time, title)| json!({
            "id": id,
            "time": time,
            "title": push::clip(title, 80),
        })).collect::<Vec<_>>(),
        "money": {
            "pay_today": { "count": digest.bills, "text": push::money(digest.bills_cents) },
            "pay_week": { "count": pay_n, "text": push::money(pay_cents) },
            "receive_week": { "count": receive_n, "text": push::money(receive_cents) },
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    async fn call(app: &axum::Router, method: &str, uri: &str, token: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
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
    async fn chave_do_widget_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("chave_do_widget_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let app = crate::routes::router(
            AppState {
                db: db.clone(),
                failed_claims: std::sync::Arc::default(),
                relay: std::sync::Arc::default(),
                shell: std::sync::Arc::new(b"site".to_vec()),
                public_url: "https://gestao.teste".into(),
                ai: std::sync::Arc::new(crate::ai::Config::new(None, String::new())),
            },
            &web,
        );
        let name = format!("iPhone {}", auth::new_id());
        let (phone_device, phone) = auth::create_device(&db, &name).await.unwrap();

        // O aparelho gera a chave do widget.
        let (status, made) = call(&app, "POST", "/api/v1/widget/key", &phone).await;
        assert_eq!(status, StatusCode::OK);
        let key = made["key"].as_str().unwrap().to_string();
        assert!(key.starts_with("tzw_"));

        // Uma tarefa atrasada e uma reunião de hoje aparecem no resumo.
        let today = Utc::now().with_timezone(&push::brasilia()).date_naive();
        let stamp = "2031-03-01T10:00:00+00:00";
        let record = |title: &str, extra: Value| {
            let mut payload = json!({ "title": title, "created_at": stamp, "updated_at": stamp });
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            payload.as_object().unwrap().clone()
        };
        let (task, meeting) = (auth::new_id(), auth::new_id());
        let late = (today - Duration::days(2)).to_string();
        let changes = vec![
            crate::sync::IncomingChange {
                entity: "tarefas".into(),
                entity_id: task.clone(),
                op: "create".into(),
                payload: record(
                    &format!("Atrasada {task}"),
                    json!({ "due_on": late, "status": "a_fazer" }),
                ),
            },
            crate::sync::IncomingChange {
                entity: "reunioes".into(),
                entity_id: meeting.clone(),
                op: "create".into(),
                payload: record(
                    &format!("Reunião {meeting}"),
                    json!({ "day": today.to_string(), "time": "23:59", "status": "agendada" }),
                ),
            },
        ];
        let pushed = crate::sync::push(&db, &phone_device.id, changes)
            .await
            .unwrap();
        assert_eq!(pushed.applied, 2, "{:?}", pushed.errors);

        let (status, data) = call(&app, "GET", "/api/v1/widget", &key).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(data["day"], today.to_string());
        assert!(data["tasks"]["late"].as_i64().unwrap() >= 1);
        assert!(data["meetings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["title"] == format!("Reunião {meeting}") && m["id"] == meeting.as_str()));
        assert!(data["tasks"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["id"].as_str().is_some_and(|id| !id.is_empty())));
        assert_eq!(data["script"], SCRIPT_VERSION);
        assert!(data["money"]["pay_week"]["text"]
            .as_str()
            .unwrap()
            .starts_with("R$ "));

        // A chave do widget não entra em mais nada; a do aparelho não serve de chave de widget.
        for (method, uri) in [
            ("GET", "/api/v1/me"),
            ("GET", "/api/v1/devices"),
            ("GET", "/api/v1/push/status"),
            ("GET", "/api/v1/notes/pull?since=0"),
            ("POST", "/api/v1/widget/key"),
        ] {
            let (status, _) = call(&app, method, uri, &key).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        }
        let (status, _) = call(&app, "GET", "/api/v1/widget", &phone).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // No cookie ela também não vale.
        let request = Request::builder()
            .uri("/api/v1/widget")
            .header(header::COOKIE, format!("{}={key}", auth::COOKIE))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        // Gerar outra desliga a anterior; desligar em Aparelhos também corta.
        let (_, second) = call(&app, "POST", "/api/v1/widget/key", &phone).await;
        let second = second["key"].as_str().unwrap().to_string();
        assert_eq!(
            call(&app, "GET", "/api/v1/widget", &key).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&app, "GET", "/api/v1/widget", &second).await.0,
            StatusCode::OK
        );
        let (_, devices) = call(&app, "GET", "/api/v1/devices", &phone).await;
        let widget = devices
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == format!("Widget · {name}"))
            .expect("o widget aparece em Aparelhos");
        let revoke = format!("/api/v1/devices/{}/revoke", widget["id"].as_str().unwrap());
        assert!(call(&app, "POST", &revoke, &phone).await.0.is_success());
        assert_eq!(
            call(&app, "GET", "/api/v1/widget", &second).await.0,
            StatusCode::UNAUTHORIZED
        );

        for id in [&task, &meeting] {
            sqlx::query("UPDATE tasks SET deleted_at = NOW(6) WHERE id = ?")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("UPDATE meetings SET deleted_at = NOW(6) WHERE id = ?")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
    }
}
