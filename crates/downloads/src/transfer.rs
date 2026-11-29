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
//! * the `.part` file is flushed **and** synced on every path — before an error is returned, and
//!   before the `rename` — so its length always equals the bytes that arrived (the resume anchor)
//!   and a promotion can never publish a file whose data is still buffered;
//! * cancellation is honoured between chunks, applies a [`CancelBehaviour`] to the `.part` file
//!   and always reports [`DownloadError::Cancelled`];
//! * nothing here logs, formats or returns the bearer token, and URLs in errors are redacted.
//!
//! One transfer is described by three objects: the [`DownloadRequest`] (peer + credentials), the
//! [`TransferTarget`] (where the bytes land) and a [`Transfer`] that binds them to a client and a
//! cancellation token. [`transfer`] is the short form for the default "cancel deletes the
//! `.part` file" policy.

use std::fmt;
use std::io;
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

/// Where a transfer writes, and whether it may continue an earlier attempt.
#[derive(Clone, Copy, Debug)]
pub struct TransferTarget<'a> {
    /// File the body streams into; deleted or kept on cancellation per [`CancelBehaviour`].
    pub part_path: &'a Path,
    /// Name the validated `.part` file is renamed to.
    pub final_path: &'a Path,
    /// Whether an existing `.part` file may be continued.
    pub resume: ResumePolicy,
}

impl<'a> TransferTarget<'a> {
    /// Target that continues an existing `.part` file whenever the server allows it.
    pub fn new(part_path: &'a Path, final_path: &'a Path) -> Self {
        Self {
            part_path,
            final_path,
            resume: ResumePolicy::ResumeIfPossible,
        }
    }

    /// Overrides the [`ResumePolicy`] for this transfer.
    pub fn resuming(mut self, resume: ResumePolicy) -> Self {
        self.resume = resume;
        self
    }
}

/// One configured transfer: peer, request, destination and cancellation policy.
///
/// Nothing runs until [`Transfer::run`] is awaited, so the configuration can be built up in
/// named steps instead of a long positional argument list.
pub struct Transfer<'a> {
    client: &'a Client,
    request: &'a DownloadRequest,
    target: TransferTarget<'a>,
    cancel_behaviour: CancelBehaviour,
    cancel: &'a CancelToken,
    redacted_url: String,
}

impl<'a> Transfer<'a> {
    /// Binds a request and its destination to a client and a cancellation token.
    ///
    /// The default cancellation policy is [`CancelBehaviour::DeletePart`], which is what
    /// "cancel" means in the queue; use [`Self::with_cancel_behaviour`] to pause instead.
    pub fn new(
        client: &'a Client,
        request: &'a DownloadRequest,
        target: TransferTarget<'a>,
        cancel: &'a CancelToken,
    ) -> Self {
        Self {
            client,
            request,
            target,
            cancel_behaviour: CancelBehaviour::DeletePart,
            cancel,
            redacted_url: redact::url(&request.url),
        }
    }

    /// Chooses what happens to the `.part` file when cancellation is observed.
    pub fn with_cancel_behaviour(mut self, behaviour: CancelBehaviour) -> Self {
        self.cancel_behaviour = behaviour;
        self
    }

    /// Streams the body into `target.part_path`, validates the length and promotes the file.
    ///
    /// The body result never short-circuits the finalise step: the `.part` file is flushed and
    /// synced exactly once after the loop, on success and on failure alike, and only then is the
    /// body error propagated. A finalise failure is itself an error — a `.part` the OS may not
    /// hold is never reported as a success.
    ///
    /// Every failure except [`DownloadError::Cancelled`] keeps the `.part` file for a later
    /// resume; cancellation applies the [`CancelBehaviour`].
    pub async fn run<F>(self, mut on_event: F) -> Result<TransferOutcome, DownloadError>
    where
        F: FnMut(TransferEvent) + Send,
    {
        self.ensure_parent_dir().await?;

        if self.cancel.is_cancelled() {
            return Err(self.abort().await);
        }

        let inbound = self.open_inbound().await?;
        on_event(TransferEvent::Started {
            resuming_from: inbound.offset,
        });

        // `File::create` truncates, `append` never rewinds: the two cases never mix.
        let mut file = open_for(self.target.part_path, inbound.offset).await?;
        let context = StreamContext {
            part_path: self.target.part_path,
            total: inbound.total,
            offset: inbound.offset,
        };
        let mut response = inbound.response;

        // The body result must never `?` past the finalise step below: `tokio::fs::File` copies
        // every write into an internal buffer and returns `Ready` as soon as the blocking task is
        // spawned, so bytes can still be in flight when a write "completes". Dropping the file on
        // the error path loses them and leaves a `.part` that is shorter than the bytes that
        // arrived — and the `.part` length is the resume anchor (ADR-0004). Finalise exactly once,
        // on success and on failure alike, before any outcome is reported.
        let body_result = self
            .stream_body(&mut response, &mut file, &context, &mut on_event)
            .await;
        let finalised = finalise(&mut file, self.target.part_path).await;
        drop(file);

        match (body_result, finalised) {
            (Ok(()), Ok(())) => self.promote(context.total, &mut on_event).await,
            // A failed flush is a failed download: never report success for a `.part` that the
            // OS may not hold.
            (Ok(()), Err(error)) => Err(error),
            (Err(error), Ok(())) => Err(self.abort_on_error(error).await),
            (Err(error), Err(finalise_error)) => {
                // The body error is the cause the caller needs; the failed finalise is recorded
                // rather than swallowed, and the `.part` file is kept for a resume either way.
                tracing::warn!(
                    path = %self.target.part_path.display(),
                    %finalise_error,
                    "could not finalise the partial download after a failed transfer"
                );
                Err(self.abort_on_error(error).await)
            }
        }
    }

