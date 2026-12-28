//! Avisos no celular: quem se inscreveu, o envio e o que avisar.
//!
//! O navegador (no iPhone, o Gestão instalado na tela inicial) se inscreve no
//! serviço de push dele e manda para cá o endereço e as chaves. A nuvem cifra
//! cada aviso para aquele navegador (`webpush.rs`) e entrega ao serviço de push.
//!
//! Os avisos saem daqui, do banco da nuvem, então chegam com o PC desligado:
//! o resumo da manhã e o lembrete de reunião. O PC também pode mandar um aviso
//! avulso (`/api/v1/push/send`).

use std::sync::OnceLock;
use std::time::Duration;

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, Days, FixedOffset, NaiveDate, NaiveTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use sqlx::MySqlPool;

use crate::auth::Device;
use crate::error::{ApiError, ApiResult};
use crate::webpush::{self, Target, Vapid};
use crate::AppState;

/// O resumo e o fim do dia saem na hora escolhida; se a nuvem estava fora do
/// ar nessa hora, ainda saem nas horas seguintes, até este limite.
const LATE_HOURS: u32 = 4;
/// As antecedências que a tela oferece para o lembrete de reunião, em minutos.
const LEADS: &[u16] = &[5, 10, 15, 30, 60];
/// A hora (Brasília) do aviso das tarefas sem hora que vencem hoje.
const DUE_TODAY_HOUR: u8 = 14;
/// Uma tarefa com hora avisa que atrasou até este tanto depois (a nuvem fora do
/// ar por mais tempo não dispara avisos velhos).
const LATE_WINDOW_MIN: i64 = 120;
/// Depois de tantas falhas seguidas, a inscrição é esquecida.
const FAILURES_MAX: i32 = 10;

/// Só os serviços de push dos navegadores: o endereço vem do aparelho, e a
/// nuvem não faz POST para qualquer lugar que lhe mandem.
const PUSH_HOSTS: &[&str] = &[
    "push.apple.com",
    "fcm.googleapis.com",
    "push.services.mozilla.com",
    "notify.windows.com",
];

pub(crate) fn brasilia() -> FixedOffset {
    FixedOffset::west_opt(3 * 3600).expect("fuso fixo")
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("cliente HTTP")
    })
}

/// A origem do endpoint (o `aud` da assinatura), se ele é de um serviço de push.
pub fn push_origin(endpoint: &str) -> Option<String> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let known = PUSH_HOSTS
        .iter()
        .any(|known| host == *known || host.ends_with(&format!(".{known}")));
    // Nos testes o serviço de push é um servidor de mentira nesta máquina.
    let local = cfg!(test) && host == "127.0.0.1";
    ((url.scheme() == "https" && known) || local).then(|| url.origin().ascii_serialization())
}

// -- os ajustes -----------------------------------------------------------------

/// O que avisar e quando. Vale para todos os aparelhos: o dono é um só.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// O resumo da manhã e a hora dele (Brasília).
    pub digest: bool,
    pub digest_hour: u8,
    /// O lembrete de reunião e quantos minutos antes.
    pub meetings: bool,
    pub meeting_lead: u16,
    /// O fim do dia: o que ficou aberto e o que vem amanhã.
    pub evening: bool,
    pub evening_hour: u8,
    /// O PC avisa quando uma resposta demorada da IA fica pronta.
    pub ai: bool,
    /// Tarefas: com hora, antes do prazo e quando atrasa; sem hora, as que vencem
    /// hoje (às 14h) e as que atrasaram ontem (com o resumo da manhã).
    pub tasks: bool,
    pub task_lead: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            digest: true,
            digest_hour: 8,
            meetings: true,
            meeting_lead: 15,
            evening: true,
            evening_hour: 18,
            ai: true,
            tasks: true,
            task_lead: 60,
        }
    }
}

impl Settings {
    /// O motivo, se algum valor não é dos que a tela oferece.
    pub fn problem(&self) -> Option<&'static str> {
        if !(5..=12).contains(&self.digest_hour) {
            Some("O resumo da manhã sai entre 5h e 12h.")
        } else if !(13..=22).contains(&self.evening_hour) {
            Some("O fim do dia sai entre 13h e 22h.")
        } else if !LEADS.contains(&self.meeting_lead) {
            Some("O lembrete de reunião é de 5, 10, 15, 30 ou 60 minutos.")
        } else if !LEADS.contains(&self.task_lead) {
            Some("O lembrete de tarefa é de 5, 10, 15, 30 ou 60 minutos.")
        } else {
            None
        }
    }
}

type SettingsRow = (bool, u8, bool, u16, bool, u8, bool, bool, u16);

pub async fn settings(db: &MySqlPool) -> Result<Settings, sqlx::Error> {
    let row: Option<SettingsRow> = sqlx::query_as(
        "SELECT digest, digest_hour, meetings, meeting_lead, evening, evening_hour, ai, tasks, task_lead \
         FROM push_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map_or_else(Settings::default, |row| Settings {
        digest: row.0,
        digest_hour: row.1,
        meetings: row.2,
        meeting_lead: row.3,
        evening: row.4,
        evening_hour: row.5,
        ai: row.6,
        tasks: row.7,
        task_lead: row.8,
    }))
}

async fn save_settings(db: &MySqlPool, new: &Settings) -> Result<(), sqlx::Error> {
    sqlx::query(
        "REPLACE INTO push_settings (id, digest, digest_hour, meetings, meeting_lead, evening, \
         evening_hour, ai, tasks, task_lead, updated_at) VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new.digest)
    .bind(new.digest_hour)
    .bind(new.meetings)
    .bind(new.meeting_lead)
    .bind(new.evening)
    .bind(new.evening_hour)
    .bind(new.ai)
    .bind(new.tasks)
    .bind(new.task_lead)
    .bind(Utc::now().naive_utc())
    .execute(db)
    .await?;
    Ok(())
}

/// A hora está na janela de um aviso diário marcado para `hour`?
fn due(hour: u8, now_hour: u32) -> bool {
    let from = u32::from(hour);
    (from..(from + LATE_HOURS).min(24)).contains(&now_hour)
}

// -- o aviso -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// Página que abre ao tocar.
    pub url: String,
    /// Avisos com a mesma etiqueta se substituem na tela do celular.
    pub tag: String,
    /// Por quanto tempo o serviço de push guarda o aviso se o celular está fora do ar.
    pub ttl: u32,
    pub urgent: bool,
}

