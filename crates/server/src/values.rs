//! Conversão entre o JSON do app e os tipos do MySQL.
//!
//! O app manda datas como "AAAA-MM-DD" e horários em ISO 8601, com ou sem fuso
//! (o SQLite devolve sem). Tudo é guardado em UTC e devolvido com "+00:00".

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::{Map, Value};
use sqlx::mysql::{MySqlArguments, MySqlRow};
use sqlx::query::Query;
use sqlx::{MySql, Row};

use crate::schema::{Column, Kind, Table};

#[derive(Debug, Clone, PartialEq)]
pub enum Bound {
    Text(Option<String>),
    Int(Option<i64>),
    Date(Option<NaiveDate>),
    DateTime(Option<NaiveDateTime>),
    /// JSON já serializado; o MySQL converte o texto ao gravar.
    Json(Option<String>),
}

#[derive(Debug, thiserror::Error)]
#[error("“{column}”: {message}")]
pub struct ValueError {
    pub column: &'static str,
    pub message: String,
}

fn bad(column: &Column, message: impl Into<String>) -> ValueError {
    ValueError {
        column: column.name,
        message: message.into(),
    }
}

pub fn parse_datetime(text: &str) -> Option<NaiveDateTime> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Some(dt.with_timezone(&Utc).naive_utc());
    }
    [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ]
    .iter()
    .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
}

pub fn format_datetime(value: NaiveDateTime) -> String {
    value.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string()
}

/// Valor de uma coluna a partir do JSON. Ausente ou nulo numa coluna que não
/// aceita NULL vira o vazio do tipo, como o default do modelo no app.
pub fn bind_value(column: &Column, value: Option<&Value>) -> Result<Bound, ValueError> {
    let value = value.filter(|v| !v.is_null());
    let missing = value.is_none();
    Ok(match column.kind {
        Kind::Text => Bound::Text(match value {
            None => (!column.nullable).then(String::new),
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            Some(Value::Bool(b)) => Some(b.to_string()),
            Some(_) => return Err(bad(column, "esperava um texto")),
        }),
        Kind::Int => Bound::Int(match value {
            None => (!column.nullable).then_some(0),
            Some(Value::Number(n)) => Some(
                n.as_i64()
                    .or_else(|| n.as_f64().map(|f| f.round() as i64))
                    .ok_or_else(|| bad(column, "número fora do intervalo"))?,
            ),
            Some(Value::String(s)) => Some(
                s.trim()
                    .parse()
                    .map_err(|_| bad(column, "esperava um número inteiro"))?,
            ),
            Some(_) => return Err(bad(column, "esperava um número inteiro")),
        }),
        Kind::Date => Bound::Date(match value {
            None => None,
            Some(Value::String(s)) if s.is_empty() => None,
            Some(Value::String(s)) => Some(
                NaiveDate::parse_from_str(&s[..s.len().min(10)], "%Y-%m-%d")
                    .map_err(|_| bad(column, "esperava uma data AAAA-MM-DD"))?,
            ),
            Some(_) => return Err(bad(column, "esperava uma data AAAA-MM-DD")),
        }),
        Kind::DateTime => Bound::DateTime(match value {
            None if column.nullable => None,
            None => Some(Utc::now().naive_utc()),
            Some(Value::String(s)) => Some(
                parse_datetime(s).ok_or_else(|| bad(column, "esperava data e hora ISO 8601"))?,
            ),
            Some(_) => return Err(bad(column, "esperava data e hora ISO 8601")),
        }),
        Kind::Json => Bound::Json(if missing {
            None
        } else {
            Some(serde_json::to_string(value.unwrap_or(&Value::Null)).unwrap_or_default())
        }),
    })
}

/// Os valores de todas as colunas de um registro, na ordem da tabela.
pub fn bind_record(table: &Table, payload: &Map<String, Value>) -> Result<Vec<Bound>, ValueError> {
    table
        .columns
        .iter()
        .map(|c| bind_value(c, payload.get(c.name)))
        .collect()
}

