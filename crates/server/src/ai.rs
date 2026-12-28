//! Chat "Gestão com Gemini" na nuvem: a chave, as conversas e as rotas.
//!
//! O PC manda a chave do Gemini (só a paga) e o modelo; a nuvem guarda a chave
//! cifrada com `SECRET_KEY`, que fica só nas variáveis do servidor. Qualquer
//! aparelho pareado conversa; só o PC troca ou apaga a chave.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::Json;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use chrono::{FixedOffset, NaiveDateTime, Utc};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::MySqlPool;

use crate::auth::{new_id, Device};
use crate::error::{ApiError, ApiResult};
use crate::{ai_tools, gemini, values, AppState};

pub const PROVIDER: &str = "gemini";
pub const DEFAULT_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Quantas mensagens antigas vão junto em cada pergunta.
const HISTORY_MESSAGES: i64 = 40;
const TEXT_MAX: usize = 8_000;
/// Quanto um turno inteiro (todas as idas ao Google) pode durar. O Cloudflare,
/// na frente do servidor, corta o pedido em 100 s; passando disso o aparelho
/// receberia um erro dele em vez da nossa mensagem.
pub const TURN_LIMIT: Duration = Duration::from_secs(80);

pub struct Config {
    /// `SECRET_KEY`: 64 dígitos hexadecimais. Sem ela, o chat fica desligado.
    pub secret: Option<[u8; 32]>,
    /// Sem `secret`: por quê, sem nunca repetir o valor (falta a variável ou o formato
    /// não serve). Vai na resposta de `/api/v1/ai/status`, para o PC mostrar.
    pub problem: String,
    /// `GEMINI_URL`, para os testes apontarem a um Google de mentira.
    pub base: String,
    pub http: reqwest::Client,
    /// `TURN_LIMIT`; os testes encurtam.
    pub turn_limit: Duration,
    /// Onde fica o gatilho da Alexa (wake.rs); os testes apontam a um de mentira.
    pub wake_url: String,
    /// Login e eventos da Alexa (alexa.rs); idem.
    pub alexa_token_url: String,
    pub alexa_events_url: String,
}

impl Config {
    pub fn from_env() -> Self {
        let raw = std::env::var("SECRET_KEY").ok();
        let secret = raw.as_deref().and_then(parse_secret);
        let mut config = Self::new(
            secret,
            std::env::var("GEMINI_URL").unwrap_or_else(|_| DEFAULT_BASE.into()),
        );
        if secret.is_none() {
            config.problem = secret_problem(raw.as_deref());
            tracing::warn!("{}", config.problem);
        }
        config
    }

    pub fn new(secret: Option<[u8; 32]>, base: String) -> Self {
        let http = reqwest::Client::builder()
            .timeout(TURN_LIMIT)
            .build()
            .expect("cliente HTTP");
        Self {
            secret,
            problem: secret_problem(None),
            base,
            http,
            turn_limit: TURN_LIMIT,
            wake_url: crate::wake::DEFAULT_URL.into(),
            alexa_token_url: crate::alexa::TOKEN_URL.into(),
            alexa_events_url: crate::alexa::EVENTS_URL.into(),
        }
    }
}

fn parse_secret(text: &str) -> Option<[u8; 32]> {
    hex::decode(text.trim()).ok()?.try_into().ok()
}

/// O que há de errado com o `SECRET_KEY` que chegou, descrito sem o valor: só o
/// tamanho e o tipo de caractere que sobra, para quem configura achar o erro.
fn secret_problem(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return "O servidor ainda não tem SECRET_KEY: a variável não chegou ao programa. \
                Confira o nome dela no Environment do serviço e reimplante."
            .into();
    };
    let text = raw.trim();
    if text.is_empty() {
        return "O SECRET_KEY chegou vazio ao servidor.".into();
    }
    let mut faults = Vec::new();
    if text.contains('"') || text.contains('\'') {
        faults.push("tem aspas");
    }
    if text.chars().any(char::is_whitespace) {
        faults.push("tem espaço no meio");
    }
    if text
        .chars()
        .any(|c| !c.is_ascii_hexdigit() && c != '"' && c != '\'' && !c.is_whitespace())
    {
        faults.push("tem letra fora de a–f ou outro símbolo");
    }
    let size = text.chars().count();
    let faults = if faults.is_empty() {
        String::new()
    } else {
        format!(" e {}", faults.join(", "))
    };
    format!(
        "O SECRET_KEY chegou com {size} caracteres{faults}; precisa de 64, só de 0 a 9 e \
         de a a f, sem aspas."
    )
}