pub(crate) fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

impl Notice {
    fn payload(&self) -> Vec<u8> {
        json!({
            "title": clip(&self.title, 120),
            "body": clip(&self.body, 600),
            "url": self.url,
            "tag": self.tag,
        })
        .to_string()
        .into_bytes()
    }
}

// -- a chave do servidor ---------------------------------------------------------

async fn vapid(db: &MySqlPool) -> Result<Vapid, sqlx::Error> {
    for _ in 0..2 {
        let found: Option<(Vec<u8>,)> =
            sqlx::query_as("SELECT private_key FROM push_keys WHERE id = 1")
                .fetch_optional(db)
                .await?;
        if let Some(key) = found.and_then(|(bytes,)| Vapid::from_bytes(&bytes)) {
            return Ok(key);
        }
        // INSERT IGNORE: se dois pedidos criam ao mesmo tempo, vale a primeira.
        sqlx::query("INSERT IGNORE INTO push_keys (id, private_key, created_at) VALUES (1, ?, ?)")
            .bind(Vapid::generate().private_bytes())
            .bind(Utc::now().naive_utc())
            .execute(db)
            .await?;
    }
    Err(sqlx::Error::RowNotFound)
}

// -- o envio -------------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    pub delivered: usize,
    /// Inscrições que o serviço de push disse que não existem mais (apagadas).
    pub gone: usize,
    pub failed: usize,
}

/// Manda o aviso para as inscrições (todas, ou só as de um aparelho).
pub async fn send(
    db: &MySqlPool,
    subject: &str,
    only_device: Option<&str>,
    notice: &Notice,
) -> Result<Sent, sqlx::Error> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT id, endpoint, p256dh, auth FROM push_subscriptions \
         WHERE (? IS NULL OR device_id = ?) ORDER BY created_at",
    )
    .bind(only_device)
    .bind(only_device)
    .fetch_all(db)
    .await?;
    let mut sent = Sent::default();
    if rows.is_empty() {
        return Ok(sent);
    }
    let key = vapid(db).await?;
    let payload = notice.payload();
    for (id, endpoint, p256dh, auth) in rows {
        let status = deliver(&key, subject, &endpoint, &p256dh, &auth, &payload, notice).await;
        match status {
            Some(200..=299) => {
                sent.delivered += 1;
                sqlx::query(
                    "UPDATE push_subscriptions SET last_ok_at = ?, failures = 0 WHERE id = ?",
                )
                .bind(Utc::now().naive_utc())
                .bind(&id)
                .execute(db)
                .await?;
            }
            // O navegador cancelou a inscrição (app removido, permissão retirada).
            Some(404 | 410) => {
                sent.gone += 1;
                sqlx::query("DELETE FROM push_subscriptions WHERE id = ?")
                    .bind(&id)
                    .execute(db)
                    .await?;
            }
            other => {
                sent.failed += 1;
                tracing::warn!(status = ?other, "aviso não entregue");
                sqlx::query("UPDATE push_subscriptions SET failures = failures + 1 WHERE id = ?")
                    .bind(&id)
                    .execute(db)
                    .await?;
                sqlx::query("DELETE FROM push_subscriptions WHERE id = ? AND failures >= ?")
                    .bind(&id)
                    .bind(FAILURES_MAX)
                    .execute(db)
                    .await?;
            }
        }
    }
    Ok(sent)
}

/// Um POST ao serviço de push. Devolve o status, ou nada se nem chegou lá.
async fn deliver(
    key: &Vapid,
    subject: &str,
    endpoint: &str,
    p256dh: &str,
    auth: &str,
    payload: &[u8],
    notice: &Notice,
) -> Option<u16> {
    let origin = push_origin(endpoint)?;
    let body = webpush::encrypt(&Target { p256dh, auth }, payload).ok()?;
    let expires = Utc::now().timestamp() + 12 * 3600;
    let response = http()
        .post(endpoint)
        .header(
            "Authorization",
            key.authorization(&origin, subject, expires),
        )
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("TTL", notice.ttl.to_string())
        .header("Urgency", if notice.urgent { "high" } else { "normal" })
        .body(body)
        .send()
        .await
        .ok()?;
    Some(response.status().as_u16())
}

// -- o que avisar ----------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct Digest {
    pub tasks_today: i64,
    pub tasks_late: i64,
    pub bills: i64,
    pub bills_cents: i64,
    pub income: i64,
    pub income_cents: i64,
    /// Hora e título das reuniões do dia.
    pub meetings: Vec<(String, String)>,
}

pub fn money(cents: i64) -> String {
    let reais = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, digit) in reais.chars().enumerate() {
        if i > 0 && (reais.len() - i).is_multiple_of(3) {
            grouped.push('.');
        }
        grouped.push(digit);
    }
    format!("R$ {grouped},{:02}", cents % 100)
}

