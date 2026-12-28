//! Túnel entre os aparelhos e o app do PC. O PC não aceita conexões de fora:
//! ele pergunta à nuvem se há pedidos (`next`), atende cada um no próprio app e
//! devolve a resposta em partes (`part`). Aqui o pedido de um aparelho fica na
//! fila até o PC buscar, e as partes da resposta passam direto para quem pediu.
//! Tudo só na memória: nada do que passa pelo túnel é gravado.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, Notify};

/// Quanto o PC fica esperando um pedido chegar antes de perguntar de novo.
const POLL: Duration = Duration::from_secs(25);
/// Sem perguntar por este tempo, o PC conta como desligado.
const ALIVE: Duration = Duration::from_secs(45);
/// Quanto um aparelho espera o PC começar a responder.
const FIRST_PART: Duration = Duration::from_secs(60);
/// O mesmo, para quem abre uma página: o PC pode ter acabado de desligar (ainda conta
/// como ligado por `ALIVE`), e a página da nuvem é melhor que um minuto de tela branca.
const FIRST_PAGE: Duration = Duration::from_secs(12);
const QUEUE_LIMIT: usize = 256;
const PARTS_AHEAD: usize = 16;

/// Um pedido HTTP de um aparelho, como o PC recebe.
#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub id: String,
    pub method: String,
    /// Caminho com a consulta: `/c/tarefas?view=quadro`.
    pub path: String,
    pub headers: Vec<(String, String)>,
    /// Corpo em base64.
    pub body: String,
    pub from: String,
    /// Só em pedido de conector. É o que faz o PC pôr a marca que libera o MCP
    /// (`services/connector.py` no app); pedido de aparelho comum nunca tem.
    #[serde(rename = "conector", skip_serializing_if = "Option::is_none")]
    pub connector: Option<ConnectorJob>,
}

/// Quem é o conector e o que ele pode, como o PC lê.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ConnectorJob {
    #[serde(rename = "cliente")]
    pub client: String,
    /// "leitura" ou "gravacao".
    #[serde(rename = "escopo")]
    pub scope: &'static str,
}

/// O pedido antes de entrar na fila (sem o número).
pub struct Ask {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub from: String,
    pub connector: Option<ConnectorJob>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Head {
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
}

#[derive(Debug)]
pub enum Part {
    Head(Head),
    Data(Bytes),
}

#[derive(Debug, PartialEq)]
pub enum RelayError {
    Offline,
    Busy,
    Timeout,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Job>,
    waiting: HashMap<String, mpsc::Sender<Part>>,
    host_seen: Option<Instant>,
    next_id: u64,
}

#[derive(Default)]
pub struct Relay {
    inner: Mutex<Inner>,
    wake: Notify,
}

impl Relay {
    pub fn online(&self) -> bool {
        let inner = self.inner.lock().expect("relé");
        inner.host_seen.is_some_and(|seen| seen.elapsed() < ALIVE)
    }

    /// Manda o pedido ao PC e espera o começo da resposta. O resto do corpo
    /// chega pelo canal devolvido, até o PC fechar.
    pub async fn ask(&self, ask: Ask) -> Result<(Head, mpsc::Receiver<Part>), RelayError> {
        self.ask_within(ask, FIRST_PART).await
    }

    /// `ask` para uma página inteira, com espera curta.
    pub async fn ask_page(&self, ask: Ask) -> Result<(Head, mpsc::Receiver<Part>), RelayError> {
        self.ask_within(ask, FIRST_PAGE).await
    }

    async fn ask_within(
        &self,
        ask: Ask,
        limit: Duration,
    ) -> Result<(Head, mpsc::Receiver<Part>), RelayError> {
        if !self.online() {
            return Err(RelayError::Offline);
        }
        let (send, mut receive) = mpsc::channel(PARTS_AHEAD);
        let id = {
            let mut inner = self.inner.lock().expect("relé");
            // Quem pediu e foi embora: o canal fechou, a entrada sai.
            inner.waiting.retain(|_, sender| !sender.is_closed());
            if inner.queue.len() >= QUEUE_LIMIT {
                return Err(RelayError::Busy);
            }
            inner.next_id += 1;
            let id = format!("r{}", inner.next_id);
            inner.waiting.insert(id.clone(), send);
            inner.queue.push_back(Job {
                id: id.clone(),
                method: ask.method,
                path: ask.path,
                headers: ask.headers,
                body: ask.body,
                from: ask.from,
                connector: ask.connector,
            });
            id
        };
        self.wake.notify_one();
        match tokio::time::timeout(limit, receive.recv()).await {
            Ok(Some(Part::Head(head))) => Ok((head, receive)),
            _ => {
                self.forget(&id);
                Err(RelayError::Timeout)
            }
        }
    }

