//! Servidor em nuvem do Tzolkin Gestão.
//!
//! Uso:
//!   gestao-server                 sobe a API (cria o banco e as tabelas se faltarem)
//!   gestao-server token <nome>    cria o token de um aparelho e mostra uma vez
//!   gestao-server conector <nome> [gravacao]
//!                                 cria um token de conector (só o MCP do PC; leitura,
//!                                 a não ser que diga "gravacao") e mostra uma vez
//!   gestao-server cliente-oauth <nome> [retorno...]
//!                                 cria o cliente OAuth do conector (retorno padrão:
//!                                 o do Claude) e mostra o secret uma vez
//!
//! Variáveis: DATABASE_URL (mysql://usuario:senha@host:3306/gestao), PORT
//! (padrão 8080), WEB_DIR (pasta do site, padrão "web"), CORS_ORIGINS (endereços do site, separados por vírgula) e
//! DEVICES ("nome=sha256 do token;..."), para criar aparelhos ao subir, e PUBLIC_URL
//! (padrão http://localhost:8080), o endereço que o OAuth anuncia.
//! SECRET_KEY (64 dígitos hex) liga o chat com Gemini e cifra a chave dele;
//! GEMINI_URL troca o endereço da API (testes). SECRET_KEY também cifra o token do
//! Voice Monkey, que liga o PC pela Alexa (wake.rs).

mod ai;
mod ai_tools;
mod alexa;
mod auth;
mod error;
mod gemini;
mod hooks;
mod notes;
mod oauth;
mod pair;
mod proxy;
mod push;
mod relay;
mod routes;
mod schema;
mod sync;
mod values;
mod wake;
mod webpush;
mod widget;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{bail, Context};
use axum::http::{header, HeaderValue, Method};
use sqlx::mysql::MySqlPoolOptions;
use sqlx::{Connection, MySqlConnection, MySqlPool};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[derive(Clone)]
pub struct AppState {
    pub db: MySqlPool,
    /// Horas das últimas tentativas erradas de pareamento, para barrar chute.
    pub failed_claims: Arc<Mutex<VecDeque<Instant>>>,
    /// Pedidos dos outros aparelhos ao PC, só na memória.
    pub relay: Arc<relay::Relay>,
    /// A página do site da nuvem (entrada e modo reduzido), para quem não chega
    /// ao app do PC.
    pub shell: Arc<Vec<u8>>,
    /// O endereço público da nuvem, sem barra no fim (`PUBLIC_URL`). É o emissor do
    /// OAuth: vem da configuração, nunca do cabeçalho Host do pedido.
    pub public_url: String,
    /// O chat com Gemini (ai.rs): o segredo que cifra a chave e o cliente HTTP.
    pub ai: Arc<ai::Config>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let url = std::env::var("DATABASE_URL").context("Defina DATABASE_URL.")?;
    let db = connect(&url).await?;
    sqlx::migrate!("./migrations")
        .run(&db)
        .await
        .context("Falha ao criar as tabelas.")?;
    if let Ok(spec) = std::env::var("DEVICES") {
        let created = auth::bootstrap(&db, &spec).await?;
        if created > 0 {
            tracing::info!(created, "aparelhos criados pela variável DEVICES");
        }
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("serve") => serve(db).await,
        Some("token") => {
            let name = args
                .get(1..)
                .map(|a| a.join(" "))
                .filter(|n| !n.trim().is_empty());
            let Some(name) = name else {
                bail!("Uso: gestao-server token <nome do aparelho>")
            };
            let (device, token) = auth::create_device(&db, name.trim()).await?;
            println!("Aparelho \"{}\" criado ({}).", device.name, device.id);
            println!("Token (guarde agora, não aparece de novo):\n{token}");
            Ok(())
        }
        Some("conector") => {
            let rest = args.get(1..).unwrap_or_default();
            let write = rest.last().is_some_and(|word| word == "gravacao");
            let words = if write { &rest[..rest.len() - 1] } else { rest };
            let name = words.join(" ");
            if name.trim().is_empty() {
                bail!("Uso: gestao-server conector <nome> [gravacao]")
            }
            let scope = if write {
                auth::Scope::Write
            } else {
                auth::Scope::Read
            };
            let (device, token) = auth::create_connector(&db, name.trim(), scope).await?;
            println!(
                "Conector \"{}\" criado ({}), escopo {}.",
                device.name,
                device.id,
                scope.as_str()
            );
            println!("Token (guarde agora, não aparece de novo):\n{token}");
            Ok(())
        }
        Some("cliente-oauth") => {
            let Some(name) = args.get(1).filter(|n| !n.trim().is_empty()) else {
                bail!("Uso: gestao-server cliente-oauth <nome> [retorno...]")
            };
            let mut redirects: Vec<String> = args.get(2..).unwrap_or_default().to_vec();
            if redirects.is_empty() {
                redirects = oauth::CLAUDE_CALLBACKS
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
            }
            if let Some(bad) = redirects.iter().find(|uri| !uri.starts_with("https://")) {
                bail!("O retorno precisa ser https: {bad}")
            }
            let (id, secret) = oauth::create_client(&db, name.trim(), &redirects).await?;
            println!(
                "Cliente OAuth \"{}\" criado. Retornos: {}",
                name.trim(),
                redirects.join(" ")
            );
            println!("Client ID: {id}");
            println!("Client secret (guarde agora, não aparece de novo):\n{secret}");
            Ok(())
        }
        Some(other) => bail!("Comando desconhecido: {other}"),
    }
}