pub fn bind<'q>(
    query: Query<'q, MySql, MySqlArguments>,
    value: Bound,
) -> Query<'q, MySql, MySqlArguments> {
    match value {
        Bound::Text(v) => query.bind(v),
        Bound::Int(v) => query.bind(v),
        Bound::Date(v) => query.bind(v),
        Bound::DateTime(v) => query.bind(v),
        Bound::Json(v) => query.bind(v),
    }
}

/// A lista de colunas para um SELECT. JSON sai como texto, o que funciona
/// tanto no MySQL quanto no MariaDB (onde JSON é um LONGTEXT).
pub fn select_list(table: &Table) -> String {
    table
        .columns
        .iter()
        .map(|c| match c.kind {
            Kind::Json => format!("CAST(`{0}` AS CHAR) AS `{0}`", c.name),
            _ => format!("`{}`", c.name),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Uma linha lida com `select_list`, no mesmo formato do `to_dict()` do app.
pub fn row_to_json(table: &Table, row: &MySqlRow) -> Result<Map<String, Value>, sqlx::Error> {
    let mut out = Map::new();
    for c in table.columns {
        let value = match c.kind {
            Kind::Text => row.try_get::<Option<String>, _>(c.name)?.map(Value::String),
            Kind::Int => match row.try_get::<Option<i64>, _>(c.name) {
                Ok(v) => v.map(Value::from),
                Err(_) => row.try_get::<Option<i32>, _>(c.name)?.map(Value::from),
            },
            Kind::Date => row
                .try_get::<Option<NaiveDate>, _>(c.name)?
                .map(|d| Value::String(d.format("%Y-%m-%d").to_string())),
            Kind::DateTime => row
                .try_get::<Option<NaiveDateTime>, _>(c.name)?
                .map(|d| Value::String(format_datetime(d))),
            Kind::Json => row
                .try_get::<Option<String>, _>(c.name)?
                .map(|s| serde_json::from_str(&s).unwrap_or(Value::Null)),
        };
        out.insert(c.name.to_string(), value.unwrap_or(Value::Null));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::table;
    use serde_json::json;

    #[test]
    fn datas_com_e_sem_fuso_viram_utc() {
        let a = parse_datetime("2026-12-09T05:00:00.123456+00:00").unwrap();
        let b = parse_datetime("2026-12-09T02:00:00.123456-03:00").unwrap();
        let c = parse_datetime("2026-12-09T05:00:00.123456").unwrap();
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(format_datetime(a), "2026-12-09T05:00:00.123456+00:00");
    }

    #[test]
    fn ausente_vira_o_vazio_do_tipo() {
        let tasks = table("tarefas").unwrap();
        let payload = json!({"id": "t1", "title": "Pagar", "due_on": "2026-12-10", "tags": ["x"]});
        let values = bind_record(tasks, payload.as_object().unwrap()).unwrap();
        let by =
            |name: &str| values[tasks.columns.iter().position(|c| c.name == name).unwrap()].clone();
        assert_eq!(by("notes"), Bound::Text(Some(String::new())));
        assert_eq!(by("priority"), Bound::Text(None));
        assert_eq!(by("deleted_at"), Bound::DateTime(None));
        assert!(matches!(by("updated_at"), Bound::DateTime(Some(_))));
        assert_eq!(
            by("due_on"),
            Bound::Date(NaiveDate::from_ymd_opt(2026, 12, 10))
        );
        assert_eq!(by("tags"), Bound::Json(Some("[\"x\"]".into())));
    }

    #[test]
    fn valor_invalido_explica_a_coluna() {
        let goals = table("metas").unwrap();
        let payload = json!({"id": "g1", "progress": "muito"});
        let error = bind_record(goals, payload.as_object().unwrap()).unwrap_err();
        assert_eq!(error.column, "progress");
    }
}
