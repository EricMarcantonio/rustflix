//! Minimal in-process HTTP/1.1 server used by the transfer and manager tests.
//!
//! Hand-rolled on `tokio::net::TcpListener` so the crate needs no runtime dependency: one
//! request per connection, scripted responses served in order, an optional per-chunk delay to
//! simulate a slow link, and an optional missing `Content-Length` to simulate a server that
//! under-delivers. It also records every request and the peak number of concurrent connections,
//! which is how the queue's concurrency bound is asserted.
//!
//! This one answers *in order*, whatever the request was: it is the right tool for queue
//! behaviour (concurrency, cancellation, ordering). Tests that need to answer a **particular**
//! request — a resume against one `Range`, a decoy `/Items/.../Download` route that must not be
//! hit — use the query-aware harness from `rustflix_ferrofin_api::testing` instead, so the
//! matching rules live in one place. The route-aware transfer tests at the bottom of this file
//! are the ones that do.

#![allow(dead_code)] // the helpers are shared by several test modules; no test uses all of them.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

/// Largest request head the mock accepts (headers only; download requests have no body).
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// One scripted response.
#[derive(Clone, Debug)]
pub struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    chunk_size: usize,
    chunk_delay: Duration,
    declare_length: bool,
}

impl MockResponse {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self::new(200).with_body(body)
    }

    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            chunk_size: 16 * 1024,
            chunk_delay: Duration::ZERO,
            declare_length: true,
        }
    }

    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    /// Sends the body in pieces of `chunk_size` bytes, pausing `delay_ms` between them.
    pub fn chunked(mut self, chunk_size: usize, delay_ms: u64) -> Self {
        self.chunk_size = chunk_size.max(1);
        self.chunk_delay = Duration::from_millis(delay_ms);
        self
    }

    /// Omits `Content-Length`, so the body is delimited by the connection closing (that is how a
    /// server that under-delivers is simulated without a transport error).
    pub fn without_content_length(mut self) -> Self {
        self.declare_length = false;
        self
    }
}

/// A request the mock received.
#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    /// Header names are lowercased.
    pub headers: Vec<(String, String)>,
}

impl RecordedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| *key == needle)
            .map(|(_, value)| value.as_str())
    }
}

struct Shared {
    script: Mutex<VecDeque<MockResponse>>,
    requests: Mutex<Vec<RecordedRequest>>,
    in_flight: AtomicUsize,
    peak_in_flight: AtomicUsize,
}

/// Handle to a running mock server.
pub struct MockServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
}

impl MockServer {
    /// Binds an ephemeral port and serves `script` in order, one response per request.
    pub async fn start(script: Vec<MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock server address");
        let shared = Arc::new(Shared {
            script: Mutex::new(script.into()),
            requests: Mutex::new(Vec::new()),
            in_flight: AtomicUsize::new(0),
            peak_in_flight: AtomicUsize::new(0),
        });

        let acceptor = Arc::clone(&shared);
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = Arc::clone(&acceptor);
                tokio::spawn(async move { serve_one(socket, handler).await });
            }
        });

        Self { addr, shared }
    }

    /// `http://127.0.0.1:<port>` without a trailing slash.
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn url(&self, path: &str) -> Url {
        Url::parse(&format!("{}{}", self.base_url(), path)).expect("mock url")
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.lock(&self.shared.requests).clone()
    }

    pub fn request_count(&self) -> usize {
        self.lock(&self.shared.requests).len()
    }

    /// Highest number of requests the mock served at the same time.
    ///
    /// Coarse: a client that starts the next transfer the instant the last byte of the previous
    /// body lands can overlap with the mock's own bookkeeping.
    pub fn peak_in_flight(&self) -> usize {
        self.shared.peak_in_flight.load(Ordering::SeqCst)
    }

    /// Queues one more response for a later request.
    pub fn push(&self, response: MockResponse) {
        self.lock(&self.shared.script).push_back(response);
    }

    fn lock<'a, T>(&self, mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
        mutex.lock().unwrap_or_else(|error| error.into_inner())
    }
}

async fn serve_one(mut socket: TcpStream, shared: Arc<Shared>) {
    let Some(raw) = read_head(&mut socket).await else {
        return;
    };
    let request = parse_request(&raw);
    {
        let mut requests = shared
            .requests
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        requests.push(request);
    }

    let response = {
        let mut script = shared
            .script
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        script.pop_front().unwrap_or_else(MockResponse::unscripted)
    };

    let current = shared.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
    shared.peak_in_flight.fetch_max(current, Ordering::SeqCst);
    write_response(&mut socket, &response).await;
    shared.in_flight.fetch_sub(1, Ordering::SeqCst);

    let _ = socket.shutdown().await;
}

impl MockResponse {
    fn unscripted() -> Self {
        Self::new(500)
    }
}

async fn read_head(socket: &mut TcpStream) -> Option<String> {
    let mut buffer = Vec::with_capacity(1024);
    loop {
        let mut chunk = [0u8; 1024];
        let read = socket.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            return Some(String::from_utf8_lossy(&buffer).into_owned());
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return None;
        }
    }
}