/// Conecta; se o banco do endereço ainda não existe, cria e conecta de novo.
async fn connect(url: &str) -> anyhow::Result<MySqlPool> {
    let pool = || MySqlPoolOptions::new().max_connections(10).connect(url);
    match pool().await {
        Ok(db) => Ok(db),
        Err(sqlx::Error::Database(e))
            if e.code().as_deref() == Some("42000") || e.message().contains("Unknown database") =>
        {
            let (server, name) =
                split_database(url).context("DATABASE_URL sem o nome do banco.")?;
            tracing::info!(banco = name, "criando o banco");
            let mut conn = MySqlConnection::connect(&server).await?;
            sqlx::query(&format!(
                "CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
            ))
            .execute(&mut conn)
            .await?;
            Ok(pool().await?)
        }
        Err(e) => Err(e).context("Não conectou ao MySQL."),
    }
}

/// "mysql://u:s@h:3306/gestao?ssl-mode=x" → ("mysql://u:s@h:3306/?ssl-mode=x", "gestao")
fn split_database(url: &str) -> Option<(String, String)> {
    let (base, query) = url
        .split_once('?')
        .map_or((url, None), |(b, q)| (b, Some(q)));
    let after_scheme = base.find("://")? + 3;
    let slash = after_scheme + base[after_scheme..].rfind('/')?;
    let name = &base[slash + 1..];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let server = format!(
        "{}/{}",
        &base[..slash],
        query.map(|q| format!("?{q}")).unwrap_or_default()
    );
    Some((server, name.to_string()))
}

async fn serve(db: MySqlPool) -> anyhow::Result<()> {
    let origins: Vec<HeaderValue> = std::env::var("CORS_ORIGINS")
        .unwrap_or_else(|_| "http://localhost:8080".into())
        .split(',')
        .filter_map(|o| HeaderValue::from_str(o.trim()).ok())
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);
    // O site da nuvem (entrada e modo reduzido) fica em /_m; WEB_DIR aponta para a pasta dele.
    let web = PathBuf::from(std::env::var("WEB_DIR").unwrap_or_else(|_| "web".into()));
    let shell = std::fs::read(web.join("index.html"))
        .with_context(|| format!("Falta o site em {}.", web.display()))?;
    let public_url = std::env::var("PUBLIC_URL")
        .unwrap_or_else(|_| "http://localhost:8080".into())
        .trim_end_matches('/')
        .to_string();
    let state = AppState {
        db,
        failed_claims: Arc::default(),
        relay: Arc::default(),
        shell: Arc::new(shell),
        public_url,
        ai: Arc::new(ai::Config::from_env()),
    };
    // O relógio dos avisos do celular (resumo da manhã, lembrete de reunião).
    tokio::spawn(push::run_forever(
        state.db.clone(),
        state.public_url.clone(),
    ));
    let app = routes::router(state, &web)
        .layer(cors)
        .layer(TraceLayer::new_for_http());

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "API no ar");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::split_database;

    #[test]
    fn separa_o_nome_do_banco() {
        assert_eq!(
            split_database("mysql://u:s@h:3306/gestao?ssl-mode=disabled"),
            Some((
                "mysql://u:s@h:3306/?ssl-mode=disabled".into(),
                "gestao".into()
            ))
        );
        assert_eq!(split_database("mysql://u:s@h:3306/"), None);
    }
}
