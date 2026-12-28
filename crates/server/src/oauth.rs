//! Login OAuth do conector (etapa 3 de `docs/conector-remoto.md`, no app).
//!
//! O Claude entra como cliente OAuth. Há um cliente só, criado aqui pelo comando
//! `gestao-server cliente-oauth`, com o endereço de retorno do Claude; não há registro
//! dinâmico. O fluxo é o de código de autorização com PKCE S256, mais renovação.
//!
//! Quem aprova é um aparelho já pareado (o cookie do site): a tela de consentimento
//! só abre nele, e é nela que se escolhe leitura ou gravação. Cada aprovação vira um
//! conector na lista de aparelhos, que se revoga como qualquer outro.
//!
//! Tokens: o de acesso vale uma hora; o de renovação vale 60 dias e é trocado a cada
//! uso (o anterior deixa de valer). O banco guarda só o SHA-256 de cada um.

use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{Duration, NaiveDateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;

use crate::auth::{self, Device, Scope};
use crate::error::ApiError;
use crate::AppState;

/// Os endereços de retorno do Claude (claude.ai e o domínio novo).
pub const CLAUDE_CALLBACKS: &[&str] = &[
    "https://claude.ai/api/mcp/auth_callback",
    "https://claude.com/api/mcp/auth_callback",
];
/// Onde o MCP atende (etapa 4). É o "resource" da descoberta.
pub const RESOURCE_PATH: &str = "/mcp";
const ACCESS_SECONDS: i64 = 3600;
const REFRESH_DAYS: i64 = 60;
const CODE_MINUTES: i64 = 5;

// -- clientes ----------------------------------------------------------------------

pub struct Client {
    pub id: String,
    pub name: String,
    pub redirects: Vec<String>,
}

/// Cria o cliente OAuth. Devolve o client ID e o secret, que só existe agora.
pub async fn create_client(
    db: &MySqlPool,
    name: &str,
    redirects: &[String],
) -> Result<(String, String), sqlx::Error> {
    let id = format!("tzgc_{}", &auth::new_secret("")[..24]);
    let secret = auth::new_secret("tzs_");
    sqlx::query(
        "INSERT INTO oauth_clients (client_id, secret_hash, name, redirect_uris, created_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(auth::hash_token(&secret))
    .bind(name)
    .bind(redirects.join(" "))
    .bind(Utc::now().naive_utc())
    .execute(db)
    .await?;
    Ok((id, secret))
}

async fn find_client(
    db: &MySqlPool,
    id: &str,
    secret: Option<&str>,
) -> Result<Option<Client>, sqlx::Error> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT name, redirect_uris FROM oauth_clients \
         WHERE client_id = ? AND revoked_at IS NULL AND (? IS NULL OR secret_hash = ?)",
    )
    .bind(id)
    .bind(secret.map(|_| 1))
    .bind(secret.map(auth::hash_token))
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(name, redirects)| Client {
        id: id.to_string(),
        name,
        redirects: redirects.split_whitespace().map(String::from).collect(),
    }))
}

// -- descoberta (RFC 9728 e RFC 8414) ----------------------------------------------

pub async fn protected_resource(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(resource_metadata(&state.public_url))
}

pub async fn authorization_server(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(server_metadata(&state.public_url))
}

fn resource_metadata(base: &str) -> serde_json::Value {
    json!({
        "resource": format!("{base}{RESOURCE_PATH}"),
        "authorization_servers": [base],
        "scopes_supported": ["leitura", "gravacao"],
        "bearer_methods_supported": ["header"],
        "resource_name": "Tzolkin Gestão",
    })
}

fn server_metadata(base: &str) -> serde_json::Value {
    json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
        "revocation_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
        "scopes_supported": ["leitura", "gravacao"],
        "authorization_response_iss_parameter_supported": true,
    })
}

// -- autorização -------------------------------------------------------------------

/// Os parâmetros do pedido de autorização. O formulário de consentimento manda os
/// mesmos de volta, mais a decisão e o escopo escolhido.
#[derive(Debug, Default, Deserialize)]
pub struct AuthorizeParams {
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    scope: String,
    /// Só no formulário: "aprovar" ou "recusar".
    #[serde(default)]
    decision: String,
    /// Só no formulário: "leitura" ou "gravacao".
    #[serde(default)]
    escopo: String,
}

/// Por que o pedido não segue.
#[derive(Debug, PartialEq)]
enum Refusal {
    /// Cliente ou retorno inválido: mostra o erro aqui (português, inglês), nunca redireciona.
    Page((&'static str, &'static str)),
    /// O resto volta ao cliente, no endereço de retorno (RFC 6749, 4.1.2.1).
    Back(&'static str, &'static str),
}

