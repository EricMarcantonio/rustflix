//! Streamed, resumable transfer of one file into a `.part` file, promoted atomically.
//!
//! Non-negotiable rules (ADR-0004, `docs/DOWNLOADS.md`):
//!
//! * the body is streamed in bounded chunks straight into the destination file — the whole body
//!   is never buffered;
//! * resuming sends `Range: bytes=<len>-` and is accepted **only** for a `206` carrying a
//!   parsable `Content-Range: bytes <start>-<end>/<total>` with `start == len` and a `total`
//!   equal to the previously declared length; everything else truncates and restarts at 0;
//! * promotion is a single `rename` after the length validates;
//! * the only paths written are the caller-provided `.part` path and its final name;
//! * cancellation is honoured between chunks, applies a [`CancelBehaviour`] to the `.part` file
//!   and always reports [`DownloadError::Cancelled`];
//! * nothing here logs, formats or returns the bearer token, and URLs in errors are redacted.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use reqwest::{Client, Response, StatusCode};
use rustflix_domain::{DownloadProgress, ResumePolicy};
use tokio::fs::{File, OpenOptions};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::cancel::CancelToken;
use crate::error::DownloadError;
use crate::progress::{ProgressThrottle, SpeedMeter};
use crate::redact;

/// Upper bound on the bytes the writer ever holds in memory at once (~64 KiB).
///
/// Every chunk `reqwest` hands out is written to the `.part` file immediately instead of being
/// buffered: a pause or a cancel must leave the bytes that already arrived on disk, and memory
/// stays bounded no matter how large the file is.
pub const CHUNK_SIZE: usize = 64 * 1024;

/// Everything a transfer needs to issue its request.
#[derive(Clone)]
pub struct DownloadRequest {
    /// Already-resolved item URL. May carry a token in its query string; never logged verbatim.
    pub url: Url,
    /// Bearer token for the request. Never logged, never rendered in errors or `Debug`.
    pub bearer_token: Option<String>,
    /// Length advertised by an earlier response (`Content-Length`, media source size, …). When
    /// present the final `.part` length must match it exactly.
    pub expected_total_bytes: Option<u64>,
    /// Extra request headers (e.g. `X-Emby-Token`). Never logged.
    pub headers: Vec<(String, String)>,
}

impl DownloadRequest {
    /// Request without a token, headers or declared length.
    pub fn new(url: Url) -> Self {
        Self {
            url,
            bearer_token: None,
            expected_total_bytes: None,
            headers: Vec::new(),
        }
    }
}

impl fmt::Debug for DownloadRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DownloadRequest")
            .field("url", &redact::url(&self.url))
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| redact::REDACTED),
            )
            .field("expected_total_bytes", &self.expected_total_bytes)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// What happens to the `.part` file when a transfer observes cancellation.
///
/// Pausing keeps the partial file so a later resume can continue; cancelling discards it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CancelBehaviour {
    /// Leave the `.part` file on disk (pause).
    KeepPart,
    /// Delete the `.part` file (cancel, remove). The default for [`transfer`].
    #[default]
    DeletePart,
}

/// Result of a successful transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferOutcome {
    /// Final path the `.part` file was promoted to.
    pub file_path: PathBuf,
    /// Size of the promoted file (bytes on disk, including any resumed prefix).
    pub bytes_written: u64,
}

/// Observable steps of one transfer, in emission order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferEvent {
    /// The request is about to stream, starting from `resuming_from` bytes.
    Started { resuming_from: u64 },
    /// Byte counter update; already throttled by the transfer.
    Progress(DownloadProgress),
    /// The body ended and the length is being verified before promotion.
    Validating,
    /// The `.part` file was renamed to its final name.
    Promoted { file_path: PathBuf, bytes: u64 },
}

/// Transfers `request` into `part_path` and promotes it to `final_path`.
///
/// Cancellation deletes the `.part` file, which is what "cancel" means in the queue. Use
/// [`transfer_with_cancel_behaviour`] with [`CancelBehaviour::KeepPart`] to pause instead.
pub async fn transfer(
    client: &Client,
    request: &DownloadRequest,
    part_path: &Path,
    final_path: &Path,
    resume: ResumePolicy,
    on_event: impl FnMut(TransferEvent) + Send,
    cancel: &CancelToken,
) -> Result<TransferOutcome, DownloadError> {
    transfer_with_cancel_behaviour(
        client,
        request,
        part_path,
        final_path,
        resume,
        CancelBehaviour::DeletePart,
        on_event,
        cancel,
    )
    .await
}