    /// Creates the directory that holds the `.part` file when it does not exist yet.
    async fn ensure_parent_dir(&self) -> Result<(), DownloadError> {
        let Some(parent) = self.target.part_path.parent() else {
            return Ok(());
        };
        if parent.as_os_str().is_empty() {
            return Ok(());
        }
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| DownloadError::io(parent, error))
    }

    /// Opens the body, resuming from the local `.part` length when the server agrees to it.
    async fn open_inbound(&self) -> Result<Inbound, DownloadError> {
        let resume_from = match self.target.resume {
            ResumePolicy::ResumeIfPossible => part_length(self.target.part_path).await,
            ResumePolicy::Restart => 0,
        };
        if resume_from == 0 {
            return self.request_fresh().await;
        }

        let attempt = self.send(Some(resume_from)).await?;
        match self.classify_resume(&attempt, resume_from)? {
            ResumeOutcome::Accepted { total } => Ok(Inbound {
                response: attempt,
                offset: resume_from,
                total: Some(total),
            }),
            // A `200` means the server ignored the range: keep the body and rewrite from zero.
            ResumeOutcome::Ignored { total } => Ok(Inbound {
                response: attempt,
                offset: 0,
                total: self.request.expected_total_bytes.or(total),
            }),
            // `416`, malformed or mismatched `Content-Range`: drop the body, ask again.
            ResumeOutcome::Rejected => self.request_fresh().await,
        }
    }

    /// Requests the whole file, without a `Range` header.
    async fn request_fresh(&self) -> Result<Inbound, DownloadError> {
        let response = self.send(None).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(DownloadError::http_status(
                status.as_u16(),
                self.redacted_url.clone(),
            ));
        }
        let total = self
            .request
            .expected_total_bytes
            .or_else(|| content_length(&response));
        Ok(Inbound {
            response,
            offset: 0,
            total,
        })
    }

    /// Streams the body into `file`, reporting throttled progress as it goes.
    async fn stream_body<F>(
        &self,
        response: &mut Response,
        file: &mut File,
        context: &StreamContext<'_>,
        on_event: &mut F,
    ) -> Result<(), DownloadError>
    where
        F: FnMut(TransferEvent) + Send,
    {
        let mut meter = SpeedMeter::default();
        let mut throttle = ProgressThrottle::default();
        let mut written: u64 = 0;

        while let Some(chunk) = self.next_chunk(response).await? {
            let chunk = chunk.as_ref();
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

            file.write_all(chunk)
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

        Ok(())
    }

    /// Waits for the next body chunk, or `None` once the body ended.
    ///
    /// Cancellation wins over an already-available chunk (`biased`), so a paused download stops
    /// between chunks instead of after the next one.
    async fn next_chunk(
        &self,
        response: &mut Response,
    ) -> Result<Option<impl AsRef<[u8]>>, DownloadError> {
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Err(DownloadError::Cancelled),
            chunk = response.chunk() => chunk.map_err(|source| DownloadError::Http {
                url: self.redacted_url.clone(),
                source,
            }),
        }
    }

    /// Verifies the on-disk length and renames the `.part` file into place.
    async fn promote<F>(
        &self,
        expected: Option<u64>,
        on_event: &mut F,
    ) -> Result<TransferOutcome, DownloadError>
    where
        F: FnMut(TransferEvent) + Send,
    {
        let actual = part_length(self.target.part_path).await;
        on_event(TransferEvent::Validating);

        if let Some(expected) = expected {
            if actual != expected {
                // Keep the `.part` file: a retry can resume it (ADR-0004).
                return Err(DownloadError::SizeMismatch { expected, actual });
            }
        }

        tokio::fs::rename(self.target.part_path, self.target.final_path)
            .await
            .map_err(|error| DownloadError::io(self.target.part_path, error))?;

        on_event(TransferEvent::Promoted {
            file_path: self.target.final_path.to_path_buf(),
            bytes: actual,
        });

        Ok(TransferOutcome {
            file_path: self.target.final_path.to_path_buf(),
            bytes_written: actual,
        })
    }

    /// Sends the request, optionally asking for everything from `range_from` onwards.
    async fn send(&self, range_from: Option<u64>) -> Result<Response, DownloadError> {
        let mut builder = self.client.get(self.request.url.clone());
        for (name, value) in &self.request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(token) = self.request.bearer_token.as_deref() {
            builder = builder.bearer_auth(token);
        }
        if let Some(offset) = range_from {
            builder = builder.header(RANGE, format!("bytes={offset}-"));
        }
        builder.send().await.map_err(|source| DownloadError::Http {
            url: self.redacted_url.clone(),
            source,
        })
    }

    /// Decides whether a response to a `Range` request may be appended to the `.part` file.
    fn classify_resume(
        &self,
        response: &Response,
        offset: u64,
    ) -> Result<ResumeOutcome, DownloadError> {
        match response.status() {
            StatusCode::PARTIAL_CONTENT => {
                let Some(range) = content_range(response) else {
                    return Ok(ResumeOutcome::Rejected);
                };
                let start_matches = range.start == offset;
                let expected = self.request.expected_total_bytes;
                let total_matches = expected.is_none_or(|expected| expected == range.total);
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
                self.redacted_url.clone(),
            )),
        }
    }

    /// Applies the cancel policy and returns the error to propagate.
    async fn abort(&self) -> DownloadError {
        if self.cancel_behaviour == CancelBehaviour::DeletePart {
            match tokio::fs::remove_file(self.target.part_path).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(
                        path = %self.target.part_path.display(),
                        %error,
                        "could not delete the partial download after cancellation"
                    );
                }
            }
        }
        DownloadError::Cancelled
    }

    /// Cancellation is the only error that touches the `.part` file: everything else keeps it for
    /// a later resume.
    async fn abort_on_error(&self, error: DownloadError) -> DownloadError {
        if matches!(error, DownloadError::Cancelled) {
            self.abort().await
        } else {
            error
        }
    }
}