/// nonce (12 bytes) + texto cifrado.
pub fn seal(secret: &[u8; 32], plain: &str) -> Vec<u8> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(secret));
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let mut out = nonce.to_vec();
    out.extend(
        cipher
            .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
            .expect("cifrar não falha com chave de 32 bytes"),
    );
    out
}

pub fn open(secret: &[u8; 32], sealed: &[u8]) -> Option<String> {
    if sealed.len() < 12 {
        return None;
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(secret));
    let plain = cipher
        .decrypt(Nonce::from_slice(&sealed[..12]), &sealed[12..])
        .ok()?;
    String::from_utf8(plain).ok()
}

fn secret(state: &AppState) -> ApiResult<&[u8; 32]> {
    state.ai.secret.as_ref().ok_or_else(|| {
        ApiError::Unavailable(format!(
            "O chat na nuvem ainda não está ligado no servidor. {}",
            state.ai.problem
        ))
    })
}

// -- a chave ----------------------------------------------------------------------

#[derive(Deserialize)]
pub struct KeyBody {
    key: String,
    model: String,
}

fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 100
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
}

/// O PC manda a chave paga e o modelo. Só o PC: o celular não troca a chave.
pub async fn put_key(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<KeyBody>,
) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    let key = body.key.trim();
    if key.len() < 10 || key.len() > 200 || key.chars().any(char::is_whitespace) {
        return Err(ApiError::Invalid(
            "Chave do Gemini em formato estranho.".into(),
        ));
    }
    if !valid_model(&body.model) {
        return Err(ApiError::Invalid("Nome de modelo inválido.".into()));
    }
    let sealed = seal(secret(&state)?, key);
    let ending: String = key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    sqlx::query(
        "INSERT INTO ai_keys (provider, sealed, ending, model, updated_by, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE sealed = VALUES(sealed), \
         ending = VALUES(ending), model = VALUES(model), updated_by = VALUES(updated_by), \
         updated_at = VALUES(updated_at)",
    )
    .bind(PROVIDER)
    .bind(sealed)
    .bind(&ending)
    .bind(&body.model)
    .bind(&device.id)
    .bind(Utc::now().naive_utc())
    .execute(&state.db)
    .await?;
    Ok(Json(
        json!({ "ok": true, "ending": ending, "model": body.model }),
    ))
}

pub async fn forget_key(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    host_only(&device)?;
    sqlx::query("DELETE FROM ai_keys WHERE provider = ?")
        .bind(PROVIDER)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

fn host_only(device: &Device) -> ApiResult<()> {
    if device.host {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "Só o computador troca a chave do Gemini.".into(),
    ))
}

/// Se o chat está pronto, e o consumo de hoje e do mês, para o painel de cota.
pub async fn status(State(state): State<AppState>, _device: Device) -> ApiResult<Json<Value>> {
    let key: Option<(String, String, NaiveDateTime, Vec<u8>)> =
        sqlx::query_as("SELECT ending, model, updated_at, sealed FROM ai_keys WHERE provider = ?")
            .bind(PROVIDER)
            .fetch_optional(&state.db)
            .await?;
    // A chave guardada pode ter sido cifrada com outro SECRET_KEY: aí ela existe,
    // mas não serve. `None`: não dá para saber (sem segredo ou sem chave).
    let key_opens = match (&state.ai.secret, &key) {
        (Some(secret), Some(key)) => Some(open(secret, &key.3).is_some()),
        _ => None,
    };
    let now = local_now();
    let today = now.date_naive();
    let month = today.format("%Y-%m-01").to_string();
    // Os dias contam no fuso de Brasília; o banco guarda UTC.
    let usage = |from: String| {
        let db = state.db.clone();
        async move {
            let (tokens_in, tokens_out, answers): (Option<i64>, Option<i64>, i64) = sqlx::query_as(
                "SELECT CAST(SUM(tokens_in) AS SIGNED), CAST(SUM(tokens_out) AS SIGNED), COUNT(*) \
                 FROM ai_messages WHERE role = 'model' AND created_at >= ?",
            )
            .bind(local_midnight_utc(&from))
            .fetch_one(&db)
            .await?;
            Ok::<Value, sqlx::Error>(json!({
                "entrada": tokens_in.unwrap_or(0),
                "saida": tokens_out.unwrap_or(0),
                "respostas": answers,
            }))
        }
    };
    let reason = match (&state.ai.secret, &key) {
        (None, _) => Some(state.ai.problem.as_str()),
        (_, None) => Some("O PC ainda não mandou a chave paga do Gemini."),
        _ if key_opens == Some(false) => Some(KEY_SHUT),
        _ => None,
    };
    Ok(Json(json!({
        "ready": reason.is_none(),
        "reason": reason,
        "ending": key.as_ref().map(|k| k.0.clone()),
        // O PC lê isto para mandar a chave de novo (integrations/gemini.py, `reconcile`).
        "key_opens": key_opens,
        "model": key.as_ref().map(|k| k.1.clone()),
        "key_updated_at": key.as_ref().map(|k| values::format_datetime(k.2)),
        "today": usage(today.to_string()).await?,
        "month": usage(month).await?,
    })))
}

