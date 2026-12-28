//! Rotas HTTP.
//!
//! `/api/c/{slug}` responde no mesmo formato do app Python, para a mesma
//! interface falar com os dois. `/api/v1/...` é o que só a nuvem tem.

use std::path::Path as FsPath;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{NaiveDateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::auth::Device;
use crate::error::{ApiError, ApiResult};
use crate::relay::Head;
use crate::schema::{self, Table};
use crate::sync::{self, IncomingChange, PullResult, PushResult};
use crate::{
    ai, alexa, auth, hooks, notes, oauth, pair, proxy, push, values, wake, widget, AppState,
};

pub fn router(state: AppState, web: &FsPath) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/v1/me", get(me))
        .route("/api/v1/session", post(session_start))
        .route("/api/v1/session/end", post(session_end))
        .route("/api/v1/sync/push", post(push))
        .route("/api/v1/sync/pull", get(pull))
        .route("/api/v1/notes/push", post(notes_push))
        .route("/api/v1/notes/pull", get(notes_pull))
        .route("/api/v1/widget", get(widget::summary))
        .route("/api/v1/widget/key", post(widget::create_key))
        .route("/api/v1/push/status", get(push::status))
        .route(
            "/api/v1/push/settings",
            get(push::read_settings).post(push::write_settings),
        )
        .route("/api/v1/push/subscribe", post(push::subscribe))
        .route("/api/v1/push/unsubscribe", post(push::unsubscribe))
        .route("/api/v1/push/test", post(push::test))
        .route("/api/v1/push/send", post(push::send_custom))
        .route("/api/v1/pair/start", post(pair_start))
        .route("/api/v1/pair/claim", post(pair_claim))
        .route("/api/v1/devices", get(devices))
        .route("/api/v1/devices/{id}/revoke", post(revoke_device))
        .route("/api/v1/pc/status", get(pc_status))
        .route("/api/v1/pc/wake", get(wake::status).post(wake::wake))
        .route("/api/v1/pc/wake/key", post(wake::put_key))
        .route("/api/v1/pc/wake/key/forget", post(wake::forget_key))
        // A skill própria da Alexa (alexa.rs): o PC configura, o Lambda repassa os pedidos.
        .route("/api/v1/pc/alexa", post(alexa::put))
        .route("/api/v1/pc/alexa/forget", post(alexa::forget))
        .route("/api/v1/alexa", post(alexa::directive))
        // Webhooks de entrada (hooks.rs): a porta é pública, o PC busca o que chegou.
        .route(
            "/w/{token}",
            post(hooks::receive).layer(DefaultBodyLimit::max(hooks::BODY_LIMIT)),
        )
        .route("/api/v1/hooks/pull", post(hooks::pull))
        .route("/api/v1/relay/next", get(relay_next))
        .route("/api/v1/relay/part/{id}", post(relay_part))
        .route("/api/v1/c/{slug}", get(list_records))
        .route("/api/v1/c/{slug}/{id}", get(get_record))
        // Chat "Gestão com Gemini" (ai.rs).
        .route("/api/v1/ai/status", get(ai::status))
        .route("/api/v1/ai/key", post(ai::put_key))
        .route("/api/v1/ai/key/forget", post(ai::forget_key))
        .route("/api/v1/ai/chats", get(ai::list_chats).post(ai::new_chat))
        .route("/api/v1/ai/chats/{id}", get(ai::get_chat))
        .route("/api/v1/ai/chats/{id}/messages", post(ai::ask))
        // Login OAuth do conector (oauth.rs).
        .route(
            "/.well-known/oauth-protected-resource",
            get(oauth::protected_resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(oauth::protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::authorization_server),
        )
        .route(
            "/oauth/authorize",
            get(oauth::authorize).post(oauth::approve),
        )
        .route("/oauth/token", post(oauth::token))
        .route("/oauth/revoke", post(oauth::revoke))
        .route("/sw.js", get(worker))
        .nest_service("/_m", site(web))
        // Todo o resto é o app do PC, entregue pelo túnel.
        .fallback(proxy::proxy)
        .layer(DefaultBodyLimit::max(proxy::BODY_LIMIT))
        .with_state(state)
}

pub const SITE_CSP: &str = "default-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Os arquivos do site da nuvem (entrada e modo reduzido).
fn site(dir: &FsPath) -> Router {
    let header = |name, value: &'static str| {
        SetResponseHeaderLayer::overriding(name, HeaderValue::from_static(value))
    };
    Router::new()
        .fallback_service(ServeDir::new(dir))
        .layer(header(header::CACHE_CONTROL, "no-cache"))
        .layer(header(header::CONTENT_SECURITY_POLICY, SITE_CSP))
        .layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header(header::REFERRER_POLICY, "no-referrer"))
}

