//! Login por aparelho: cada app (PC, celular, site) tem um token próprio, que
//! pode ser revogado sozinho. O banco guarda só o SHA-256 do token.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::HeaderMap;
use chrono::Utc;
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;

use crate::error::ApiError;
use crate::AppState;

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// O PC: o único que atende os pedidos do relé.
    pub host: bool,
    /// Token de conector (docs/conector-remoto.md no app): só chega ao MCP do PC.
    pub connector: Option<Scope>,
}

/// O que um conector pode fazer no PC. A gravação ainda depende da chave do PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Read,
    Write,
}

impl Scope {
    /// O nome que vai no banco e no pedido ao PC.
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Read => "leitura",
            Scope::Write => "gravacao",
        }
    }
}

/// O tipo guardado no aparelho. Escopo desconhecido vale como leitura.
fn connector_of(kind: &str, scope: Option<&str>) -> Option<Scope> {
    (kind == "conector").then(|| {
        if scope == Some("gravacao") {
            Scope::Write
        } else {
            Scope::Read
        }
    })
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Um segredo novo (token, código, senha de cliente): 32 bytes aleatórios em hex,
/// com um prefixo que diz o que é.
pub fn new_secret(prefix: &str) -> String {
    let mut secret = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut secret);
    format!("{prefix}{}", hex::encode(secret))
}

pub(crate) fn new_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // UUID v4, como o app usa
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Cria um aparelho e devolve o token, que só existe neste momento.
pub async fn create_device(db: &MySqlPool, name: &str) -> Result<(Device, String), sqlx::Error> {
    insert(db, name, None).await
}

/// Cria um conector: o token só fala com o MCP do PC, com o escopo dado.
pub async fn create_connector(
    db: &MySqlPool,
    name: &str,
    scope: Scope,
) -> Result<(Device, String), sqlx::Error> {
    insert(db, name, Some(scope)).await
}

async fn insert(
    db: &MySqlPool,
    name: &str,
    connector: Option<Scope>,
) -> Result<(Device, String), sqlx::Error> {
    let token = new_secret("tzg_");
    let device = Device {
        id: new_id(),
        name: name.to_string(),
        host: false,
        connector,
    };
    sqlx::query(
        "INSERT INTO devices (id, name, token_hash, created_at, kind, scope) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&device.id)
    .bind(&device.name)
    .bind(hash_token(&token))
    .bind(Utc::now().naive_utc())
    .bind(if connector.is_some() {
        "conector"
    } else {
        "aparelho"
    })
    .bind(connector.map(Scope::as_str))
    .execute(db)
    .await?;
    Ok((device, token))
}

/// Aparelhos declarados na variável `DEVICES` ("nome=sha256;nome=sha256"): entram
/// ao subir, se ainda não existem. Assim o token nasce no aparelho e só o
/// SHA-256 dele chega ao servidor. Devolve quantos foram criados.
pub async fn bootstrap(db: &MySqlPool, spec: &str) -> Result<u64, sqlx::Error> {
    let mut created = 0;
    for (name, hash) in parse_devices(spec) {
        created += sqlx::query(
            "INSERT IGNORE INTO devices (id, name, token_hash, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(name)
        .bind(&hash)
        .bind(Utc::now().naive_utc())
        .execute(db)
        .await?
        .rows_affected();
        sqlx::query("UPDATE devices SET host = 1 WHERE token_hash = ? AND host = 0")
            .bind(&hash)
            .execute(db)
            .await?;
    }
    Ok(created)
}

/// Só as entradas bem formadas: nome não vazio e 64 dígitos hexadecimais.
fn parse_devices(spec: &str) -> Vec<(String, String)> {
    spec.split(';')
        .filter_map(|entry| entry.split_once('='))
        .map(|(name, hash)| (name.trim().to_string(), hash.trim().to_lowercase()))
        .filter(|(name, hash)| {
            !name.is_empty() && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())
        })
        .collect()
}

/// Nome do cookie de sessão do navegador (o token do aparelho, só para o servidor).
pub const COOKIE: &str = "tzg";

/// O valor de um cookie pelo nome, se veio no pedido.
pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// Quem está pedindo: o token vem no cabeçalho (app, PC) ou no cookie (páginas).
/// Um conector, só no cabeçalho: ele nunca vira cookie de navegador.
pub async fn identify(headers: &HeaderMap, db: &MySqlPool) -> Result<Device, ApiError> {
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let token = bearer
        .or_else(|| cookie(headers, COOKIE))
        .ok_or_else(|| ApiError::Unauthorized("Falta o token do aparelho.".into()))?;
    // `expires_at`: só o conector do OAuth tem; o token de acesso dele vence em uma hora.
    let found: Option<(String, String, bool, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, host, kind, scope FROM devices \
         WHERE token_hash = ? AND revoked_at IS NULL \
         AND (expires_at IS NULL OR expires_at > ?)",
    )
    .bind(hash_token(token.trim()))
    .bind(Utc::now().naive_utc())
    .fetch_optional(db)
    .await?;
    let (id, name, host, kind, scope) =
        found.ok_or_else(|| ApiError::Unauthorized("Token inválido ou revogado.".into()))?;
    // A chave do widget só lê o resumo dele (`identify_widget`): aqui ela não entra.
    if kind == WIDGET {
        return Err(ApiError::Unauthorized("Esta chave é só do widget.".into()));
    }
    let connector = connector_of(&kind, scope.as_deref());
    if connector.is_some() && bearer.is_none() {
        return Err(ApiError::Unauthorized(
            "O token do conector vai no cabeçalho Authorization.".into(),
        ));
    }
    // Uma página do app são dezenas de pedidos: anota a visita no máximo uma vez por minuto.
    let now = Utc::now().naive_utc();
    sqlx::query(
        "UPDATE devices SET last_seen_at = ? WHERE id = ? \
         AND (last_seen_at IS NULL OR last_seen_at < ?)",
    )
    .bind(now)
    .bind(&id)
    .bind(now - chrono::Duration::seconds(60))
    .execute(db)
    .await?;
    Ok(Device {
        id,
        name,
        // Conector nunca atende o relé, mesmo que a linha diga o contrário.
        host: host && connector.is_none(),
        connector,
    })
}

/// O tipo, no banco, da chave do widget da tela inicial (widget.rs).
const WIDGET: &str = "widget";

/// Cria a chave do widget com este nome e desliga a anterior de mesmo nome.
/// Devolve a chave, que só existe neste momento.
pub async fn create_widget_key(db: &MySqlPool, name: &str) -> Result<String, sqlx::Error> {
    let now = Utc::now().naive_utc();
    sqlx::query(
        "UPDATE devices SET revoked_at = ? WHERE kind = ? AND name = ? AND revoked_at IS NULL",
    )
    .bind(now)
    .bind(WIDGET)
    .bind(name)
    .execute(db)
    .await?;
    let token = new_secret("tzw_");
    sqlx::query(
        "INSERT INTO devices (id, name, token_hash, created_at, kind) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(name)
    .bind(hash_token(&token))
    .bind(now)
    .bind(WIDGET)
    .execute(db)
    .await?;
    Ok(token)
}

/// Confere a chave do widget: só no cabeçalho, e só chave desse tipo.
pub async fn identify_widget(headers: &HeaderMap, db: &MySqlPool) -> Result<(), ApiError> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| ApiError::Unauthorized("Falta a chave do widget.".into()))?;
    let now = Utc::now().naive_utc();
    let found: Option<(String,)> = sqlx::query_as(
        "SELECT id FROM devices WHERE token_hash = ? AND kind = ? AND revoked_at IS NULL",
    )
    .bind(hash_token(token.trim()))
    .bind(WIDGET)
    .fetch_optional(db)
    .await?;
    let (id,) = found
        .ok_or_else(|| ApiError::Unauthorized("Chave do widget inválida ou desligada.".into()))?;
    sqlx::query(
        "UPDATE devices SET last_seen_at = ? WHERE id = ? \
         AND (last_seen_at IS NULL OR last_seen_at < ?)",
    )
    .bind(now)
    .bind(&id)
    .bind(now - chrono::Duration::seconds(60))
    .execute(db)
    .await?;
    Ok(())
}

