//! A dependency-free mock HTTP/1.1 server for tests: query-aware routing, request sequences and
//! fault injection.
//!
//! Only `tokio` (already a dependency of this crate) is used: a `TcpListener` accepts
//! connections, records the request it received (method, path, query, headers and body) and
//! answers from a table of routes. That is enough to assert exactly what the client sent — query
//! strings, headers, JSON bodies — which is the point of these tests: the wire contract, not the
//! server.
//!
//! Enabled by the `testing` feature so `rustflix-auth`, `rustflix-downloads` and the app-core
//! integration suite can reuse it instead of duplicating a fixture.
//!
//! # Writing a route in five lines
//!
//! ```no_run
//! # use rustflix_ferrofin_api::testing::{MockResponse, MockServer, QueryMatch};
//! # async fn run() {
//! let server = MockServer::start().await;
//! server.route_query(
//!     "GET",
//!     "/Items",
//!     QueryMatch::param("startIndex", "60"), // only this page
//!     MockResponse::json(200, serde_json::json!({ "Items": [], "TotalRecordCount": 65 })),
//! );
//! # }
//! ```
//!
//! Everything else hangs off the same two objects: [`QueryMatch`] decides *which* request a route
//! answers, [`MockResponse`] decides *what* the answer looks like (including its faults).
//!
//! # Matching rules
//!
//! A route matches a request when **all three** of these hold:
//!
//! 1. **Method** — equal, ASCII case-insensitively (`"get"` matches `GET`).
//! 2. **Path** — equal to the raw request path, byte for byte, *without* percent-decoding. A route
//!    for `/Items/a%20b` matches a request for `/Items/a%20b`, not one for `/Items/a b`.
//! 3. **Query** — per [`QueryMatch`], compared as *decoded* `(name, value)` pairs:
//!    * `QueryMatch::Any` — the default for [`MockServer::route`]; any query string matches, so a
//!      route registered that way keeps answering for every page;
//!    * `QueryMatch::Subset` — every pair of the route must be present in the request; the request
//!      may carry extra parameters (`userId`, `limit`, …), which is what makes a route readable;
//!    * `QueryMatch::Exact` — the same pairs, in any order, and nothing else.
//!
//!    Route pairs are written in the decoded form: register `("q", "a b")`, not `("q", "a+b")`.
//!
//! **Which route answers when several match.** Highest [`QueryMatch::rank`] wins (`Exact` >
//! `Subset` > `Any`); among routes of the same rank the **most recently registered** wins. Both
//! rules are stable regardless of registration order, so a test can register a broad default and
//! then a narrow case, in either order, and get the narrow answer.
//!
//! # Sequences
//!
//! [`MockServer::route_sequence`] and [`MockServer::route_sequence_query`] attach several
//! responses to one route: the *n*-th request that matches the route gets the *n*-th response.
//! That is how a test expresses "the token expired between two calls" (401 then 200) or
//! "the transfer is truncated, then the resume succeeds" (short body then 206).
//!
//! **Exhaustion policy: the last response repeats forever.** A route with one response answers
//! every request the same way, and a three-response route keeps returning the third. Nothing here
//! ever fails a test *silently* by returning a 500 after the script runs out — an unscripted
//! *path* is the only 404/500 case.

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

/// Which requests a route answers, by query string.
///
/// See the module docs for the matching rules. The variants are ordered by specificity:
/// [`QueryMatch::rank`] is what makes a narrow route win over a broad one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum QueryMatch {
    /// Any query string, including none. The default for [`MockServer::route`].
    #[default]
    Any,
    /// Every pair listed here must be present in the request; extra parameters are allowed.
    Subset(Vec<(String, String)>),
    /// Exactly these pairs, in any order, and no others.
    Exact(Vec<(String, String)>),
}

impl QueryMatch {
    /// Any query string matches.
    pub fn any() -> Self {
        Self::Any
    }

    /// A subset of one parameter: `QueryMatch::param("startIndex", "60")`.
    pub fn param(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self::Subset(vec![(name.into(), value.into())])
    }

