//! As ferramentas que o Gemini usa no chat da nuvem: ler as coleções do MySQL e
//! ler e escrever as notas do cofre.
//!
//! Nas coleções, só leitura. Nas notas, cria e acrescenta, nunca reescreve nem
//! apaga: o que ele grava desce para o PC pela sincronização. Tudo o que vem do modelo é conferido contra o
//! `schema` antes de virar SQL: coleção, colunas de filtro e de ordem só entram
//! se existem, e os valores vão sempre como parâmetro.

use serde_json::{json, Map, Value};
use sqlx::MySqlPool;

use crate::notes;
use crate::schema::{self, Kind, Table};
use crate::values;

const LIST_DEFAULT: i64 = 30;
const LIST_MAX: i64 = 100;
/// O resultado de uma ferramenta volta inteiro para o modelo; acima disto é cortado.
pub const RESULT_MAX_CHARS: usize = 24_000;

/// As declarações no formato `functionDeclarations` do Gemini.
pub fn declarations() -> Value {
    let slugs: Vec<&str> = schema::TABLES.iter().map(|t| t.slug).collect();
    // As colunas de cada coleção já na descrição: sem isso o modelo gastava uma ida
    // a mais (uns 10 s) perguntando as colunas antes de listar.
    let columns: Vec<String> = schema::TABLES
        .iter()
        .map(|t| {
            let names: Vec<&str> = t
                .columns
                .iter()
                .map(|c| c.name)
                .filter(|name| !HIDDEN.contains(name))
                .collect();
            format!("{}: {}", t.slug, names.join(", "))
        })
        .collect();
    json!([
        {
            "name": "listar",
            "description": format!(
                "Lista registros de uma coleção da gestão. Use filtros para restringir \
                 (igualdade exata por coluna) e busca para procurar no título. \
                 Colunas de cada coleção — {}.",
                columns.join("; ")
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "colecao": { "type": "string", "enum": slugs },
                    "busca": { "type": "string", "description": "Trecho do título (nome, título ou descrição)." },
                    // O Gemini recusa objeto sem propriedades fixas: por isso uma lista de pares.
                    "filtros": {
                        "type": "array",
                        "description": "Igualdade exata por coluna. Sem valor, procura a coluna vazia.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "coluna": { "type": "string" },
                                "valor": { "type": "string" }
                            },
                            "required": ["coluna"]
                        }
                    },
                    "ordenar": { "type": "string", "description": "Coluna para ordenar, crescente. Padrão: mais recentes primeiro." },
                    "limite": { "type": "integer", "description": "Até 100. Padrão 30." }
                },
                "required": ["colecao"]
            }
        },
        {
            "name": "ver",
            "description": "Um registro inteiro, pelo id.",
            "parameters": {
                "type": "object",
                "properties": {
                    "colecao": { "type": "string", "enum": slugs },
                    "id": { "type": "string" }
                },
                "required": ["colecao", "id"]
            }
        },
        {
            "name": "buscar",
            "description": "Procura um texto no título de todas as coleções de uma vez.",
            "parameters": {
                "type": "object",
                "properties": { "texto": { "type": "string" } },
                "required": ["texto"]
            }
        },
        {
            "name": "colunas",
            "description": "As colunas de uma coleção, para saber o que filtrar e o que existe.",
            "parameters": {
                "type": "object",
                "properties": { "colecao": { "type": "string", "enum": slugs } },
                "required": ["colecao"]
            }
        },
        {
            "name": "notas",
            "description": "Procura nas notas do cofre (atas, diário, páginas de projeto, \
                            contatos): pelo nome ou por um trecho do texto. Sem busca, lista \
                            as mais recentes. Devolve os caminhos; leia uma com `nota`.",
            "parameters": {
                "type": "object",
                "properties": {
                    "busca": { "type": "string", "description": "Trecho do nome ou do texto." },
                    "pasta": { "type": "string", "description": "Só dentro desta pasta, por exemplo \"Reuniões\" ou \"Projetos/Aurora\"." },
                    "limite": { "type": "integer", "description": "Até 100. Padrão 30." }
                }
            }
        },
        {
            "name": "nota",
            "description": "O texto de uma nota do cofre, pelo caminho que `notas` devolveu.",
            "parameters": {
                "type": "object",
                "properties": { "caminho": { "type": "string" } },
                "required": ["caminho"]
            }
        },
        {
            "name": "nota_gravar",
            "description": "Escreve no cofre. modo \"criar\": nota nova (recusa se já existe). \
                            modo \"anexar\": acrescenta o texto ao fim de uma nota (cria se não \
                            existe). Não reescreve nem apaga o que já está lá. O PC recebe a \
                            nota na próxima sincronização.",
            "parameters": {
                "type": "object",
                "properties": {
                    "caminho": { "type": "string", "description": "Pasta/Nome.md, por exemplo \"Reuniões/2026-12-16 Aurora.md\"." },
                    "texto": { "type": "string", "description": "Markdown." },
                    "modo": { "type": "string", "enum": ["criar", "anexar"] }
                },
                "required": ["caminho", "texto", "modo"]
            }
        }
    ])
}