    fn forget(&self, id: &str) {
        let mut inner = self.inner.lock().expect("relé");
        inner.waiting.remove(id);
        inner.queue.retain(|job| job.id != id);
    }

    /// O PC busca os pedidos: devolve na hora os que houver, ou espera um chegar.
    pub async fn next(&self) -> Vec<Job> {
        self.next_within(POLL).await
    }

    pub(crate) async fn next_within(&self, limit: Duration) -> Vec<Job> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            {
                let mut inner = self.inner.lock().expect("relé");
                inner.host_seen = Some(Instant::now());
                if !inner.queue.is_empty() {
                    return inner.queue.drain(..).collect();
                }
            }
            if tokio::time::timeout_at(deadline, self.wake.notified())
                .await
                .is_err()
            {
                self.inner.lock().expect("relé").host_seen = Some(Instant::now());
                return Vec::new();
            }
        }
    }

    /// Uma parte da resposta do PC. A primeira traz o cabeçalho; `done` fecha.
    /// `false`: ninguém mais espera esse pedido (o aparelho desistiu), e o PC
    /// pode parar de mandar.
    pub async fn part(&self, id: &str, head: Option<Head>, data: Bytes, done: bool) -> bool {
        let sender = {
            let mut inner = self.inner.lock().expect("relé");
            if done {
                inner.waiting.remove(id)
            } else {
                inner.waiting.get(id).cloned()
            }
        };
        let Some(sender) = sender else { return false };
        let mut delivered = true;
        if let Some(head) = head {
            delivered = sender.send(Part::Head(head)).await.is_ok();
        }
        if delivered && !data.is_empty() {
            delivered = sender.send(Part::Data(data)).await.is_ok();
        }
        if !delivered {
            self.forget(id);
        }
        delivered
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn ask(path: &str) -> Ask {
        Ask {
            method: "GET".into(),
            path: path.into(),
            headers: vec![("accept".into(), "text/html".into())],
            body: String::new(),
            from: "iPhone".into(),
            connector: None,
        }
    }

    fn ok() -> Option<Head> {
        Some(Head {
            status: 200,
            headers: vec![("content-type".into(), "text/plain".into())],
        })
    }

    #[tokio::test]
    async fn sem_pc_avisa_que_esta_desligado() {
        let relay = Relay::default();
        assert_eq!(
            relay.ask(ask("/")).await.map(|_| ()),
            Err(RelayError::Offline)
        );
    }

    #[tokio::test]
    async fn resposta_volta_em_partes_na_ordem() {
        let relay = Arc::new(Relay::default());
        assert!(relay.next_within(Duration::from_millis(5)).await.is_empty());
        assert!(relay.online());

        let host = relay.clone();
        let pc = tokio::spawn(async move {
            let jobs = host.next_within(Duration::from_secs(5)).await;
            assert_eq!(jobs.len(), 1);
            assert_eq!(
                (jobs[0].path.as_str(), jobs[0].from.as_str()),
                ("/c/tarefas", "iPhone")
            );
            let id = jobs[0].id.clone();
            assert!(host.part(&id, ok(), Bytes::from("um "), false).await);
            assert!(host.part(&id, None, Bytes::from("dois"), true).await);
            assert!(!host.part(&id, None, Bytes::from("tarde"), true).await);
        });
        let (head, mut parts) = relay.ask(ask("/c/tarefas")).await.unwrap();
        assert_eq!(head.status, 200);
        let mut text = Vec::new();
        while let Some(Part::Data(data)) = parts.recv().await {
            text.extend_from_slice(&data);
        }
        assert_eq!(text, b"um dois");
        pc.await.unwrap();
    }

    #[tokio::test]
    async fn pedido_sem_resposta_vence_e_sai_da_fila() {
        let relay = Relay::default();
        relay.next_within(Duration::from_millis(1)).await;
        let asked = relay.ask_within(ask("/"), Duration::from_millis(20)).await;
        assert_eq!(asked.map(|_| ()), Err(RelayError::Timeout));
        assert!(relay.next_within(Duration::from_millis(1)).await.is_empty());
        assert!(!relay.part("r1", ok(), Bytes::new(), true).await);
    }

    #[tokio::test]
    async fn aparelho_que_desiste_faz_o_pc_parar() {
        let relay = Arc::new(Relay::default());
        relay.next_within(Duration::from_millis(1)).await;
        let host = relay.clone();
        let pc = tokio::spawn(async move {
            let id = host.next_within(Duration::from_secs(5)).await[0].id.clone();
            assert!(host.part(&id, ok(), Bytes::new(), false).await);
            id
        });
        let (_, parts) = relay.ask(ask("/api/ai/chats/1/messages")).await.unwrap();
        let id = pc.await.unwrap();
        drop(parts);
        assert!(!relay.part(&id, None, Bytes::from("mais"), false).await);
    }
}
