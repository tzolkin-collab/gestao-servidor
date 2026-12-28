//! Pareamento: um aparelho já logado gera um código curto; o aparelho novo
//! digita o código e recebe o próprio token. O código vale dez minutos e uma
//! vez só, e o banco guarda só o SHA-256 dele.

use chrono::{Duration, NaiveDateTime, Utc};
use rand::Rng;
use sqlx::MySqlPool;

use crate::auth::{self, Device};

/// Sem 0/O, 1/I/L: letras que se confundem ao digitar.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const LENGTH: usize = 8;
const MINUTES: i64 = 10;

pub fn new_code() -> String {
    let mut rng = rand::thread_rng();
    (0..LENGTH)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect()
}

/// "abcd-2345 " e "ABCD2345" são o mesmo código.
pub fn normalize(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub async fn start(
    db: &MySqlPool,
    device_id: &str,
) -> Result<(String, NaiveDateTime), sqlx::Error> {
    let code = new_code();
    let now = Utc::now().naive_utc();
    let expires = now + Duration::minutes(MINUTES);
    sqlx::query("DELETE FROM pairings WHERE expires_at < ?")
        .bind(now)
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO pairings (code_hash, created_by, created_at, expires_at) VALUES (?, ?, ?, ?)",
    )
    .bind(auth::hash_token(&code))
    .bind(device_id)
    .bind(now)
    .bind(expires)
    .execute(db)
    .await?;
    Ok((code, expires))
}

/// Troca o código por um aparelho novo. `None`: código errado, usado ou vencido.
pub async fn claim(
    db: &MySqlPool,
    code: &str,
    name: &str,
) -> Result<Option<(Device, String)>, sqlx::Error> {
    let now = Utc::now().naive_utc();
    let taken = sqlx::query(
        "UPDATE pairings SET claimed_at = ? \
         WHERE code_hash = ? AND claimed_at IS NULL AND expires_at > ?",
    )
    .bind(now)
    .bind(auth::hash_token(&normalize(code)))
    .bind(now)
    .execute(db)
    .await?
    .rows_affected();
    if taken != 1 {
        return Ok(None);
    }
    Ok(Some(auth::create_device(db, name).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigo_tem_oito_letras_sem_ambiguas() {
        let code = new_code();
        assert_eq!(code.len(), LENGTH);
        assert!(code.bytes().all(|b| ALPHABET.contains(&b)));
    }

    #[test]
    fn normaliza_o_que_a_pessoa_digita() {
        assert_eq!(normalize(" abcd-2345 "), "ABCD2345");
    }
}