/// As rotas da própria nuvem (sincronizar, parear, aparelhos, coleções, relé) são só
/// dos aparelhos. O conector fica de fora: ele só chega ao MCP do PC, pelo proxy.
fn device_only(device: Device) -> Result<Device, ApiError> {
    if device.connector.is_some() {
        return Err(ApiError::Forbidden(
            "Este token é de conector: ele só fala com o MCP do computador.".into(),
        ));
    }
    Ok(device)
}

impl FromRequestParts<AppState> for Device {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        device_only(identify(&parts.headers, &state.db).await?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn aparelhos_da_variavel() {
        let hash = "A".repeat(64);
        let found = super::parse_devices(&format!("PC = {hash}; ruim=123;=x;Celular={hash}"));
        assert_eq!(
            found,
            vec![
                ("PC".to_string(), "a".repeat(64)),
                ("Celular".to_string(), "a".repeat(64))
            ]
        );
    }

    #[test]
    fn cookie_pelo_nome() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("cookie", "tema=escuro; tzg=tzg_abc; x=1".parse().unwrap());
        assert_eq!(super::cookie(&headers, "tzg"), Some("tzg_abc"));
        assert_eq!(super::cookie(&headers, "tz"), None);
    }

    #[test]
    fn tipo_do_aparelho() {
        use super::{connector_of, Scope};
        assert_eq!(connector_of("aparelho", None), None);
        assert_eq!(connector_of("aparelho", Some("gravacao")), None);
        assert_eq!(
            connector_of("conector", Some("gravacao")),
            Some(Scope::Write)
        );
        assert_eq!(connector_of("conector", Some("leitura")), Some(Scope::Read));
        assert_eq!(connector_of("conector", Some("tudo")), Some(Scope::Read));
        assert_eq!(connector_of("conector", None), Some(Scope::Read));
        assert_eq!(Scope::Write.as_str(), "gravacao");
    }

    #[test]
    fn conector_nao_entra_nas_rotas_da_nuvem() {
        let device = |connector| super::Device {
            id: "d".into(),
            name: "Claude".into(),
            host: false,
            connector,
        };
        assert!(super::device_only(device(None)).is_ok());
        let refused = super::device_only(device(Some(super::Scope::Read)));
        assert!(matches!(refused, Err(crate::error::ApiError::Forbidden(_))));
    }

    #[test]
    fn ids_sao_uuid_v4() {
        let id = super::new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