fn count(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Uma tarefa com hora chegando: "Tarefa em 30 min" ou "Prazo agora".
pub fn task_soon_notice(id: &str, title: &str, time: &str, minutes: i64, lead: u16) -> Notice {
    Notice {
        title: if minutes <= 0 {
            "Prazo agora".into()
        } else {
            format!("Tarefa em {minutes} min")
        },
        body: format!("{time} · {}", clip(title, 120)),
        url: format!("/c/tarefas?open={id}"),
        tag: format!("tarefa-{id}"),
        ttl: u32::from(lead) * 60,
        urgent: true,
    }
}

/// Uma tarefa com hora que passou do prazo aberta. Substitui o lembrete dela.
pub fn task_late_notice(id: &str, title: &str, time: &str) -> Notice {
    Notice {
        title: "Tarefa atrasou".into(),
        body: format!("Era para {time} · {}", clip(title, 120)),
        url: format!("/c/tarefas?open={id}"),
        tag: format!("tarefa-{id}"),
        ttl: 6 * 3600,
        urgent: true,
    }
}

/// Uma lista de tarefas pelo nome, até 4, num aviso só.
fn task_list(titles: &[String]) -> String {
    let mut lines: Vec<String> = titles
        .iter()
        .take(4)
        .map(|t| format!("• {}", clip(t, 70)))
        .collect();
    if titles.len() > 4 {
        lines.push(format!("e mais {}", titles.len() - 4));
    }
    lines.join("\n")
}

/// As tarefas sem hora que vencem hoje e seguem abertas.
pub fn due_today_notice(titles: &[String]) -> Option<Notice> {
    (!titles.is_empty()).then(|| Notice {
        title: if titles.len() == 1 {
            "Vence hoje".into()
        } else {
            format!("{} tarefas vencem hoje", titles.len())
        },
        body: task_list(titles),
        url: "/c/tarefas".into(),
        tag: "vence-hoje".into(),
        ttl: 6 * 3600,
        urgent: false,
    })
}

/// As tarefas que venciam ontem e ficaram abertas: atrasaram.
pub fn overdue_notice(titles: &[String]) -> Option<Notice> {
    (!titles.is_empty()).then(|| Notice {
        title: if titles.len() == 1 {
            "Uma tarefa atrasou".into()
        } else {
            format!("{} tarefas atrasaram", titles.len())
        },
        body: task_list(titles),
        url: "/c/tarefas".into(),
        tag: "atrasaram".into(),
        ttl: 12 * 3600,
        urgent: false,
    })
}

/// O texto do resumo da manhã; nada se o dia está vazio.
pub fn digest_notice(digest: &Digest, day: NaiveDate) -> Option<Notice> {
    let mut lines = Vec::new();
    match (digest.tasks_today, digest.tasks_late) {
        (0, 0) => {}
        (today, 0) => lines.push(count(today, "tarefa para hoje", "tarefas para hoje")),
        (0, late) => lines.push(count(late, "tarefa atrasada", "tarefas atrasadas")),
        (today, late) => lines.push(format!(
            "{} e {}",
            count(today, "tarefa para hoje", "tarefas para hoje"),
            count(late, "atrasada", "atrasadas")
        )),
    }
    if digest.bills > 0 {
        lines.push(format!(
            "{}: {}",
            count(digest.bills, "conta a pagar", "contas a pagar"),
            money(digest.bills_cents)
        ));
    }
    if digest.income > 0 {
        lines.push(format!(
            "{}: {}",
            count(
                digest.income,
                "recebimento previsto",
                "recebimentos previstos"
            ),
            money(digest.income_cents)
        ));
    }
    for (time, title) in digest.meetings.iter().take(3) {
        let when = if time.is_empty() {
            "Reunião".to_string()
        } else {
            format!("{time} ·")
        };
        lines.push(format!("{when} {}", clip(title, 60)));
    }
    if digest.meetings.len() > 3 {
        lines.push(format!("e mais {} reuniões", digest.meetings.len() - 3));
    }
    if lines.is_empty() {
        return None;
    }
    Some(Notice {
        title: format!("Hoje, {}", day.format("%d/%m")),
        body: lines.join("\n"),
        url: "/".into(),
        tag: "resumo".into(),
        ttl: 12 * 3600,
        urgent: false,
    })
}

/// O texto do fim do dia, a partir do resumo de amanhã: nele, "atrasadas" são
/// as tarefas que ficaram abertas até hoje. Nada se não há o que dizer.
pub fn evening_notice(next: &Digest, tomorrow: NaiveDate) -> Option<Notice> {
    let mut lines = Vec::new();
    if next.tasks_late > 0 {
        lines.push(format!(
            "Ficou aberto: {}",
            count(next.tasks_late, "tarefa", "tarefas")
        ));
    }
    let mut ahead = Vec::new();
    if next.tasks_today > 0 {
        ahead.push(count(next.tasks_today, "tarefa", "tarefas"));
    }
    if next.bills > 0 {
        ahead.push(format!(
            "{} ({})",
            count(next.bills, "conta a pagar", "contas a pagar"),
            money(next.bills_cents)
        ));
    }
    if next.income > 0 {
        ahead.push(format!(
            "{} ({})",
            count(next.income, "recebimento", "recebimentos"),
            money(next.income_cents)
        ));
    }
    if !ahead.is_empty() {
        lines.push(format!("Amanhã: {}", ahead.join(", ")));
    }
    for (time, title) in next.meetings.iter().take(3) {
        let when = if time.is_empty() {
            "Amanhã ·".to_string()
        } else {
            format!("Amanhã {time} ·")
        };
        lines.push(format!("{when} {}", clip(title, 60)));
    }
    if lines.is_empty() {
        return None;
    }
    Some(Notice {
        title: format!("Fim do dia · amanhã é {}", tomorrow.format("%d/%m")),
        body: lines.join("\n"),
        url: "/c/tarefas".into(),
        tag: "fim-do-dia".into(),
        ttl: 6 * 3600,
        urgent: false,
    })
}

pub(crate) async fn digest(db: &MySqlPool, day: NaiveDate) -> Result<Digest, sqlx::Error> {
    let open = "deleted_at IS NULL AND status <> 'concluida'";
    let (tasks_today,): (i64,) = sqlx::query_as(&format!(
        "SELECT COUNT(*) FROM tasks WHERE {open} AND due_on = ?"
    ))
    .bind(day)
    .fetch_one(db)
    .await?;
    let (tasks_late,): (i64,) = sqlx::query_as(&format!(
        "SELECT COUNT(*) FROM tasks WHERE {open} AND due_on < ?"
    ))
    .bind(day)
    .fetch_one(db)
    .await?;
    let money_rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT kind, COUNT(*), CAST(COALESCE(SUM(amount_cents), 0) AS SIGNED) FROM transactions \
         WHERE deleted_at IS NULL AND status = 'pendente' AND due_on = ? GROUP BY kind",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    let meetings: Vec<(String, String)> = sqlx::query_as(
        "SELECT `time`, title FROM meetings WHERE deleted_at IS NULL \
         AND status <> 'cancelada' AND day = ? ORDER BY `time`",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    let mut digest = Digest {
        tasks_today,
        tasks_late,
        meetings,
        ..Digest::default()
    };
    for (kind, n, cents) in money_rows {
        match kind.as_str() {
            "despesa" => (digest.bills, digest.bills_cents) = (n, cents),
            "receita" => (digest.income, digest.income_cents) = (n, cents),
            _ => {}
        }
    }
    Ok(digest)
}

/// Minutos até a reunião começar, se ela tem hora ("HH:MM").
pub fn minutes_until(time: &str, now: NaiveTime) -> Option<i64> {
    let start = NaiveTime::parse_from_str(time.trim(), "%H:%M").ok()?;
    Some((start - now).num_minutes())
}

/// Marca que este aviso vai sair agora. Falso se já saiu.
async fn first_time(db: &MySqlPool, what: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("INSERT IGNORE INTO push_sent (what, sent_at) VALUES (?, ?)")
        .bind(what)
        .bind(Utc::now().naive_utc())
        .execute(db)
        .await?;
    Ok(done.rows_affected() == 1)
}

/// Uma volta do relógio: manda o que está na hora e ainda não saiu.
pub async fn tick(
    db: &MySqlPool,
    subject: &str,
    now: DateTime<FixedOffset>,
) -> Result<usize, sqlx::Error> {
    let (subscribed,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM push_subscriptions")
        .fetch_one(db)
        .await?;
    if subscribed == 0 {
        return Ok(0); // ninguém para avisar: nada é marcado como enviado
    }
    let chosen = settings(db).await?;
    let day = now.date_naive();
    let mut notices = Vec::new();
    if chosen.digest
        && due(chosen.digest_hour, now.hour())
        && first_time(db, &format!("resumo:{day}")).await?
    {
        notices.extend(digest_notice(&digest(db, day).await?, day));
    }
    if chosen.evening
        && due(chosen.evening_hour, now.hour())
        && first_time(db, &format!("fim:{day}")).await?
    {
        if let Some(tomorrow) = day.checked_add_days(Days::new(1)) {
            notices.extend(evening_notice(&digest(db, tomorrow).await?, tomorrow));
        }
    }
    if chosen.tasks {
        notices.extend(task_notices(db, &chosen, now).await?);
    }
    if chosen.meetings {
        notices.extend(meeting_notices(db, &chosen, now).await?);
    }
    for notice in &notices {
        send(db, subject, None, notice).await?;
    }
    Ok(notices.len())
}

/// As tarefas abertas com prazo no dia, pelo nome.
async fn open_tasks(
    db: &MySqlPool,
    day: NaiveDate,
    timed: bool,
) -> Result<Vec<(String, String, String)>, sqlx::Error> {
    let time = if timed {
        "COALESCE(due_time, '') <> ''"
    } else {
        "COALESCE(due_time, '') = ''"
    };
    sqlx::query_as(&format!(
        "SELECT id, title, COALESCE(due_time, '') FROM tasks WHERE deleted_at IS NULL \
         AND status <> 'concluida' AND due_on = ? AND {time} ORDER BY title"
    ))
    .bind(day)
    .fetch_all(db)
    .await
}

/// Os avisos de tarefa que estão na hora e ainda não saíram.
async fn task_notices(
    db: &MySqlPool,
    chosen: &Settings,
    now: DateTime<FixedOffset>,
) -> Result<Vec<Notice>, sqlx::Error> {
    let day = now.date_naive();
    let mut notices = Vec::new();
    for (id, title, time) in open_tasks(db, day, true).await? {
        let Some(minutes) = minutes_until(&time, now.time()) else {
            continue;
        };
        if (0..=i64::from(chosen.task_lead)).contains(&minutes) {
            if first_time(db, &format!("tarefa:{id}:{day} {time}")).await? {
                notices.push(task_soon_notice(
                    &id,
                    &title,
                    &time,
                    minutes,
                    chosen.task_lead,
                ));
            }
        } else if (-LATE_WINDOW_MIN..0).contains(&minutes)
            && first_time(db, &format!("atrasou:{id}:{day} {time}")).await?
        {
            notices.push(task_late_notice(&id, &title, &time));
        }
    }
    if due(DUE_TODAY_HOUR, now.hour()) && first_time(db, &format!("vence:{day}")).await? {
        let titles: Vec<String> = open_tasks(db, day, false)
            .await?
            .into_iter()
            .map(|t| t.1)
            .collect();
        notices.extend(due_today_notice(&titles));
    }
    if due(chosen.digest_hour, now.hour()) && first_time(db, &format!("atrasaram:{day}")).await? {
        if let Some(yesterday) = day.checked_sub_days(Days::new(1)) {
            let titles: Vec<String> = open_tasks(db, yesterday, false)
                .await?
                .into_iter()
                .map(|t| t.1)
                .collect();
            notices.extend(overdue_notice(&titles));
        }
    }
    Ok(notices)
}

/// Os lembretes de reunião que estão na hora e ainda não saíram.
async fn meeting_notices(
    db: &MySqlPool,
    chosen: &Settings,
    now: DateTime<FixedOffset>,
) -> Result<Vec<Notice>, sqlx::Error> {
    let day = now.date_naive();
    let mut notices = Vec::new();
    let soon: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, title, `time` FROM meetings WHERE deleted_at IS NULL \
         AND status = 'agendada' AND day = ? AND `time` <> ''",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    for (id, title, time) in soon {
        let Some(minutes) = minutes_until(&time, now.time()) else {
            continue;
        };
        if !(0..=i64::from(chosen.meeting_lead)).contains(&minutes)
            || !first_time(db, &format!("reuniao:{id}:{day} {time}")).await?
        {
            continue;
        }
        notices.push(Notice {
            title: if minutes == 0 {
                "Reunião agora".into()
            } else {
                format!("Reunião em {minutes} min")
            },
            body: format!("{time} · {title}"),
            url: format!("/c/reunioes?open={id}"),
            tag: format!("reuniao-{id}"),
            ttl: u32::from(chosen.meeting_lead) * 60,
            urgent: true,
        });
    }
    Ok(notices)
}

/// O relógio dos avisos: uma volta por minuto, enquanto o servidor vive.
pub async fn run_forever(db: MySqlPool, subject: String) {
    let mut every = tokio::time::interval(Duration::from_secs(60));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        every.tick().await;
        let now = Utc::now().with_timezone(&brasilia());
        if let Err(error) = tick(&db, &subject, now).await {
            tracing::error!(%error, "avisos: a volta falhou");
        }
        // O que já foi avisado há mais de um mês não precisa ficar.
        let old = Utc::now().naive_utc() - chrono::Duration::days(30);
        let _ = sqlx::query("DELETE FROM push_sent WHERE sent_at < ?")
            .bind(old)
            .execute(&db)
            .await;
    }
}

