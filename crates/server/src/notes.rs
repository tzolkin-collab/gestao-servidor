//! O cofre na nuvem: as notas em Markdown, sincronizadas nos dois sentidos.
//!
//! Cada nota tem um estado: o SHA-256 do texto, ou vazio se está apagada. Quem
//! grava manda a `base`, o estado que conhecia. A gravação só entra se a nota
//! ainda está nesse estado; se outro mexeu antes, volta um conflito com a versão
//! daqui, e quem mandou guarda a dele numa cópia. Assim nenhuma ponta passa por
//! cima da outra sem ver.
//!
//! Recebimento: como nas coleções, o aparelho pede o que veio depois do último
//! `rev` que viu e recebe só o que os outros gravaram.

use chrono::{NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;

/// Maior nota aceita. O app pula as maiores antes de mandar.
pub const BODY_MAX_BYTES: usize = 1_000_000;
pub const PUSH_MAX_NOTES: usize = 200;
/// Uma página do pull para quando passa disto, para a resposta não crescer sem fim.
const PAGE_MAX_BYTES: usize = 4_000_000;
const PATH_MAX_CHARS: usize = 500;

#[derive(Debug, Deserialize)]
pub struct IncomingNote {
    pub path: String,
    #[serde(default)]
    pub body: String,
    /// O estado que o aparelho conhecia: ausente se nunca viu a nota.
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Stored {
    pub path: String,
    pub body: String,
    pub hash: String,
    pub deleted: bool,
    pub rev: i64,
}

#[derive(Debug, Serialize)]
pub struct Applied {
    pub path: String,
    pub hash: String,
    pub rev: i64,
}

#[derive(Debug, Serialize)]
pub struct NoteError {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Default, Serialize)]
pub struct PushResult {
    pub applied: Vec<Applied>,
    /// Notas que mudaram aqui desde a base: vai a versão da nuvem.
    pub conflicts: Vec<Stored>,
    pub errors: Vec<NoteError>,
}

#[derive(Debug, Serialize)]
pub struct PullResult {
    pub notes: Vec<Stored>,
    pub cursor: i64,
    pub more: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// A nuvem já está assim: nada a gravar.
    Same,
    Apply,
    Conflict,
}

pub fn state_of(body: &str) -> String {
    hex::encode(Sha256::digest(body.as_bytes()))
}

/// `current`: o estado da nota na nuvem (ausente se não existe). `new`: o estado
/// que querem gravar, vazio para apagar.
pub fn decide(current: Option<&str>, base: Option<&str>, new: &str) -> Decision {
    let current = current.unwrap_or("");
    if new == current {
        return Decision::Same;
    }
    // Criar onde não há nada (ou só uma apagada) não passa por cima de ninguém.
    if base.unwrap_or("") == current || current.is_empty() {
        return Decision::Apply;
    }
    Decision::Conflict
}

const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Um caminho que cabe no cofre de qualquer aparelho: relativo, sem voltar pasta,
/// sem pasta de sistema e sem o que o Windows recusa em nome de arquivo.
pub fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.chars().count() > PATH_MAX_CHARS {
        return Err("Caminho vazio ou longo demais.".into());
    }
    if !path.ends_with(".md") {
        return Err("A nota precisa terminar em .md.".into());
    }
    if path
        .chars()
        .any(|c| c.is_control() || "\\<>:\"|?*".contains(c))
    {
        return Err("O caminho tem um caractere que não pode.".into());
    }
    for part in path.split('/') {
        let stem = part.split('.').next().unwrap_or_default();
        if part.is_empty()
            || part.starts_with(['.', '_'])
            || part.ends_with([' ', '.'])
            || part.starts_with(' ')
            || RESERVED.contains(&stem.to_lowercase().as_str())
        {
            return Err(format!("Parte do caminho recusada: \"{part}\"."));
        }
    }
    Ok(())
}

pub enum Written {
    Applied(Applied),
    Conflict(Stored),
}