/// Same as [`transfer`] with an explicit [`CancelBehaviour`].
#[allow(clippy::too_many_arguments)] // mirrors the transfer contract; grouping adds noise
pub async fn transfer_with_cancel_behaviour(
    client: &Client,
    request: &DownloadRequest,
    part_path: &Path,
    final_path: &Path,
    resume: ResumePolicy,
    cancel_behaviour: CancelBehaviour,
    mut on_event: impl FnMut(TransferEvent) + Send,
    cancel: &CancelToken,
) -> Result<TransferOutcome, DownloadError> {
    let redacted_url = redact::url(&request.url);

    if let Some(parent) = part_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| DownloadError::io(parent, error))?;
        }
    }

    if cancel.is_cancelled() {
        return Err(abort(part_path, cancel_behaviour).await);
    }

    let existing = part_length(part_path).await;
    let mut offset = if resume == ResumePolicy::ResumeIfPossible {
        existing
    } else {
        0
    };
    let mut declared_total = request.expected_total_bytes;
    let mut response: Option<Response> = None;

    if offset > 0 {
        let attempt = send(client, request, &redacted_url, Some(offset)).await?;
        match classify_resume(&attempt, offset, declared_total, &redacted_url)? {
            ResumeOutcome::Accepted { total } => {
                declared_total = Some(total);
                response = Some(attempt);
            }
            // A `200` means the server ignored the range: keep the body and rewrite from zero.
            ResumeOutcome::Ignored { total } => {
                declared_total = declared_total.or(total);
                offset = 0;
                response = Some(attempt);
            }
            // `416`, malformed or mismatched `Content-Range`: drop the body, ask again.
            ResumeOutcome::Rejected => offset = 0,
        }
    }

    let response = match response {
        Some(response) => response,
        None => {
            let fresh = send(client, request, &redacted_url, None).await?;
            let status = fresh.status();
            if !status.is_success() {
                return Err(DownloadError::http_status(status.as_u16(), redacted_url));
            }
            declared_total = declared_total.or_else(|| content_length(&fresh));
            fresh
        }
    };

    on_event(TransferEvent::Started {
        resuming_from: offset,
    });

    // `File::create` truncates, `append` never rewinds: the two cases never mix.
    let mut file = open_for(part_path, offset).await?;
    let mut response = response;

    let context = StreamContext {
        part_path,
        redacted_url: &redacted_url,
        total: declared_total,
        offset,
    };
    let written = match stream_body(&mut response, &mut file, &context, &mut on_event, cancel).await
    {
        Ok(written) => written,
        Err(error) => return Err(abort_on_error(part_path, cancel_behaviour, error).await),
    };
    let _ = written;

    file.flush()
        .await
        .map_err(|error| DownloadError::io(part_path, error))?;
    drop(file);

    let actual = part_length(part_path).await;
    on_event(TransferEvent::Validating);

    if let Some(expected) = context.total.or(declared_total) {
        if actual != expected {
            // Keep the `.part` file: a retry can resume it (ADR-0004).
            return Err(DownloadError::SizeMismatch { expected, actual });
        }
    }

    tokio::fs::rename(part_path, final_path)
        .await
        .map_err(|error| DownloadError::io(part_path, error))?;

    on_event(TransferEvent::Promoted {
        file_path: final_path.to_path_buf(),
        bytes: actual,
    });

    Ok(TransferOutcome {
        file_path: final_path.to_path_buf(),
        bytes_written: actual,
    })
}

/// Everything the streaming loop needs to know about where it writes.
struct StreamContext<'a> {
    part_path: &'a Path,
    redacted_url: &'a str,
    total: Option<u64>,
    offset: u64,
}