    /// A subset of several parameters; each must be present, extras are allowed.
    pub fn subset<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        Self::Subset(
            pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    /// Exactly these parameters, in any order, and nothing else.
    pub fn exact<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        Self::Exact(
            pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    /// Specificity: `Exact` (2) beats `Subset` (1) beats `Any` (0).
    pub fn rank(&self) -> u8 {
        match self {
            Self::Any => 0,
            Self::Subset(_) => 1,
            Self::Exact(_) => 2,
        }
    }

    /// Whether the decoded request pairs satisfy this spec.
    fn matches(&self, request: &[(String, String)]) -> bool {
        match self {
            Self::Any => true,
            Self::Subset(expected) => expected
                .iter()
                .all(|pair| request.iter().any(|actual| actual == pair)),
            Self::Exact(expected) => {
                if expected.len() != request.len() {
                    return false;
                }
                let mut expected = expected.clone();
                let mut request = request.to_vec();
                expected.sort();
                request.sort();
                expected == request
            }
        }
    }
}

/// How a response declares its length. Faults live here: a body shorter than the declared
/// `Content-Length` is how a truncating server is simulated, and omitting the header entirely is
/// how a close-delimited (or under-delivering) body is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContentLength {
    /// `Content-Length: <body length>`.
    #[default]
    FromBody,
    /// No `Content-Length` at all; the body ends when the connection closes.
    Omit,
    /// Declare exactly this length, whatever the body turns out to be.
    Declare(u64),
}

/// What happens to the body after the headers are on the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyFault {
    /// The whole body is written.
    #[default]
    Complete,
    /// Write this many body bytes, then close the connection without finishing the body.
    AbortAfter(usize),
}

/// One canned response.
#[derive(Clone, Debug)]
pub struct MockResponse {
    pub status: u16,
    pub content_type: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
    /// Delay before the status line — "headers arrive late".
    pub delay: Option<Duration>,
    /// Delay after the headers and before the first body byte — "headers arrive, the body stalls".
    pub body_delay: Option<Duration>,
    /// Bytes written per socket write; `0` means "the whole body at once".
    pub chunk_size: usize,
    /// Truncation / mid-body disconnect.
    pub body_fault: BodyFault,
    /// Declared length behaviour.
    pub content_length: ContentLength,
}

impl MockResponse {
    pub fn new(status: u16, content_type: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            body: body.into(),
            headers: Vec::new(),
            delay: None,
            body_delay: None,
            chunk_size: 0,
            body_fault: BodyFault::Complete,
            content_length: ContentLength::FromBody,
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

    /// `text/html` page — the shape a reverse proxy puts in front of a `500`.
    pub fn html(status: u16, body: impl Into<String>) -> Self {
        Self::new(status, "text/html", body)
    }

    /// `3xx` with `Location`, for redirect tests. The client must refuse a foreign host.
    pub fn redirect(status: u16, location: impl Into<String>) -> Self {
        Self::new(status, "text/plain", "").header("Location", location)
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Delays the whole answer, headers included, used to exercise client timeouts.
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self
    }

    /// Sends the headers immediately, then stalls before the body.
    pub fn body_delay(mut self, delay: Duration) -> Self {
        self.body_delay = Some(delay);
        self
    }

    /// Writes the body in pieces of `size` bytes, so a client sees it arrive in several reads.
    pub fn chunks(mut self, size: usize) -> Self {
        self.chunk_size = size.max(1);
        self
    }

    /// Writes `bytes` bytes of the body and then closes the connection: a mid-body disconnect.
    pub fn abort_after(mut self, bytes: usize) -> Self {
        self.body_fault = BodyFault::AbortAfter(bytes);
        self
    }

    /// Declares `Content-Length: <bytes>` even when the body is longer or shorter.
    pub fn declared_length(mut self, bytes: u64) -> Self {
        self.content_length = ContentLength::Declare(bytes);
        self
    }

    /// Omits `Content-Length`; the body is delimited by the connection closing.
    pub fn without_content_length(mut self) -> Self {
        self.content_length = ContentLength::Omit;
        self
    }
}

/// One registered route: which requests it answers, and the responses it hands out in order.
#[derive(Clone, Debug)]
pub struct MockRoute {
    pub method: String,
    pub path: String,
    pub query: QueryMatch,
    pub responses: Vec<MockResponse>,
}

impl MockRoute {
    fn matches(&self, request: &RecordedRequest, pairs: &[(String, String)]) -> bool {
        self.method.eq_ignore_ascii_case(&request.method)
            && self.path == request.path
            && self.query.matches(pairs)
    }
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