fn check(params: &AuthorizeParams, client: Option<&Client>) -> Result<(), Refusal> {
    let Some(client) = client else {
        return Err(Refusal::Page((
            "Cliente OAuth desconhecido ou revogado.",
            "Unknown or revoked OAuth client.",
        )));
    };
    if !client.redirects.contains(&params.redirect_uri) {
        return Err(Refusal::Page((
            "Endereço de retorno não autorizado para este cliente.",
            "Return address not authorized for this client.",
        )));
    }
    if params.response_type != "code" {
        return Err(Refusal::Back(
            "unsupported_response_type",
            "Só o fluxo de código (response_type=code).",
        ));
    }
    if params.code_challenge_method != "S256" || !valid_challenge(&params.code_challenge) {
        return Err(Refusal::Back("invalid_request", "PKCE S256 é obrigatório."));
    }
    if params.state.len() > 512 {
        return Err(Refusal::Back("invalid_request", "state longo demais."));
    }
    Ok(())
}

/// PKCE S256: o SHA-256 em base64url sem preenchimento tem 43 caracteres.
fn valid_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// RFC 7636: 43 a 128 caracteres "unreserved".
fn valid_verifier(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    valid_verifier(verifier)
        && URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge
}

/// O aparelho pareado que vai aprovar. `Ok(None)`: este navegador não está pareado.
async fn approver(headers: &HeaderMap, db: &MySqlPool) -> Result<Option<Device>, ApiError> {
    match auth::identify(headers, db).await {
        Ok(device) if device.connector.is_none() => Ok(Some(device)),
        Ok(_) | Err(ApiError::Unauthorized(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

pub async fn authorize(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<AuthorizeParams>, QueryRejection>,
) -> Response {
    let lang = Lang::of(&headers);
    let Ok(Query(params)) = query else {
        return page(
            lang,
            StatusCode::BAD_REQUEST,
            lang.pick("Erro", "Error"),
            &message(lang.pick(
                "Pedido de autorização inválido.",
                "Invalid authorization request.",
            )),
            None,
        );
    };
    let client = match find_client(&state.db, &params.client_id, None).await {
        Ok(client) => client,
        Err(error) => return ApiError::from(error).into_response(),
    };
    if let Err(refusal) = check(&params, client.as_ref()) {
        return refuse(lang, refusal, &params, &state.public_url);
    }
    let client = client.expect("conferido em check");
    match approver(&headers, &state.db).await {
        Ok(Some(device)) => consent(lang, &client, &params, &device),
        Ok(None) => not_paired(lang, &state.public_url),
        Err(error) => error.into_response(),
    }
}

/// A resposta do formulário de consentimento.
pub async fn approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    form: Result<Form<AuthorizeParams>, FormRejection>,
) -> Response {
    let lang = Lang::of(&headers);
    let Ok(Form(params)) = form else {
        return page(
            lang,
            StatusCode::BAD_REQUEST,
            lang.pick("Erro", "Error"),
            &message(lang.pick("Formulário inválido.", "Invalid form.")),
            None,
        );
    };
    // O cookie já não vai em POST de outro site (SameSite); esta é a segunda trava.
    if crate::proxy::cross_site(&headers) {
        return page(
            lang,
            StatusCode::FORBIDDEN,
            lang.pick("Erro", "Error"),
            &message(lang.pick("Pedido de outra origem.", "Request from another origin.")),
            None,
        );
    }
    let client = match find_client(&state.db, &params.client_id, None).await {
        Ok(client) => client,
        Err(error) => return ApiError::from(error).into_response(),
    };
    if let Err(refusal) = check(&params, client.as_ref()) {
        return refuse(lang, refusal, &params, &state.public_url);
    }
    let device = match approver(&headers, &state.db).await {
        Ok(Some(device)) => device,
        Ok(None) => return not_paired(lang, &state.public_url),
        Err(error) => return error.into_response(),
    };
    if params.decision != "aprovar" {
        return back(
            &params,
            &[
                ("error", "access_denied"),
                ("error_description", "Acesso recusado."),
            ],
            &state.public_url,
        );
    }
    let scope = if params.escopo == "gravacao" {
        Scope::Write
    } else {
        Scope::Read
    };
    match issue_code(&state.db, &params, scope, &device.id).await {
        Ok(code) => back(&params, &[("code", &code)], &state.public_url),
        Err(error) => ApiError::from(error).into_response(),
    }
}

async fn issue_code(
    db: &MySqlPool,
    params: &AuthorizeParams,
    scope: Scope,
    approved_by: &str,
) -> Result<String, sqlx::Error> {
    let code = auth::new_secret("");
    let now = Utc::now().naive_utc();
    sqlx::query("DELETE FROM oauth_codes WHERE expires_at < ?")
        .bind(now - Duration::days(1))
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO oauth_codes (code_hash, client_id, redirect_uri, challenge, scope, \
         approved_by, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(auth::hash_token(&code))
    .bind(&params.client_id)
    .bind(&params.redirect_uri)
    .bind(&params.code_challenge)
    .bind(scope.as_str())
    .bind(approved_by)
    .bind(now)
    .bind(now + Duration::minutes(CODE_MINUTES))
    .execute(db)
    .await?;
    Ok(code)
}

fn refuse(lang: Lang, refusal: Refusal, params: &AuthorizeParams, base: &str) -> Response {
    match refusal {
        Refusal::Page(text) => page(
            lang,
            StatusCode::BAD_REQUEST,
            lang.pick("Erro", "Error"),
            &message(lang.pick(text.0, text.1)),
            None,
        ),
        Refusal::Back(error, description) => back(
            params,
            &[("error", error), ("error_description", description)],
            base,
        ),
    }
}

/// Volta ao cliente com o resultado, o `state` dele e o emissor (RFC 9207).
fn back(params: &AuthorizeParams, pairs: &[(&str, &str)], base: &str) -> Response {
    let mut all: Vec<(&str, &str)> = pairs.to_vec();
    if !params.state.is_empty() {
        all.push(("state", &params.state));
    }
    all.push(("iss", base));
    let location = with_query(&params.redirect_uri, &all);
    let mut response = StatusCode::SEE_OTHER.into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn with_query(uri: &str, pairs: &[(&str, &str)]) -> String {
    let query: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect();
    let separator = if uri.contains('?') { '&' } else { '?' };
    format!("{uri}{separator}{}", query.join("&"))
}

/// Percent-encoding de tudo que não é "unreserved" (RFC 3986).
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

// -- as telas ----------------------------------------------------------------------

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            other => other.to_string(),
        })
        .collect()
}

/// "https://claude.ai/api/..." → "https://claude.ai".
fn origin_of(uri: &str) -> Option<&str> {
    let start = uri.find("://")? + 3;
    let end = uri[start..].find('/').map_or(uri.len(), |i| start + i);
    (end > start).then(|| &uri[..end])
}

/// O idioma das telas daqui, pelo que o navegador pede. Sem o cabeçalho, português.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lang {
    Pt,
    En,
}

impl Lang {
    fn of(headers: &HeaderMap) -> Self {
        let wanted = headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("pt");
        if wanted.trim().to_ascii_lowercase().starts_with("pt") {
            Lang::Pt
        } else {
            Lang::En
        }
    }

    fn pick<'a>(self, pt: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Pt => pt,
            Lang::En => en,
        }
    }
}