fn parse_request(raw: &str) -> RecordedRequest {
    let mut lines = raw.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    RecordedRequest {
        method,
        path,
        headers,
    }
}

async fn write_response(socket: &mut TcpStream, response: &MockResponse) {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        response.status,
        reason(response.status)
    );
    for (name, value) in &response.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    if response.declare_length {
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    head.push_str("Connection: close\r\n\r\n");

    if socket.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    if socket.flush().await.is_err() {
        return;
    }

    for piece in response.body.chunks(response.chunk_size) {
        if socket.write_all(piece).await.is_err() {
            return;
        }
        if socket.flush().await.is_err() {
            return;
        }
        if !response.chunk_delay.is_zero() {
            tokio::time::sleep(response.chunk_delay).await;
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::Client;

    #[tokio::test]
    async fn scripted_responses_are_served_in_order_and_requests_are_recorded() {
        let server = MockServer::start(vec![
            MockResponse::ok(b"first".to_vec()),
            MockResponse::new(404),
        ])
        .await;
        let client = Client::new();

        let first = client
            .get(server.url("/Items/1/Download"))
            .header("X-Probe", "yes")
            .send()
            .await
            .expect("first request");
        assert_eq!(first.status(), 200);
        assert_eq!(first.text().await.expect("body"), "first");

        let second = client
            .get(server.url("/Items/2/Download"))
            .send()
            .await
            .expect("second request");
        assert_eq!(second.status(), 404);

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].path, "/Items/1/Download");
        assert_eq!(requests[0].header("x-probe"), Some("yes"));
        assert_eq!(requests[0].header("X-PROBE"), Some("yes"));

        let third = client
            .get(server.url("/Items/3/Download"))
            .send()
            .await
            .expect("third request");
        assert_eq!(third.status(), 500, "an unscripted request is a 500");
    }

    #[tokio::test]
    async fn without_content_length_the_body_is_close_delimited() {
        let server = MockServer::start(vec![
            MockResponse::ok(b"abc".to_vec()).without_content_length()
        ])
        .await;
        let response = Client::new()
            .get(server.url("/Items/1/Download"))
            .send()
            .await
            .expect("request");
        assert_eq!(response.status(), 200);
        assert!(response.headers().get("content-length").is_none());
        assert_eq!(response.bytes().await.expect("body").as_ref(), b"abc");
    }
}

/// Route-aware transfer tests: resume and restart against the *shared* query-aware harness.
///
/// These live in this module because it is test-only. They use
/// `rustflix_ferrofin_api::testing`, whose matching rules (method + path + query, the most
/// specific route wins, a sequence repeats its last response) are documented in that module.
/// The reason to route instead of scripting in order: a decoy `/Items/.../Download` answer can be
/// registered for another rendition, and a query-blind fixture would hand its body to the test.
mod route_aware {
    use std::path::PathBuf;

    use reqwest::Client;
    use rustflix_domain::ResumePolicy;
    use rustflix_ferrofin_api::testing::{MockResponse, MockServer, QueryMatch};
    use tempfile::TempDir;
    use url::Url;

    use crate::cancel::CancelToken;
    use crate::error::DownloadError;
    use crate::transfer::{transfer, DownloadRequest, TransferOutcome, TransferTarget};

    const BODY: &str = "hello world";
    const DOWNLOAD_PATH: &str = "/Items/abc/Download";

    struct Fixture {
        server: MockServer,
        dir: TempDir,
        client: Client,
    }

    impl Fixture {
        async fn new() -> Self {
            Self {
                server: MockServer::start().await,
                dir: TempDir::new().expect("temp dir"),
                client: Client::new(),
            }
        }

        fn part_path(&self) -> PathBuf {
            self.dir.path().join("payload.part")
        }

        fn final_path(&self) -> PathBuf {
            self.dir.path().join("payload.mkv")
        }

        fn seed_part(&self, bytes: &[u8]) {
            std::fs::write(self.part_path(), bytes).expect("seed part file");
        }

        fn part_len(&self) -> u64 {
            std::fs::metadata(self.part_path())
                .map(|metadata| metadata.len())
                .unwrap_or(0)
        }

        fn read_final(&self) -> String {
            std::fs::read_to_string(self.final_path()).expect("final file")
        }

        /// One `200` whose declared length is the whole body but which stops after `bytes`.
        fn truncating_response(bytes: usize) -> MockResponse {
            MockResponse::new(200, "application/octet-stream", BODY)
                .declared_length(BODY.len() as u64)
                .abort_after(bytes)
        }

        /// One `206` that continues the body from `start`.
        fn resume_response(start: usize) -> MockResponse {
            MockResponse::new(206, "application/octet-stream", &BODY[start..]).header(
                "Content-Range",
                format!("bytes {start}-{}/{BODY_LEN}", BODY_LEN - 1),
            )
        }