/// O service worker do site: recebe os avisos (push.rs) e mostra na tela do
/// aparelho. Não intercepta pedidos nem guarda páginas: o app continua vindo da
/// rede. A primeira versão do site guardava páginas; o `activate` apaga o que
/// sobrou dela, menos o idioma escolhido, que o site deixa em `tzg-idioma` (web/idioma.js).
const WORKER: &str = r#"importScripts('/_m/aviso-idioma.js');
const idioma = async () => {
  try {
    const saved = await caches.match('/_m/idioma', { cacheName: 'tzg-idioma' });
    if (saved) return await saved.text();
  } catch (error) { /* sem a escolha gravada, vale o idioma do aparelho */ }
  return (self.navigator.language || 'pt').toLowerCase().startsWith('pt') ? 'pt' : 'en';
};
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(
  caches.keys().then((keys) => Promise.all(keys.filter((key) => key !== 'tzg-idioma').map((key) => caches.delete(key))))
    .then(() => self.clients.claim())));
self.addEventListener('push', (event) => {
  let data = {};
  try { data = event.data ? event.data.json() : {}; } catch (error) { data = {}; }
  // O iPhone cancela a inscrição de quem recebe um push e não mostra nada.
  event.waitUntil(idioma().then((lang) => (lang === 'en' ? self.avisoEmIngles : (text) => text || '')).then((say) => self.registration.showNotification(say(data.title) || 'Tzolkin Gestão', {
    body: say(data.body),
    tag: data.tag || undefined,
    icon: '/_m/icons/icon-192.png',
    badge: '/_m/icons/icon-192.png',
    data: { url: typeof data.url === 'string' && data.url.startsWith('/') ? data.url : '/' },
  })));
});
self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const url = (event.notification.data && event.notification.data.url) || '/';
  event.waitUntil(self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((open) => {
    const app = open.find((client) => 'focus' in client);
    if (!app) return self.clients.openWindow(url);
    if (url !== '/' && 'navigate' in app) app.navigate(url).catch(() => {});
    return app.focus();
  }));
});
"#;

async fn worker() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        WORKER,
    )
}

/// O cookie que leva o token nas páginas (o navegador não manda o cabeçalho
/// Authorization ao abrir um endereço). Só o servidor lê.
fn session_cookie(token: &str, seconds: u64) -> HeaderValue {
    let cookie = format!(
        "{}={token}; Path=/; Max-Age={seconds}; HttpOnly; Secure; SameSite=Lax",
        auth::COOKIE
    );
    HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static(""))
}

const SESSION_SECONDS: u64 = 400 * 24 * 3600;

/// Troca o token (cabeçalho Authorization) pelo cookie de sessão.
async fn session_start(_device: Device, headers: HeaderMap) -> Response {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .or_else(|| auth::cookie(&headers, auth::COOKIE))
        .unwrap_or_default()
        .trim()
        .to_string();
    (
        [(header::SET_COOKIE, session_cookie(&token, SESSION_SECONDS))],
        Json(json!({ "ok": true })),
    )
        .into_response()
}

async fn session_end() -> Response {
    (
        [(header::SET_COOKIE, session_cookie("", 0))],
        Json(json!({ "ok": true })),
    )
        .into_response()
}

async fn pc_status(State(state): State<AppState>, _device: Device) -> Json<Value> {
    Json(json!({ "online": state.relay.online() }))
}

fn host_only(device: &Device) -> ApiResult<()> {
    if device.host {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "Só o computador atende os pedidos dos outros aparelhos.".into(),
    ))
}