// -- rotas -----------------------------------------------------------------------

pub async fn status(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    let key = vapid(&state.db).await?;
    let (mine,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM push_subscriptions WHERE device_id = ?")
            .bind(&device.id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({ "key": key.public_b64(), "subscribed": mine })))
}

#[derive(Deserialize)]
pub struct Keys {
    p256dh: String,
    auth: String,
}

#[derive(Deserialize)]
pub struct Subscription {
    endpoint: String,
    keys: Keys,
}

fn endpoint_hash(endpoint: &str) -> String {
    hex::encode(Sha256::digest(endpoint.as_bytes()))
}

pub async fn subscribe(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<Subscription>,
) -> ApiResult<Json<Value>> {
    if body.endpoint.len() > 1000 || push_origin(&body.endpoint).is_none() {
        return Err(ApiError::Invalid(
            "Este endereço não é de um serviço de avisos conhecido.".into(),
        ));
    }
    // Cifrar um aviso vazio confere as duas chaves antes de guardar.
    let target = Target {
        p256dh: &body.keys.p256dh,
        auth: &body.keys.auth,
    };
    if body.keys.p256dh.len() > 120
        || webpush::unb64(&body.keys.auth).is_none_or(|auth| auth.len() != 16)
        || webpush::encrypt(&target, b"{}").is_err()
    {
        return Err(ApiError::Invalid(
            "As chaves do navegador não servem.".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO push_subscriptions \
         (id, device_id, endpoint, endpoint_hash, p256dh, auth, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE device_id = VALUES(device_id), p256dh = VALUES(p256dh), \
         auth = VALUES(auth), failures = 0",
    )
    .bind(crate::auth::new_id())
    .bind(&device.id)
    .bind(&body.endpoint)
    .bind(endpoint_hash(&body.endpoint))
    .bind(&body.keys.p256dh)
    .bind(body.keys.auth.trim_end_matches('='))
    .bind(Utc::now().naive_utc())
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Endpoint {
    endpoint: String,
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<Endpoint>,
) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM push_subscriptions WHERE endpoint_hash = ? AND device_id = ?")
        .bind(endpoint_hash(&body.endpoint))
        .bind(&device.id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

fn report(sent: Sent) -> Json<Value> {
    Json(json!({ "delivered": sent.delivered, "gone": sent.gone, "failed": sent.failed }))
}

/// Um aviso de teste, só para o aparelho que pediu.
pub async fn test(State(state): State<AppState>, device: Device) -> ApiResult<Json<Value>> {
    let notice = Notice {
        title: "Tzolkin Gestão".into(),
        body: "Os avisos estão ligados neste aparelho.".into(),
        url: "/".into(),
        tag: "teste".into(),
        ttl: 300,
        urgent: true,
    };
    let sent = send(&state.db, &state.public_url, Some(&device.id), &notice).await?;
    if sent.delivered + sent.gone + sent.failed == 0 {
        return Err(ApiError::Invalid(
            "Este aparelho ainda não ligou os avisos.".into(),
        ));
    }
    Ok(report(sent))
}

pub async fn read_settings(
    State(state): State<AppState>,
    _device: Device,
) -> ApiResult<Json<Settings>> {
    Ok(Json(settings(&state.db).await?))
}

pub async fn write_settings(
    State(state): State<AppState>,
    _device: Device,
    Json(new): Json<Settings>,
) -> ApiResult<Json<Settings>> {
    if let Some(problem) = new.problem() {
        return Err(ApiError::Invalid(problem.into()));
    }
    save_settings(&state.db, &new).await?;
    Ok(Json(new))
}

#[derive(Deserialize)]
pub struct Custom {
    /// "ia": a resposta da IA ficou pronta; só sai se esse aviso está ligado.
    #[serde(default)]
    kind: String,
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    tag: String,
}

/// Um aviso avulso para todos os aparelhos. Só o PC manda.
pub async fn send_custom(
    State(state): State<AppState>,
    device: Device,
    Json(body): Json<Custom>,
) -> ApiResult<Json<Value>> {
    if !device.host {
        return Err(ApiError::Forbidden("Só o computador manda avisos.".into()));
    }
    if body.title.trim().is_empty() {
        return Err(ApiError::Invalid("Falta o título do aviso.".into()));
    }
    if body.kind == "ia" && !settings(&state.db).await?.ai {
        return Ok(Json(
            json!({ "delivered": 0, "gone": 0, "failed": 0, "off": true }),
        ));
    }
    // Só caminho do próprio app: o toque no aviso nunca leva para outro site.
    let url = if body.url.starts_with('/') && !body.url.starts_with("//") {
        body.url
    } else {
        "/".into()
    };
    let notice = Notice {
        title: body.title,
        body: body.body,
        url,
        tag: if body.tag.is_empty() {
            "aviso".into()
        } else {
            clip(&body.tag, 40)
        },
        ttl: 3600,
        urgent: false,
    };
    Ok(report(
        send(&state.db, &state.public_url, None, &notice).await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_servico_de_push_conhecido() {
        assert_eq!(
            push_origin("https://web.push.apple.com/QGk3abc").as_deref(),
            Some("https://web.push.apple.com")
        );
        assert!(push_origin("https://fcm.googleapis.com/fcm/send/x").is_some());
        assert!(push_origin("https://updates.push.services.mozilla.com/wpush/v2/x").is_some());
        for bad in [
            "http://web.push.apple.com/x",
            "https://push.apple.com.exemplo.com/x",
            "https://exemplo.com/push.apple.com",
            "https://10.0.0.1/x",
            "https://localhost/x",
            "não é endereço",
        ] {
            assert!(push_origin(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn dinheiro_em_reais() {
        assert_eq!(money(5), "R$ 0,05");
        assert_eq!(money(12345), "R$ 123,45");
        assert_eq!(money(123456789), "R$ 1.234.567,89");
        assert_eq!(money(100000), "R$ 1.000,00");
    }

    #[test]
    fn resumo_do_dia() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        assert_eq!(digest_notice(&Digest::default(), day), None);
        let full = Digest {
            tasks_today: 3,
            tasks_late: 1,
            bills: 2,
            bills_cents: 150_000,
            income: 1,
            income_cents: 90_000,
            meetings: vec![
                ("14:00".into(), "Kickoff".into()),
                ("".into(), "Sem hora".into()),
            ],
        };
        let notice = digest_notice(&full, day).unwrap();
        assert_eq!(notice.title, "Hoje, 17/12");
        assert_eq!(
            notice.body,
            "3 tarefas para hoje e 1 atrasada\n2 contas a pagar: R$ 1.500,00\n\
             1 recebimento previsto: R$ 900,00\n14:00 · Kickoff\nReunião Sem hora"
        );
        let late = Digest {
            tasks_late: 6,
            ..Digest::default()
        };
        assert_eq!(
            digest_notice(&late, day).unwrap().body,
            "6 tarefas atrasadas"
        );
        let one = Digest {
            tasks_today: 1,
            ..Digest::default()
        };
        assert_eq!(digest_notice(&one, day).unwrap().body, "1 tarefa para hoje");
    }

    #[test]
    fn avisos_de_tarefa() {
        let soon = task_soon_notice("t1", "Mandar a proposta", "15:00", 30, 60);
        assert_eq!(
            (soon.title.as_str(), soon.body.as_str()),
            ("Tarefa em 30 min", "15:00 · Mandar a proposta")
        );
        assert_eq!(
            (soon.url.as_str(), soon.tag.as_str()),
            ("/c/tarefas?open=t1", "tarefa-t1")
        );
        assert_eq!(
            task_soon_notice("t1", "X", "15:00", 0, 60).title,
            "Prazo agora"
        );
        let late = task_late_notice("t1", "Mandar a proposta", "15:00");
        assert_eq!(
            (late.title.as_str(), late.body.as_str()),
            ("Tarefa atrasou", "Era para 15:00 · Mandar a proposta")
        );
        assert_eq!(late.tag, soon.tag); // o atraso substitui o lembrete no celular
        assert!(due_today_notice(&[]).is_none() && overdue_notice(&[]).is_none());
        let one = due_today_notice(&["Pagar o DAS".into()]).unwrap();
        assert_eq!(
            (one.title.as_str(), one.body.as_str()),
            ("Vence hoje", "• Pagar o DAS")
        );
        let many: Vec<String> = (1..=6).map(|n| format!("Tarefa {n}")).collect();
        let late = overdue_notice(&many).unwrap();
        assert_eq!(late.title, "6 tarefas atrasaram");
        assert_eq!(
            late.body,
            "• Tarefa 1\n• Tarefa 2\n• Tarefa 3\n• Tarefa 4\ne mais 2"
        );
    }

    #[test]
    fn fim_do_dia() {
        let tomorrow = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        assert_eq!(evening_notice(&Digest::default(), tomorrow), None);
        let next = Digest {
            tasks_today: 2,
            tasks_late: 4,
            bills: 1,
            bills_cents: 150_000,
            income: 0,
            income_cents: 0,
            meetings: vec![("09:00".into(), "Daily".into())],
        };
        let notice = evening_notice(&next, tomorrow).unwrap();
        assert_eq!(notice.title, "Fim do dia · amanhã é 18/12");
        assert_eq!(
            notice.body,
            "Ficou aberto: 4 tarefas\nAmanhã: 2 tarefas, 1 conta a pagar (R$ 1.500,00)\nAmanhã 09:00 · Daily"
        );
        assert_eq!(notice.url, "/c/tarefas");
    }

    #[test]
    fn ajustes_validos_e_janela() {
        assert_eq!(Settings::default().problem(), None);
        for bad in [
            Settings {
                digest_hour: 3,
                ..Settings::default()
            },
            Settings {
                evening_hour: 9,
                ..Settings::default()
            },
            Settings {
                meeting_lead: 7,
                ..Settings::default()
            },
        ] {
            assert!(bad.problem().is_some(), "{bad:?}");
        }
        // Campo que falta vale o padrão: a tela pode mandar só o que mudou.
        let partial: Settings = serde_json::from_str(r#"{"evening":false}"#).unwrap();
        assert_eq!(
            partial,
            Settings {
                evening: false,
                ..Settings::default()
            }
        );
        assert!(due(8, 8) && due(8, 11) && !due(8, 12) && !due(8, 7));
        assert!(due(22, 23) && !due(22, 21));
    }

    #[test]
    fn minutos_ate_a_reuniao() {
        let now = NaiveTime::from_hms_opt(13, 50, 30).unwrap();
        assert_eq!(minutes_until("14:00", now), Some(9));
        assert_eq!(minutes_until("13:50", now), Some(0));
        assert_eq!(minutes_until("13:00", now), Some(-50));
        assert_eq!(minutes_until("", now), None);
        assert_eq!(minutes_until("à tarde", now), None);
    }

    // -- inscrição e envio num MySQL de verdade, com um serviço de push de mentira ------
    //
    // Roda quando TEST_DATABASE_URL aponta para um banco de teste (o CI sobe um MySQL).

    use std::sync::{Arc, Mutex};

    use aes_gcm::aead::{Aead, KeyInit};
    use axum::body::{to_bytes, Body, Bytes};
    use axum::extract::Path;
    use axum::http::{header, HeaderMap, Request, StatusCode};
    use hkdf::Hkdf;
    use p256::elliptic_curve::sec1::ToEncodedPoint;
    use tower::ServiceExt;

    type Seen = Arc<Mutex<Vec<(String, HeaderMap, Vec<u8>)>>>;

    /// Um serviço de push em 127.0.0.1: aceita em /ok/..., diz que a inscrição
    /// acabou em /gone/..., e guarda o que recebeu.
    async fn fake_push() -> (String, Seen) {
        let seen: Seen = Arc::default();
        let log = seen.clone();
        let app = axum::Router::new().route(
            "/{kind}/{id}",
            axum::routing::post(
                move |Path((kind, id)): Path<(String, String)>, headers: HeaderMap, body: Bytes| {
                    let log = log.clone();
                    async move {
                        log.lock().unwrap().push((id, headers, body.to_vec()));
                        if kind == "ok" {
                            StatusCode::CREATED
                        } else {
                            StatusCode::GONE
                        }
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, seen)
    }

    /// O caminho de volta do `webpush::encrypt`, como o navegador faz.
    fn decrypt(receiver: &p256::SecretKey, auth: &[u8], body: &[u8]) -> Value {
        let (salt, rest) = body.split_at(16);
        let sender = p256::PublicKey::from_sec1_bytes(&rest[5..70]).unwrap();
        let shared = p256::ecdh::diffie_hellman(receiver.to_nonzero_scalar(), sender.as_affine());
        let mut info = b"WebPush: info\0".to_vec();
        info.extend_from_slice(receiver.public_key().to_encoded_point(false).as_bytes());
        info.extend_from_slice(&rest[5..70]);
        let mut ikm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes().as_slice())
            .expand(&info, &mut ikm)
            .unwrap();
        let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
        let (mut key, mut nonce) = ([0u8; 16], [0u8; 12]);
        prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
            .unwrap();
        prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
            .unwrap();
        let mut plain = aes_gcm::Aes128Gcm::new_from_slice(&key)
            .unwrap()
            .decrypt(aes_gcm::Nonce::from_slice(&nonce), &rest[70..])
            .unwrap();
        assert_eq!(plain.pop(), Some(2));
        serde_json::from_slice(&plain).unwrap()
    }

    async fn call(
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
    async fn inscricao_e_avisos_no_mysql() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("inscricao_e_avisos_no_mysql: sem TEST_DATABASE_URL, pulado");
            return;
        };
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
        let subject = "https://gestao.teste";
        let app = crate::routes::router(
            AppState {
                db: db.clone(),
                failed_claims: std::sync::Arc::default(),
                relay: std::sync::Arc::default(),
                shell: std::sync::Arc::new(b"site".to_vec()),
                public_url: subject.into(),
                ai: std::sync::Arc::new(crate::ai::Config::new(None, String::new())),
            },
            &web,
        );
        let (pc, pc_token) = crate::auth::create_device(&db, "PC dos avisos")
            .await
            .unwrap();
        sqlx::query("UPDATE devices SET host = 1 WHERE id = ?")
            .bind(&pc.id)
            .execute(&db)
            .await
            .unwrap();
        let (phone_device, phone) = crate::auth::create_device(&db, "iPhone dos avisos")
            .await
            .unwrap();
        let (push_base, seen) = fake_push().await;
        let run = crate::auth::new_id();

        // A chave pública do servidor é a mesma a cada pedido.
        let (status, first) = call(&app, "GET", "/api/v1/push/status", &phone, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(first["subscribed"], 0);
        let key = first["key"].as_str().unwrap().to_string();
        assert_eq!(webpush::unb64(&key).unwrap().len(), 65);
        let (_, again) = call(&app, "GET", "/api/v1/push/status", &pc_token, Value::Null).await;
        assert_eq!(again["key"], key.as_str());

        // Endereço que não é de serviço de push e chave torta são recusados.
        let browser = p256::SecretKey::random(&mut rand::rngs::OsRng);
        let p256dh = webpush::b64(browser.public_key().to_encoded_point(false).as_bytes());
        let auth = [7u8; 16];
        let keys = json!({ "p256dh": p256dh, "auth": webpush::b64(&auth) });
        for bad in [
            json!({ "endpoint": "https://exemplo.com/x", "keys": keys }),
            json!({ "endpoint": format!("{push_base}/ok/x"), "keys": { "p256dh": "AAAA", "auth": webpush::b64(&auth) } }),
            json!({ "endpoint": format!("{push_base}/ok/x"), "keys": { "p256dh": p256dh, "auth": "AAAA" } }),
        ] {
            let (status, _) = call(&app, "POST", "/api/v1/push/subscribe", &phone, bad).await;
            assert!(status.is_client_error(), "{status}");
        }

        // O iPhone liga os avisos (duas inscrições: uma boa, uma que já venceu).
        let good = format!("{push_base}/ok/{run}");
        let gone = format!("{push_base}/gone/{run}");
        for endpoint in [&good, &good, &gone] {
            let body = json!({ "endpoint": endpoint, "keys": keys });
            let (status, _) = call(&app, "POST", "/api/v1/push/subscribe", &phone, body).await;
            assert_eq!(status, StatusCode::OK);
        }
        let (_, now) = call(&app, "GET", "/api/v1/push/status", &phone, Value::Null).await;
        assert_eq!(
            now["subscribed"], 2,
            "a mesma inscrição duas vezes conta uma"
        );

        // O teste chega cifrado e assinado; a vencida some.
        let (status, sent) = call(&app, "POST", "/api/v1/push/test", &phone, json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (sent["delivered"].clone(), sent["gone"].clone()),
            (json!(1), json!(1))
        );
        let (_, now) = call(&app, "GET", "/api/v1/push/status", &phone, Value::Null).await;
        assert_eq!(now["subscribed"], 1);
        {
            let log = seen.lock().unwrap();
            let (_, headers, body) = log.iter().find(|(id, _, _)| *id == run).unwrap();
            assert_eq!(headers["content-encoding"], "aes128gcm");
            assert_eq!(headers["ttl"], "300");
            let authorization = headers["authorization"].to_str().unwrap();
            assert!(
                authorization.starts_with("vapid t=")
                    && authorization.ends_with(&format!("k={key}"))
            );
            let notice = decrypt(&browser, &auth, body);
            assert_eq!(notice["title"], "Tzolkin Gestão");
            assert_eq!(notice["url"], "/");
        }
        // O PC não ligou avisos: o teste dele diz isso.
        let (status, _) = call(&app, "POST", "/api/v1/push/test", &pc_token, json!({})).await;
        assert!(status.is_client_error());

        // Aviso avulso: só o PC manda, e o toque nunca leva para fora do app.
        let custom = json!({ "title": "A IA terminou", "body": "Relatório pronto", "url": "https://mal.exemplo" });
        let (status, _) = call(&app, "POST", "/api/v1/push/send", &phone, custom.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, sent) = call(&app, "POST", "/api/v1/push/send", &pc_token, custom).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(sent["delivered"], 1);
        let last = seen.lock().unwrap().last().cloned().unwrap();
        let notice = decrypt(&browser, &auth, &last.2);
        assert_eq!(
            (notice["title"].clone(), notice["url"].clone()),
            (json!("A IA terminou"), json!("/"))
        );

        // O relógio: uma reunião daqui a 10 minutos e uma tarefa para o dia.
        let day = NaiveDate::from_ymd_opt(2031, 3, 4).unwrap();
        let meeting = crate::auth::new_id();
        let task = crate::auth::new_id();
        let stamp = "2031-03-01T10:00:00+00:00";
        let record = |title: &str, extra: Value| {
            let mut payload = json!({ "title": title, "created_at": stamp, "updated_at": stamp });
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            payload.as_object().unwrap().clone()
        };
        let changes = vec![
            crate::sync::IncomingChange {
                entity: "reunioes".into(),
                entity_id: meeting.clone(),
                op: "create".into(),
                payload: record(
                    &format!("Kickoff {run}"),
                    json!({ "day": "2031-03-04", "time": "14:00", "status": "agendada" }),
                ),
            },
            crate::sync::IncomingChange {
                entity: "tarefas".into(),
                entity_id: task.clone(),
                op: "create".into(),
                payload: record(
                    "Fechar proposta",
                    json!({ "due_on": "2031-03-04", "status": "a_fazer" }),
                ),
            },
        ];
        let pushed = crate::sync::push(&db, &phone_device.id, changes)
            .await
            .unwrap();
        assert_eq!(pushed.applied, 2, "{:?}", pushed.errors);
        sqlx::query("DELETE FROM push_sent WHERE what = ?")
            .bind(format!("resumo:{day}"))
            .execute(&db)
            .await
            .unwrap();
        let at = |h, m| {
            day.and_hms_opt(h, m, 0)
                .unwrap()
                .and_local_timezone(brasilia())
                .unwrap()
        };

        // 13:00: fora da hora do resumo e longe da reunião. Nada sai.
        assert_eq!(tick(&db, subject, at(13, 0)).await.unwrap(), 0);
        // 13:50: o lembrete sai, uma vez só.
        assert_eq!(tick(&db, subject, at(13, 50)).await.unwrap(), 1);
        assert_eq!(tick(&db, subject, at(13, 51)).await.unwrap(), 0);
        let last = seen.lock().unwrap().last().cloned().unwrap();
        let notice = decrypt(&browser, &auth, &last.2);
        assert_eq!(notice["title"], "Reunião em 10 min");
        assert_eq!(notice["body"], format!("14:00 · Kickoff {run}"));
        assert_eq!(last.1["urgency"], "high");
        // 08:30: o resumo sai, uma vez só.
        assert_eq!(tick(&db, subject, at(8, 30)).await.unwrap(), 1);
        assert_eq!(tick(&db, subject, at(8, 31)).await.unwrap(), 0);
        let last = seen.lock().unwrap().last().cloned().unwrap();
        let notice = decrypt(&browser, &auth, &last.2);
        assert_eq!(notice["title"], "Hoje, 04/03");
        let body = notice["body"].as_str().unwrap();
        assert!(
            body.contains("tarefa") && body.contains(&format!("14:00 · Kickoff {run}")),
            "{body}"
        );

        // Fim do dia: desligado não sai; ligado para as 19h, sai às 19h, uma vez só.
        sqlx::query("DELETE FROM push_sent WHERE what = ?")
            .bind(format!("fim:{day}"))
            .execute(&db)
            .await
            .unwrap();
        let (status, _) = call(
            &app,
            "POST",
            "/api/v1/push/settings",
            &phone,
            json!({ "meeting_lead": 7 }),
        )
        .await;
        assert!(status.is_client_error());
        let (status, saved) = call(
            &app,
            "POST",
            "/api/v1/push/settings",
            &phone,
            json!({ "evening": false }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (saved["evening"].clone(), saved["digest_hour"].clone()),
            (json!(false), json!(8))
        );
        assert_eq!(tick(&db, subject, at(18, 30)).await.unwrap(), 0);
        let (_, saved) = call(
            &app,
            "POST",
            "/api/v1/push/settings",
            &phone,
            json!({ "evening_hour": 19, "ai": false }),
        )
        .await;
        assert_eq!(saved["evening"], true);
        let (_, read) = call(&app, "GET", "/api/v1/push/settings", &phone, Value::Null).await;
        assert_eq!(read, saved);
        assert_eq!(tick(&db, subject, at(18, 30)).await.unwrap(), 0);
        assert_eq!(tick(&db, subject, at(19, 5)).await.unwrap(), 1);
        assert_eq!(tick(&db, subject, at(19, 6)).await.unwrap(), 0);
        let last = seen.lock().unwrap().last().cloned().unwrap();
        let notice = decrypt(&browser, &auth, &last.2);
        assert_eq!(notice["title"], "Fim do dia · amanhã é 05/03");
        assert!(
            notice["body"]
                .as_str()
                .unwrap()
                .starts_with("Ficou aberto: "),
            "{notice}"
        );
        // Aviso da IA desligado: o PC manda e nada sai.
        let before = seen.lock().unwrap().len();
        let ia = json!({ "kind": "ia", "title": "A IA terminou" });
        let (status, sent) = call(&app, "POST", "/api/v1/push/send", &pc_token, ia).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (sent["off"].clone(), seen.lock().unwrap().len()),
            (json!(true), before)
        );
        let (status, _) = call(&app, "POST", "/api/v1/push/settings", &phone, json!({})).await;
        assert_eq!(status, StatusCode::OK, "de volta aos padrões");

        // Desligar: a inscrição some e nada mais é enviado.
        let (status, _) = call(
            &app,
            "POST",
            "/api/v1/push/unsubscribe",
            &phone,
            json!({ "endpoint": good }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, now) = call(&app, "GET", "/api/v1/push/status", &phone, Value::Null).await;
        assert_eq!(now["subscribed"], 0);
        for id in [&meeting, &task] {
            sqlx::query("UPDATE meetings SET deleted_at = NOW(6) WHERE id = ?")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("UPDATE tasks SET deleted_at = NOW(6) WHERE id = ?")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
    }

    #[test]
    fn aviso_longo_e_cortado() {
        let notice = Notice {
            title: "t".repeat(500),
            body: "b".repeat(5000),
            url: "/".into(),
            tag: "x".into(),
            ttl: 60,
            urgent: false,
        };
        assert!(notice.payload().len() < webpush::PAYLOAD_MAX);
    }
}