        async fn transfer(
            &self,
            rendition: &str,
            expected_total: Option<u64>,
        ) -> Result<TransferOutcome, DownloadError> {
            let url = Url::parse(&format!(
                "{}{DOWNLOAD_PATH}?mediaSourceId={rendition}",
                self.server.base_url()
            ))
            .expect("download url");
            let request = DownloadRequest {
                url,
                bearer_token: Some("secret-token".to_owned()),
                expected_total_bytes: expected_total,
                headers: Vec::new(),
            };
            transfer(
                &self.client,
                &request,
                TransferTarget::new(&self.part_path(), &self.final_path())
                    .resuming(ResumePolicy::ResumeIfPossible),
                &CancelToken::new(),
                |_event| {},
            )
            .await
        }
    }

    const BODY_LEN: usize = BODY.len();

    /// Registers the rendition the test downloads from plus a decoy for another rendition on the
    /// same path. If query matching were ignored, the decoy (registered later) would win and the
    /// transfer would fail with a `500`.
    fn route(fixture: &Fixture, responses: Vec<MockResponse>) -> &MockServer {
        fixture
            .server
            .route_sequence_query(
                "GET",
                DOWNLOAD_PATH,
                QueryMatch::param("mediaSourceId", "src-1"),
                responses,
            )
            .route_query(
                "GET",
                DOWNLOAD_PATH,
                QueryMatch::param("mediaSourceId", "src-2"),
                MockResponse::text(500, "wrong rendition"),
            )
    }

    #[tokio::test]
    async fn a_truncated_body_keeps_its_bytes_and_the_retry_asks_for_a_range_then_accepts_206() {
        let fixture = Fixture::new().await;
        route(
            &fixture,
            vec![Fixture::truncating_response(5), Fixture::resume_response(5)],
        );

        let interrupted = fixture
            .transfer("src-1", Some(BODY_LEN as u64))
            .await
            .expect_err("a body shorter than its Content-Length must fail");
        assert!(matches!(interrupted, DownloadError::Http { .. }));
        assert!(
            !fixture.final_path().exists(),
            "a truncated transfer never promotes"
        );
        assert_eq!(
            fixture.part_len(),
            5,
            "the received bytes are the resume anchor"
        );

        let outcome = fixture
            .transfer("src-1", Some(BODY_LEN as u64))
            .await
            .expect("the resume succeeds");
        assert_eq!(outcome.bytes_written, BODY_LEN as u64);
        assert_eq!(fixture.read_final(), BODY);
        assert!(!fixture.part_path().exists(), ".part is renamed away");

        let requests = fixture.server.requests_to(DOWNLOAD_PATH);
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].header("range"),
            None,
            "a fresh transfer must not ask for a range"
        );
        assert_eq!(
            requests[1].header("range"),
            Some("bytes=5-"),
            "the retry resumes from the .part length"
        );
        // The decoy rendition was never asked for, and no token reached a URL.
        assert!(requests
            .iter()
            .all(|request| request.query_param("mediaSourceId").as_deref() == Some("src-1")));
        assert!(requests
            .iter()
            .all(|request| !request.query.contains("secret-token")));
    }

    #[tokio::test]
    async fn a_server_that_ignores_the_range_is_restarted_from_zero_without_a_second_request() {
        let fixture = Fixture::new().await;
        fixture.seed_part(&BODY.as_bytes()[..5]);
        route(
            &fixture,
            vec![MockResponse::new(200, "application/octet-stream", BODY)],
        );

        let outcome = fixture
            .transfer("src-1", Some(BODY_LEN as u64))
            .await
            .expect("a 200 to a range request is the whole file");

        assert_eq!(outcome.bytes_written, BODY_LEN as u64);
        assert_eq!(
            fixture.read_final(),
            BODY,
            "the stale prefix is rewritten, not appended to"
        );
        let requests = fixture.server.requests_to(DOWNLOAD_PATH);
        assert_eq!(requests.len(), 1, "a 200 body is already the whole file");
        assert_eq!(requests[0].header("range"), Some("bytes=5-"));
    }

    #[tokio::test]
    async fn a_malformed_content_range_restarts_from_zero() {
        let fixture = Fixture::new().await;
        fixture.seed_part(&BODY.as_bytes()[..5]);
        route(
            &fixture,
            vec![
                MockResponse::new(206, "application/octet-stream", "garbage")
                    .header("Content-Range", "bytes nonsense"),
                MockResponse::new(200, "application/octet-stream", BODY),
            ],
        );

        let outcome = fixture
            .transfer("src-1", Some(BODY_LEN as u64))
            .await
            .expect("the restart succeeds");

        assert_eq!(outcome.bytes_written, BODY_LEN as u64);
        assert_eq!(fixture.read_final(), BODY);
        let requests = fixture.server.requests_to(DOWNLOAD_PATH);
        assert_eq!(
            requests.len(),
            2,
            "the unparsable range is discarded and the file is asked for again"
        );
        assert_eq!(requests[0].header("range"), Some("bytes=5-"));
        assert_eq!(
            requests[1].header("range"),
            None,
            "the restart is a plain request for the whole file"
        );
    }
}