/// Streams the body into `file`, returning the number of bytes written in this run.
async fn stream_body(
    response: &mut Response,
    file: &mut File,
    context: &StreamContext<'_>,
    on_event: &mut (impl FnMut(TransferEvent) + Send),
    cancel: &CancelToken,
) -> Result<u64, DownloadError> {
    let mut meter = SpeedMeter::default();
    let mut throttle = ProgressThrottle::default();
    let mut written: u64 = 0;

    loop {
        let chunk = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(DownloadError::Cancelled),
            chunk = response.chunk() => chunk.map_err(|source| DownloadError::Http {
                url: context.redacted_url.to_owned(),
                source,
            })?,
        };

        let Some(chunk) = chunk else { break };
        if chunk.is_empty() {
            continue;
        }

        written += chunk.len() as u64;
        let downloaded = context.offset + written;
        if let Some(total) = context.total {
            if downloaded > total {
                return Err(DownloadError::TooLarge {
                    expected: total,
                    actual: downloaded,
                });
            }
        }

        file.write_all(&chunk)
            .await
            .map_err(|error| DownloadError::io(context.part_path, error))?;

        let now = Instant::now();
        if throttle.should_emit(now) {
            on_event(TransferEvent::Progress(meter.progress(
                now,
                downloaded,
                context.total,
            )));
        }
    }

    let downloaded = context.offset + written;
    if let Some(total) = context.total {
        if downloaded != total {
            return Err(DownloadError::SizeMismatch {
                expected: total,
                actual: downloaded,
            });
        }
    }
    on_event(TransferEvent::Progress(meter.progress(
        Instant::now(),
        downloaded,
        context.total,
    )));

    Ok(written)
}

/// Outcome of probing the server with a `Range` request.
enum ResumeOutcome {
    /// `206` with a `Content-Range` that matches the local `.part` file.
    Accepted { total: u64 },
    /// `200`: the server ignored the range and is sending the whole file.
    Ignored { total: Option<u64> },
    /// Anything else: discard the response and start from zero.
    Rejected,
}

fn classify_resume(
    response: &Response,
    offset: u64,
    expected_total: Option<u64>,
    redacted_url: &str,
) -> Result<ResumeOutcome, DownloadError> {
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let Some(range) = content_range(response) else {
                return Ok(ResumeOutcome::Rejected);
            };
            let start_matches = range.start == offset;
            let total_matches = expected_total.is_none_or(|expected| expected == range.total);
            if start_matches && total_matches {
                Ok(ResumeOutcome::Accepted { total: range.total })
            } else {
                Ok(ResumeOutcome::Rejected)
            }
        }
        StatusCode::OK => Ok(ResumeOutcome::Ignored {
            total: content_length(response),
        }),
        StatusCode::RANGE_NOT_SATISFIABLE => Ok(ResumeOutcome::Rejected),
        // Real failures are reported, never silently restarted.
        status if status.is_success() => Ok(ResumeOutcome::Rejected),
        status => Err(DownloadError::http_status(
            status.as_u16(),
            redacted_url.to_owned(),
        )),
    }
}

/// A parsed `Content-Range: bytes <start>-<end>/<total>` header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ByteRange {
    start: u64,
    end: u64,
    total: u64,
}

fn content_range(response: &Response) -> Option<ByteRange> {
    let raw = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    parse_content_range(raw).ok()
}

/// Parses `bytes <start>-<end>/<total>`. `*` for the total is rejected: a resume decision needs
/// the length the server believes the file has (ADR-0004).
fn parse_content_range(raw: &str) -> Result<ByteRange, DownloadError> {
    let value = raw.trim();
    let malformed = |reason: &str| DownloadError::MalformedRange {
        value: raw.to_owned(),
        reason: reason.to_owned(),
    };

    let rest = value
        .strip_prefix("bytes")
        .or_else(|| value.strip_prefix("Bytes"))
        .ok_or_else(|| malformed("missing `bytes` unit"))?
        .trim_start();

    let (range, total) = rest
        .split_once('/')
        .ok_or_else(|| malformed("missing `/total`"))?;
    let (start, end) = range
        .split_once('-')
        .ok_or_else(|| malformed("missing `<start>-<end>`"))?;

    let start = start
        .trim()
        .parse::<u64>()
        .map_err(|_| malformed("unparsable start"))?;
    let end = end
        .trim()
        .parse::<u64>()
        .map_err(|_| malformed("unparsable end"))?;
    let total = total
        .trim()
        .parse::<u64>()
        .map_err(|_| malformed("unparsable total (or `*`)"))?;

    if start > end {
        return Err(malformed("start is greater than end"));
    }
    if end >= total {
        return Err(malformed("end is not below total"));
    }

    Ok(ByteRange { start, end, total })
}