/// Grava (ou apaga, com `body` ausente) uma nota, se a base confere.
pub async fn write(
    db: &MySqlPool,
    device_id: Option<&str>,
    author: Option<&str>,
    path: &str,
    body: Option<&str>,
    base: Option<&str>,
) -> Result<Written, sqlx::Error> {
    let new = body.map(state_of).unwrap_or_default();
    let mut tx = db.begin().await?;
    // Trava o contador primeiro: as gravações de notas entram em fila, sem impasse
    // entre duas que criam a mesma nota, e os `rev` saem na ordem em que confirmam.
    let rev = sqlx::query("UPDATE note_revs SET rev = LAST_INSERT_ID(rev + 1) WHERE id = 1")
        .execute(&mut *tx)
        .await?
        .last_insert_id() as i64;
    let current: Option<(String, String, i64)> =
        sqlx::query_as("SELECT hash, body, rev FROM notes WHERE path = ?")
            .bind(path)
            .fetch_optional(&mut *tx)
            .await?;
    let state = current.as_ref().map(|c| c.0.as_str());
    match decide(state, base, &new) {
        Decision::Same => {
            tx.rollback().await?;
            Ok(Written::Applied(Applied {
                path: path.into(),
                hash: new,
                rev: current.map_or(0, |c| c.2),
            }))
        }
        Decision::Conflict => {
            tx.rollback().await?;
            let (hash, text, rev) = current.unwrap_or_default();
            Ok(Written::Conflict(stored(path, text, hash, rev)))
        }
        Decision::Apply => {
            let now = Utc::now().naive_utc();
            match body {
                Some(text) => {
                    sqlx::query(
                        "INSERT INTO notes (path, body, hash, deleted_at, rev, device_id, author, updated_at) \
                         VALUES (?, ?, ?, NULL, ?, ?, ?, ?) \
                         ON DUPLICATE KEY UPDATE body = VALUES(body), hash = VALUES(hash), \
                         deleted_at = NULL, rev = VALUES(rev), device_id = VALUES(device_id), \
                         author = VALUES(author), updated_at = VALUES(updated_at)",
                    )
                    .bind(path)
                    .bind(text)
                    .bind(&new)
                    .bind(rev)
                    .bind(device_id)
                    .bind(author)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                }
                // Apagar guarda o último texto na linha, para dar para recuperar.
                None => {
                    sqlx::query(
                        "UPDATE notes SET hash = '', deleted_at = ?, rev = ?, device_id = ?, \
                         author = ?, updated_at = ? WHERE path = ?",
                    )
                    .bind(now)
                    .bind(rev)
                    .bind(device_id)
                    .bind(author)
                    .bind(now)
                    .bind(path)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            tx.commit().await?;
            Ok(Written::Applied(Applied {
                path: path.into(),
                hash: new,
                rev,
            }))
        }
    }
}

fn stored(path: &str, body: String, hash: String, rev: i64) -> Stored {
    let deleted = hash.is_empty();
    Stored {
        path: path.into(),
        body: if deleted { String::new() } else { body },
        hash,
        deleted,
        rev,
    }
}

pub async fn push(
    db: &MySqlPool,
    device_id: &str,
    notes: Vec<IncomingNote>,
) -> Result<PushResult, sqlx::Error> {
    let mut result = PushResult::default();
    for note in notes {
        let refused = check_path(&note.path).err().or_else(|| {
            (note.body.len() > BODY_MAX_BYTES).then(|| "Nota grande demais para a nuvem.".into())
        });
        if let Some(message) = refused {
            result.errors.push(NoteError {
                path: note.path,
                message,
            });
            continue;
        }
        let body = (!note.deleted).then_some(note.body.as_str());
        match write(
            db,
            Some(device_id),
            None,
            &note.path,
            body,
            note.base.as_deref(),
        )
        .await
        {
            Ok(Written::Applied(done)) => result.applied.push(done),
            Ok(Written::Conflict(theirs)) => result.conflicts.push(theirs),
            // Uma nota que falhou não derruba o lote: o app tenta de novo na volta.
            Err(error) => {
                tracing::error!(%error, path = %note.path, "nota não gravada");
                result.errors.push(NoteError {
                    path: note.path,
                    message: "O banco não gravou a nota. Vai de novo na próxima volta.".into(),
                });
            }
        }
    }
    Ok(result)
}

pub async fn pull(
    db: &MySqlPool,
    device_id: &str,
    since: i64,
    limit: i64,
) -> Result<PullResult, sqlx::Error> {
    let limit = limit.clamp(1, 200);
    let rows: Vec<(String, String, String, i64, Option<String>)> = sqlx::query_as(
        // CAST: o sqlx lê coluna de collation binária como bytes, não como texto.
        "SELECT CAST(path AS CHAR), body, hash, rev, device_id FROM notes \
         WHERE rev > ? ORDER BY rev LIMIT ?",
    )
    .bind(since)
    .bind(limit + 1)
    .fetch_all(db)
    .await?;
    let end = page_end(rows.iter().map(|r| r.1.len()), limit as usize);
    let more = rows.len() > end;
    let cursor = rows[..end].last().map_or(since, |r| r.3);
    let notes = rows
        .into_iter()
        .take(end)
        .filter(|r| r.4.as_deref() != Some(device_id))
        .map(|(path, body, hash, rev, _)| stored(&path, body, hash, rev))
        .collect();
    Ok(PullResult {
        notes,
        cursor,
        more,
    })
}

/// Quantas linhas cabem na página: até `limit` e até o teto de bytes, mas sempre
/// pelo menos uma, para o cursor andar.
fn page_end(sizes: impl Iterator<Item = usize>, limit: usize) -> usize {
    let mut total = 0;
    let mut end = 0;
    for size in sizes.take(limit) {
        if end > 0 && total + size > PAGE_MAX_BYTES {
            break;
        }
        total += size;
        end += 1;
    }
    end
}

/// Uma nota viva, para o chat: o texto e o estado (a base de uma gravação).
pub async fn read(db: &MySqlPool, path: &str) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT body, hash FROM notes WHERE path = ? AND deleted_at IS NULL")
        .bind(path)
        .fetch_optional(db)
        .await
}

pub struct Listed {
    pub path: String,
    pub updated_at: NaiveDateTime,
    pub chars: i64,
}

/// Notas vivas cujo caminho ou texto contém `text`, as mais recentes primeiro.
pub async fn find(
    db: &MySqlPool,
    text: &str,
    folder: &str,
    limit: i64,
) -> Result<Vec<Listed>, sqlx::Error> {
    let like = format!("%{}%", escape_like(text));
    let under = format!("{}%", escape_like(folder));
    let rows: Vec<(String, NaiveDateTime, i64)> = sqlx::query_as(
        "SELECT CAST(path AS CHAR), updated_at, CHAR_LENGTH(body) FROM notes \
         WHERE deleted_at IS NULL AND path LIKE ? \
         AND (path COLLATE utf8mb4_unicode_ci LIKE ? OR body LIKE ?) \
         ORDER BY updated_at DESC LIMIT ?",
    )
    .bind(under)
    .bind(&like)
    .bind(&like)
    .bind(limit.clamp(1, 100))
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(path, updated_at, chars)| Listed {
            path,
            updated_at,
            chars,
        })
        .collect())
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_decide_quem_grava() {
        let a = state_of("a");
        let b = state_of("b");
        // Nota nova.
        assert_eq!(decide(None, None, &a), Decision::Apply);
        // Ninguém mexeu desde a base.
        assert_eq!(decide(Some(&a), Some(&a), &b), Decision::Apply);
        // Outro mexeu antes: conflito, mesmo para apagar.
        assert_eq!(
            decide(Some(&b), Some(&a), &state_of("c")),
            Decision::Conflict
        );
        assert_eq!(decide(Some(&b), Some(&a), ""), Decision::Conflict);
        assert_eq!(decide(Some(&b), None, &a), Decision::Conflict);
        // Já está igual: o mesmo lote pode chegar duas vezes.
        assert_eq!(decide(Some(&a), None, &a), Decision::Same);
        assert_eq!(decide(None, Some(&a), ""), Decision::Same);
        assert_eq!(decide(Some(""), Some(&a), ""), Decision::Same);
        // Escrever sobre uma apagada não passa por cima de ninguém.
        assert_eq!(decide(Some(""), Some(&a), &b), Decision::Apply);
        assert_eq!(decide(Some(""), None, &b), Decision::Apply);
        // Apagar o que o aparelho viu.
        assert_eq!(decide(Some(&a), Some(&a), ""), Decision::Apply);
    }

    #[test]
    fn o_estado_e_o_sha256_do_texto() {
        assert_eq!(
            state_of("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_ne!(state_of("a\n"), state_of("a\r\n"));
    }

    #[test]
    fn caminho_que_sai_do_cofre_e_recusado() {
        for good in ["Início.md", "Projetos/Aurora - Site/Ata 12.md", "a/b/c.md"] {
            assert!(check_path(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "nota.txt",
            "../fora.md",
            "a/../b.md",
            "/raiz.md",
            "a//b.md",
            "a\\b.md",
            ".gestao/ponte.md",
            "Chats/.dados/x.md",
            "_interno/x.md",
            "C:/x.md",
            "a/con.md",
            "NUL.md",
            "a /b.md",
            "a\n.md",
            "pasta./x.md",
        ] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        assert!(check_path(&format!("{}.md", "x".repeat(500))).is_err());
    }

    // -- ida e volta num MySQL de verdade --------------------------------------------
    //
    // Roda quando TEST_DATABASE_URL aponta para um banco de teste (o CI sobe um MySQL).

    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use serde_json::{json, Value};
    use tower::ServiceExt;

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
        let bytes = to_bytes(response.into_body(), 8 << 20).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn ida_e_volta_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("ida_e_volta_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let app = crate::routes::router(
            crate::AppState {
                db: db.clone(),
                failed_claims: std::sync::Arc::default(),
                relay: std::sync::Arc::default(),
                shell: std::sync::Arc::new(b"site".to_vec()),
                public_url: "https://gestao.teste".into(),
                ai: std::sync::Arc::new(crate::ai::Config::new(None, String::new())),
            },
            &web,
        );
        let (pc_device, pc) = crate::auth::create_device(&db, "PC das notas")
            .await
            .unwrap();
        let (_, vps) = crate::auth::create_device(&db, "VPS das notas")
            .await
            .unwrap();
        // Uma pasta só deste teste: o banco é dividido com os outros testes.
        let dir = format!("t{}", &pc_device.id[..8]);
        let ata = format!("{dir}/Ata é ção.md");
        let start: (i64,) = sqlx::query_as("SELECT rev FROM note_revs WHERE id = 1")
            .fetch_one(&db)
            .await
            .unwrap();
        let since = start.0;
        let pull = |token: String| {
            let app = app.clone();
            let dir = dir.clone();
            async move {
                let uri = format!("/api/v1/notes/pull?since={since}&limit=200");
                let (status, body) = send(&app, "GET", &uri, &token, Value::Null).await;
                assert_eq!(status, StatusCode::OK);
                let mine: Vec<Value> = body["notes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|n| n["path"].as_str().unwrap().starts_with(&dir))
                    .cloned()
                    .collect();
                mine
            }
        };

        // Sem token não entra.
        let (status, _) = send(&app, "GET", "/api/v1/notes/pull", "tzg_errado", Value::Null).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // O PC manda uma nota; o texto volta byte a byte para a outra ponta.
        let text = "# Ata\r\ncom acento: ção 🎯  \n";
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/notes/push",
            &pc,
            json!({ "notes": [
                { "path": ata, "body": text, "base": null, "deleted": false },
                { "path": "../fora.md", "body": "x" },
            ] }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["applied"][0]["hash"], state_of(text));
        assert_eq!(body["errors"][0]["path"], "../fora.md");
        assert!(
            pull(pc.clone()).await.is_empty(),
            "o próprio envio não volta"
        );
        let seen = pull(vps.clone()).await;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["body"], text);
        assert_eq!(seen[0]["hash"], state_of(text));

        // A outra ponta edita com a base certa: entra. O mesmo lote de novo: nada muda.
        let edit = json!({ "notes": [
            { "path": ata, "body": "da vps", "base": state_of(text), "deleted": false }
        ] });
        let (_, first) = send(&app, "POST", "/api/v1/notes/push", &vps, edit.clone()).await;
        let (_, again) = send(&app, "POST", "/api/v1/notes/push", &vps, edit).await;
        assert_eq!(first["applied"][0]["rev"], again["applied"][0]["rev"]);

        // O PC, com a base velha, não passa por cima: recebe a versão da nuvem.
        for deleted in [false, true] {
            let (_, body) = send(
                &app,
                "POST",
                "/api/v1/notes/push",
                &pc,
                json!({ "notes": [
                    { "path": ata, "body": "do pc", "base": state_of(text), "deleted": deleted }
                ] }),
            )
            .await;
            assert_eq!(body["applied"].as_array().unwrap().len(), 0);
            assert_eq!(body["conflicts"][0]["body"], "da vps");
            assert_eq!(body["conflicts"][0]["deleted"], false);
        }

        // O chat acha, lê e acrescenta; criar por cima é recusado.
        let found =
            crate::ai_tools::run(&db, "notas", &json!({ "busca": "DA VPS", "pasta": dir })).await;
        assert_eq!(found["notas"][0]["caminho"], ata.as_str());
        let read = crate::ai_tools::run(&db, "nota", &json!({ "caminho": ata })).await;
        assert_eq!(read["texto"], "da vps");
        let args = json!({ "caminho": ata, "texto": "linha do gemini", "modo": "criar" });
        let refused = crate::ai_tools::run(&db, "nota_gravar", &args).await;
        assert!(refused["erro"].as_str().unwrap().contains("Já existe"));
        let args = json!({ "caminho": ata, "texto": "linha do gemini", "modo": "anexar" });
        let wrote = crate::ai_tools::run(&db, "nota_gravar", &args).await;
        assert_eq!(wrote["como"], "texto acrescentado");
        let nova = format!("{dir}/Nova");
        let args = json!({ "caminho": nova, "texto": "criada na nuvem", "modo": "criar" });
        assert_eq!(
            crate::ai_tools::run(&db, "nota_gravar", &args).await["como"],
            "nota criada"
        );

        // O que a nuvem gravou desce para as duas pontas, na ordem.
        let seen = pull(pc.clone()).await;
        let paths: Vec<&str> = seen.iter().map(|n| n["path"].as_str().unwrap()).collect();
        assert_eq!(paths, [ata.as_str(), &format!("{nova}.md")]);
        assert_eq!(seen[0]["body"], "da vps\n\nlinha do gemini\n");
        let latest = seen[0]["hash"].clone();

        // Apagar com a base certa: some da busca, o pull avisa, e o texto fica guardado.
        let (_, body) = send(
            &app,
            "POST",
            "/api/v1/notes/push",
            &pc,
            json!({ "notes": [{ "path": ata, "base": latest, "deleted": true }] }),
        )
        .await;
        assert_eq!(body["applied"][0]["hash"], "");
        let gone = pull(vps.clone()).await;
        let tomb = gone.iter().find(|n| n["path"] == ata.as_str()).unwrap();
        assert_eq!(tomb["deleted"], true);
        assert_eq!(tomb["body"], "");
        let read = crate::ai_tools::run(&db, "nota", &json!({ "caminho": ata })).await;
        assert!(read["erro"].is_string());
        let kept: (String,) = sqlx::query_as("SELECT body FROM notes WHERE path = ?")
            .bind(&ata)
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(kept.0.contains("linha do gemini"));

        // Escrever de novo no lugar da apagada entra, mesmo sem base.
        let (_, body) = send(
            &app,
            "POST",
            "/api/v1/notes/push",
            &vps,
            json!({ "notes": [{ "path": ata, "body": "de volta", "base": null }] }),
        )
        .await;
        assert_eq!(body["applied"][0]["hash"], state_of("de volta"));

        // A página do pull respeita o limite e diz que há mais.
        let uri = format!("/api/v1/notes/pull?since={since}&limit=1");
        let (_, page) = send(&app, "GET", &uri, &pc, Value::Null).await;
        assert_eq!(page["more"], true);
        assert!(page["cursor"].as_i64().unwrap() > since);
    }

    #[test]
    fn a_pagina_para_no_teto_mas_sempre_anda() {
        assert_eq!(page_end([10, 20, 30].into_iter(), 2), 2);
        assert_eq!(page_end([3_000_000, 3_000_000].into_iter(), 10), 1);
        assert_eq!(page_end([9_000_000, 1].into_iter(), 10), 1);
        assert_eq!(page_end(std::iter::empty(), 10), 0);
    }
}
