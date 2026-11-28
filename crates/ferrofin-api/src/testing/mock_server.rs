//! A dependency-free mock HTTP/1.1 server for tests.
//!
//! Only `tokio` (already a dependency of this crate) is used: a `TcpListener` accepts one
//! connection at a time, records the request it received (method, path, query, headers and
//! body) and answers from a table of canned routes. That is enough to assert exactly what the
//! client sent — query strings, headers, JSON bodies — which is the point of these tests: the
//! wire contract, not the server.
//!
//! Enabled by the `testing` feature so `rustflix-auth`, and later the live-server integration
//! suite, can reuse it instead of duplicating a fixture.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// How long a single connection may take to produce a request before the fixture gives up.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// One canned response.
#[derive(Clone, Debug)]
pub struct MockResponse {
    pub status: u16,
    pub content_type: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
    /// Artificial delay before answering, used to exercise client timeouts.
    pub delay: Option<Duration>,
}

impl MockResponse {
    pub fn new(status: u16, content_type: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            body: body.into(),
            headers: Vec::new(),
            delay: None,
        }
    }

    /// `application/json` response from a JSON value.
    pub fn json(status: u16, body: serde_json::Value) -> Self {
        Self::new(status, "application/json", body.to_string())
    }

    /// `application/json` response from a literal JSON string (to test malformed payloads).
    pub fn raw_json(status: u16, body: impl Into<String>) -> Self {
        Self::new(status, "application/json", body)
    }

    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self::new(status, "text/plain", body)
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self
    }
}

/// One registered route. The path must match exactly; the query string is ignored for matching
/// and captured for assertions.
#[derive(Clone, Debug)]
pub struct MockRoute {
    pub method: String,
    pub path: String,
    pub response: MockResponse,
}

/// A request the server received.
#[derive(Clone, Debug, Default)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl RecordedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn query_pairs(&self) -> Vec<(String, String)> {
        url::form_urlencoded::parse(self.query.as_bytes())
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect()
    }

    pub fn query_map(&self) -> HashMap<String, String> {
        self.query_pairs().into_iter().collect()
    }

    pub fn json_body(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

#[derive(Default)]
struct Routes {
    routes: Vec<MockRoute>,
    requests: Vec<RecordedRequest>,
}

/// A running mock server. Drop it (or call [`MockServer::shutdown`]) when the test ends.
pub struct MockServer {
    base_url: String,
    addr: SocketAddr,
    state: Arc<Mutex<Routes>>,
    shutdown: Option<oneshot::Sender<()>>,
    handle: JoinHandle<()>,
}

impl MockServer {
    /// Binds a random loopback port and starts serving.
    pub async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind a loopback port for the mock server");
        let addr = listener.local_addr().expect("local address");
        let state = Arc::new(Mutex::new(Routes::default()));
        let (shutdown, mut shutdown_rx) = oneshot::channel::<()>();
        let serve_state = Arc::clone(&state);
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _)) => {
                                let connection_state = Arc::clone(&serve_state);
                                tokio::spawn(async move {
                                    let _ = serve_connection(stream, connection_state).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            addr,
            state,
            shutdown: Some(shutdown),
            handle,
        }
    }

    /// Registers a route. Later registrations for the same method+path win, so a test can
    /// replace a default answer.
    pub fn route(&self, method: &str, path: &str, response: MockResponse) -> &Self {
        let mut state = self.state.lock().expect("mock server state");
        state.routes.push(MockRoute {
            method: method.to_ascii_uppercase(),
            path: path.to_owned(),
            response,
        });
        self
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Requests received so far, in order.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.state
            .lock()
            .expect("mock server state")
            .requests
            .clone()
    }

    /// The single request the test expects, panicking with a useful message otherwise.
    pub fn only_request(&self) -> RecordedRequest {
        let requests = self.requests();
        assert_eq!(
            requests.len(),
            1,
            "expected exactly one request, got {requests:#?}"
        );
        requests.into_iter().next().expect("one request")
    }

    /// Last request received for `path`.
    pub fn last_request_to(&self, path: &str) -> Option<RecordedRequest> {
        self.requests()
            .into_iter()
            .rfind(|request| request.path == path)
    }

    pub fn shutdown(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.shutdown();
        self.handle.abort();
    }
}

