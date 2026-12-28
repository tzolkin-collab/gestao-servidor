//! Conversa com a API do Gemini (`generateContent`), com ferramentas.
//!
//! Um turno: manda o histórico, e enquanto o modelo pedir ferramentas, roda cada
//! uma e devolve o resultado, até ele responder em texto. As partes que o modelo
//! manda voltam ao histórico como vieram (inclusive as assinaturas de
//! pensamento), que é o que a API pede para a conversa continuar.

use std::time::Duration;

use serde_json::{json, Value};

use crate::error::ApiError;

/// Quantas idas ao modelo um turno pode ter, para um laço de ferramentas não
/// rodar sem fim.
pub const MAX_STEPS: usize = 8;

/// Quanto se espera uma ida ao modelo antes de passar para o de reserva. Medido em
/// 23/12/2026: o flash cheio responde em 4 a 12 s ou fica preso mais de 80 s; o lite,
/// em 1 a 3 s.
pub const PATIENCE: Duration = Duration::from_secs(14);

/// Quem responde quando o modelo escolhido está sobrecarregado, na ordem.
pub const SPARES: [&str; 2] = ["gemini-flash-lite-latest", "gemini-3.5-flash-lite"];

pub struct Turn {
    /// O texto final da resposta.
    pub text: String,
    /// Tudo o que o turno acrescentou ao histórico: as respostas do modelo e as
    /// respostas das ferramentas, no formato `Content` da API.
    pub contents: Vec<Value>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    /// Quem respondeu: o modelo escolhido ou um de reserva.
    pub model: String,
}

pub struct Request<'a> {
    pub http: &'a reqwest::Client,
    /// Ex.: https://generativelanguage.googleapis.com/v1beta
    pub base: &'a str,
    pub key: &'a str,
    pub model: &'a str,
    /// Os modelos de reserva (`SPARES`); os testes de um modelo só deixam vazio.
    pub spares: &'a [&'a str],
    /// `PATIENCE`; os testes encurtam.
    pub patience: Duration,
    pub system: &'a str,
    pub tools: Value,
}

/// Roda um turno. `history` termina na pergunta da pessoa. `run_tool` recebe o
/// nome e os argumentos e devolve o resultado em JSON.
pub async fn turn<F, Fut>(
    request: &Request<'_>,
    history: &[Value],
    run_tool: F,
) -> Result<Turn, ApiError>
where
    // Argumentos por valor: com referências o futuro deixa de ser `Send`, e o axum exige.
    F: Fn(String, Value) -> Fut,
    Fut: std::future::Future<Output = Value> + Send,
{
    let mut contents: Vec<Value> = Vec::new();
    let (mut tokens_in, mut tokens_out) = (0, 0);
    // Quem falhou não é tentado de novo neste turno: cada ida presa custa segundos.
    let mut models = vec![request.model];
    for &spare in request.spares {
        if spare != request.model {
            models.push(spare);
        }
    }
    let mut current = 0;
    for _ in 0..MAX_STEPS {
        let all: Vec<&Value> = history.iter().chain(contents.iter()).collect();
        let body = json!({
            "systemInstruction": { "parts": [{ "text": request.system }] },
            "contents": all,
            "tools": [{ "functionDeclarations": request.tools }],
            // Pensar pouco: consulta de gestão não pede raciocínio longo, e cada
            // ida ao modelo pensando alto levava dezenas de segundos.
            "generationConfig": { "thinkingConfig": { "thinkingLevel": "low" } },
        });
        let started = std::time::Instant::now();
        let answer = loop {
            let model = models[current];
            match call_once(request, model, &body).await {
                Ok(answer) => break answer,
                Err(Failure::Busy(error)) => {
                    current += 1;
                    let Some(spare) = models.get(current) else {
                        return Err(error);
                    };
                    tracing::warn!(model, spare, "Gemini: vai o de reserva");
                }
                Err(Failure::Other(error)) => return Err(error),
            }
        };
        tracing::info!(ms = started.elapsed().as_millis() as u64, "ida ao Gemini");
        #[cfg(test)]
        eprintln!("ida ao Gemini: {:?}", started.elapsed());
        if let Some(usage) = answer.get("usageMetadata") {
            tokens_in += usage["promptTokenCount"].as_i64().unwrap_or(0);
            tokens_out += usage["candidatesTokenCount"].as_i64().unwrap_or(0)
                + usage["thoughtsTokenCount"].as_i64().unwrap_or(0);
        }
        let candidate = &answer["candidates"][0];
        let Some(content) = candidate.get("content").filter(|c| c["parts"].is_array()) else {
            return Err(ApiError::Unavailable(blocked(candidate, &answer)));
        };
        let mut content = content.clone();
        content["role"] = json!("model");
        let parts = content["parts"].as_array().cloned().unwrap_or_default();
        contents.push(content);

        let calls: Vec<&Value> = parts.iter().filter_map(|p| p.get("functionCall")).collect();
        if calls.is_empty() {
            let text = parts
                .iter()
                .filter(|p| p["thought"] != json!(true))
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("");
            return Ok(Turn {
                text: text.trim().to_string(),
                contents,
                tokens_in,
                tokens_out,
                model: models[current].to_string(),
            });
        }
        let mut replies = Vec::new();
        for call in calls {
            let name = call["name"].as_str().unwrap_or_default();
            let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
            let result = run_tool(name.to_string(), args).await;
            let mut reply = json!({ "name": name, "response": { "resultado": result } });
            if let Some(id) = call.get("id") {
                reply["id"] = id.clone();
            }
            replies.push(json!({ "functionResponse": reply }));
        }
        contents.push(json!({ "role": "user", "parts": replies }));
    }
    Err(ApiError::Unavailable(
        "O Gemini pediu ferramentas demais sem chegar a uma resposta. Tente perguntar de outro jeito."
            .into(),
    ))
}