fn message(text: &str) -> String {
    format!("<p>{}</p>", escape(text))
}

/// Página sem script. `form_to`: a origem para onde o formulário pode levar (o
/// navegador aplica `form-action` também ao redirecionamento que vem depois).
fn page(
    lang: Lang,
    status: StatusCode,
    title: &str,
    body: &str,
    form_to: Option<&str>,
) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"{code}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title} · Tzolkin Gestão</title><style>{STYLE}</style></head>\
         <body><main><h1>{title}</h1>{body}</main></body></html>",
        code = lang.pick("pt-BR", "en"),
        title = escape(title),
    );
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; \
         frame-ancestors 'none'; form-action 'self'{}",
        form_to
            .map(|origin| format!(" {origin}"))
            .unwrap_or_default()
    );
    let mut response = (status, html).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(value) = HeaderValue::from_str(&csp) {
        headers.insert(header::CONTENT_SECURITY_POLICY, value);
    }
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // "same-origin", e não "no-referrer": com "no-referrer" o navegador manda
    // `Origin: null` no POST do formulário, e a trava de origem o recusaria.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

const STYLE: &str = "body{margin:0;font:16px/1.5 system-ui,sans-serif;background:#1b1a18;\
color:#ece9e2}main{max-width:440px;margin:10vh auto;padding:0 20px}h1{font-size:20px}\
fieldset{border:1px solid #3a3733;border-radius:10px;padding:12px 16px;margin:20px 0}\
label{display:block;margin:6px 0}small{color:#a39e94}.acoes{display:flex;gap:10px}\
button{flex:1;padding:10px;border-radius:8px;border:1px solid #3a3733;background:#2a2825;\
color:inherit;font:inherit;cursor:pointer}button[value=aprovar]{background:#c96442;\
border-color:#c96442;color:#fff}a{color:#e08a6a}";

fn consent(lang: Lang, client: &Client, params: &AuthorizeParams, device: &Device) -> Response {
    let write = params.scope.split_whitespace().any(|s| s == "gravacao");
    let hidden: String = [
        ("response_type", &params.response_type),
        ("client_id", &params.client_id),
        ("redirect_uri", &params.redirect_uri),
        ("code_challenge", &params.code_challenge),
        ("code_challenge_method", &params.code_challenge_method),
        ("state", &params.state),
    ]
    .iter()
    .map(|(name, value)| {
        format!(
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
            escape(value)
        )
    })
    .collect();
    let checked = |yes: bool| if yes { " checked" } else { "" };
    let text = lang
        .pick(CONSENT_PT, CONSENT_EN)
        .replace("{read}", checked(!write))
        .replace("{write}", checked(write))
        .replacen("{device}", &escape(&device.name), 1)
        .replacen("{client}", &escape(&client.name), 1)
        // Por último: vem do pedido (`state`), e um marcador escrito nele não pode ser trocado.
        .replacen("{hidden}", &hidden, 1);
    page(
        lang,
        StatusCode::OK,
        lang.pick("Ligar o conector", "Connect the connector"),
        &text,
        origin_of(&params.redirect_uri),
    )
}