/// Transfers `request` into `target.part_path` and promotes it to `target.final_path`.
///
/// Cancellation deletes the `.part` file, which is what "cancel" means in the queue. Build a
/// [`Transfer`] with [`CancelBehaviour::KeepPart`] to pause instead.
pub async fn transfer(
    client: &Client,
    request: &DownloadRequest,
    target: TransferTarget<'_>,
    cancel: &CancelToken,
    on_event: impl FnMut(TransferEvent) + Send,
) -> Result<TransferOutcome, DownloadError> {
    Transfer::new(client, request, target, cancel)
        .run(on_event)
        .await
}

/// A response that is about to be streamed, plus the offset and total it settled on.
struct Inbound {
    response: Response,
    offset: u64,
    total: Option<u64>,
}

/// Everything the streaming loop needs to know about where it writes.
struct StreamContext<'a> {
    part_path: &'a Path,
    total: Option<u64>,
    offset: u64,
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

/// Pushes every buffered byte of the `.part` file to the OS and then to stable storage.
///
/// `flush` is what waits for the blocking write a `tokio::fs::File` deferred; `sync_all` is what
/// makes the length survive a crash in the window before the `rename`, so promotion can never
/// publish a file whose data is still only in the page cache. Both run on every path — success,
/// failure and cancellation — because the `.part` length is the resume anchor either way.
///
/// The parent directory is deliberately not synced: rename durability across a power cut is
/// outside the MVP scope (ADR-0004).
async fn finalise(file: &mut File, part_path: &Path) -> Result<(), DownloadError> {
    file.flush()
        .await
        .map_err(|error| finalise_error(part_path, "flush", error))?;
    file.sync_all()
        .await
        .map_err(|error| finalise_error(part_path, "sync", error))
}

/// Names the failed finalise step while keeping the OS error reachable as the `source`.
#[derive(Debug)]
struct FinaliseError {
    step: &'static str,
    source: io::Error,
}