    /// One decoded query parameter, if the request carried it.
    pub fn query_param(&self, name: &str) -> Option<String> {
        self.query_pairs()
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    pub fn json_body(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// Route table plus the hit counter that makes sequences work.
#[derive(Default)]
struct Routes {
    routes: Vec<MockRoute>,
    /// How many requests each route has answered; index-aligned with `routes`.
    hits: Vec<usize>,
    requests: Vec<RecordedRequest>,
}

impl Routes {
    fn register(&mut self, route: MockRoute) {
        self.routes.push(route);
        self.hits.push(0);
    }

    /// The response for `request`, or `None` when no route matches its path and query.
    ///
    /// Selection: highest [`QueryMatch::rank`], then the most recently registered route. The
    /// sequence position is the number of requests this route already answered, clamped to the
    /// last response (see the exhaustion policy in the module docs).
    fn respond(&mut self, request: &RecordedRequest) -> Option<MockResponse> {
        let pairs = request.query_pairs();
        let (index, _) = self
            .routes
            .iter()
            .enumerate()
            .filter(|(_, route)| route.matches(request, &pairs))
            .max_by_key(|(index, route)| (route.query.rank(), *index))?;

        let route = &self.routes[index];
        let hits = self.hits[index];
        let position = hits.min(route.responses.len().saturating_sub(1));
        self.hits[index] = hits.saturating_add(1);
        route.responses.get(position).cloned()
    }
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

    /// Registers a route that answers any query string, with one response.
    ///
    /// A later registration for the same method+path wins, so a test can replace a default
    /// answer. Use [`Self::route_query`] to key a route on the query string.
    pub fn route(&self, method: &str, path: &str, response: MockResponse) -> &Self {
        self.route_sequence_query(method, path, QueryMatch::Any, vec![response])
    }

    /// Registers a route that answers only the requests [`QueryMatch`] selects.
    pub fn route_query(
        &self,
        method: &str,
        path: &str,
        query: QueryMatch,
        response: MockResponse,
    ) -> &Self {
        self.route_sequence_query(method, path, query, vec![response])
    }

    /// Registers a route with several responses, handed out in order; the last one repeats.
    pub fn route_sequence(&self, method: &str, path: &str, responses: Vec<MockResponse>) -> &Self {
        self.route_sequence_query(method, path, QueryMatch::Any, responses)
    }

    /// Registers a query-selected route with several responses, handed out in order.
    pub fn route_sequence_query(
        &self,
        method: &str,
        path: &str,
        query: QueryMatch,
        responses: Vec<MockResponse>,
    ) -> &Self {
        assert!(
            !responses.is_empty(),
            "a route needs at least one response: {method} {path}"
        );
        self.state
            .lock()
            .expect("mock server state")
            .register(MockRoute {
                method: method.to_ascii_uppercase(),
                path: path.to_owned(),
                query,
                responses,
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

    /// How many requests have been received in total.
    pub fn request_count(&self) -> usize {
        self.state.lock().expect("mock server state").requests.len()
    }

    /// Requests received for exactly `path`, in order (query strings ignored).
    pub fn requests_to(&self, path: &str) -> Vec<RecordedRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.path == path)
            .collect()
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
        state.respond(&request)
    };

    let response = response.unwrap_or_else(|| {
        MockResponse::text(
            404,
            format!(
                "no mock route for {} {}{}",
                request.method,
                request.path,
                if request.query.is_empty() {
                    String::new()
                } else {
                    format!("?{}", request.query)
                }
            ),
        )
    });

    write_response(&mut stream, &response).await
}

/// Writes one response, applying the delays, the declared-length fault and the body fault.
async fn write_response(stream: &mut TcpStream, response: &MockResponse) -> io::Result<()> {
    if let Some(delay) = response.delay {
        tokio::time::sleep(delay).await;
    }

    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\n",
        response.status,
        reason_phrase(response.status),
        response.content_type,
    );
    for (name, value) in &response.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    match response.content_length {
        ContentLength::FromBody => {
            head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
        }
        // A response with no length at all: the body ends when this connection closes.
        ContentLength::Omit => {}
        // A length the body may not honour, which is what a truncating server looks like.
        ContentLength::Declare(bytes) => {
            head.push_str(&format!("Content-Length: {bytes}\r\n"));
        }
    }
    head.push_str("Connection: close\r\n\r\n");

    stream.write_all(head.as_bytes()).await?;
    stream.flush().await?;

    if let Some(delay) = response.body_delay {
        tokio::time::sleep(delay).await;
    }

    let body = response.body.as_bytes();
    let limit = match response.body_fault {
        BodyFault::Complete => body.len(),
        BodyFault::AbortAfter(bytes) => bytes.min(body.len()),
    };
    let chunk = if response.chunk_size == 0 {
        body.len().max(1)
    } else {
        response.chunk_size
    };

    let mut written = 0;
    while written < limit {
        let end = (written + chunk).min(limit);
        stream.write_all(&body[written..end]).await?;
        stream.flush().await?;
        written = end;
    }

    // Closing the write half is the whole point of the abort fault: the client sees a connection
    // that ended before the declared length, not a clean end of body.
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
        206 => "Partial Content",
        302 => "Found",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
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

    // ---------------------------------------------------------------------------------------
    // Routing rules
    // ---------------------------------------------------------------------------------------

    fn page_body(id: &str) -> serde_json::Value {
        serde_json::json!({ "Items": [{ "Id": id }], "TotalRecordCount": 1, "StartIndex": 0 })
    }

    #[tokio::test]
    async fn query_matching_serves_different_pages_from_one_path() {
        let server = MockServer::start().await;
        server
            .route_query(
                "GET",
                "/Items",
                QueryMatch::param("startIndex", "0"),
                MockResponse::json(200, page_body("page-1")),
            )
            .route_query(
                "GET",
                "/Items",
                QueryMatch::param("startIndex", "60"),
                MockResponse::json(200, page_body("page-2")),
            );

        let http = reqwest::Client::new();
        // Extra parameters (`userId`, `limit`) do not stop a subset route from matching.
        let first = http
            .get(format!(
                "{}/Items?userId=u&startIndex=0&limit=60",
                server.base_url()
            ))
            .send()
            .await
            .expect("page 1")
            .text()
            .await
            .expect("body");
        let second = http
            .get(format!(
                "{}/Items?userId=u&startIndex=60&limit=60",
                server.base_url()
            ))
            .send()
            .await
            .expect("page 2")
            .text()
            .await
            .expect("body");

        assert!(first.contains("page-1"), "{first}");
        assert!(second.contains("page-2"), "{second}");
    }

    #[tokio::test]
    async fn a_specific_route_wins_over_a_broad_one_whatever_the_registration_order() {
        let http = reqwest::Client::new();

        // Broad first, specific second.
        let server = MockServer::start().await;
        server
            .route("GET", "/Items", MockResponse::json(200, page_body("broad")))
            .route_query(
                "GET",
                "/Items",
                QueryMatch::param("startIndex", "60"),
                MockResponse::json(200, page_body("specific")),
            );
        let body = http
            .get(format!("{}/Items?startIndex=60", server.base_url()))
            .send()
            .await
            .expect("request")
            .text()
            .await
            .expect("body");
        assert!(body.contains("specific"), "{body}");
        let body = http
            .get(format!("{}/Items?startIndex=0", server.base_url()))
            .send()
            .await
            .expect("request")
            .text()
            .await
            .expect("body");
        assert!(body.contains("broad"), "{body}");

        // Specific first, broad second: the specific route still wins.
        let server = MockServer::start().await;
        server
            .route_query(
                "GET",
                "/Items",
                QueryMatch::param("startIndex", "60"),
                MockResponse::json(200, page_body("specific")),
            )
            .route("GET", "/Items", MockResponse::json(200, page_body("broad")));
        let body = http
            .get(format!("{}/Items?startIndex=60", server.base_url()))
            .send()
            .await
            .expect("request")
            .text()
            .await
            .expect("body");
        assert!(body.contains("specific"), "{body}");
    }

    #[tokio::test]
    async fn equal_specificity_is_won_by_the_last_registration_and_exact_beats_subset() {
        let http = reqwest::Client::new();
        let server = MockServer::start().await;
        server
            .route_query(
                "GET",
                "/Items",
                QueryMatch::param("startIndex", "0"),
                MockResponse::json(200, page_body("first")),
            )
            .route_query(
                "GET",
                "/Items",
                QueryMatch::param("startIndex", "0"),
                MockResponse::json(200, page_body("second")),
            )
            .route_query(
                "GET",
                "/Items",
                QueryMatch::exact([("startIndex", "0")]),
                MockResponse::json(200, page_body("exact")),
            );

        let exact = http
            .get(format!("{}/Items?startIndex=0", server.base_url()))
            .send()
            .await
            .expect("request")
            .text()
            .await
            .expect("body");
        assert!(exact.contains("exact"), "{exact}");

        // With an extra parameter the exact route cannot match, and the later subset wins.
        let subset = http
            .get(format!("{}/Items?startIndex=0&limit=60", server.base_url()))
            .send()
            .await
            .expect("request")
            .text()
            .await
            .expect("body");
        assert!(subset.contains("second"), "{subset}");
    }

    #[tokio::test]
    async fn an_unmatched_query_is_a_404_that_names_the_request() {
        let server = MockServer::start().await;
        server.route_query(
            "GET",
            "/Items",
            QueryMatch::param("startIndex", "0"),
            MockResponse::json(200, page_body("only-page")),
        );
        let response = reqwest::Client::new()
            .get(format!("{}/Items?startIndex=60", server.base_url()))
            .send()
            .await
            .expect("request");
        assert_eq!(response.status(), 404);
        let body = response.text().await.expect("body");
        assert!(body.contains("GET /Items?startIndex=60"), "{body}");
    }

    #[tokio::test]
    async fn a_sequence_hands_out_its_responses_in_order_and_repeats_the_last() {
        let server = MockServer::start().await;
        server.route_sequence(
            "GET",
            "/UserViews",
            vec![
                MockResponse::text(401, "expired"),
                MockResponse::json(200, serde_json::json!({"Items": []})),
            ],
        );

        let http = reqwest::Client::new();
        let url = format!("{}/UserViews", server.base_url());
        assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
        assert_eq!(http.get(&url).send().await.unwrap().status(), 200);
        assert_eq!(
            http.get(&url).send().await.unwrap().status(),
            200,
            "the last response repeats once the sequence is exhausted"
        );
        assert_eq!(server.request_count(), 3);
    }

    // ---------------------------------------------------------------------------------------
    // Fault injection
    // ---------------------------------------------------------------------------------------

    #[tokio::test]
    async fn a_delayed_body_arrives_after_the_headers() {
        let server = MockServer::start().await;
        server.route(
            "GET",
            "/System/Ping",
            MockResponse::text(200, "Pong").body_delay(Duration::from_millis(150)),
        );
        let started = std::time::Instant::now();
        let body = reqwest::Client::new()
            .get(format!("{}/System/Ping", server.base_url()))
            .send()
            .await
            .expect("headers arrive at once")
            .text()
            .await
            .expect("body");
        assert_eq!(body, "Pong");
        assert!(started.elapsed() >= Duration::from_millis(140));
    }

    #[tokio::test]
    async fn a_body_shorter_than_the_declared_length_is_a_transport_error() {
        let server = MockServer::start().await;
        server.route(
            "GET",
            "/Items",
            MockResponse::json(200, serde_json::json!({"Items": []}))
                .declared_length(4096)
                .abort_after(16),
        );
        let error = reqwest::Client::new()
            .get(format!("{}/Items", server.base_url()))
            .send()
            .await
            .expect("the headers are fine")
            .text()
            .await
            .expect_err("a body shorter than Content-Length must not read as success");
        assert!(!error.is_timeout());
        // `.text()` reports the short body as a decode failure of the body stream; either way it
        // must never look like a success. (The client maps it to `ApiError::Connectivity`.)
        assert!(
            error.is_decode() || error.is_body(),
            "expected a body failure, got {error:?}"
        );
    }

    #[tokio::test]
    async fn an_aborted_body_reports_the_bytes_that_did_arrive() {
        let server = MockServer::start().await;
        server.route(
            "GET",
            "/Items/1/Download",
            MockResponse::new(200, "application/octet-stream", "0123456789")
                .chunks(2)
                .abort_after(4),
        );
        let mut response = reqwest::Client::new()
            .get(format!("{}/Items/1/Download", server.base_url()))
            .send()
            .await
            .expect("headers");
        let mut seen = Vec::new();
        let mut failed = false;
        while let Some(chunk) = response.chunk().await.transpose() {
            match chunk {
                Ok(bytes) => seen.extend_from_slice(bytes.as_ref()),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        assert_eq!(
            seen, b"0123",
            "only the bytes written before the abort arrive"
        );
        assert!(
            failed,
            "the declared length was never reached, so the body must fail"
        );
    }

    #[tokio::test]
    async fn a_response_without_content_length_is_close_delimited() {
        let server = MockServer::start().await;
        server.route(
            "GET",
            "/Items",
            MockResponse::raw_json(200, "{\"Items\":[]}").without_content_length(),
        );
        let response = reqwest::Client::new()
            .get(format!("{}/Items", server.base_url()))
            .send()
            .await
            .expect("request");
        assert!(response.headers().get("content-length").is_none());
        assert_eq!(response.text().await.expect("body"), "{\"Items\":[]}");
    }

    #[tokio::test]
    async fn fault_constructors_cover_html_malformed_json_and_redirects() {
        let server = MockServer::start().await;
        server
            .route(
                "GET",
                "/Items/html",
                MockResponse::html(500, "<html><body>proxy exploded</body></html>"),
            )
            .route(
                "GET",
                "/Items/broken",
                MockResponse::raw_json(200, "{\"Items\": ["),
            )
            .route(
                "GET",
                "/Items/elsewhere",
                MockResponse::redirect(302, "http://127.0.0.1:1/Items"),
            )
            .route(
                "GET",
                "/Items/ranged",
                MockResponse::new(206, "application/octet-stream", "abc")
                    .header("Content-Range", "bytes nonsense"),
            );

        let http = reqwest::Client::builder()
            // The fixture redirects to port 1 on loopback: following it would be a connect
            // error, so a test can tell "followed" from "did not follow" without a second host.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client");

        let html = http
            .get(format!("{}/Items/html", server.base_url()))
            .send()
            .await
            .expect("html page");
        assert_eq!(html.status(), 500);
        assert_eq!(
            html.headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("text/html")
        );

        let broken = http
            .get(format!("{}/Items/broken", server.base_url()))
            .send()
            .await
            .expect("malformed json")
            .text()
            .await
            .expect("body");
        assert!(serde_json::from_str::<serde_json::Value>(&broken).is_err());

        let redirect = http
            .get(format!("{}/Items/elsewhere", server.base_url()))
            .send()
            .await
            .expect("redirect");
        assert_eq!(redirect.status(), 302);
        assert_eq!(
            redirect
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok()),
            Some("http://127.0.0.1:1/Items")
        );

        let ranged = http
            .get(format!("{}/Items/ranged", server.base_url()))
            .send()
            .await
            .expect("partial");
        assert_eq!(ranged.status(), 206);
        assert_eq!(
            ranged
                .headers()
                .get("content-range")
                .and_then(|value| value.to_str().ok()),
            Some("bytes nonsense")
        );
    }

    #[test]
    fn query_match_specificity_and_matching_table() {
        let pairs = |raw: &[(&str, &str)]| -> Vec<(String, String)> {
            raw.iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };

        assert_eq!(QueryMatch::Any.rank(), 0);
        assert_eq!(QueryMatch::param("a", "1").rank(), 1);
        assert_eq!(QueryMatch::exact([("a", "1")]).rank(), 2);

        let request = pairs(&[("startIndex", "60"), ("userId", "u")]);
        assert!(QueryMatch::any().matches(&request));
        assert!(QueryMatch::param("startIndex", "60").matches(&request));
        assert!(!QueryMatch::param("startIndex", "0").matches(&request));
        assert!(!QueryMatch::exact([("startIndex", "60")]).matches(&request));
        assert!(QueryMatch::exact([("userId", "u"), ("startIndex", "60")]).matches(&request));

        // Decoded comparison: a subset registered with a space matches an encoded request.
        let encoded = pairs(&[("q", "a b")]);
        assert!(QueryMatch::param("q", "a b").matches(&encoded));
    }
}
