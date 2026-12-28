//! Entrega o app do PC ao aparelho pareado. Todo endereço que não é da própria
//! nuvem (`/api/v1`, `/_m`) vira um pedido no túnel (`relay`): o PC atende no app
//! dele e a resposta volta por aqui. Quem não está pareado, ou chega com o PC
//! desligado, recebe a página da nuvem (entrada e modo reduzido).

use std::convert::Infallible;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt;

use crate::auth::{self, Device};
use crate::error::ApiError;
use crate::relay::{Ask, ConnectorJob, Part, RelayError};
use crate::AppState;

/// Maior corpo de pedido que passa pelo túnel (anexos do chat, imagens coladas).
pub const BODY_LIMIT: usize = 32 * 1024 * 1024;

/// Vai no pedido quando o aparelho aceita gzip: o PC então comprime a resposta antes
/// de subir (remote_control.py), e ela passa por aqui do jeito que chegou. Um PC que
/// não conhece a marca responde sem comprimir, como antes.
const GZIP_ASK: &str = "x-tunel-gzip";

fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|item| {
            let mut words = item.split(';').map(str::trim);
            let named = words
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("gzip"));
            let refused = words
                .filter_map(|word| word.strip_prefix("q="))
                .any(|q| q.parse::<f32>().is_ok_and(|q| q == 0.0));
            named && !refused
        })
}

/// Cabeçalhos do aparelho que não seguem para o PC: os da conexão, os que os
/// intermediários (Cloudflare, Traefik) acrescentam e os que identificam a
/// origem, que o app do PC compara com o endereço local dele.
fn request_header_stays(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "authorization"
            | "cookie"
            | "content-length"
            | "connection"
            | "accept-encoding"
            | "origin"
            | "referer"
            | "te"
            | "upgrade"
            | "transfer-encoding"
            | "keep-alive"
            | "cdn-loop"
            | "true-client-ip"
            | "x-tzolkin-remote"
            | GZIP_ASK
    ) || [
        "cf-",
        "x-forwarded-",
        "x-real-",
        "sec-",
        "proxy-",
        // A marca do conector é posta só pelo PC; vinda de fora, é falsa.
        "x-gestao-conector",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// O único endereço do PC que um conector alcança (a rota do MCP no app).
pub const CONNECTOR_PATH: &str = "/api/mcp";

/// Conector: só `POST /api/mcp`, sem consulta. O PC confere de novo.
fn connector_may(method: &Method, path: &str) -> bool {
    *method == Method::POST && path == CONNECTOR_PATH
}

fn response_header_stays(name: &str) -> bool {
    matches!(
        name,
        "content-length"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "content-encoding"
            | "server"
            | "date"
            | "upgrade"
    )
}

/// Os cookies do aparelho, sem o da sessão da nuvem.
fn cookies_for_pc(headers: &HeaderMap) -> Option<String> {
    let kept: Vec<&str> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .map(str::trim)
        .filter(|pair| {
            !pair.is_empty() && pair.split_once('=').map(|(key, _)| key) != Some(auth::COOKIE)
        })
        .collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

fn wants_page(headers: &HeaderMap) -> bool {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    value("sec-fetch-mode") == Some("navigate")
        || (value("sec-fetch-mode").is_none()
            && value("accept").is_some_and(|accept| accept.contains("text/html")))
}

/// Pedido que muda algo e veio de outro site. O cookie já não acompanha esses
/// pedidos (SameSite); esta é a segunda trava.
pub(crate) fn cross_site(headers: &HeaderMap) -> bool {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if matches!(value("sec-fetch-site"), Some("cross-site" | "same-site")) {
        return true;
    }
    match (value("origin"), value("host")) {
        (Some(origin), Some(host)) => origin.split_once("://").map(|(_, rest)| rest) != Some(host),
        _ => false,
    }
}

fn shell(state: &AppState) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, crate::routes::SITE_CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        state.shell.as_ref().clone(),
    )
        .into_response()
}