const KEY_SHUT: &str = "A chave guardada não abre com a SECRET_KEY atual. O PC manda a chave \
                        de novo sozinho em até dez minutos, se estiver ligado.";

fn brasilia() -> FixedOffset {
    FixedOffset::west_opt(3 * 3600).expect("fuso fixo")
}

fn local_now() -> chrono::DateTime<FixedOffset> {
    Utc::now().with_timezone(&brasilia())
}

/// "AAAA-MM-DD" à meia-noite de Brasília, em UTC.
fn local_midnight_utc(day: &str) -> NaiveDateTime {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap_or_default();
    date.and_hms_opt(3, 0, 0).expect("hora válida")
}

// -- as conversas -----------------------------------------------------------------

pub async fn list_chats(State(state): State<AppState>, _device: Device) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, NaiveDateTime)> = sqlx::query_as(
        "SELECT id, title, updated_at FROM ai_chats ORDER BY updated_at DESC LIMIT 50",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, title, updated)| json!({
            "id": id, "title": title, "updated_at": values::format_datetime(updated)
        }))
        .collect::<Vec<_>>())))
}

pub async fn get_chat(
    State(state): State<AppState>,
    _device: Device,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let title = chat_title(&state.db, &id).await?;
    let rows: Vec<(i64, String, String, NaiveDateTime)> = sqlx::query_as(
        "SELECT id, role, text, created_at FROM ai_messages WHERE chat_id = ? ORDER BY id",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "id": id,
        "title": title,
        "messages": rows.into_iter().map(|(n, role, text, at)| json!({
            "id": n, "role": role, "text": text, "created_at": values::format_datetime(at)
        })).collect::<Vec<_>>(),
    })))
}

async fn chat_title(db: &MySqlPool, id: &str) -> ApiResult<String> {
    sqlx::query_scalar("SELECT title FROM ai_chats WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Conversa não encontrada.".into()))
}

#[derive(Deserialize)]
pub struct AskBody {
    text: String,
}

/// Começa uma conversa com a primeira pergunta.
pub async fn new_chat(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<AskBody>,
) -> ApiResult<Json<Value>> {
    let text = question(&body.text)?;
    let (key, model) = key_and_model(&state).await?;
    let id = new_id();
    let now = Utc::now().naive_utc();
    sqlx::query(
        "INSERT INTO ai_chats (id, title, created_by, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(title_from(&text))
    .bind(&device.id)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await?;
    let answer = answer(&state, &id, &text, &key, &model).await;
    Ok(Json(json!({ "id": id, "answer": answer? })))
}

/// Mais uma pergunta numa conversa.
pub async fn ask(
    State(state): State<AppState>,
    _device: Device,
    Path(id): Path<String>,
    Json(body): Json<AskBody>,
) -> ApiResult<Json<Value>> {
    let text = question(&body.text)?;
    chat_title(&state.db, &id).await?;
    let (key, model) = key_and_model(&state).await?;
    Ok(Json(
        json!({ "id": id, "answer": answer(&state, &id, &text, &key, &model).await? }),
    ))
}

fn question(text: &str) -> ApiResult<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ApiError::Invalid("Escreva a pergunta.".into()));
    }
    if text.chars().count() > TEXT_MAX {
        return Err(ApiError::Invalid("Pergunta longa demais.".into()));
    }
    Ok(text.to_string())
}