/// Roda uma ferramenta. Erro de uso (coleção ou coluna que não existe) volta como
/// `{"erro": ...}` para o modelo corrigir, não como falha da conversa.
pub async fn run(db: &MySqlPool, name: &str, args: &Value) -> Value {
    let result = match name {
        "listar" => list(db, args).await,
        "ver" => view(db, args).await,
        "buscar" => search(db, args).await,
        "colunas" => columns(args),
        "notas" => find_notes(db, args).await,
        "nota" => read_note(db, args).await,
        "nota_gravar" => write_note(db, args).await,
        other => Err(format!("Ferramenta desconhecida: {other}.")),
    };
    let value = result.unwrap_or_else(|erro| json!({ "erro": erro }));
    clip(value)
}

fn table_arg(args: &Value) -> Result<&'static Table, String> {
    let slug = args
        .get("colecao")
        .and_then(Value::as_str)
        .unwrap_or_default();
    schema::table(slug).ok_or_else(|| {
        let known: Vec<&str> = schema::TABLES.iter().map(|t| t.slug).collect();
        format!(
            "Coleção desconhecida: \"{slug}\". Use uma destas: {}.",
            known.join(", ")
        )
    })
}

fn has_column(table: &Table, name: &str) -> bool {
    table.columns.iter().any(|c| c.name == name)
}

fn columns(args: &Value) -> Result<Value, String> {
    let table = table_arg(args)?;
    Ok(json!(table
        .columns
        .iter()
        .filter(|c| !HIDDEN.contains(&c.name))
        .map(|c| c.name)
        .collect::<Vec<_>>()))
}