fn content_length(response: &Response) -> Option<u64> {
    response
        .headers()
        .get(CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

async fn send(
    client: &Client,
    request: &DownloadRequest,
    redacted_url: &str,
    range_from: Option<u64>,
) -> Result<Response, DownloadError> {
    let mut builder = client.get(request.url.clone());
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if let Some(token) = request.bearer_token.as_deref() {
        builder = builder.bearer_auth(token);
    }
    if let Some(offset) = range_from {
        builder = builder.header(RANGE, format!("bytes={offset}-"));
    }
    builder.send().await.map_err(|source| DownloadError::Http {
        url: redacted_url.to_owned(),
        source,
    })
}

async fn part_length(part_path: &Path) -> u64 {
    tokio::fs::metadata(part_path)
        .await
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

async fn open_for(part_path: &Path, offset: u64) -> Result<File, DownloadError> {
    if offset == 0 {
        File::create(part_path)
            .await
            .map_err(|error| DownloadError::io(part_path, error))
    } else {
        OpenOptions::new()
            .append(true)
            .open(part_path)
            .await
            .map_err(|error| DownloadError::io(part_path, error))
    }
}

/// Applies the cancel policy and returns the error to propagate.
async fn abort(part_path: &Path, behaviour: CancelBehaviour) -> DownloadError {
    if behaviour == CancelBehaviour::DeletePart {
        match tokio::fs::remove_file(part_path).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(
                    path = %part_path.display(),
                    %error,
                    "could not delete the partial download after cancellation"
                );
            }
        }
    }
    DownloadError::Cancelled
}

/// Cancellation is the only error that touches the `.part` file: everything else keeps it for a
/// later resume.
async fn abort_on_error(
    part_path: &Path,
    behaviour: CancelBehaviour,
    error: DownloadError,
) -> DownloadError {
    if matches!(error, DownloadError::Cancelled) {
        abort(part_path, behaviour).await
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_server::{MockResponse, MockServer};
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    const BODY: &[u8] = b"hello world";

    /// Shared event sink, so a test can read what the `FnMut` closure collected.
    type EventSink = Arc<Mutex<Vec<TransferEvent>>>;

    fn event_sink() -> (EventSink, impl FnMut(TransferEvent) + Send) {
        let sink: EventSink = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&sink);
        let closure = move |event: TransferEvent| {
            writer.lock().expect("event sink").push(event);
        };
        (sink, closure)
    }

    fn collected(sink: &EventSink) -> Vec<TransferEvent> {
        sink.lock().expect("events").clone()
    }

    struct Fixture {
        dir: TempDir,
        server: MockServer,
        client: Client,
    }

    impl Fixture {
        async fn new(script: Vec<MockResponse>) -> Self {
            Self {
                dir: TempDir::new().expect("temp dir"),
                server: MockServer::start(script).await,
                client: Client::new(),
            }
        }

        fn part_path(&self) -> PathBuf {
            self.dir.path().join("payload.part")
        }

        fn final_path(&self) -> PathBuf {
            self.dir.path().join("payload.mkv")
        }

        fn request(&self, expected_total_bytes: Option<u64>) -> DownloadRequest {
            DownloadRequest {
                url: self.server.url("/Items/abc/Download"),
                bearer_token: Some("secret-token".to_owned()),
                expected_total_bytes,
                headers: vec![("X-Test".to_owned(), "1".to_owned())],
            }
        }

        fn seed_part(&self, bytes: &[u8]) {
            std::fs::write(self.part_path(), bytes).expect("seed part file");
        }

        fn part_exists(&self) -> bool {
            self.part_path().exists()
        }

        fn read_final(&self) -> Vec<u8> {
            std::fs::read(self.final_path()).expect("final file")
        }
    }

    #[tokio::test]
    async fn full_download_streams_promotes_and_reports_progress() {
        let fixture = Fixture::new(vec![MockResponse::ok(BODY)]).await;
        let (sink, closure) = event_sink();

        let outcome = transfer(
            &fixture.client,
            &fixture.request(Some(BODY.len() as u64)),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            closure,
            &CancelToken::new(),
        )
        .await
        .expect("transfer succeeds");

        assert_eq!(outcome.file_path, fixture.final_path());
        assert_eq!(outcome.bytes_written, BODY.len() as u64);
        assert_eq!(fixture.read_final(), BODY);
        assert!(!fixture.part_exists(), ".part must be renamed away");

        let events = collected(&sink);
        assert_eq!(
            events.first(),
            Some(&TransferEvent::Started { resuming_from: 0 })
        );
        assert!(events.contains(&TransferEvent::Validating));
        assert_eq!(
            events.last(),
            Some(&TransferEvent::Promoted {
                file_path: fixture.final_path(),
                bytes: BODY.len() as u64,
            })
        );

        let progress: Vec<&DownloadProgress> = events
            .iter()
            .filter_map(|event| match event {
                TransferEvent::Progress(progress) => Some(progress),
                _ => None,
            })
            .collect();
        assert!(!progress.is_empty(), "progress must be reported");
        let mut previous = 0;
        for sample in progress {
            assert!(
                sample.downloaded_bytes >= previous,
                "progress went backwards"
            );
            assert_eq!(sample.total_bytes, Some(BODY.len() as u64));
            previous = sample.downloaded_bytes;
        }
        assert_eq!(previous, BODY.len() as u64);
    }

    #[tokio::test]
    async fn progress_is_monotonic_for_a_multi_chunk_body() {
        let body: Vec<u8> = (0..8192u32).map(|index| (index % 251) as u8).collect();
        let fixture = Fixture::new(vec![MockResponse::ok(body.clone()).chunked(512, 0)]).await;
        let (sink, closure) = event_sink();

        let outcome = transfer(
            &fixture.client,
            &fixture.request(None),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            closure,
            &CancelToken::new(),
        )
        .await
        .expect("transfer succeeds");
        assert_eq!(outcome.bytes_written, body.len() as u64);

        let downloaded: Vec<u64> = collected(&sink)
            .iter()
            .filter_map(|event| match event {
                TransferEvent::Progress(progress) => Some(progress.downloaded_bytes),
                _ => None,
            })
            .collect();
        assert!(downloaded.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(downloaded.last().copied(), Some(body.len() as u64));
    }

    #[tokio::test]
    async fn valid_partial_content_resumes_from_the_part_length() {
        let fixture = Fixture::new(vec![MockResponse::ok(&BODY[5..])
            .with_status(206)
            .header("Content-Range", "bytes 5-10/11")])
        .await;
        fixture.seed_part(&BODY[..5]);

        let outcome = transfer(
            &fixture.client,
            &fixture.request(Some(BODY.len() as u64)),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("resumed transfer succeeds");

        assert_eq!(outcome.bytes_written, BODY.len() as u64);
        assert_eq!(fixture.read_final(), BODY);
        let requests = fixture.server.requests();
        assert_eq!(requests.len(), 1, "a good resume must not re-request");
        assert_eq!(requests[0].header("range"), Some("bytes=5-"));
    }

    #[tokio::test]
    async fn wrong_content_range_start_restarts_from_zero() {
        let fixture = Fixture::new(vec![
            MockResponse::ok(BODY)
                .with_status(206)
                .header("Content-Range", "bytes 0-10/11"),
            MockResponse::ok(BODY),
        ])
        .await;
        fixture.seed_part(&BODY[..5]);

        let outcome = transfer(
            &fixture.client,
            &fixture.request(Some(BODY.len() as u64)),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("restart succeeds");

        assert_eq!(outcome.bytes_written, BODY.len() as u64);
        assert_eq!(fixture.read_final(), BODY);
        assert_eq!(fixture.server.request_count(), 2);
    }

    #[tokio::test]
    async fn malformed_content_range_restarts_from_zero() {
        let fixture = Fixture::new(vec![
            MockResponse::ok(BODY)
                .with_status(206)
                .header("Content-Range", "bytes nonsense"),
            MockResponse::ok(BODY),
        ])
        .await;
        fixture.seed_part(&BODY[..5]);

        transfer(
            &fixture.client,
            &fixture.request(None),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("restart succeeds");

        assert_eq!(fixture.read_final(), BODY);
        assert_eq!(fixture.server.request_count(), 2);
    }

    #[tokio::test]
    async fn mismatched_total_restarts_from_zero() {
        let fixture = Fixture::new(vec![
            MockResponse::ok(BODY)
                .with_status(206)
                .header("Content-Range", "bytes 5-10/999"),
            MockResponse::ok(BODY),
        ])
        .await;
        fixture.seed_part(&BODY[..5]);

        transfer(
            &fixture.client,
            &fixture.request(Some(BODY.len() as u64)),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("restart succeeds");

        assert_eq!(fixture.read_final(), BODY);
        assert_eq!(fixture.server.request_count(), 2);
    }

    #[tokio::test]
    async fn http_416_restarts_from_zero() {
        let fixture = Fixture::new(vec![MockResponse::new(416), MockResponse::ok(BODY)]).await;
        fixture.seed_part(BODY);

        transfer(
            &fixture.client,
            &fixture.request(Some(BODY.len() as u64)),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("restart succeeds");

        assert_eq!(fixture.read_final(), BODY);
        assert_eq!(fixture.server.request_count(), 2);
    }

    #[tokio::test]
    async fn a_200_response_to_a_range_request_restarts_without_a_second_request() {
        let fixture = Fixture::new(vec![MockResponse::ok(BODY)]).await;
        fixture.seed_part(&BODY[..5]);

        transfer(
            &fixture.client,
            &fixture.request(None),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("restart succeeds");

        assert_eq!(fixture.read_final(), BODY);
        assert_eq!(
            fixture.server.request_count(),
            1,
            "a 200 body is already the whole file"
        );
    }

    #[tokio::test]
    async fn restart_policy_never_sends_a_range_header() {
        let fixture = Fixture::new(vec![MockResponse::ok(BODY)]).await;
        fixture.seed_part(b"stale");

        transfer(
            &fixture.client,
            &fixture.request(None),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::Restart,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("restart succeeds");

        assert_eq!(fixture.read_final(), BODY);
        let requests = fixture.server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].header("range"), None);
    }

    #[tokio::test]
    async fn declared_length_mismatch_fails_without_promoting() {
        let fixture = Fixture::new(vec![MockResponse::ok(BODY).without_content_length()]).await;

        let error = transfer(
            &fixture.client,
            &fixture.request(Some(4096)),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect_err("length mismatch must fail");

        assert!(matches!(
            error,
            DownloadError::SizeMismatch {
                expected: 4096,
                actual: 11
            }
        ));
        assert!(!fixture.final_path().exists(), "must not promote");
        assert_eq!(
            std::fs::read(fixture.part_path()).expect("part kept for retry"),
            BODY
        );
    }

    #[tokio::test]
    async fn http_status_errors_are_reported_with_a_redacted_url() {
        let fixture = Fixture::new(vec![MockResponse::new(403)]).await;

        let error = transfer(
            &fixture.client,
            &fixture.request(None),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect_err("403 must fail");

        let message = error.to_string();
        assert!(message.contains("403"), "{message}");
        assert!(!message.contains("secret-token"), "{message}");
        assert!(!message.contains("X-Test"), "{message}");
        assert!(!fixture.final_path().exists());
        assert!(!fixture.part_exists());
    }

    #[tokio::test]
    async fn cancel_deletes_the_part_file() {
        let fixture = slow_fixture().await;
        let cancel = CancelToken::new();

        let attempt = spawn_transfer(&fixture, CancelBehaviour::DeletePart, cancel.clone()).await;
        wait_for_partial_bytes(&fixture).await;
        cancel.cancel();
        let error = attempt.await.expect("task joins").expect_err("cancelled");

        assert!(matches!(error, DownloadError::Cancelled));
        assert!(!fixture.part_exists(), "cancel deletes the .part file");
        assert!(!fixture.final_path().exists());
    }

    #[tokio::test]
    async fn cancel_keeps_the_part_file_when_pausing() {
        let fixture = slow_fixture().await;
        let cancel = CancelToken::new();

        let attempt = spawn_transfer(&fixture, CancelBehaviour::KeepPart, cancel.clone()).await;
        wait_for_partial_bytes(&fixture).await;
        cancel.cancel();
        let error = attempt.await.expect("task joins").expect_err("cancelled");

        assert!(matches!(error, DownloadError::Cancelled));
        let kept = std::fs::read(fixture.part_path()).expect("partial file kept");
        assert!(!kept.is_empty(), "at least one chunk should be on disk");
        assert!(!fixture.final_path().exists());
    }

    /// Waits until at least one chunk is on disk, so cancellation is observed mid-transfer
    /// instead of before the request even started.
    async fn wait_for_partial_bytes(fixture: &Fixture) {
        for _ in 0..200 {
            let written = std::fs::metadata(fixture.part_path())
                .map(|meta| meta.len())
                .unwrap_or(0);
            if written > 0 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("the transfer never wrote a chunk");
    }

    async fn slow_fixture() -> Fixture {
        let body: Vec<u8> = vec![7u8; 32 * 1024];
        Fixture::new(vec![MockResponse::ok(body).chunked(1024, 25)]).await
    }

    async fn spawn_transfer(
        fixture: &Fixture,
        behaviour: CancelBehaviour,
        cancel: CancelToken,
    ) -> tokio::task::JoinHandle<Result<TransferOutcome, DownloadError>> {
        let client = fixture.client.clone();
        let request = fixture.request(None);
        let part = fixture.part_path();
        let final_path = fixture.final_path();
        tokio::spawn(async move {
            transfer_with_cancel_behaviour(
                &client,
                &request,
                &part,
                &final_path,
                ResumePolicy::ResumeIfPossible,
                behaviour,
                |_event| {},
                &cancel,
            )
            .await
        })
    }

    #[test]
    fn content_range_parsing_table() {
        let parsed = parse_content_range("bytes 5-10/11").expect("valid");
        assert_eq!(
            parsed,
            ByteRange {
                start: 5,
                end: 10,
                total: 11
            }
        );
        assert_eq!(
            parse_content_range("  BYTES 0-0/1 ").err().map(|_| ()),
            Some(()),
            "unit is case-sensitive on purpose"
        );
        assert_eq!(
            parse_content_range("Bytes 0-0/1").expect("mixed case accepted"),
            ByteRange {
                start: 0,
                end: 0,
                total: 1
            }
        );
        for raw in [
            "",
            "bytes",
            "bytes 5-10",
            "bytes 5-10/*",
            "bytes a-b/c",
            "bytes 10-5/20",
            "bytes 5-10/10",
            "items 5-10/11",
        ] {
            assert!(
                parse_content_range(raw).is_err(),
                "{raw:?} should be malformed"
            );
        }
    }

    #[test]
    fn debug_output_never_contains_the_token() {
        let request = DownloadRequest {
            url: Url::parse("https://jelly.test/Items/1/Download?api_key=leaky").expect("url"),
            bearer_token: Some("top-secret".to_owned()),
            expected_total_bytes: Some(10),
            headers: vec![("X-Emby-Token".to_owned(), "also-secret".to_owned())],
        };
        let rendered = format!("{request:?}");
        assert!(!rendered.contains("top-secret"), "{rendered}");
        assert!(!rendered.contains("also-secret"), "{rendered}");
        assert!(!rendered.contains("leaky"), "{rendered}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
    }

    #[tokio::test]
    async fn missing_destination_directory_is_created() {
        let dir = TempDir::new().expect("temp dir");
        let nested = dir.path().join("nested").join("deeper");
        let fixture = Fixture::new(vec![MockResponse::ok(BODY)]).await;

        transfer(
            &fixture.client,
            &fixture.request(Some(BODY.len() as u64)),
            &nested.join("payload.part"),
            &nested.join("payload.mkv"),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("transfer creates the directory");

        assert_eq!(
            std::fs::read(nested.join("payload.mkv")).expect("file"),
            BODY
        );
        assert_eq!(fixture.server.request_count(), 1);
    }

    #[tokio::test]
    async fn delay_between_chunks_is_tolerated() {
        // Guards the streaming loop against assuming a single-chunk body.
        let body = vec![1u8; 4096];
        let fixture = Fixture::new(vec![MockResponse::ok(body.clone()).chunked(512, 1)]).await;
        let outcome = transfer(
            &fixture.client,
            &fixture.request(None),
            &fixture.part_path(),
            &fixture.final_path(),
            ResumePolicy::ResumeIfPossible,
            |_event| {},
            &CancelToken::new(),
        )
        .await
        .expect("transfer succeeds");
        assert_eq!(outcome.bytes_written, body.len() as u64);
    }
}