fn title_from(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let mut title: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        title.push('…');
    }
    title
}

async fn key_and_model(state: &AppState) -> ApiResult<(String, String)> {
    let secret = secret(state)?;
    let row: Option<(Vec<u8>, String)> =
        sqlx::query_as("SELECT sealed, model FROM ai_keys WHERE provider = ?")
            .bind(PROVIDER)
            .fetch_optional(&state.db)
            .await?;
    let (sealed, model) = row.ok_or_else(|| {
        ApiError::Unavailable(
            "A chave paga do Gemini ainda não chegou à nuvem. Abra o app no PC uma vez.".into(),
        )
    })?;
    let key = open(secret, &sealed).ok_or_else(|| ApiError::Unavailable(KEY_SHUT.into()))?;
    Ok((key, model))
}

/// Grava a pergunta, roda o turno e grava a resposta. Se o Gemini falhar ou
/// passar de `turn_limit`, a falha vira a resposta (com `error`), gravada na
/// conversa: quem perguntou sempre recebe o número da conversa de volta.
async fn answer(
    state: &AppState,
    chat: &str,
    text: &str,
    key: &str,
    model: &str,
) -> ApiResult<Value> {
    let question = json!({ "role": "user", "parts": [{ "text": text }] });
    let history = history(&state.db, chat).await?;
    save_message(
        &state.db,
        chat,
        "user",
        text,
        &json!([question]),
        None,
        0,
        0,
    )
    .await?;

    let mut contents = history;
    contents.push(question);
    let request = gemini::Request {
        http: &state.ai.http,
        base: &state.ai.base,
        key,
        model,
        spares: &gemini::SPARES,
        patience: gemini::PATIENCE,
        system: &system_prompt(),
        tools: ai_tools::declarations(),
    };
    let db = state.db.clone();
    let run_tool = |name: String, args: Value| {
        let db = db.clone();
        async move { ai_tools::run(&db, &name, &args).await }
    };
    let turn = tokio::time::timeout(
        state.ai.turn_limit,
        gemini::turn(&request, &contents, run_tool),
    )
    .await
    .unwrap_or_else(|_| {
        Err(ApiError::Timeout(
            "O Gemini demorou demais para responder. Tente uma pergunta mais direta.".into(),
        ))
    });
    let turn = match turn {
        Ok(turn) => turn,
        Err(error) => {
            // A falha vira a resposta da conversa: fica gravada no histórico e
            // volta com o número da conversa, para o aparelho mostrá-la ali mesmo.
            let note = format!("Não consegui responder: {}", detail(&error));
            let reply = json!({ "role": "model", "parts": [{ "text": note }] });
            let id = save_message(
                &state.db,
                chat,
                "model",
                &note,
                &json!([reply]),
                Some(model),
                0,
                0,
            )
            .await?;
            return Ok(
                json!({ "id": id, "role": "model", "text": note, "model": model,
                "error": detail(&error), "tokens_in": 0, "tokens_out": 0 }),
            );
        }
    };
    let text = if turn.text.is_empty() {
        "(o Gemini não escreveu nada)".to_string()
    } else {
        turn.text.clone()
    };
    let id = save_message(
        &state.db,
        chat,
        "model",
        &text,
        &json!(turn.contents),
        Some(&turn.model),
        turn.tokens_in,
        turn.tokens_out,
    )
    .await?;
    Ok(
        json!({ "id": id, "role": "model", "text": text, "model": turn.model,
        "tokens_in": turn.tokens_in, "tokens_out": turn.tokens_out }),
    )
}

/// O erro em palavras para a pessoa; erro de banco não expõe o SQL.
fn detail(error: &ApiError) -> String {
    match error {
        ApiError::Db(_) => "erro interno no banco.".into(),
        other => other.to_string(),
    }
}