/// O SQL da listagem e os valores, já conferidos. Puro, para testar sem banco.
pub fn list_query(table: &Table, args: &Value) -> Result<(String, Vec<String>), String> {
    let mut sql = format!(
        "SELECT {} FROM `{}` WHERE deleted_at IS NULL",
        values::select_list(table),
        table.table
    );
    let mut binds = Vec::new();
    if let Some(text) = args.get("busca").and_then(Value::as_str).map(str::trim) {
        if !text.is_empty() {
            sql.push_str(&format!(" AND `{}` LIKE ?", table.title));
            binds.push(format!("%{}%", escape_like(text)));
        }
    }
    if let Some(filters) = args.get("filtros").and_then(Value::as_array) {
        for filter in filters {
            let column = filter
                .get("coluna")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let value = filter.get("valor").unwrap_or(&Value::Null);
            let Some(spec) = table.columns.iter().find(|c| c.name == column) else {
                return Err(format!(
                    "A coleção {} não tem a coluna \"{column}\". Veja com a ferramenta colunas.",
                    table.slug
                ));
            };
            if spec.kind == Kind::Json {
                return Err(format!(
                    "Não dá para filtrar pela coluna \"{column}\" (lista)."
                ));
            }
            if value.is_null() {
                sql.push_str(&format!(" AND `{column}` IS NULL"));
                continue;
            }
            let text = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            sql.push_str(&format!(" AND CAST(`{column}` AS CHAR) = ?"));
            binds.push(text);
        }
    }
    match args.get("ordenar").and_then(Value::as_str) {
        Some(column) if has_column(table, column) => {
            sql.push_str(&format!(" ORDER BY `{column}` IS NULL, `{column}`"))
        }
        Some(column) => {
            return Err(format!(
                "A coleção {} não tem a coluna \"{column}\" para ordenar.",
                table.slug
            ))
        }
        None => sql.push_str(" ORDER BY updated_at DESC"),
    }
    let limit = args
        .get("limite")
        .and_then(Value::as_i64)
        .unwrap_or(LIST_DEFAULT)
        .clamp(1, LIST_MAX);
    sql.push_str(&format!(" LIMIT {limit}"));
    Ok((sql, binds))
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

async fn list(db: &MySqlPool, args: &Value) -> Result<Value, String> {
    let table = table_arg(args)?;
    let (sql, binds) = list_query(table, args)?;
    let mut query = sqlx::query(&sql);
    for value in binds {
        query = query.bind(value);
    }
    let rows = query.fetch_all(db).await.map_err(db_error)?;
    let records = rows
        .iter()
        .map(|row| values::row_to_json(table, row).map(compact))
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;
    Ok(json!({ "colecao": table.slug, "total": records.len(), "registros": records }))
}

async fn view(db: &MySqlPool, args: &Value) -> Result<Value, String> {
    let table = table_arg(args)?;
    let id = args.get("id").and_then(Value::as_str).unwrap_or_default();
    let sql = format!(
        "SELECT {} FROM `{}` WHERE id = ? AND deleted_at IS NULL",
        values::select_list(table),
        table.table
    );
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(db_error)?
        .ok_or_else(|| format!("Nenhum registro {id} em {}.", table.slug))?;
    Ok(Value::Object(
        values::row_to_json(table, &row).map_err(db_error)?,
    ))
}

async fn search(db: &MySqlPool, args: &Value) -> Result<Value, String> {
    let text = args
        .get("texto")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if text.is_empty() {
        return Err("Diga o que procurar.".into());
    }
    let mut found = Map::new();
    for table in schema::TABLES {
        let sql = format!(
            "SELECT id, `{title}` FROM `{table}` WHERE deleted_at IS NULL AND `{title}` LIKE ? \
             ORDER BY updated_at DESC LIMIT 10",
            title = table.title,
            table = table.table
        );
        let rows: Vec<(String, String)> = sqlx::query_as(&sql)
            .bind(format!("%{}%", escape_like(text)))
            .fetch_all(db)
            .await
            .map_err(db_error)?;
        if !rows.is_empty() {
            let items = rows
                .into_iter()
                .map(|(id, title)| json!({ "id": id, "titulo": title }))
                .collect();
            found.insert(table.slug.into(), Value::Array(items));
        }
    }
    Ok(Value::Object(found))
}

fn text_arg<'a>(args: &'a Value, name: &str) -> &'a str {
    args.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// O caminho como o modelo mandou, com ".md" se faltou.
fn note_path(args: &Value) -> Result<String, String> {
    let mut path = text_arg(args, "caminho")
        .trim()
        .trim_matches('/')
        .to_string();
    if !path.is_empty() && !path.ends_with(".md") {
        path.push_str(".md");
    }
    notes::check_path(&path)?;
    Ok(path)
}

async fn find_notes(db: &MySqlPool, args: &Value) -> Result<Value, String> {
    let folder = text_arg(args, "pasta").trim().trim_matches('/');
    let folder = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let limit = args
        .get("limite")
        .and_then(Value::as_i64)
        .unwrap_or(LIST_DEFAULT)
        .clamp(1, LIST_MAX);
    let found = notes::find(db, text_arg(args, "busca").trim(), &folder, limit)
        .await
        .map_err(db_error)?;
    let items: Vec<Value> = found
        .into_iter()
        .map(|n| {
            json!({
                "caminho": n.path,
                "atualizada": values::format_datetime(n.updated_at),
                "letras": n.chars
            })
        })
        .collect();
    Ok(json!({ "total": items.len(), "notas": items }))
}