async fn relay_next(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    Ok(Json(json!({ "jobs": state.relay.next().await })))
}

#[derive(Deserialize)]
struct PartParams {
    #[serde(default)]
    done: u8,
}

/// Uma parte da resposta do PC a um pedido do túnel. O corpo do POST são os
/// bytes; o cabeçalho `x-relay-head` (JSON em base64) vem na primeira parte.
async fn relay_part(
    State(state): State<AppState>,
    device: Device,
    Path(id): Path<String>,
    Query(params): Query<PartParams>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    let head = match headers.get("x-relay-head") {
        None => None,
        Some(value) => Some(
            STANDARD
                .decode(value.as_bytes())
                .ok()
                .and_then(|json| serde_json::from_slice::<Head>(&json).ok())
                .ok_or_else(|| ApiError::Invalid("Cabeçalho da resposta inválido.".into()))?,
        ),
    };
    let delivered = state.relay.part(&id, head, body, params.done == 1).await;
    Ok(Json(json!({ "delivered": delivered })))
}

async fn pair_start(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    let (code, expires) = pair::start(&state.db, &device.id).await?;
    Ok(Json(json!({
        "code": format!("{}-{}", &code[..4], &code[4..]),
        "expires_at": values::format_datetime(expires),
    })))
}

#[derive(Deserialize)]
struct ClaimBody {
    code: String,
    #[serde(default)]
    name: String,
}

const CLAIM_WINDOW: Duration = Duration::from_secs(600);
const CLAIM_LIMIT: usize = 10;

/// Sem login: é por aqui que um aparelho novo entra. Dez códigos errados em dez
/// minutos (de qualquer origem) fecham a porta até a janela passar.
async fn pair_claim(
    State(state): State<AppState>,
    Json(body): Json<ClaimBody>,
) -> ApiResult<Response> {
    {
        let mut failed = state
            .failed_claims
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        while failed
            .front()
            .is_some_and(|t| now.duration_since(*t) > CLAIM_WINDOW)
        {
            failed.pop_front();
        }
        if failed.len() >= CLAIM_LIMIT {
            return Err(ApiError::TooMany(
                "Muitas tentativas. Espere dez minutos e gere um código novo.".into(),
            ));
        }
    }
    let name: String = body.name.trim().chars().take(60).collect();
    let name = if name.is_empty() { "Celular" } else { &name };
    match pair::claim(&state.db, &body.code, name).await? {
        Some((device, token)) => Ok((
            [(header::SET_COOKIE, session_cookie(&token, SESSION_SECONDS))],
            Json(json!({
                "token": token,
                "device": { "id": device.id, "name": device.name },
            })),
        )
            .into_response()),
        None => {
            state
                .failed_claims
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back(Instant::now());
            Err(ApiError::Invalid(
                "Código errado, já usado ou vencido.".into(),
            ))
        }
    }
}

async fn devices(State(state): State<AppState>, device: Device) -> ApiResult<Json<Vec<Value>>> {
    type Row = (
        String,
        String,
        NaiveDateTime,
        Option<NaiveDateTime>,
        String,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, created_at, last_seen_at, kind, scope FROM devices \
         WHERE revoked_at IS NULL ORDER BY created_at",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, created, seen, kind, scope)| {
                json!({
                    "current": id == device.id,
                    "id": id,
                    "name": name,
                    "created_at": values::format_datetime(created),
                    "last_seen_at": seen.map(values::format_datetime),
                    // Conector: o escopo ("leitura" ou "gravacao"); aparelho: null.
                    "connector": (kind == "conector")
                        .then(|| scope.unwrap_or_else(|| "leitura".into())),
                })
            })
            .collect(),
    ))
}