const CONSENT_PT: &str =
    "<p><strong>{client}</strong> quer acessar o Tzolkin Gestão pelo conector.</p>\
     <p><small>Ele só usa o MCP do computador: lê projetos, tarefas, financeiro, \
     reuniões e notas. Não abre o navegador, a tela nem as sessões do PC.</small></p>\
     <form method=\"post\" action=\"/oauth/authorize\">{hidden}\
     <fieldset><label><input type=\"radio\" name=\"escopo\" value=\"leitura\"{read}> \
     Só leitura</label><label><input type=\"radio\" name=\"escopo\" value=\"gravacao\"{write}> \
     Leitura e gravação<br><small>Gravar ainda depende da chave no PC \
     (GESTAO_CONNECTOR_WRITE).</small></label></fieldset>\
     <div class=\"acoes\"><button name=\"decision\" value=\"recusar\">Recusar</button>\
     <button name=\"decision\" value=\"aprovar\">Aprovar</button></div></form>\
     <p><small>Aprovando por: {device}. O acesso aparece na lista de aparelhos, \
     onde dá para revogar.</small></p>";

const CONSENT_EN: &str =
    "<p><strong>{client}</strong> wants to access Tzolkin Gestão through the connector.</p>\
     <p><small>It only uses the computer's MCP: it reads projects, tasks, finance, \
     meetings and notes. It can't open the PC's browser, screen or sessions.</small></p>\
     <form method=\"post\" action=\"/oauth/authorize\">{hidden}\
     <fieldset><label><input type=\"radio\" name=\"escopo\" value=\"leitura\"{read}> \
     Read only</label><label><input type=\"radio\" name=\"escopo\" value=\"gravacao\"{write}> \
     Read and write<br><small>Writing also depends on the setting on the PC \
     (GESTAO_CONNECTOR_WRITE).</small></label></fieldset>\
     <div class=\"acoes\"><button name=\"decision\" value=\"recusar\">Decline</button>\
     <button name=\"decision\" value=\"aprovar\">Approve</button></div></form>\
     <p><small>Approving as: {device}. The access shows up in the list of devices, \
     where you can revoke it.</small></p>";

fn not_paired(lang: Lang, base: &str) -> Response {
    let body = lang
        .pick(
            "<p>Este navegador ainda não está ligado ao Tzolkin Gestão, e só um aparelho \
             pareado pode aprovar o conector.</p>\
             <p>Gere um código de pareamento no celular ou no PC, abra \
             <a href=\"{base}/_m/\" target=\"_blank\" rel=\"noopener\">{base}/_m/</a> neste \
             navegador, digite o código e depois recarregue esta página.</p>",
            "<p>This browser isn't connected to Tzolkin Gestão yet, and only a paired \
             device can approve the connector.</p>\
             <p>Generate a pairing code on the phone or the PC, open \
             <a href=\"{base}/_m/\" target=\"_blank\" rel=\"noopener\">{base}/_m/</a> in this \
             browser, type the code, then reload this page.</p>",
        )
        .replace("{base}", &escape(base));
    page(
        lang,
        StatusCode::UNAUTHORIZED,
        lang.pick("Parear este navegador", "Pair this browser"),
        &body,
        None,
    )
}

// -- token -------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub struct TokenForm {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    let mut response = (
        status,
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// O cliente se identifica pelo cabeçalho Basic ou pelos campos do formulário.
fn credentials(headers: &HeaderMap, form: &TokenForm) -> Option<(String, String)> {
    let basic = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|v| STANDARD.decode(v.trim()).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok());
    if let Some(pair) = basic {
        let (id, secret) = pair.split_once(':')?;
        return Some((id.to_string(), secret.to_string()));
    }
    (!form.client_id.is_empty() && !form.client_secret.is_empty())
        .then(|| (form.client_id.clone(), form.client_secret.clone()))
}

async fn client_of(
    db: &MySqlPool,
    headers: &HeaderMap,
    form: &TokenForm,
) -> Result<Client, Response> {
    let invalid = || {
        oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "Cliente desconhecido ou secret errado.",
        )
    };
    let (id, secret) = credentials(headers, form).ok_or_else(invalid)?;
    match find_client(db, &id, Some(&secret)).await {
        Ok(Some(client)) => Ok(client),
        Ok(None) => Err(invalid()),
        Err(error) => Err(ApiError::from(error).into_response()),
    }
}

pub async fn token(
    State(state): State<AppState>,
    headers: HeaderMap,
    form: Result<Form<TokenForm>, FormRejection>,
) -> Response {
    let Ok(Form(form)) = form else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "O corpo vai como application/x-www-form-urlencoded.",
        );
    };
    let client = match client_of(&state.db, &headers, &form).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let result = match form.grant_type.as_str() {
        "authorization_code" => exchange(&state.db, &client, &form).await,
        "refresh_token" => refresh(&state.db, &client, &form).await,
        _ => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "unsupported_grant_type",
                "Só authorization_code e refresh_token.",
            )
        }
    };
    result.unwrap_or_else(|error| ApiError::from(error).into_response())
}