/// Uma nota longa chega ao modelo cortada, com o aviso, em vez de estourar o pedido.
const NOTE_MAX_CHARS: usize = 16_000;

async fn read_note(db: &MySqlPool, args: &Value) -> Result<Value, String> {
    let path = note_path(args)?;
    let (body, _) = notes::read(db, &path)
        .await
        .map_err(db_error)?
        .ok_or_else(|| format!("Nenhuma nota em \"{path}\". Procure o caminho com `notas`."))?;
    let total = body.chars().count();
    if total <= NOTE_MAX_CHARS {
        return Ok(json!({ "caminho": path, "texto": body }));
    }
    let head: String = body.chars().take(NOTE_MAX_CHARS).collect();
    Ok(json!({
        "caminho": path,
        "texto": head,
        "aviso": format!("Nota longa: vieram as primeiras {NOTE_MAX_CHARS} de {total} letras.")
    }))
}

async fn write_note(db: &MySqlPool, args: &Value) -> Result<Value, String> {
    let path = note_path(args)?;
    let text = text_arg(args, "texto");
    if text.trim().is_empty() {
        return Err("Falta o texto.".into());
    }
    let append = match text_arg(args, "modo") {
        "criar" => false,
        "anexar" => true,
        _ => return Err("modo é \"criar\" ou \"anexar\".".into()),
    };
    // Outra gravação pode entrar entre ler e gravar: a base recusa, e tenta de novo.
    for _ in 0..3 {
        let current = notes::read(db, &path).await.map_err(db_error)?;
        let (body, base) = match (&current, append) {
            (Some(_), false) => {
                return Err(format!(
                    "Já existe uma nota em \"{path}\". Use modo \"anexar\" ou outro nome."
                ))
            }
            (Some((old, hash)), true) => (join(old, text), Some(hash.as_str())),
            (None, _) => (text.to_string(), None),
        };
        if body.len() > notes::BODY_MAX_BYTES {
            return Err("A nota ficaria grande demais.".into());
        }
        match notes::write(db, None, Some("gemini"), &path, Some(&body), base)
            .await
            .map_err(db_error)?
        {
            notes::Written::Applied(_) => {
                return Ok(json!({
                    "gravada": path,
                    "como": if current.is_some() { "texto acrescentado" } else { "nota criada" }
                }))
            }
            notes::Written::Conflict(_) => continue,
        }
    }
    Err("A nota mudou enquanto eu gravava. Tente de novo.".into())
}

/// O texto novo depois do antigo, com uma linha em branco no meio e a quebra de
/// linha que a nota já usa.
fn join(old: &str, new: &str) -> String {
    let newline = if old.contains("\r\n") { "\r\n" } else { "\n" };
    let new = new.trim_end().replace("\r\n", "\n").replace('\n', newline);
    format!("{}{newline}{newline}{new}{newline}", old.trim_end())
}

fn db_error(error: sqlx::Error) -> String {
    tracing::error!(%error, "ferramenta do chat: erro no banco");
    "O banco não respondeu. Tente de novo.".into()
}

/// Colunas que só ocupam espaço na resposta ao modelo.
const HIDDEN: &[&str] = &["deleted_at", "google_seen", "external_id", "icon", "color"];

/// Tira vazios e colunas internas: a listagem chega ao modelo mais curta.
pub fn compact(record: Map<String, Value>) -> Value {
    Value::Object(
        record
            .into_iter()
            .filter(|(key, value)| {
                !HIDDEN.contains(&key.as_str())
                    && !matches!(value, Value::Null)
                    && value.as_str() != Some("")
                    && value.as_array().is_none_or(|a| !a.is_empty())
            })
            .collect(),
    )
}