async fn revoke_device(
    State(state): State<AppState>,
    _device: Device,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let done = sqlx::query("UPDATE devices SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
        .bind(Utc::now().naive_utc())
        .bind(&id)
        .execute(&state.db)
        .await?
        .rows_affected();
    if done == 0 {
        return Err(ApiError::NotFound("Aparelho não encontrado.".into()));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let db = sqlx::query("SELECT 1").execute(&state.db).await.is_ok();
    // `pc`: o app do PC está ligado ao túnel agora.
    Json(json!({
        "ok": db,
        "db": db,
        "pc": state.relay.online(),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn me(device: Device) -> Json<Value> {
    Json(json!({ "id": device.id, "name": device.name }))
}

#[derive(Deserialize)]
struct PushBody {
    changes: Vec<IncomingChange>,
}

async fn push(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<PushBody>,
) -> ApiResult<Json<PushResult>> {
    if body.changes.len() > 2000 {
        return Err(ApiError::Invalid(
            "Mande no máximo 2000 mudanças por vez.".into(),
        ));
    }
    Ok(Json(sync::push(&state.db, &device.id, body.changes).await?))
}

#[derive(Deserialize)]
struct PullParams {
    #[serde(default)]
    since: i64,
    #[serde(default = "default_limit")]
    limit: i64,
}

fn default_limit() -> i64 {
    500
}

async fn pull(
    State(state): State<AppState>,
    device: Device,
    Query(p): Query<PullParams>,
) -> ApiResult<Json<PullResult>> {
    Ok(Json(
        sync::pull(&state.db, &device.id, p.since, p.limit).await?,
    ))
}

#[derive(Deserialize)]
struct NotesBody {
    notes: Vec<notes::IncomingNote>,
}

async fn notes_push(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<NotesBody>,
) -> ApiResult<Json<notes::PushResult>> {
    if body.notes.len() > notes::PUSH_MAX_NOTES {
        return Err(ApiError::Invalid(format!(
            "Mande no máximo {} notas por vez.",
            notes::PUSH_MAX_NOTES
        )));
    }
    Ok(Json(notes::push(&state.db, &device.id, body.notes).await?))
}

#[derive(Deserialize)]
struct NotesPullParams {
    #[serde(default)]
    since: i64,
    #[serde(default = "default_notes_limit")]
    limit: i64,
}

fn default_notes_limit() -> i64 {
    100
}

async fn notes_pull(
    State(state): State<AppState>,
    device: Device,
    Query(p): Query<NotesPullParams>,
) -> ApiResult<Json<notes::PullResult>> {
    Ok(Json(
        notes::pull(&state.db, &device.id, p.since, p.limit).await?,
    ))
}

fn table_from(slug: &str) -> ApiResult<&'static Table> {
    schema::table(slug).ok_or_else(|| ApiError::NotFound(format!("Coleção desconhecida: {slug}.")))
}

#[derive(Deserialize)]
struct ListParams {
    #[serde(default)]
    q: String,
}

async fn list_records(
    State(state): State<AppState>,
    _device: Device,
    Path(slug): Path<String>,
    Query(p): Query<ListParams>,
) -> ApiResult<Json<Vec<Map<String, Value>>>> {
    let table = table_from(&slug)?;
    let mut sql = format!(
        "SELECT {} FROM `{}` WHERE deleted_at IS NULL",
        values::select_list(table),
        table.table
    );
    let query_text = p.q.trim();
    if !query_text.is_empty() {
        sql.push_str(&format!(" AND `{}` LIKE ?", table.title));
    }
    sql.push_str(" ORDER BY created_at");
    let mut query = sqlx::query(&sql);
    if !query_text.is_empty() {
        let escaped = query_text
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        query = query.bind(format!("%{escaped}%"));
    }
    let rows = query.fetch_all(&state.db).await?;
    let records = rows
        .iter()
        .map(|r| values::row_to_json(table, r))
        .collect::<Result<_, _>>()?;
    Ok(Json(records))
}

async fn get_record(
    State(state): State<AppState>,
    _device: Device,
    Path((slug, id)): Path<(String, String)>,
) -> ApiResult<Json<Map<String, Value>>> {
    let table = table_from(&slug)?;
    let sql = format!(
        "SELECT {} FROM `{}` WHERE id = ? AND deleted_at IS NULL",
        values::select_list(table),
        table.table
    );
    let row = sqlx::query(&sql)
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Registro não encontrado.".into()))?;
    Ok(Json(values::row_to_json(table, &row)?))
}