/// O histórico da conversa no formato da API, das mensagens mais recentes.
/// Começa sempre numa pergunta: o Gemini recusa histórico que abre com o modelo.
async fn history(db: &MySqlPool, chat: &str) -> ApiResult<Vec<Value>> {
    let rows: Vec<(String, Value)> = sqlx::query_as(
        "SELECT role, contents FROM (SELECT id, role, contents FROM ai_messages \
         WHERE chat_id = ? ORDER BY id DESC LIMIT ?) recent ORDER BY id",
    )
    .bind(chat)
    .bind(HISTORY_MESSAGES)
    .fetch_all(db)
    .await?;
    let start = rows
        .iter()
        .position(|(role, _)| role == "user")
        .unwrap_or(rows.len());
    Ok(rows[start..]
        .iter()
        .flat_map(|(_, contents)| contents.as_array().cloned().unwrap_or_default())
        .collect())
}

#[allow(clippy::too_many_arguments)]
async fn save_message(
    db: &MySqlPool,
    chat: &str,
    role: &str,
    text: &str,
    contents: &Value,
    model: Option<&str>,
    tokens_in: i64,
    tokens_out: i64,
) -> ApiResult<u64> {
    let now = Utc::now().naive_utc();
    let id = sqlx::query(
        "INSERT INTO ai_messages (chat_id, role, text, contents, model, tokens_in, tokens_out, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(chat)
    .bind(role)
    .bind(text)
    .bind(contents)
    .bind(model)
    .bind(tokens_in)
    .bind(tokens_out)
    .bind(now)
    .execute(db)
    .await?
    .last_insert_id();
    sqlx::query("UPDATE ai_chats SET updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(chat)
        .execute(db)
        .await?;
    Ok(id)
}

pub(crate) fn system_prompt() -> String {
    let now = local_now();
    let weekday = [
        "segunda-feira",
        "terça-feira",
        "quarta-feira",
        "quinta-feira",
        "sexta-feira",
        "sábado",
        "domingo",
    ][now.format("%u").to_string().parse::<usize>().unwrap_or(1) - 1];
    format!(
        "Você é o assistente do gestão da pessoa, rodando na nuvem. Agora é {} ({weekday}), \
         horário de Brasília.\n\
         - Responda no idioma em que a pessoa escrever; na dúvida, em português do Brasil. \
         Seja direto e curto.\n\
         - Consulte os dados com as ferramentas antes de responder; não invente registro, \
         valor nem data. Se não achou, diga que não achou.\n\
         - Coleções: tarefas, projetos, lancamentos (financeiro), metas, reunioes, contatos.\n\
         - Valores em centavos: amount_cents 12345 é R$ 123,45. Datas em AAAA-MM-DD.\n\
         - Valores de status: tarefas a_fazer, em_andamento, concluida; lancamentos \
         pendente ou pago, e kind receita ou despesa; projetos proposta, ativo, pausado, \
         concluido; metas nao_iniciada, em_andamento, pausada, concluida; reunioes \
         agendada, realizada, cancelada.\n\
         - Nas coleções você só lê: não cria, não edita e não apaga registro. Se pedirem, \
         diga que gravar registro pela nuvem ainda não está disponível e que dá para fazer \
         pelo app.\n\
         - O cofre de notas (atas, diário, páginas de projeto) está aqui: procure com \
         `notas`, leia com `nota` e escreva com `nota_gravar`, que cria nota nova ou \
         acrescenta ao fim de uma. Você não reescreve nem apaga nota. O que você grava \
         chega ao computador na próxima sincronização.\n\
         - Você não alcança os arquivos nem o navegador do computador. Para isso, a pessoa \
         usa o app com o computador ligado.",
        now.format("%d/%m/%Y %H:%M")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chave_cifrada_so_abre_com_o_segredo() {
        let secret = [7u8; 32];
        let sealed = seal(&secret, "AIza-chave-de-teste");
        assert!(!String::from_utf8_lossy(&sealed).contains("AIza"));
        assert_eq!(
            open(&secret, &sealed).as_deref(),
            Some("AIza-chave-de-teste")
        );
        assert_eq!(open(&[8u8; 32], &sealed), None);
        // Duas cifras da mesma chave saem diferentes (nonce novo).
        assert_ne!(seal(&secret, "x"), seal(&secret, "x"));
        assert_eq!(open(&secret, b"curto"), None);
    }

    #[test]
    fn segredo_do_servidor() {
        assert_eq!(parse_secret(&"ab".repeat(32)), Some([0xab; 32]));
        assert_eq!(parse_secret("curto"), None);
        assert_eq!(parse_secret(&"zz".repeat(32)), None);
    }

    #[test]
    fn problema_do_segredo_nunca_repete_o_valor() {
        let falta = secret_problem(None);
        assert!(falta.contains("não chegou"));
        let com_aspas = format!("\"{}\"", "ab".repeat(32));
        let dito = secret_problem(Some(&com_aspas));
        assert!(
            dito.contains("66 caracteres") && dito.contains("aspas"),
            "{dito}"
        );
        assert!(!dito.contains("abab"));
        let curto = secret_problem(Some("abc123"));
        assert!(
            curto.contains("6 caracteres") && !curto.contains("abc123"),
            "{curto}"
        );
        let estranho = secret_problem(Some(&"zz".repeat(32)));
        assert!(estranho.contains("fora de a–f"), "{estranho}");
        assert!(secret_problem(Some("  ")).contains("vazio"));
    }

    #[test]
    fn modelo_e_titulo() {
        assert!(valid_model("gemini-3.8-flash"));
        assert!(!valid_model("../x"));
        assert!(!valid_model("a b"));
        assert_eq!(
            title_from("Quais tarefas vencem hoje?\nobrigado"),
            "Quais tarefas vencem hoje?"
        );
        assert_eq!(title_from(&"a".repeat(100)).chars().count(), 81);
    }

    #[test]
    fn meia_noite_de_brasilia_em_utc() {
        assert_eq!(
            local_midnight_utc("2026-12-14").to_string(),
            "2026-12-14 03:00:00"
        );
    }

    // -- a conversa inteira, num MySQL de verdade --------------------------------------
    //
    // Roda quando TEST_DATABASE_URL aponta para um banco de teste (o CI sobe um MySQL).

    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    use crate::gemini::tests::{fake_google, model};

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

    #[tokio::test]
    async fn conversa_inteira_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("conversa_inteira_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let (base, seen) = fake_google(vec![
            (
                200,
                model(json!([{ "functionCall": { "name": "listar",
                    "args": { "colecao": "tarefas", "busca": "nada-com-este-nome" } } }])),
            ),
            (200, model(json!([{ "text": "Não achei nenhuma." }]))),
            (200, model(json!([{ "text": "Segunda resposta." }]))),
            (
                400,
                json!({ "error": { "status": "INVALID_ARGUMENT", "message": "modelo ruim" } }),
            ),
        ])
        .await;
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let router_for = |ai: Config| {
            crate::routes::router(
                AppState {
                    db: db.clone(),
                    failed_claims: std::sync::Arc::default(),
                    relay: std::sync::Arc::default(),
                    shell: std::sync::Arc::new(b"site".to_vec()),
                    public_url: "https://gestao.teste".into(),
                    ai: std::sync::Arc::new(ai),
                },
                &web,
            )
        };
        let app = router_for(Config::new(Some([9u8; 32]), base));
        let (pc, pc_token) = crate::auth::create_device(&db, "PC de teste")
            .await
            .unwrap();
        sqlx::query("UPDATE devices SET host = 1 WHERE id = ?")
            .bind(&pc.id)
            .execute(&db)
            .await
            .unwrap();
        let (_, phone) = crate::auth::create_device(&db, "Celular de teste")
            .await
            .unwrap();
        sqlx::query("DELETE FROM ai_keys")
            .execute(&db)
            .await
            .unwrap();

        // Sem chave, o chat explica o que falta.
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/ai/chats",
            &phone,
            json!({ "text": "oi" }),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body["detail"]
            .as_str()
            .unwrap()
            .contains("ainda não chegou"));

        // Só o PC manda a chave.
        let key = json!({ "key": "AIza-chave-do-teste-1234", "model": "gemini-teste-flash" });
        let (status, _) = send(&app, "POST", "/api/v1/ai/key", &phone, key.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = send(&app, "POST", "/api/v1/ai/key", &pc_token, key).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ending"], "1234");
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT sealed FROM ai_keys")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("AIza"));
        let (_, status_body) = send(&app, "GET", "/api/v1/ai/status", &phone, Value::Null).await;
        assert_eq!(status_body["ready"], true);
        assert_eq!(status_body["model"], "gemini-teste-flash");

        // Primeira pergunta: o modelo usa a ferramenta, que lê o MySQL de verdade.
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/ai/chats",
            &phone,
            json!({ "text": "Tenho tarefa chamada nada-com-este-nome?" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["answer"]["text"], "Não achei nenhuma.");
        let chat = body["id"].as_str().unwrap().to_string();
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen[0].0, "AIza-chave-do-teste-1234");
            let tool_reply = &seen[1].1["contents"][2]["parts"][0]["functionResponse"];
            assert_eq!(tool_reply["response"]["resultado"]["colecao"], "tarefas");
            assert_eq!(tool_reply["response"]["resultado"]["total"], 0);
        }

        // Segunda pergunta leva o histórico: pergunta, chamada, resposta da
        // ferramenta, texto, e a pergunta nova.
        let (status, body) = send(
            &app,
            "POST",
            &format!("/api/v1/ai/chats/{chat}/messages"),
            &phone,
            json!({ "text": "E agora?" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["answer"]["text"], "Segunda resposta.");
        assert_eq!(
            seen.lock().unwrap()[2].1["contents"]
                .as_array()
                .unwrap()
                .len(),
            5
        );

        let (_, body) = send(
            &app,
            "GET",
            &format!("/api/v1/ai/chats/{chat}"),
            &phone,
            Value::Null,
        )
        .await;
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[3]["text"], "Segunda resposta.");
        let (_, list) = send(&app, "GET", "/api/v1/ai/chats", &phone, Value::Null).await;
        assert!(list
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == chat.as_str()));
        let (_, status_body) = send(&app, "GET", "/api/v1/ai/status", &phone, Value::Null).await;
        assert!(status_body["today"]["respostas"].as_i64().unwrap() >= 2);

        // O Google recusa logo a primeira pergunta: a conversa existe, volta com
        // o número, e a falha fica nela como resposta.
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/ai/chats",
            &phone,
            json!({ "text": "Pergunta que falha" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let failed = body["id"].as_str().unwrap().to_string();
        assert!(body["answer"]["error"]
            .as_str()
            .unwrap()
            .contains("recusou o pedido"));
        let (_, body) = send(
            &app,
            "GET",
            &format!("/api/v1/ai/chats/{failed}"),
            &phone,
            Value::Null,
        )
        .await;
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert!(messages[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("Não consegui responder"));

        // Google lento: o turno para no limite, antes do Cloudflare cortar.
        let slow = axum::Router::new().route(
            "/v1beta/models/{model}",
            axum::routing::post(|| async {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                "{}"
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, slow).await.unwrap() });
        let mut patient = Config::new(Some([9u8; 32]), format!("http://{address}/v1beta"));
        patient.turn_limit = std::time::Duration::from_millis(300);
        let slow_app = router_for(patient);
        let clock = std::time::Instant::now();
        let (status, body) = send(
            &slow_app,
            "POST",
            &format!("/api/v1/ai/chats/{chat}/messages"),
            &phone,
            json!({ "text": "Demora?" }),
        )
        .await;
        assert!(clock.elapsed() < std::time::Duration::from_secs(3));
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["answer"]["error"]
            .as_str()
            .unwrap()
            .contains("demorou demais"));

        // Servidor com outro SECRET_KEY: a chave está lá, mas não abre, e o estado diz.
        let other = router_for(Config::new(Some([1u8; 32]), String::new()));
        let (_, status_body) = send(&other, "GET", "/api/v1/ai/status", &phone, Value::Null).await;
        assert_eq!(status_body["ready"], false);
        assert_eq!(status_body["key_opens"], false);
        assert_eq!(status_body["ending"], "1234");
        let (_, status_body) = send(&app, "GET", "/api/v1/ai/status", &phone, Value::Null).await;
        assert_eq!(status_body["key_opens"], true);

        // Apagar no PC desliga o chat.
        let (status, _) = send(
            &app,
            "POST",
            "/api/v1/ai/key/forget",
            &pc_token,
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, status_body) = send(&app, "GET", "/api/v1/ai/status", &phone, Value::Null).await;
        assert_eq!(status_body["ready"], false);
    }
}
