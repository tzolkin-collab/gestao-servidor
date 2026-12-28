//! As coleções que o app sincroniza, coluna por coluna.
//!
//! Espelha `src/gestao/models` do app Python e `migrations/0001_inicial.sql`.
//! O slug é o mesmo das rotas `/api/c/{slug}` e do campo `entity` do log de
//! mudanças, então um registro passa de um lado para o outro sem tradução.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// VARCHAR ou TEXT.
    Text,
    /// INT ou BIGINT.
    Int,
    /// DATE, em "AAAA-MM-DD".
    Date,
    /// DATETIME(6) em UTC.
    DateTime,
    /// JSON (listas de etiquetas, pastas).
    Json,
}

#[derive(Debug)]
pub struct Column {
    pub name: &'static str,
    pub kind: Kind,
    /// Aceita NULL. As que não aceitam recebem o vazio do tipo ("" ou 0).
    pub nullable: bool,
}

#[derive(Debug)]
pub struct Table {
    pub slug: &'static str,
    pub table: &'static str,
    /// Coluna que dá nome ao registro, usada na busca.
    pub title: &'static str,
    pub columns: &'static [Column],
}

const fn col(name: &'static str, kind: Kind, nullable: bool) -> Column {
    Column {
        name,
        kind,
        nullable,
    }
}

use Kind::{Date, DateTime, Int, Json, Text};

/// Colunas que todo registro tem (`Record` no app).
macro_rules! record {
    ($($extra:expr),* $(,)?) => {
        &[
            col("id", Text, false),
            col("created_at", DateTime, false),
            col("updated_at", DateTime, false),
            col("deleted_at", DateTime, true),
            $($extra),*
        ]
    };
}

pub static TABLES: &[Table] = &[
    Table {
        slug: "projetos",
        table: "projects",
        title: "name",
        columns: record![
            col("name", Text, false),
            col("client", Text, false),
            col("status", Text, false),
            col("contract_value_cents", Int, false),
            col("started_on", Date, true),
            col("notes", Text, false),
            col("color", Text, true),
            col("icon", Text, true),
            col("tags", Json, true),
            col("folder", Text, true),
            col("folders", Json, true),
            col("parent_id", Text, true),
        ],
    },
    Table {
        slug: "tarefas",
        table: "tasks",
        title: "title",
        columns: record![
            col("title", Text, false),
            col("status", Text, false),
            col("priority", Text, true),
            col("assignee", Text, true),
            col("due_on", Date, true),
            col("project_id", Text, true),
            col("icon", Text, true),
            col("tags", Json, true),
            col("notes", Text, false),
            col("due_time", Text, true),
            col("parent_id", Text, true),
        ],
    },
    Table {
        slug: "lancamentos",
        table: "transactions",
        title: "description",
        columns: record![
            col("description", Text, false),
            col("kind", Text, false),
            col("status", Text, false),
            col("amount_cents", Int, false),
            col("due_on", Date, true),
            col("category", Text, true),
            col("project_id", Text, true),
            col("tags", Json, true),
            col("notes", Text, false),
            col("recurrence", Text, true),
            col("series_id", Text, true),
            col("source", Text, false),
            col("external_id", Text, true),
            col("icon", Text, true),
        ],
    },
    Table {
        slug: "metas",
        table: "goals",
        title: "name",
        columns: record![
            col("name", Text, false),
            col("area", Text, true),
            col("status", Text, true),
            col("progress", Int, true),
            col("target_on", Date, true),
            col("icon", Text, true),
            col("amount_cents", Int, false),
            col("notes", Text, false),
            col("kind", Text, false),
            col("category", Text, true),
        ],
    },
    Table {
        slug: "contatos",
        table: "contacts",
        title: "name",
        columns: record![
            col("name", Text, false),
            col("role", Text, false),
            col("company", Text, false),
            col("email", Text, false),
            col("phone", Text, false),
            col("icon", Text, true),
            col("project_id", Text, true),
            col("tags", Json, true),
            col("notes", Text, false),
            col("source", Text, false),
            col("external_id", Text, true),
            col("parent_id", Text, true),
            col("project_ids", Json, true),
            col("google_seen", Json, true),
        ],
    },
    Table {
        slug: "reunioes",
        table: "meetings",
        title: "title",
        columns: record![
            col("title", Text, false),
            col("day", Date, true),
            col("time", Text, false),
            col("status", Text, false),
            col("project_id", Text, true),
            col("attendees", Text, false),
            col("link", Text, false),
            col("notes_url", Text, false),
            col("icon", Text, true),
            col("tags", Json, true),
            col("notes", Text, false),
            col("source", Text, false),
            col("external_id", Text, true),
            col("call_id", Text, true),
            col("people", Json, true),
            col("recording_url", Text, true),
            col("transcript_url", Text, true),
        ],
    },
];

pub fn table(slug: &str) -> Option<&'static Table> {
    TABLES.iter().find(|t| t.slug == slug)
}