impl std::fmt::Debug for MockServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockServer")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

async fn serve_connection(mut stream: TcpStream, state: Arc<Mutex<Routes>>) -> io::Result<()> {
    let Some(request) = read_request(&mut stream).await? else {
        return Ok(());
    };

    let response = {
        let mut state = state.lock().expect("mock server state");
        state.requests.push(request.clone());
        state
            .routes
            .iter()
            .rev()
            .find(|route| route.method == request.method && route.path == request.path)
            .map(|route| route.response.clone())
    };

    let response = response.unwrap_or_else(|| {
        MockResponse::text(
            404,
            format!("no mock route for {} {}", request.method, request.path),
        )
    });

    if let Some(delay) = response.delay {
        tokio::time::sleep(delay).await;
    }

    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status,
        reason_phrase(response.status),
        response.content_type,
        response.body.len(),
    );
    for (name, value) in &response.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");

    stream.write_all(head.as_bytes()).await?;
    stream.write_all(response.body.as_bytes()).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn read_request(stream: &mut TcpStream) -> io::Result<Option<RecordedRequest>> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + READ_TIMEOUT;
    loop {
        if buffer.len() > MAX_REQUEST_BYTES {
            return Ok(None);
        }
        let header_end = find_header_end(&buffer);
        if let Some(header_end) = header_end {
            let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
            let body_start = header_end + 4;
            let content_length = content_length(&head);
            if buffer.len() >= body_start + content_length {
                let body =
                    String::from_utf8_lossy(&buffer[body_start..body_start + content_length])
                        .to_string();
                return Ok(Some(parse_request(&head, body)));
            }
        }
        let read = tokio::time::timeout_at(deadline, stream.read(&mut chunk)).await;
        match read {
            Ok(Ok(0)) => return Ok(None),
            Ok(Ok(bytes)) => buffer.extend_from_slice(&chunk[..bytes]),
            Ok(Err(err)) => return Err(err),
            Err(_) => return Ok(None),
        }
    }
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn content_length(head: &str) -> usize {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0)
}

fn parse_request(head: &str, body: String) -> RecordedRequest {
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default();
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_owned(), query.to_owned()),
        None => (target.to_owned(), String::new()),
    };
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    RecordedRequest {
        method,
        path,
        query,
        headers,
        body,
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_requests_and_answers_canned_routes() {
        let server = MockServer::start().await;
        server.route("GET", "/System/Ping", MockResponse::text(200, "Pong"));
        server.route(
            "POST",
            "/Users/AuthenticateByName",
            MockResponse::json(200, serde_json::json!({"AccessToken": "t"})),
        );

        let http = reqwest::Client::new();
        let ping = http
            .get(format!("{}/System/Ping?x=1", server.base_url()))
            .send()
            .await
            .expect("ping");
        assert_eq!(ping.status(), 200);
        assert_eq!(ping.text().await.expect("body"), "Pong");

        let login = http
            .post(format!("{}/Users/AuthenticateByName", server.base_url()))
            .header("Authorization", "MediaBrowser DeviceId=\"d\"")
            .json(&serde_json::json!({"Username": "alice", "Pw": "pw"}))
            .send()
            .await
            .expect("login");
        assert_eq!(login.status(), 200);

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].query_map().get("x").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            requests[1].header("authorization"),
            Some("MediaBrowser DeviceId=\"d\"")
        );
        assert_eq!(requests[1].json_body()["Username"], "alice");
        assert_eq!(
            server
                .last_request_to("/Users/AuthenticateByName")
                .expect("login")
                .method,
            "POST"
        );
    }

    #[test]
    fn request_parsing_handles_query_headers_and_body() {
        let head = "POST /Items/a%20b/PlaybackInfo?userId=u&limit=5 HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 2";
        let request = parse_request(head, "{}".to_owned());
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/Items/a%20b/PlaybackInfo");
        assert_eq!(
            request.query_map().get("limit").map(String::as_str),
            Some("5")
        );
        assert_eq!(request.header("content-type"), Some("application/json"));
        assert_eq!(content_length(head), 2);
        assert_eq!(find_header_end(b"GET / HTTP/1.1\r\n\r\nrest"), Some(14));
        assert_eq!(reason_phrase(418), "Status");
    }
}
