//! Sincronização dos aparelhos com o banco da nuvem.
//!
//! Envio: o aparelho manda as linhas do seu log de mudanças (`changes` no app),
//! cada uma com o registro inteiro. Vence a versão com `updated_at` mais novo;
//! uma versão mais velha é ignorada e o aparelho recebe a nova no próximo pull.
//! Excluir é só preencher `deleted_at`, então também segue essa regra.
//!
//! Recebimento: o aparelho pede tudo depois do último `seq` que viu e recebe só
//! o que veio de outros aparelhos (o que ele mesmo mandou ele já tem).

use chrono::{NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{MySql, MySqlPool, Transaction};

use crate::schema::{self, Table};
use crate::values::{self, parse_datetime};

#[derive(Debug, Deserialize)]
pub struct IncomingChange {
    pub entity: String,
    pub entity_id: String,
    pub op: String,
    pub payload: Map<String, Value>,
}

#[derive(Debug, Default, Serialize)]
pub struct PushResult {
    /// Mudanças gravadas.
    pub applied: usize,
    /// Ids que chegaram com uma versão mais velha que a da nuvem.
    pub stale: Vec<String>,
    /// Mudanças recusadas, com o motivo.
    pub errors: Vec<PushError>,
}

#[derive(Debug, Serialize)]
pub struct PushError {
    pub entity: String,
    pub entity_id: String,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct OutgoingChange {
    pub seq: i64,
    pub entity: String,
    pub entity_id: String,
    pub op: String,
    pub payload: Value,
}

#[derive(Debug, Serialize)]
pub struct PullResult {
    pub changes: Vec<OutgoingChange>,
    /// Último seq lido; o aparelho manda este número no próximo pull.
    pub cursor: i64,
    /// Há mais mudanças depois desta página.
    pub more: bool,
}

enum Outcome {
    Applied,
    Stale,
}

pub async fn push(
    db: &MySqlPool,
    device_id: &str,
    changes: Vec<IncomingChange>,
) -> Result<PushResult, sqlx::Error> {
    let mut result = PushResult::default();
    for change in changes {
        let Some(table) = schema::table(&change.entity) else {
            result.errors.push(PushError {
                message: format!("Coleção desconhecida: {}.", change.entity),
                entity: change.entity,
                entity_id: change.entity_id,
            });
            continue;
        };
        // Uma transação por mudança: uma recusada não desfaz as outras.
        let mut tx = db.begin().await?;
        match apply(&mut tx, table, device_id, &change).await {
            Ok(Outcome::Applied) => {
                tx.commit().await?;
                result.applied += 1;
            }
            Ok(Outcome::Stale) => {
                tx.rollback().await?;
                result.stale.push(change.entity_id);
            }
            Err(message) => {
                tx.rollback().await?;
                result.errors.push(PushError {
                    entity: change.entity,
                    entity_id: change.entity_id,
                    message,
                });
            }
        }
    }
    Ok(result)
}

async fn apply(
    tx: &mut Transaction<'_, MySql>,
    table: &Table,
    device_id: &str,
    change: &IncomingChange,
) -> Result<Outcome, String> {
    let mut payload = change.payload.clone();
    payload.insert("id".into(), Value::String(change.entity_id.clone()));
    if change.op == "delete" && payload.get("deleted_at").is_none_or(Value::is_null) {
        let when = payload
            .get("updated_at")
            .cloned()
            .unwrap_or_else(|| Value::String(values::format_datetime(Utc::now().naive_utc())));
        payload.insert("deleted_at".into(), when);
    }
    let incoming = payload
        .get("updated_at")
        .and_then(Value::as_str)
        .and_then(parse_datetime)
        .unwrap_or_else(|| Utc::now().naive_utc());
    payload.insert(
        "updated_at".into(),
        Value::String(values::format_datetime(incoming)),
    );

    let current: Option<(NaiveDateTime,)> = sqlx::query_as(&format!(
        "SELECT updated_at FROM `{}` WHERE id = ? FOR UPDATE",
        table.table
    ))
    .bind(&change.entity_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    if let Some((existing,)) = current {
        if incoming < existing {
            return Ok(Outcome::Stale);
        }
    }

    let bound = values::bind_record(table, &payload).map_err(|e| e.to_string())?;
    let names: Vec<String> = table
        .columns
        .iter()
        .map(|c| format!("`{}`", c.name))
        .collect();
    // `updated_at` por último: no MySQL as atribuições valem da esquerda para a direita.
    let mut updates: Vec<String> = table
        .columns
        .iter()
        .filter(|c| c.name != "id" && c.name != "updated_at")
        .map(|c| format!("`{0}` = VALUES(`{0}`)", c.name))
        .collect();
    updates.push("`updated_at` = VALUES(`updated_at`)".into());
    let sql = format!(
        "INSERT INTO `{}` ({}) VALUES ({}) ON DUPLICATE KEY UPDATE {}",
        table.table,
        names.join(", "),
        vec!["?"; names.len()].join(", "),
        updates.join(", ")
    );
    let mut query = sqlx::query(&sql);
    for value in bound {
        query = values::bind(query, value);
    }
    query.execute(&mut **tx).await.map_err(|e| match e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            "Outro registro já usa o mesmo id externo.".to_string()
        }
        other => other.to_string(),
    })?;

    // O feed leva o registro como ficou gravado, já normalizado.
    let row = sqlx::query(&format!(
        "SELECT {} FROM `{}` WHERE id = ?",
        values::select_list(table),
        table.table
    ))
    .bind(&change.entity_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    let stored = values::row_to_json(table, &row).map_err(|e| e.to_string())?;
    sqlx::query(
        "INSERT INTO changes (entity, entity_id, op, payload, device_id, created_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(table.slug)
    .bind(&change.entity_id)
    .bind(&change.op)
    .bind(Value::Object(stored).to_string())
    .bind(device_id)
    .bind(Utc::now().naive_utc())
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(Outcome::Applied)
}

pub async fn pull(
    db: &MySqlPool,
    device_id: &str,
    since: i64,
    limit: i64,
) -> Result<PullResult, sqlx::Error> {
    let limit = limit.clamp(1, 1000);
    let rows: Vec<(i64, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT seq, entity, entity_id, op, CAST(payload AS CHAR), device_id \
         FROM changes WHERE seq > ? ORDER BY seq LIMIT ?",
    )
    .bind(since)
    .bind(limit + 1)
    .fetch_all(db)
    .await?;
    let more = rows.len() as i64 > limit;
    let page = &rows[..rows.len().min(limit as usize)];
    let cursor = page.last().map_or(since, |r| r.0);
    let changes = page
        .iter()
        .filter(|r| r.5.as_deref() != Some(device_id))
        .map(|(seq, entity, entity_id, op, payload, _)| OutgoingChange {
            seq: *seq,
            entity: entity.clone(),
            entity_id: entity_id.clone(),
            op: op.clone(),
            payload: serde_json::from_str(payload).unwrap_or(Value::Null),
        })
        .collect();
    Ok(PullResult {
        changes,
        cursor,
        more,
    })
}