impl fmt::Display for FinaliseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "could not finalise the partial download ({} failed): {}",
            self.step, self.source
        )
    }
}

impl std::error::Error for FinaliseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// A `.part` file that could not be finalised is an [`DownloadError::Io`] on that file: the
/// download did not succeed, the bytes that did arrive stay on disk for a retry, and the message
/// says which step failed. `DownloadError` itself is unchanged (public API frozen).
fn finalise_error(part_path: &Path, step: &'static str, error: io::Error) -> DownloadError {
    DownloadError::io(
        part_path,
        io::Error::new(
            error.kind(),
            FinaliseError {
                step,
                source: error,
            },
        ),
    )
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

        /// Length of the `.part` file as the OS reports it, `0` when it does not exist.
        fn part_len(&self) -> u64 {
            std::fs::metadata(self.part_path())
                .map(|metadata| metadata.len())
                .unwrap_or(0)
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            closure,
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            closure,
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::Restart),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
        assert_eq!(
            fixture.part_len(),
            BODY.len() as u64,
            "the kept .part length must be the resume offset"
        );
    }

    /// Regression for the Linux CI failure on PR #2.
    ///
    /// `tokio::fs::File` copies writes into an internal buffer and only hands them to the OS from
    /// a blocking task, so a `?` between the write loop and the flush drops bytes that already
    /// counted towards the transfer. The `.part` is the resume anchor (ADR-0004): after a
    /// `SizeMismatch` its length must equal the bytes received and its content must be exactly
    /// what the server sent. Multi-chunk on purpose — a single write that happens to finish is
    /// what hid this on macOS.
    #[tokio::test]
    async fn size_mismatch_leaves_every_received_byte_on_disk_for_resume() {
        let body: Vec<u8> = (0..128 * 1024u32).map(|i| (i % 251) as u8).collect();
        let declared = body.len() as u64 + 1024 * 1024;
        let fixture = Fixture::new(vec![MockResponse::ok(body.clone()).chunked(8 * 1024, 0)]).await;

        let error = transfer(
            &fixture.client,
            &fixture.request(Some(declared)),
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
        )
        .await
        .expect_err("an under-delivering body must fail");

        assert!(matches!(
            error,
            DownloadError::SizeMismatch {
                expected,
                actual
            } if expected == declared && actual == body.len() as u64
        ));
        assert!(!fixture.final_path().exists(), "must not promote");
        assert_eq!(
            fixture.part_len(),
            body.len() as u64,
            "every byte that arrived must be on disk when the error is returned"
        );
        assert_eq!(
            std::fs::read(fixture.part_path()).expect("part kept for retry"),
            body,
            "the kept .part must be resumable from its own length"
        );
    }

    /// The other error raised from inside the body loop: the chunk after the advertised length is
    /// never written, and the bytes that were accepted are still on disk when the error returns.
    #[tokio::test]
    async fn too_large_keeps_the_accepted_bytes_and_never_exceeds_the_declared_length() {
        // The 10 ms gap keeps the 4-byte writes in separate reads, so the chunk that crosses the
        // advertised length is the second one (same technique as the cancellation tests).
        let fixture = Fixture::new(vec![MockResponse::ok(BODY).chunked(4, 10)]).await;

        let error = transfer(
            &fixture.client,
            &fixture.request(Some(5)),
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
        )
        .await
        .expect_err("a body longer than the declared length must fail");

        assert!(matches!(
            error,
            DownloadError::TooLarge {
                expected: 5,
                actual: 8
            }
        ));
        assert!(!fixture.final_path().exists(), "must not promote");
        assert_eq!(fixture.part_len(), 4, "only the accepted chunk is written");
        assert_eq!(
            std::fs::read(fixture.part_path()).expect("part kept for retry"),
            &BODY[..4]
        );
    }

    #[tokio::test]
    async fn http_status_errors_are_reported_with_a_redacted_url() {
        let fixture = Fixture::new(vec![MockResponse::new(403)]).await;

        let error = transfer(
            &fixture.client,
            &fixture.request(None),
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            Transfer::new(
                &client,
                &request,
                TransferTarget::new(&part, &final_path),
                &cancel,
            )
            .with_cancel_behaviour(behaviour)
            .run(|_event| {})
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
            TransferTarget::new(&nested.join("payload.part"), &nested.join("payload.mkv"))
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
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
            TransferTarget::new(&fixture.part_path(), &fixture.final_path())
                .resuming(ResumePolicy::ResumeIfPossible),
            &CancelToken::new(),
            |_event| {},
        )
        .await
        .expect("transfer succeeds");
        assert_eq!(outcome.bytes_written, body.len() as u64);
    }
}