/// Resultado grande demais vira um aviso, para não estourar o pedido ao Gemini.
fn clip(value: Value) -> Value {
    let text = value.to_string();
    if text.len() <= RESULT_MAX_CHARS {
        return value;
    }
    json!({
        "erro": "O resultado ficou grande demais. Use filtros, busca ou um limite menor."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks() -> &'static Table {
        schema::table("tarefas").unwrap()
    }

    #[test]
    fn listagem_simples_vem_dos_mais_recentes() {
        let (sql, binds) = list_query(tasks(), &json!({ "colecao": "tarefas" })).unwrap();
        assert!(sql.ends_with("ORDER BY updated_at DESC LIMIT 30"));
        assert!(binds.is_empty());
    }

    #[test]
    fn filtros_viram_parametros() {
        let args = json!({
            "colecao": "tarefas",
            "busca": "50%_off",
            "filtros": [{ "coluna": "status", "valor": "a_fazer" }, { "coluna": "project_id" }],
            "ordenar": "due_on",
            "limite": 500
        });
        let (sql, binds) = list_query(tasks(), &args).unwrap();
        assert!(sql.contains("`title` LIKE ?"));
        assert!(sql.contains("CAST(`status` AS CHAR) = ?"));
        assert!(sql.contains("`project_id` IS NULL"));
        assert!(sql.contains("ORDER BY `due_on` IS NULL, `due_on` LIMIT 100"));
        assert_eq!(
            binds,
            vec!["%50\\%\\_off%".to_string(), "a_fazer".to_string()]
        );
    }

    #[test]
    fn coluna_inventada_nao_vira_sql() {
        let bad_filter = json!({
            "colecao": "tarefas",
            "filtros": [{ "coluna": "x`; DROP TABLE tasks; --", "valor": "1" }]
        });
        assert!(list_query(tasks(), &bad_filter)
            .unwrap_err()
            .contains("não tem a coluna"));
        let bad_order = json!({ "colecao": "tarefas", "ordenar": "title; DROP" });
        assert!(list_query(tasks(), &bad_order).is_err());
        let json_filter =
            json!({ "colecao": "tarefas", "filtros": [{ "coluna": "tags", "valor": "x" }] });
        assert!(list_query(tasks(), &json_filter).is_err());
    }

    #[test]
    fn colecao_inventada_diz_quais_existem() {
        let error = table_arg(&json!({ "colecao": "usuarios" })).unwrap_err();
        assert!(error.contains("tarefas") && error.contains("lancamentos"));
    }

    #[test]
    fn registro_compacto() {
        let record = json!({
            "id": "1", "title": "Ligar", "notes": "", "tags": [], "due_on": null,
            "icon": "x", "status": "a_fazer"
        });
        let Value::Object(map) = record else {
            unreachable!()
        };
        assert_eq!(
            compact(map),
            json!({ "id": "1", "title": "Ligar", "status": "a_fazer" })
        );
    }

    #[test]
    fn resultado_grande_vira_aviso() {
        let big = json!({ "x": "a".repeat(RESULT_MAX_CHARS + 1) });
        assert!(clip(big)["erro"].is_string());
    }

    #[test]
    fn anexar_mantem_a_quebra_de_linha_da_nota() {
        assert_eq!(join("a\n", "b\nc"), "a\n\nb\nc\n");
        assert_eq!(join("a\r\nb\r\n\r\n", "c\nd\n"), "a\r\nb\r\n\r\nc\r\nd\r\n");
    }

    #[test]
    fn caminho_da_nota_ganha_md_e_nao_sai_do_cofre() {
        assert_eq!(
            note_path(&json!({ "caminho": "/Reuniões/Ata" })).unwrap(),
            "Reuniões/Ata.md"
        );
        assert!(note_path(&json!({ "caminho": "../x" })).is_err());
        assert!(note_path(&json!({ "caminho": ".gestao/ponte" })).is_err());
        assert!(note_path(&json!({})).is_err());
    }

    #[test]
    fn declaracoes_trazem_as_colecoes() {
        let list = declarations();
        assert_eq!(list[0]["name"], "listar");
        assert_eq!(
            list[0]["parameters"]["properties"]["colecao"]["enum"]
                .as_array()
                .unwrap()
                .len(),
            schema::TABLES.len()
        );
    }
}