fn invalid_grant(description: &str) -> Response {
    oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", description)
}

/// Os dois tokens novos e os SHA-256 deles.
struct Pair {
    access: String,
    refresh: String,
}

impl Pair {
    fn new() -> Self {
        Pair {
            access: auth::new_secret("tzc_"),
            refresh: auth::new_secret("tzr_"),
        }
    }

    fn response(&self, scope: &str) -> Response {
        let mut response = Json(json!({
            "access_token": self.access,
            "token_type": "Bearer",
            "expires_in": ACCESS_SECONDS,
            "refresh_token": self.refresh,
            "scope": scope,
        }))
        .into_response();
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
        response
    }
}

fn deadlines(now: NaiveDateTime) -> (NaiveDateTime, NaiveDateTime) {
    (
        now + Duration::seconds(ACCESS_SECONDS),
        now + Duration::days(REFRESH_DAYS),
    )
}

/// Troca o código pelo primeiro par de tokens e cria o conector.
async fn exchange(
    db: &MySqlPool,
    client: &Client,
    form: &TokenForm,
) -> Result<Response, sqlx::Error> {
    let now = Utc::now().naive_utc();
    let code_hash = auth::hash_token(&form.code);
    // Gasta o código antes de conferir o resto: um verificador errado também o queima.
    let taken = sqlx::query(
        "UPDATE oauth_codes SET used_at = ? \
         WHERE code_hash = ? AND used_at IS NULL AND expires_at > ?",
    )
    .bind(now)
    .bind(&code_hash)
    .bind(now)
    .execute(db)
    .await?
    .rows_affected();
    if taken != 1 {
        return Ok(invalid_grant("Código inválido, já usado ou vencido."));
    }
    let (client_id, redirect_uri, challenge, scope, approved_by): (
        String,
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT client_id, redirect_uri, challenge, scope, approved_by \
             FROM oauth_codes WHERE code_hash = ?",
    )
    .bind(&code_hash)
    .fetch_one(db)
    .await?;
    if client_id != client.id || redirect_uri != form.redirect_uri {
        return Ok(invalid_grant(
            "O código não é deste cliente ou deste retorno.",
        ));
    }
    if !pkce_matches(&form.code_verifier, &challenge) {
        return Ok(invalid_grant("O code_verifier não confere."));
    }
    // Quem aprovou foi revogado nesse meio-tempo: a aprovação cai junto.
    let approver: Option<(String,)> =
        sqlx::query_as("SELECT id FROM devices WHERE id = ? AND revoked_at IS NULL")
            .bind(&approved_by)
            .fetch_optional(db)
            .await?;
    if approver.is_none() {
        return Ok(invalid_grant("O aparelho que aprovou foi revogado."));
    }
    let pair = Pair::new();
    let (access_until, refresh_until) = deadlines(now);
    sqlx::query(
        "INSERT INTO devices (id, name, token_hash, created_at, kind, scope, client_id, \
         expires_at, refresh_hash, refresh_expires_at) \
         VALUES (?, ?, ?, ?, 'conector', ?, ?, ?, ?, ?)",
    )
    .bind(auth::new_id())
    .bind(&client.name)
    .bind(auth::hash_token(&pair.access))
    .bind(now)
    .bind(&scope)
    .bind(&client.id)
    .bind(access_until)
    .bind(auth::hash_token(&pair.refresh))
    .bind(refresh_until)
    .execute(db)
    .await?;
    Ok(pair.response(&scope))
}

/// Troca o token de renovação por um par novo. O anterior deixa de valer.
async fn refresh(
    db: &MySqlPool,
    client: &Client,
    form: &TokenForm,
) -> Result<Response, sqlx::Error> {
    let now = Utc::now().naive_utc();
    let pair = Pair::new();
    let (access_until, refresh_until) = deadlines(now);
    let new_refresh = auth::hash_token(&pair.refresh);
    let changed = sqlx::query(
        "UPDATE devices SET token_hash = ?, expires_at = ?, refresh_hash = ?, \
         refresh_expires_at = ? \
         WHERE refresh_hash = ? AND client_id = ? AND kind = 'conector' \
         AND revoked_at IS NULL AND refresh_expires_at > ?",
    )
    .bind(auth::hash_token(&pair.access))
    .bind(access_until)
    .bind(&new_refresh)
    .bind(refresh_until)
    .bind(auth::hash_token(&form.refresh_token))
    .bind(&client.id)
    .bind(now)
    .execute(db)
    .await?
    .rows_affected();
    if changed != 1 {
        return Ok(invalid_grant(
            "Token de renovação inválido, revogado ou vencido.",
        ));
    }
    let (scope,): (Option<String>,) =
        sqlx::query_as("SELECT scope FROM devices WHERE refresh_hash = ?")
            .bind(&new_refresh)
            .fetch_one(db)
            .await?;
    Ok(pair.response(scope.as_deref().unwrap_or("leitura")))
}