enum Failure {
    /// Outro modelo pode responder: este demorou, está cheio, sem cota ou não existe mais.
    Busy(ApiError),
    Other(ApiError),
}

/// Uma ida ao modelo, com prazo.
async fn call_once(request: &Request<'_>, model: &str, body: &Value) -> Result<Value, Failure> {
    let url = format!(
        "{}/models/{}:generateContent",
        request.base.trim_end_matches('/'),
        model
    );
    let response = request
        .http
        .post(url)
        // A chave vai no cabeçalho, nunca no endereço (que acaba em log).
        .header("x-goog-api-key", request.key)
        .json(body)
        .timeout(request.patience)
        .send()
        .await
        .map_err(|error| {
            let timeout = error.is_timeout();
            tracing::warn!(error = %error.without_url(), "Gemini não respondeu");
            if timeout {
                Failure::Busy(ApiError::Timeout(
                    "O Gemini demorou demais para responder. Tente de novo em instantes.".into(),
                ))
            } else {
                Failure::Other(ApiError::Unavailable(
                    "Não deu para falar com o Gemini agora.".into(),
                ))
            }
        })?;
    let status = response.status().as_u16();
    // O prazo vale também para o corpo: se ele não chega inteiro, vai o de reserva.
    let answer: Value = match response.json().await {
        Ok(answer) => answer,
        Err(error) if error.is_timeout() => {
            return Err(Failure::Busy(ApiError::Timeout(
                "O Gemini demorou demais para responder. Tente de novo em instantes.".into(),
            )))
        }
        Err(_) => Value::Null,
    };
    if status == 200 {
        return Ok(answer);
    }
    tracing::warn!(
        status,
        error = %answer["error"]["status"],
        message = %answer["error"]["message"],
        "Gemini recusou"
    );
    let error = refusal(status, &answer);
    Err(if matches!(status, 404 | 429 | 500 | 503) {
        Failure::Busy(error)
    } else {
        Failure::Other(error)
    })
}