pub async fn proxy(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let page = parts.method == Method::GET && wants_page(&parts.headers);
    let device = match auth::identify(&parts.headers, &state.db).await {
        Ok(device) => device,
        Err(_) if page => return shell(&state),
        Err(error) => return error.into_response(),
    };
    forward(&state, device, parts, body).await
}

/// O pedido de quem já foi identificado, até o PC e de volta.
async fn forward(state: &AppState, device: Device, parts: Parts, body: Body) -> Response {
    let page = parts.method == Method::GET && wants_page(&parts.headers);
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |path| path.as_str())
        .to_string();
    let connector = device.connector.map(|scope| ConnectorJob {
        client: device.name.clone(),
        scope: scope.as_str(),
    });
    if connector.is_some() && !connector_may(&parts.method, &path) {
        return ApiError::Forbidden("O conector só usa a rota do MCP.".into()).into_response();
    }
    let offline = || {
        ApiError::Unavailable(
            "O computador não está conectado. Abra o Tzolkin Gestão no PC.".into(),
        )
    };
    if !state.relay.online() {
        return if page {
            shell(state)
        } else {
            offline().into_response()
        };
    }
    let safe = matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
    // A trava de origem protege o cookie, que o navegador manda sozinho. O conector
    // só entra pelo cabeçalho Authorization (auth::identify), que nenhum site põe
    // por conta própria, e vem dos servidores do Claude, não de um navegador.
    if !safe && connector.is_none() && cross_site(&parts.headers) {
        return ApiError::Forbidden("Pedido de outra origem.".into()).into_response();
    }
    let Ok(body) = to_bytes(body, BODY_LIMIT).await else {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "Arquivo grande demais para mandar pelo celular.",
        )
            .into_response();
    };

    let mut headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .filter(|(name, _)| !request_header_stays(name.as_str()))
        .filter_map(|(name, value)| {
            Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))
        })
        .collect();
    if let Some(cookies) = cookies_for_pc(&parts.headers) {
        headers.push(("cookie".into(), cookies));
    }
    let gzip = accepts_gzip(&parts.headers);
    if gzip {
        headers.push((GZIP_ASK.into(), "1".into()));
    }
    let versioned = path.starts_with("/static/v");
    let ask = Ask {
        method: parts.method.as_str().to_string(),
        path,
        headers,
        body: STANDARD.encode(&body),
        from: device.name,
        connector,
    };
    let asked = if page {
        state.relay.ask_page(ask).await
    } else {
        state.relay.ask(ask).await
    };
    let (head, parts_of_body) = match asked {
        Ok(answer) => answer,
        // Quem abre uma página nunca recebe o erro cru: o PC pode ter acabado de
        // desligar (ainda conta como ligado por 45 s) ou estar com a fila cheia, e a
        // página da nuvem tem o modo reduzido e o botão de tentar o app completo.
        Err(_) if page => return shell(state),
        Err(RelayError::Offline) => return offline().into_response(),
        Err(RelayError::Busy) => {
            return ApiError::TooMany("Muitos pedidos esperando o computador.".into())
                .into_response()
        }
        Err(RelayError::Timeout) => {
            return ApiError::Timeout("O computador demorou a responder.".into()).into_response()
        }
    };

    let stream = ReceiverStream::new(parts_of_body).map_while(|part| match part {
        Part::Data(data) => Some(Ok::<_, Infallible>(data)),
        Part::Head(_) => None,
    });
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::from_u16(head.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let out = response.headers_mut();
    for (name, value) in head.headers {
        let name = name.to_ascii_lowercase();
        if name == "content-encoding" && gzip && value.eq_ignore_ascii_case("gzip") {
            out.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            out.append(header::VARY, HeaderValue::from_static("accept-encoding"));
            continue;
        }
        if response_header_stays(&name) {
            continue;
        }
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            out.append(name, value);
        }
    }
    if versioned && head.status == 200 {
        // /static/v123/...: o número muda quando o arquivo muda, então o celular
        // pode guardar a cópia e não pedir de novo ao PC.
        out.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        );
    }
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    out.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(
                HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        map
    }

    #[test]
    fn cookie_da_sessao_nao_vai_ao_pc() {
        let h = headers(&[
            ("cookie", "tzg=tzg_segredo; drive_visao=lista"),
            ("cookie", "x=1"),
        ]);
        assert_eq!(
            cookies_for_pc(&h).as_deref(),
            Some("drive_visao=lista; x=1")
        );
        assert_eq!(cookies_for_pc(&headers(&[("cookie", "tzg=abc")])), None);
    }

    #[test]
    fn cabecalhos_que_ficam_na_nuvem() {
        for name in [
            "authorization",
            "origin",
            "cf-connecting-ip",
            "x-forwarded-for",
            "sec-fetch-site",
        ] {
            assert!(request_header_stays(name), "{name}");
        }
        for name in ["accept", "content-type", "if-none-match", "range"] {
            assert!(!request_header_stays(name), "{name}");
        }
    }

    #[test]
    fn pagina_ou_pedido_do_app() {
        assert!(wants_page(&headers(&[("sec-fetch-mode", "navigate")])));
        assert!(wants_page(&headers(&[("accept", "text/html,*/*")])));
        assert!(!wants_page(&headers(&[
            ("sec-fetch-mode", "cors"),
            ("accept", "text/html")
        ])));
        assert!(!wants_page(&headers(&[("accept", "application/json")])));
    }

    #[test]
    fn marca_do_conector_vinda_de_fora_fica_na_nuvem() {
        for name in [
            "x-gestao-conector",
            "x-gestao-conector-cliente",
            "x-gestao-conector-escopo",
        ] {
            assert!(request_header_stays(name), "{name}");
        }
    }

    #[test]
    fn conector_so_no_post_do_mcp() {
        assert!(connector_may(&Method::POST, "/api/mcp"));
        assert!(!connector_may(&Method::GET, "/api/mcp"));
        assert!(!connector_may(&Method::POST, "/api/mcp?x=1"));
        assert!(!connector_may(&Method::POST, "/api/mcp/"));
        assert!(!connector_may(&Method::POST, "/api/c/tarefas"));
    }

    // -- o caminho inteiro, com um "PC" de mentira na outra ponta do túnel --------

    use std::sync::Arc;
    use std::time::Duration;

    use axum::body::Bytes;

    use crate::relay::{Head, Job};

    fn state() -> AppState {
        AppState {
            // Nunca conecta: `forward` recebe o aparelho já identificado.
            db: sqlx::mysql::MySqlPoolOptions::new()
                .connect_lazy("mysql://teste@127.0.0.1:9/teste")
                .unwrap(),
            failed_claims: Arc::default(),
            relay: Arc::default(),
            shell: Arc::new(b"site".to_vec()),
            public_url: "https://gestao.teste".into(),
            ai: Arc::new(crate::ai::Config::new(None, String::new())),
        }
    }

    fn device(connector: Option<auth::Scope>) -> Device {
        Device {
            id: "d1".into(),
            name: "Claude".into(),
            host: false,
            connector,
        }
    }

    /// Manda o pedido pelo proxy. Devolve a resposta e o que o PC recebeu (`None`:
    /// nada chegou ao PC).
    async fn through_pc(
        device: Device,
        method: &str,
        uri: &str,
        extra: &[(&str, &str)],
    ) -> (StatusCode, Option<Job>) {
        let state = state();
        state.relay.next_within(Duration::from_millis(1)).await; // PC ligado
        let host = state.relay.clone();
        let pc = tokio::spawn(async move {
            let job = host
                .next_within(Duration::from_millis(300))
                .await
                .into_iter()
                .next()?;
            let ok = Head {
                status: 200,
                headers: vec![],
            };
            host.part(&job.id, Some(ok), Bytes::from("{}"), true).await;
            Some(job)
        });
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let (parts, body) = request
            .body(Body::from(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            ))
            .unwrap()
            .into_parts();
        let response = forward(&state, device, parts, body).await;
        (response.status(), pc.await.unwrap())
    }

    fn marked(job: &Job) -> bool {
        job.headers
            .iter()
            .any(|(name, _)| name.to_ascii_lowercase().starts_with("x-gestao-conector"))
    }

    #[tokio::test]
    async fn conector_chega_ao_mcp_e_o_pc_sabe_que_e_conector() {
        let forged = [
            ("x-gestao-conector", "chute"),
            ("x-gestao-conector-escopo", "gravacao"),
            ("origin", "https://claude.ai"),
        ];
        let (status, job) =
            through_pc(device(Some(auth::Scope::Read)), "POST", "/api/mcp", &forged).await;
        assert_eq!(status, StatusCode::OK);
        let job = job.expect("o pedido chegou ao PC");
        assert_eq!(job.path, "/api/mcp");
        assert_eq!(
            job.connector,
            Some(ConnectorJob {
                client: "Claude".into(),
                scope: "leitura"
            })
        );
        assert!(!marked(&job), "{:?}", job.headers);
        // O formato que o PC lê (remote_control.py): o campo "conector".
        assert_eq!(
            serde_json::to_value(&job).unwrap()["conector"],
            serde_json::json!({ "cliente": "Claude", "escopo": "leitura" })
        );

        let (_, job) = through_pc(device(Some(auth::Scope::Write)), "POST", "/api/mcp", &[]).await;
        assert_eq!(job.unwrap().connector.unwrap().scope, "gravacao");
    }

    #[tokio::test]
    async fn conector_fora_da_rota_do_mcp_nem_chega_ao_pc() {
        for (method, uri) in [
            ("GET", "/api/mcp"),
            ("POST", "/api/mcp?x=1"),
            ("POST", "/api/c/tarefas"),
            ("POST", "/api/ai/chats/1/messages"),
            ("GET", "/"),
        ] {
            let (status, job) =
                through_pc(device(Some(auth::Scope::Write)), method, uri, &[]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert!(job.is_none(), "{method} {uri} chegou ao PC");
        }
    }

    #[tokio::test]
    async fn aparelho_comum_continua_igual() {
        let forged = [("x-gestao-conector", "chute")];
        let (status, job) = through_pc(device(None), "POST", "/api/mcp", &forged).await;
        assert_eq!(status, StatusCode::OK);
        let job = job.unwrap();
        assert_eq!(job.connector, None);
        assert!(!marked(&job));
        assert!(serde_json::to_value(&job)
            .unwrap()
            .get("conector")
            .is_none());

        let (status, job) = through_pc(device(None), "GET", "/c/tarefas?view=quadro", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(job.unwrap().path, "/c/tarefas?view=quadro");

        let other_site = [
            ("origin", "https://mal.example"),
            ("host", "gestao.example.com"),
        ];
        let (status, job) = through_pc(device(None), "POST", "/api/c/tarefas", &other_site).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(job.is_none());
    }

    #[tokio::test]
    async fn pagina_nunca_recebe_o_erro_do_tunel() {
        let state = state();
        state.relay.next_within(Duration::from_millis(1)).await; // PC ligado, mas parado
        let ask = || Ask {
            method: "GET".into(),
            path: "/".into(),
            headers: vec![],
            body: String::new(),
            from: "iPhone".into(),
            connector: None,
        };
        // Enche a fila: o próximo pedido encontra o túnel ocupado.
        let mut stuck = Vec::new();
        for _ in 0..256 {
            let relay = state.relay.clone();
            let ask = ask();
            stuck.push(tokio::spawn(
                async move { relay.ask(ask).await.map(|_| ()) },
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;

        let get = |accept: &str| {
            Request::builder()
                .uri("/c/tarefas")
                .header("accept", accept)
                .body(Body::empty())
                .unwrap()
                .into_parts()
        };
        let (parts, body) = get("text/html");
        let page = forward(&state, device(None), parts, body).await;
        assert_eq!(page.status(), StatusCode::OK);
        let bytes = to_bytes(page.into_body(), 1024).await.unwrap();
        assert_eq!(&bytes[..], b"site");

        let (parts, body) = get("application/json");
        let data = forward(&state, device(None), parts, body).await;
        assert_eq!(data.status(), StatusCode::TOO_MANY_REQUESTS);
        for task in stuck {
            task.abort();
        }
    }

    #[test]
    fn quem_aceita_gzip() {
        for value in ["gzip", "gzip, br", "br;q=1.0, GZIP;q=0.5"] {
            assert!(
                accepts_gzip(&headers(&[("accept-encoding", value)])),
                "{value}"
            );
        }
        for value in ["", "br", "gzip;q=0", "identity, gzip; q=0.0", "x-gzip2"] {
            assert!(
                !accepts_gzip(&headers(&[("accept-encoding", value)])),
                "{value}"
            );
        }
    }

    /// O PC responde com gzip. Devolve se ele foi avisado de que podia, os cabeçalhos e
    /// o corpo que o aparelho recebe.
    async fn zipped(extra: &[(&str, &str)]) -> (bool, HeaderMap, Vec<u8>) {
        let state = state();
        state.relay.next_within(Duration::from_millis(1)).await; // PC ligado
        let host = state.relay.clone();
        let pc = tokio::spawn(async move {
            let job = host.next_within(Duration::from_secs(5)).await.remove(0);
            let head = Head {
                status: 200,
                headers: vec![("content-encoding".into(), "gzip".into())],
            };
            host.part(
                &job.id,
                Some(head),
                Bytes::from_static(b"\x1f\x8bzip"),
                true,
            )
            .await;
            job.headers.iter().any(|(name, _)| name == GZIP_ASK)
        });
        let mut request = Request::builder().uri("/api/c/tarefas");
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let (parts, body) = request.body(Body::empty()).unwrap().into_parts();
        let response = forward(&state, device(None), parts, body).await;
        let asked = pc.await.unwrap();
        let (head, body) = response.into_parts();
        let body = to_bytes(body, 1024).await.unwrap().to_vec();
        (asked, head.headers, body)
    }

    #[tokio::test]
    async fn resposta_comprimida_passa_do_jeito_que_chegou() {
        let (asked, head, body) = zipped(&[("accept-encoding", "gzip, br")]).await;
        assert!(asked);
        assert_eq!(head[header::CONTENT_ENCODING], "gzip");
        assert_eq!(head[header::VARY], "accept-encoding");
        assert_eq!(body, b"\x1f\x8bzip");
    }

    #[tokio::test]
    async fn quem_nao_aceita_gzip_nao_pede_nem_com_a_marca_forjada() {
        let (asked, head, _) = zipped(&[(GZIP_ASK, "1")]).await;
        assert!(!asked);
        assert!(!head.contains_key(header::CONTENT_ENCODING));
    }

    #[test]
    fn outra_origem_e_barrada() {
        let own = [
            ("origin", "https://gestao.example.com"),
            ("host", "gestao.example.com"),
        ];
        assert!(!cross_site(&headers(&own)));
        assert!(cross_site(&headers(&[
            ("origin", "https://mal.example"),
            ("host", "gestao.example.com")
        ])));
        assert!(cross_site(&headers(&[("sec-fetch-site", "cross-site")])));
        assert!(!cross_site(&headers(&[("sec-fetch-site", "same-origin")])));
    }
}