/// RFC 7009: revoga o conector dono do token (de acesso ou de renovação). Responde
/// 200 mesmo quando o token não existe, como a norma pede.
pub async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    form: Result<Form<TokenForm>, FormRejection>,
) -> Response {
    let Ok(Form(form)) = form else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Formulário inválido.",
        );
    };
    let client = match client_of(&state.db, &headers, &form).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let hash = auth::hash_token(&form.token);
    let done = sqlx::query(
        "UPDATE devices SET revoked_at = ? WHERE client_id = ? AND revoked_at IS NULL \
         AND (token_hash = ? OR refresh_hash = ?)",
    )
    .bind(Utc::now().naive_utc())
    .bind(&client.id)
    .bind(&hash)
    .bind(&hash)
    .execute(&state.db)
    .await;
    match done {
        Ok(_) => StatusCode::OK.into_response(),
        Err(error) => ApiError::from(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idioma_da_tela_segue_o_navegador() {
        let of = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static(value));
            Lang::of(&headers)
        };
        assert_eq!(of("pt-BR,pt;q=0.9,en;q=0.8"), Lang::Pt);
        assert_eq!(of("en-US,en;q=0.9"), Lang::En);
        assert_eq!(of("de"), Lang::En);
        assert_eq!(Lang::of(&HeaderMap::new()), Lang::Pt);
        for mark in ["{client}", "{device}", "{hidden}", "{read}", "{write}"] {
            assert!(
                CONSENT_PT.contains(mark) && CONSENT_EN.contains(mark),
                "{mark}"
            );
        }
    }

    fn client() -> Client {
        Client {
            id: "tzgc_1".into(),
            name: "Claude".into(),
            redirects: CLAUDE_CALLBACKS.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn params() -> AuthorizeParams {
        AuthorizeParams {
            response_type: "code".into(),
            client_id: "tzgc_1".into(),
            redirect_uri: CLAUDE_CALLBACKS[0].into(),
            code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
            code_challenge_method: "S256".into(),
            state: "abc".into(),
            ..Default::default()
        }
    }

    #[test]
    fn pkce_do_exemplo_da_rfc_7636() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert!(pkce_matches(
            verifier,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        ));
        assert!(!pkce_matches(
            verifier,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cN"
        ));
        assert!(!pkce_matches(
            "curto",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        ));
        assert!(!valid_verifier(&"a".repeat(129)));
        assert!(!valid_verifier(&format!("{}!", "a".repeat(43))));
    }

    #[test]
    fn pedido_de_autorizacao_conferido() {
        assert_eq!(check(&params(), Some(&client())), Ok(()));
        assert!(matches!(check(&params(), None), Err(Refusal::Page(_))));

        let mut other = params();
        other.redirect_uri = "https://mal.example/callback".into();
        assert!(matches!(
            check(&other, Some(&client())),
            Err(Refusal::Page(_))
        ));
        // Comparação exata: barra a mais também não serve.
        other.redirect_uri = format!("{}/", CLAUDE_CALLBACKS[0]);
        assert!(matches!(
            check(&other, Some(&client())),
            Err(Refusal::Page(_))
        ));

        let mut plain = params();
        plain.code_challenge_method = "plain".into();
        assert!(matches!(
            check(&plain, Some(&client())),
            Err(Refusal::Back("invalid_request", _))
        ));

        let mut missing = params();
        missing.code_challenge = String::new();
        assert!(matches!(
            check(&missing, Some(&client())),
            Err(Refusal::Back("invalid_request", _))
        ));

        let mut token = params();
        token.response_type = "token".into();
        assert!(matches!(
            check(&token, Some(&client())),
            Err(Refusal::Back("unsupported_response_type", _))
        ));
    }

    #[test]
    fn retorno_leva_o_state_codificado_e_o_emissor() {
        let mut p = params();
        p.state = "a b&c=d".into();
        let response = back(&p, &[("code", "xyz")], "https://gestao.example.com");
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response.headers()[header::LOCATION],
            "https://claude.ai/api/mcp/auth_callback?code=xyz&state=a%20b%26c%3Dd\
             &iss=https%3A%2F%2Fgestao.example.com"
        );
        assert_eq!(
            with_query("https://x.example/cb?a=1", &[("b", "2")]),
            "https://x.example/cb?a=1&b=2"
        );
    }

    #[test]
    fn tela_de_consentimento_escapa_e_libera_so_o_retorno() {
        let mut p = params();
        p.state = "\"><script>alert(1)</script>".into();
        let device = Device {
            id: "d".into(),
            name: "<iPhone>".into(),
            host: false,
            connector: None,
        };
        let response = consent(Lang::Pt, &client(), &p, &device);
        let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(
            csp.contains("form-action 'self' https://claude.ai"),
            "{csp}"
        );
        assert!(csp.contains("frame-ancestors 'none'"));
        assert_eq!(response.headers()[header::REFERRER_POLICY], "same-origin");
        assert_eq!(
            escape("<a href=\"x\">'"),
            "&lt;a href=&quot;x&quot;&gt;&#39;"
        );
        assert_eq!(
            origin_of("https://claude.ai/api/mcp/auth_callback"),
            Some("https://claude.ai")
        );
        assert_eq!(origin_of("https://claude.ai"), Some("https://claude.ai"));
        assert_eq!(origin_of("sem-esquema"), None);
    }

    #[test]
    fn credenciais_pelo_basic_ou_pelo_formulario() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Basic {}", STANDARD.encode("tzgc_1:tzs_abc"))
                .parse()
                .unwrap(),
        );
        let empty = TokenForm::default();
        assert_eq!(
            credentials(&headers, &empty),
            Some(("tzgc_1".into(), "tzs_abc".into()))
        );
        let form = TokenForm {
            client_id: "tzgc_2".into(),
            client_secret: "tzs_def".into(),
            ..Default::default()
        };
        assert_eq!(
            credentials(&HeaderMap::new(), &form),
            Some(("tzgc_2".into(), "tzs_def".into()))
        );
        assert_eq!(credentials(&HeaderMap::new(), &empty), None);
    }

    #[test]
    fn descoberta_so_anuncia_o_que_existe() {
        let server = server_metadata("https://gestao.example.com");
        assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
        assert!(server.get("registration_endpoint").is_none());
        assert_eq!(
            server["token_endpoint"],
            "https://gestao.example.com/oauth/token"
        );
        let resource = resource_metadata("https://gestao.example.com");
        assert_eq!(resource["resource"], "https://gestao.example.com/mcp");
        assert_eq!(
            resource["authorization_servers"],
            json!(["https://gestao.example.com"])
        );
    }

    // -- o fluxo inteiro, num MySQL de verdade --------------------------------------
    //
    // Roda quando TEST_DATABASE_URL aponta para um banco de teste (o CI sobe um MySQL).
    // Sem a variável, o teste avisa e passa.

    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use axum::Router;
    use tower::ServiceExt;

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    const BASE: &str = "https://gestao.teste";

    async fn send(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, String) {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, headers, String::from_utf8_lossy(&body).into_owned())
    }

    fn form_post(uri: &str, body: &str, extra: &[(&str, &str)]) -> Request<Body> {
        let mut request = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        request.body(Body::from(body.to_string())).unwrap()
    }

    fn query_value(location: &str, key: &str) -> Option<String> {
        location
            .split_once('?')?
            .1
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
            .map(String::from)
    }

    #[tokio::test]
    async fn fluxo_inteiro_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("fluxo_inteiro_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let state = AppState {
            db: db.clone(),
            failed_claims: std::sync::Arc::default(),
            relay: std::sync::Arc::default(),
            shell: std::sync::Arc::new(b"site".to_vec()),
            public_url: BASE.into(),
            ai: std::sync::Arc::new(crate::ai::Config::new(None, String::new())),
        };
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let app = crate::routes::router(state, &web);

        let redirect = CLAUDE_CALLBACKS[0];
        let (client_id, secret) = create_client(&db, "Claude", &[redirect.to_string()])
            .await
            .unwrap();
        let (phone, phone_token) = auth::create_device(&db, "Celular de teste").await.unwrap();
        let cookie = format!("{}={phone_token}", auth::COOKIE);
        let basic = format!("Basic {}", STANDARD.encode(format!("{client_id}:{secret}")));
        let authorize = format!(
            "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}\
             &code_challenge={CHALLENGE}&code_challenge_method=S256&state=s1&scope=leitura",
            encode(redirect)
        );

        // Sem aparelho pareado, a tela pede pareamento.
        let get = |cookie: Option<&str>| {
            let mut request = Request::builder().uri(&authorize);
            if let Some(cookie) = cookie {
                request = request.header(header::COOKIE, cookie);
            }
            request.body(Body::empty()).unwrap()
        };
        let (status, _, body) = send(&app, get(None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body.contains("Parear este navegador"));

        // Pareado, mostra o consentimento.
        let (status, _, body) = send(&app, get(Some(&cookie))).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Aprovar") && body.contains("Celular de teste"));

        // Aprova: volta ao Claude com o código e o state.
        let approve_body = format!(
            "response_type=code&client_id={client_id}&redirect_uri={}&code_challenge={CHALLENGE}\
             &code_challenge_method=S256&state=s1&escopo=leitura&decision=aprovar",
            encode(redirect)
        );
        let same_site = [
            ("cookie", cookie.as_str()),
            ("origin", BASE),
            ("host", "gestao.teste"),
        ];
        // De outro site, não.
        let other_site = [
            ("cookie", cookie.as_str()),
            ("sec-fetch-site", "cross-site"),
        ];
        let (status, _, _) = send(
            &app,
            form_post("/oauth/authorize", &approve_body, &other_site),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, headers, _) = send(
            &app,
            form_post("/oauth/authorize", &approve_body, &same_site),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let location = headers[header::LOCATION].to_str().unwrap().to_string();
        assert!(location.starts_with(redirect), "{location}");
        assert_eq!(query_value(&location, "state").as_deref(), Some("s1"));
        let code = query_value(&location, "code").unwrap();

        // Troca o código: secret errado, verificador errado e código repetido falham.
        let exchange = |verifier: &str| {
            format!(
                "grant_type=authorization_code&code={code}&redirect_uri={}&code_verifier={verifier}",
                encode(redirect)
            )
        };
        let wrong = format!(
            "Basic {}",
            STANDARD.encode(format!("{client_id}:tzs_errado"))
        );
        let (status, _, body) = send(
            &app,
            form_post(
                "/oauth/token",
                &exchange(VERIFIER),
                &[("authorization", &wrong)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        let (status, _, body) = send(
            &app,
            form_post(
                "/oauth/token",
                &exchange(VERIFIER),
                &[("authorization", &basic)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let tokens: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(tokens["scope"], "leitura");
        assert_eq!(tokens["expires_in"], ACCESS_SECONDS);
        let access = tokens["access_token"].as_str().unwrap().to_string();
        let refresh_1 = tokens["refresh_token"].as_str().unwrap().to_string();
        let (status, _, body) = send(
            &app,
            form_post(
                "/oauth/token",
                &exchange(VERIFIER),
                &[("authorization", &basic)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("invalid_grant"));

        // O token de acesso é um conector de leitura, fora das rotas da nuvem.
        let bearer = |token: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {token}").parse().unwrap(),
            );
            headers
        };
        let connector = auth::identify(&bearer(&access), &db).await.unwrap();
        assert_eq!(connector.connector, Some(Scope::Read));
        assert_eq!(connector.name, "Claude");
        let me = Request::builder()
            .uri("/api/v1/me")
            .header(header::AUTHORIZATION, format!("Bearer {access}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&app, me).await.0, StatusCode::FORBIDDEN);

        // Renova: par novo; o token de acesso e o de renovação antigos deixam de valer.
        let renew = |token: &str| format!("grant_type=refresh_token&refresh_token={token}");
        let (status, _, body) = send(
            &app,
            form_post(
                "/oauth/token",
                &renew(&refresh_1),
                &[("authorization", &basic)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let tokens: serde_json::Value = serde_json::from_str(&body).unwrap();
        let access_2 = tokens["access_token"].as_str().unwrap().to_string();
        let refresh_2 = tokens["refresh_token"].as_str().unwrap().to_string();
        assert!(auth::identify(&bearer(&access), &db).await.is_err());
        assert_eq!(
            auth::identify(&bearer(&access_2), &db).await.unwrap().id,
            connector.id,
            "a renovação mantém o mesmo conector na lista"
        );
        let (status, _, body) = send(
            &app,
            form_post(
                "/oauth/token",
                &renew(&refresh_1),
                &[("authorization", &basic)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("invalid_grant"));

        // Revogado pela lista de aparelhos: acaba o acesso e a renovação.
        let revoke = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/devices/{}/revoke", connector.id))
            .header(header::AUTHORIZATION, format!("Bearer {phone_token}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&app, revoke).await.0, StatusCode::OK);
        assert!(auth::identify(&bearer(&access_2), &db).await.is_err());
        let (status, _, _) = send(
            &app,
            form_post(
                "/oauth/token",
                &renew(&refresh_2),
                &[("authorization", &basic)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Um código com o verificador errado é recusado e queimado.
        let (_, headers, _) = send(
            &app,
            form_post("/oauth/authorize", &approve_body, &same_site),
        )
        .await;
        let code = query_value(headers[header::LOCATION].to_str().unwrap(), "code").unwrap();
        let bad = format!(
            "grant_type=authorization_code&code={code}&redirect_uri={}&code_verifier={}",
            encode(redirect),
            "x".repeat(43)
        );
        let (status, _, _) = send(
            &app,
            form_post("/oauth/token", &bad, &[("authorization", &basic)]),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let good = bad.replace(&"x".repeat(43), VERIFIER);
        let (status, _, _) = send(
            &app,
            form_post("/oauth/token", &good, &[("authorization", &basic)]),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "o código já foi queimado");

        // E a revogação pela norma (RFC 7009) num conector novo.
        let (_, headers, _) = send(
            &app,
            form_post("/oauth/authorize", &approve_body, &same_site),
        )
        .await;
        let code = query_value(headers[header::LOCATION].to_str().unwrap(), "code").unwrap();
        let fresh = format!(
            "grant_type=authorization_code&code={code}&redirect_uri={}&code_verifier={VERIFIER}",
            encode(redirect)
        );
        let (_, _, body) = send(
            &app,
            form_post("/oauth/token", &fresh, &[("authorization", &basic)]),
        )
        .await;
        let tokens: serde_json::Value = serde_json::from_str(&body).unwrap();
        let access_3 = tokens["access_token"].as_str().unwrap();
        let (status, _, _) = send(
            &app,
            form_post(
                "/oauth/revoke",
                &format!("token={access_3}"),
                &[("authorization", &basic)],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(auth::identify(&bearer(access_3), &db).await.is_err());

        // O celular que aprovou continua pareado e comum.
        let still = auth::identify(&bearer(&phone_token), &db).await.unwrap();
        assert_eq!((still.id, still.connector), (phone.id, None));
    }
}