/// O erro do Google em palavras de quem usa.
pub fn refusal(status: u16, answer: &Value) -> ApiError {
    let error = &answer["error"];
    let reasons = error["details"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|d| d["reason"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let message = error["message"].as_str().unwrap_or_default();
    if reasons.contains("API_KEY_INVALID") || message.contains("API key not valid") {
        return ApiError::Unavailable(
            "O Google recusou a chave do Gemini. Teste a chave em Integrações → Inteligência artificial, no PC.".into(),
        );
    }
    match status {
        429 => ApiError::TooMany("A cota do Gemini acabou por agora. Tente mais tarde.".into()),
        403 => ApiError::Unavailable(
            "A chave existe, mas a API do Gemini não está liberada no projeto dela.".into(),
        ),
        404 => ApiError::Unavailable(
            "O modelo escolhido não existe mais para esta chave. Teste a chave no PC.".into(),
        ),
        500 | 503 => ApiError::Unavailable(
            "O Gemini está sobrecarregado agora. Tente de novo em instantes.".into(),
        ),
        400 => ApiError::Unavailable(
            "O Gemini recusou o pedido. Avise quem cuida do app: pode ser o modelo escolhido."
                .into(),
        ),
        _ => ApiError::Unavailable(format!(
            "O Gemini respondeu {status}. Tente de novo em instantes."
        )),
    }
}

fn blocked(candidate: &Value, answer: &Value) -> String {
    let reason = candidate["finishReason"]
        .as_str()
        .or_else(|| answer["promptFeedback"]["blockReason"].as_str())
        .unwrap_or("sem motivo");
    format!("O Gemini não respondeu ({reason}). Tente perguntar de outro jeito.")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use axum::routing::post;
    use axum::{Json, Router};

    use super::*;

    /// Um Google de mentira: devolve as respostas da lista, uma por pedido, e
    /// guarda os pedidos e a chave que chegou.
    pub(crate) async fn fake_google(
        answers: Vec<(u16, Value)>,
    ) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::new(Mutex::new(answers));
        let log = seen.clone();
        let app = Router::new().route(
            "/v1beta/models/{model}",
            post(
                move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                    let queue = queue.clone();
                    let log = log.clone();
                    async move {
                        let key = headers["x-goog-api-key"].to_str().unwrap().to_string();
                        log.lock().unwrap().push((key, body));
                        let (status, answer) = queue.lock().unwrap().remove(0);
                        (
                            axum::http::StatusCode::from_u16(status).unwrap(),
                            Json(answer),
                        )
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}/v1beta"), seen)
    }

    pub(crate) fn model(parts: Value) -> Value {
        json!({
            "candidates": [{ "content": { "role": "model", "parts": parts } }],
            "usageMetadata": { "promptTokenCount": 100, "candidatesTokenCount": 10 }
        })
    }

    #[tokio::test]
    async fn chama_a_ferramenta_e_responde() {
        let (base, seen) = fake_google(vec![
            (200, model(json!([{ "functionCall": { "name": "listar", "args": { "colecao": "tarefas" } }, "thoughtSignature": "abc" }]))),
            (200, model(json!([{ "text": "pensando", "thought": true }, { "text": "Você tem 1 tarefa." }]))),
        ])
        .await;
        let http = reqwest::Client::new();
        let request = Request {
            http: &http,
            base: &base,
            key: "AIza-teste",
            model: "gemini-teste-flash",
            spares: &[],
            patience: PATIENCE,
            system: "seja breve",
            tools: json!([]),
        };
        let history = vec![json!({ "role": "user", "parts": [{ "text": "o que tenho?" }] })];
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let turn = turn(&request, &history, move |name: String, args: Value| {
            log.lock().unwrap().push((name, args));
            async { json!({ "total": 1 }) }
        })
        .await
        .unwrap();

        assert_eq!(turn.text, "Você tem 1 tarefa.");
        assert_eq!((turn.tokens_in, turn.tokens_out), (200, 20));
        assert_eq!(asked.lock().unwrap()[0].0, "listar");
        // Histórico: chamada (com a assinatura), resposta da ferramenta, texto final.
        assert_eq!(turn.contents.len(), 3);
        assert_eq!(turn.contents[0]["parts"][0]["thoughtSignature"], "abc");
        assert_eq!(turn.contents[1]["role"], "user");
        assert_eq!(
            turn.contents[1]["parts"][0]["functionResponse"]["response"]["resultado"]["total"],
            1
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].0, "AIza-teste");
        // O segundo pedido leva a pergunta, a chamada e a resposta da ferramenta.
        assert_eq!(seen[1].1["contents"].as_array().unwrap().len(), 3);
        assert_eq!(
            seen[1].1["systemInstruction"]["parts"][0]["text"],
            "seja breve"
        );
    }

    #[tokio::test]
    async fn chave_recusada_vira_mensagem_clara() {
        let refused = json!({ "error": { "status": "INVALID_ARGUMENT", "message": "API key not valid.",
            "details": [{ "reason": "API_KEY_INVALID" }] } });
        let (base, _) = fake_google(vec![(400, refused)]).await;
        let http = reqwest::Client::new();
        let request = Request {
            http: &http,
            base: &base,
            key: "x",
            model: "m",
            spares: &[],
            patience: PATIENCE,
            system: "",
            tools: json!([]),
        };
        let error = turn(&request, &[], |_: String, _: Value| async { json!({}) })
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("recusou a chave"));
    }

    #[tokio::test]
    async fn laco_sem_fim_para() {
        let calling = model(json!([{ "functionCall": { "name": "listar", "args": {} } }]));
        let (base, _) = fake_google(vec![(200, calling); MAX_STEPS]).await;
        let http = reqwest::Client::new();
        let request = Request {
            http: &http,
            base: &base,
            key: "x",
            model: "m",
            spares: &[],
            patience: PATIENCE,
            system: "",
            tools: json!([]),
        };
        let error = turn(&request, &[], |_: String, _: Value| async { json!({}) })
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("ferramentas demais"));
    }

    #[tokio::test]
    async fn modelo_cheio_passa_para_o_de_reserva_e_fica_nele() {
        let full = json!({ "error": { "status": "UNAVAILABLE", "message": "high demand" } });
        let (base, seen) = fake_google(vec![
            (503, full),
            (
                200,
                model(json!([{ "functionCall": { "name": "listar", "args": {} } }])),
            ),
            (200, model(json!([{ "text": "Sete." }]))),
        ])
        .await;
        let http = reqwest::Client::new();
        let request = Request {
            http: &http,
            base: &base,
            key: "x",
            model: "cheio",
            spares: &["reserva"],
            patience: PATIENCE,
            system: "",
            tools: json!([]),
        };
        let turn = turn(&request, &[], |_: String, _: Value| async { json!({}) })
            .await
            .unwrap();
        assert_eq!(
            (turn.text.as_str(), turn.model.as_str()),
            ("Sete.", "reserva")
        );
        // A segunda ida do turno não volta ao modelo que falhou: foram três pedidos.
        assert_eq!(seen.lock().unwrap().len(), 3);
    }

    /// O primeiro modelo não responde nunca; o de reserva responde na hora.
    #[tokio::test]
    async fn modelo_preso_passa_para_o_de_reserva() {
        let app = Router::new().route(
            "/v1beta/models/{model}",
            post(
                |axum::extract::Path(name): axum::extract::Path<String>| async move {
                    if name.starts_with("preso") {
                        tokio::time::sleep(Duration::from_secs(20)).await;
                    }
                    Json(model(json!([{ "text": "Pronto." }])))
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        let mut request = Request {
            http: &http,
            base: &base,
            key: "x",
            model: "preso",
            spares: &["reserva"],
            patience: Duration::from_millis(300),
            system: "",
            tools: json!([]),
        };
        let run = |_: String, _: Value| async { json!({}) };
        let answer = turn(&request, &[], run).await.unwrap();
        assert_eq!(
            (answer.text.as_str(), answer.model.as_str()),
            ("Pronto.", "reserva")
        );
        request.spares = &["preso-tambem"];
        let error = turn(&request, &[], run).await.err().unwrap();
        assert!(error.to_string().contains("demorou demais"));
    }

    #[test]
    fn cota_e_modelo_sumido() {
        assert!(matches!(refusal(429, &Value::Null), ApiError::TooMany(_)));
        assert!(refusal(404, &Value::Null).to_string().contains("modelo"));
    }

    /// Contra o Google de verdade, com as ferramentas de verdade e dados inventados.
    /// Só roda pedido: `GEMINI_TEST_KEY=... GEMINI_TEST_MODEL=... cargo test -- --ignored google`.
    #[tokio::test]
    #[ignore]
    async fn google_de_verdade() {
        let key = std::env::var("GEMINI_TEST_KEY").expect("GEMINI_TEST_KEY");
        let model = std::env::var("GEMINI_TEST_MODEL").expect("GEMINI_TEST_MODEL");
        let http = reqwest::Client::new();
        let system = crate::ai::system_prompt();
        let request = Request {
            http: &http,
            base: crate::ai::DEFAULT_BASE,
            key: &key,
            model: &model,
            spares: &SPARES,
            patience: PATIENCE,
            system: &system,
            tools: crate::ai_tools::declarations(),
        };
        let fake = |name: String, args: Value| async move {
            eprintln!("ferramenta pedida: {name} {args}");
            json!({ "colecao": "tarefas", "total": 2, "registros": [
                { "id": "t1", "title": "Revisar proposta de teste", "status": "a_fazer", "due_on": "2026-12-15" },
                { "id": "t2", "title": "Ligar para fornecedor fictício", "status": "a_fazer" }
            ]})
        };
        let mut history = vec![
            json!({ "role": "user", "parts": [{ "text": "Quantas tarefas a fazer eu tenho?" }] }),
        ];
        let clock = std::time::Instant::now();
        let first = turn(&request, &history, fake).await.unwrap();
        eprintln!("1º turno em {:?}", clock.elapsed());
        eprintln!(
            "1ª resposta: {} | passos {} | tokens {}+{}",
            first.text,
            first.contents.len(),
            first.tokens_in,
            first.tokens_out
        );
        assert!(first.contents.len() >= 3, "o modelo não usou a ferramenta");
        assert!(!first.text.is_empty());

        // A segunda pergunta leva o histórico com as assinaturas de pensamento.
        history.extend(first.contents);
        history.push(json!({ "role": "user", "parts": [{ "text": "Qual delas tem prazo?" }] }));
        let clock = std::time::Instant::now();
        let second = turn(&request, &history, fake).await.unwrap();
        eprintln!("2º turno em {:?}", clock.elapsed());
        eprintln!(
            "2ª resposta: {} | passos {} | tokens {}+{}",
            second.text,
            second.contents.len(),
            second.tokens_in,
            second.tokens_out
        );
        assert!(!second.text.is_empty());
    }
}
