//! The typed HTTP client.
//!
//! Design rules (see `ENDPOINTS.md` for the contract each call is verified against):
//!
//! * Every request carries the `Authorization: MediaBrowser …` header built from
//!   [`DeviceInfo`] and, when present, the access token. The Emby-era `X-Emby-*` headers and the
//!   `api_key` query parameter are never used: Ferrofin and Jellyfin 12 refuse them by default.
//! * No token is ever placed in a URL, so no URL this client builds is secret-bearing. That is
//!   what makes it safe to log request paths.
//! * Timeouts are set on the client (15 s connect, 30 s total by default) and can be tightened
//!   for tests with [`FerrofinClientBuilder::timeouts`].
//! * Redirects are followed only within the configured host, at most five hops, so a
//!   mis-configured or hostile server cannot bounce an `Authorization` header to another host.
//! * There is no `unwrap`/`expect` on any I/O or JSON path: every failure becomes an
//!   [`ApiError`].

use std::fmt;
use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION};
use reqwest::{Client, Response};
use serde::de::DeserializeOwned;
use serde::Serialize;
use url::Url;

use rustflix_domain::{
    ItemId, MediaItem, MediaSource, PlaybackMode, ServerInfo, Ticks, UserId, UserItemData,
};

use crate::convert;
use crate::device::DeviceInfo;
use crate::endpoints::{self, ItemsQuery, RouteStyle};
use crate::error::ApiError;
use crate::images::{self, ImageRequest};
use crate::paging::ItemsPage;
use crate::secrets::{ApiToken, Password};
use crate::wire;

/// Default TCP/TLS connect timeout.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Default whole-request timeout (headers plus body).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Redirect hops allowed before the chain is abandoned.
const MAX_REDIRECTS: usize = 5;
/// Container used for the `/Videos/{itemId}/stream.{container}` fallback when the server's
/// `MediaSourceInfo` did not report one. Matroska plays in every engine this app ships.
const DEFAULT_STREAM_CONTAINER: &str = "mkv";

/// Result of a successful `POST /Users/AuthenticateByName`.
///
/// `Debug` is safe to log: [`ApiToken`] prints a placeholder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthSession {
    pub token: ApiToken,
    pub user_id: UserId,
    pub user_name: String,
    /// `ServerId` as reported by the server (not the client-side profile id).
    pub server_id: Option<String>,
}

/// Reachability probe result: public system info plus whether `/System/Ping` answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerHealth {
    pub info: ServerInfo,
    pub ping_ok: bool,
}

/// Request body for `POST /Items/{itemId}/PlaybackInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackInfoQuery {
    pub user_id: UserId,
    pub start_time_ticks: Ticks,
    pub max_streaming_bitrate: Option<u32>,
    pub media_source_id: Option<String>,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
    pub enable_direct_play: Option<bool>,
    pub enable_direct_stream: Option<bool>,
    pub enable_transcoding: Option<bool>,
}

impl PlaybackInfoQuery {
    pub fn new(user_id: impl Into<UserId>) -> Self {
        Self {
            user_id: user_id.into(),
            start_time_ticks: 0,
            max_streaming_bitrate: None,
            media_source_id: None,
            audio_stream_index: None,
            subtitle_stream_index: None,
            enable_direct_play: None,
            enable_direct_stream: None,
            enable_transcoding: None,
        }
    }

    /// Resume position the server should plan for.
    pub fn at(mut self, position_ticks: Ticks) -> Self {
        self.start_time_ticks = position_ticks;
        self
    }

    pub fn with_bitrate(mut self, bitrate: u32) -> Self {
        self.max_streaming_bitrate = Some(bitrate);
        self
    }

    /// Declares what the client can decode so the server can pick direct play.
    pub fn with_direct_play(
        mut self,
        direct_play: bool,
        direct_stream: bool,
        transcode: bool,
    ) -> Self {
        self.enable_direct_play = Some(direct_play);
        self.enable_direct_stream = Some(direct_stream);
        self.enable_transcoding = Some(transcode);
        self
    }

    fn to_wire(&self) -> wire::PlaybackInfoRequest {
        wire::PlaybackInfoRequest {
            user_id: Some(self.user_id.to_string()),
            max_streaming_bitrate: self.max_streaming_bitrate.map(i64::from),
            start_time_ticks: Some(self.start_time_ticks),
            audio_stream_index: self.audio_stream_index,
            subtitle_stream_index: self.subtitle_stream_index,
            media_source_id: self.media_source_id.clone(),
            enable_direct_play: self.enable_direct_play,
            enable_direct_stream: self.enable_direct_stream,
            enable_transcoding: self.enable_transcoding,
        }
    }
}

/// Server-side playback plan: the renditions it is willing to serve for one item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackInfo {
    pub media_sources: Vec<MediaSource>,
    /// Must be echoed in `/Sessions/Playing*` reports so the server can match them.
    pub play_session_id: Option<String>,
    /// Set when the server refuses playback (`NotAllowed`, `NoCompatibleStream`, …).
    pub error_code: Option<String>,
}

impl PlaybackInfo {
    /// The rendition a client normally plays: the first one the server offered.
    pub fn primary_source(&self) -> Option<&MediaSource> {
        self.media_sources.first()
    }

    pub fn source(&self, media_source_id: &str) -> Option<&MediaSource> {
        self.media_sources
            .iter()
            .find(|source| source.id == media_source_id)
    }
}

/// The subset of a playback report every `/Sessions/Playing*` body carries.
struct SessionFields {
    media_source_id: Option<String>,
    play_session_id: Option<String>,
    position_ticks: Option<i64>,
    audio_stream_index: Option<i32>,
    subtitle_stream_index: Option<i32>,
}

/// One `/Sessions/Playing*` report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackReport {
    pub item_id: ItemId,
    pub media_source_id: Option<String>,
    pub play_session_id: Option<String>,
    pub position_ticks: Ticks,
    pub is_paused: bool,
    pub is_muted: bool,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
    pub play_method: Option<PlaybackMode>,
}

impl PlaybackReport {
    pub fn new(item_id: impl Into<ItemId>, position_ticks: Ticks) -> Self {
        Self {
            item_id: item_id.into(),
            media_source_id: None,
            play_session_id: None,
            position_ticks,
            is_paused: false,
            is_muted: false,
            audio_stream_index: None,
            subtitle_stream_index: None,
            play_method: None,
        }
    }

    pub fn for_source(mut self, media_source_id: impl Into<String>) -> Self {
        self.media_source_id = Some(media_source_id.into());
        self
    }

    pub fn for_play_session(mut self, play_session_id: impl Into<String>) -> Self {
        self.play_session_id = Some(play_session_id.into());
        self
    }

    pub fn paused(mut self, paused: bool) -> Self {
        self.is_paused = paused;
        self
    }

    pub fn with_tracks(mut self, audio: Option<i32>, subtitle: Option<i32>) -> Self {
        self.audio_stream_index = audio;
        self.subtitle_stream_index = subtitle;
        self
    }

    pub fn with_method(mut self, method: PlaybackMode) -> Self {
        self.play_method = Some(method);
        self
    }

    /// Wire fields shared by every `/Sessions/Playing*` body.
    fn common_fields(&self) -> SessionFields {
        SessionFields {
            media_source_id: self.media_source_id.clone(),
            play_session_id: self.play_session_id.clone(),
            position_ticks: Some(self.position_ticks),
            audio_stream_index: self.audio_stream_index,
            subtitle_stream_index: self.subtitle_stream_index,
        }
    }
}

/// An absolute URL plus the headers needed to fetch it.
///
/// Used for byte transfers (`/Items/{id}/Download`, `/Videos/{id}/stream`) where the consumer is
/// the download queue or the playback engine, not this client: the client builds the request,
/// the other crate performs it. `Debug` prints header names only, never values, because the
/// `Authorization` value carries the token.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequestTarget {
    pub url: Url,
    pub headers: Vec<(String, String)>,
}

impl HttpRequestTarget {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

impl fmt::Debug for HttpRequestTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("HttpRequestTarget")
            .field("url", &redacted_url(&self.url))
            .field("headers", &names)
            .finish()
    }
}

/// Query parameters that carry a credential. A server-built `TranscodingUrl` embeds the token
/// as `ApiKey` (Ferrofin's `UPGRADING.md` documents that), so the URL of a stream target can be
/// secret-bearing even though this client never puts a token in a URL itself. Anything that
/// renders a target for a log has to redact these.
const CREDENTIAL_QUERY_PARAMS: [&str; 4] = ["apikey", "api_key", "token", "access_token"];

fn is_credential_param(key: &str) -> bool {
    CREDENTIAL_QUERY_PARAMS
        .iter()
        .any(|param| key.eq_ignore_ascii_case(param))
}

/// The URL with credential query values replaced, for logging.
fn redacted_url(url: &Url) -> String {
    if !url.query_pairs().any(|(key, _)| is_credential_param(&key)) {
        return url.as_str().to_owned();
    }
    let mut redacted = url.clone();
    redacted
        .query_pairs_mut()
        .clear()
        .extend_pairs(url.query_pairs().map(|(key, value)| {
            if is_credential_param(&key) {
                (key, std::borrow::Cow::Borrowed("redacted"))
            } else {
                (key, value)
            }
        }));
    redacted.as_str().to_owned()
}

/// Builds a [`FerrofinClient`].
#[derive(Clone, Debug)]
pub struct FerrofinClientBuilder {
    base_url: String,
    device: DeviceInfo,
    token: Option<ApiToken>,
    route_style: RouteStyle,
    connect_timeout: Duration,
    request_timeout: Duration,
}

impl FerrofinClientBuilder {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            device: DeviceInfo::default(),
            token: None,
            route_style: RouteStyle::default(),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }

    pub fn device(mut self, device: DeviceInfo) -> Self {
        self.device = device;
        self
    }

    pub fn token(mut self, token: ApiToken) -> Self {
        self.token = Some(token);
        self
    }

    pub fn route_style(mut self, style: RouteStyle) -> Self {
        self.route_style = style;
        self
    }

    /// Overrides the connect and whole-request timeouts. Intended for tests and for a caller
    /// that knows it is on a slow link; the defaults are fine for the app.
    pub fn timeouts(mut self, connect: Duration, request: Duration) -> Self {
        self.connect_timeout = connect;
        self.request_timeout = request;
        self
    }

    pub fn build(self) -> Result<FerrofinClient, ApiError> {
        let base = endpoints::normalize_base_url(&self.base_url)?;
        FerrofinClient::from_parts(
            base,
            self.device,
            self.token,
            self.route_style,
            self.connect_timeout,
            self.request_timeout,
        )
    }
}

/// Typed Jellyfin-compatible HTTP client. Cheap to clone (`reqwest::Client` owns a shared
/// connection pool), so it can be held by both the session and the session reporter.
#[derive(Clone, Debug)]
pub struct FerrofinClient {
    base: Url,
    http: Client,
    device: DeviceInfo,
    token: Option<ApiToken>,
    route_style: RouteStyle,
}

impl FerrofinClient {
    /// Builds a client for `base_url` with the default device identity and no token.
    pub fn new(base_url: impl Into<String>) -> Result<Self, ApiError> {
        FerrofinClientBuilder::new(base_url).build()
    }

    pub fn builder(base_url: impl Into<String>) -> FerrofinClientBuilder {
        FerrofinClientBuilder::new(base_url)
    }

    /// Builds a client for an already-validated base URL (for example
    /// `domain::ServerProfile::base_url`); the URL is re-validated here.
    pub fn from_url(base: Url, device: DeviceInfo) -> Result<Self, ApiError> {
        Self::from_parts(
            endpoints::normalize_base_url(base.as_str())?,
            device,
            None,
            RouteStyle::default(),
            DEFAULT_CONNECT_TIMEOUT,
            DEFAULT_REQUEST_TIMEOUT,
        )
    }

    fn from_parts(
        base: Url,
        device: DeviceInfo,
        token: Option<ApiToken>,
        route_style: RouteStyle,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, ApiError> {
        let host = base.host_str().unwrap_or_default().to_owned();
        let http = Client::builder()
            .user_agent(device.user_agent())
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .redirect(redirect_policy(host))
            .build()
            .map_err(|err| ApiError::Connectivity {
                operation: "client setup",
                detail: crate::error::sanitise(&err.to_string()),
            })?;
        Ok(Self {
            base,
            http,
            device,
            token,
            route_style,
        })
    }

    /// The normalised base URL (always ends in `/`).
    pub fn base_url(&self) -> &Url {
        &self.base
    }

    pub fn device(&self) -> &DeviceInfo {
        &self.device
    }

    pub fn has_token(&self) -> bool {
        self.token.as_ref().is_some_and(|token| !token.is_empty())
    }

    pub fn route_style(&self) -> RouteStyle {
        self.route_style
    }

    /// Copy of this client carrying a token (same connection pool).
    pub fn with_token(&self, token: ApiToken) -> Self {
        Self {
            base: self.base.clone(),
            http: self.http.clone(),
            device: self.device.clone(),
            token: Some(token),
            route_style: self.route_style,
        }
    }

    // ---------------------------------------------------------------------------------------
    // System
    // ---------------------------------------------------------------------------------------

    /// `GET /System/Info/Public` -> `ServerInfo`.
    pub async fn server_info(&self) -> Result<ServerInfo, ApiError> {
        let url = endpoints::system_info_public(&self.base)?;
        let info: wire::PublicSystemInfo = self.get_json("server info", url).await?;
        Ok(convert::server_info(&info))
    }

    /// `GET /System/Ping`. Answers an empty body; only reachability matters.
    pub async fn ping(&self) -> Result<(), ApiError> {
        let url = endpoints::system_ping(&self.base)?;
        self.get_text("server ping", url).await.map(|_| ())
    }

    /// Combined probe used by the connection screen: system info plus a ping.
    ///
    /// A failed ping does not fail the probe — the info already proved reachability — it is
    /// reported in [`ServerHealth::ping_ok`].
    pub async fn health(&self) -> Result<ServerHealth, ApiError> {
        let info = self.server_info().await?;
        let ping_ok = self.ping().await.is_ok();
        Ok(ServerHealth { info, ping_ok })
    }

    // ---------------------------------------------------------------------------------------
    // Authentication
    // ---------------------------------------------------------------------------------------

    /// `POST /Users/AuthenticateByName`.
    ///
    /// The password is used once to build the request body and then dropped; it is never
    /// logged and never stored. The client keeps no token after this call — use
    /// [`Self::with_token`] with the returned session.
    pub async fn authenticate(
        &self,
        username: &str,
        password: &Password,
    ) -> Result<AuthSession, ApiError> {
        let url = endpoints::authenticate_by_name(&self.base)?;
        let body = wire::AuthenticateUserByName::new(username, password.expose_secret());
        let result: wire::AuthenticationResult = self.post_json("authenticate", url, &body).await?;
        let token = result
            .access_token
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                ApiError::decode("authenticate", "response has no AccessToken".into())
            })?;
        let user = result.user.unwrap_or_default();
        let user_id = user
            .id
            .filter(|id| !id.is_empty())
            .ok_or_else(|| ApiError::decode("authenticate", "response has no User.Id".into()))?;
        let user_name = user
            .name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| username.to_owned());
        Ok(AuthSession {
            token: ApiToken::new(token),
            user_id: UserId::new(user_id),
            user_name,
            server_id: result.server_id,
        })
    }

    // ---------------------------------------------------------------------------------------
    // Library browsing
    // ---------------------------------------------------------------------------------------

    /// `GET /UserViews?userId=…` -> the user's libraries (as folder items).
    pub async fn user_views(&self, user_id: &UserId) -> Result<Vec<MediaItem>, ApiError> {
        let url = endpoints::user_views(&self.base, self.route_style, user_id)?;
        let result: wire::BaseItemDtoQueryResult = self.get_json("user views", url).await?;
        Ok(convert::media_items(&result.items))
    }

    /// `GET /Items?userId=…` with paging. See [`ItemsQuery`] for the filters.
    pub async fn items(&self, user_id: &UserId, query: &ItemsQuery) -> Result<ItemsPage, ApiError> {
        let url = endpoints::items(&self.base, self.route_style, user_id, query)?;
        let result: wire::BaseItemDtoQueryResult = self.get_json("items", url).await?;
        Ok(ItemsPage {
            items: convert::media_items(&result.items),
            total_record_count: result.total_record_count,
            start_index: result.start_index.or(query.start_index).unwrap_or(0),
            limit: query.limit,
        })
    }

    /// `GET /Items/Latest?userId=…` -> newest items, usually for the home screen.
    pub async fn latest_items(
        &self,
        user_id: &UserId,
        parent_id: Option<&ItemId>,
        limit: Option<u32>,
    ) -> Result<Vec<MediaItem>, ApiError> {
        let url = endpoints::latest_items(&self.base, self.route_style, user_id, parent_id, limit)?;
        let items: Vec<wire::BaseItemDto> = self.get_json("latest items", url).await?;
        Ok(convert::media_items(&items))
    }

    /// `GET /UserItems/Resume?userId=…` -> continue-watching row.
    pub async fn resume_items(
        &self,
        user_id: &UserId,
        start_index: Option<u32>,
        limit: Option<u32>,
    ) -> Result<ItemsPage, ApiError> {
        let url =
            endpoints::resume_items(&self.base, self.route_style, user_id, start_index, limit)?;
        let result: wire::BaseItemDtoQueryResult = self.get_json("resume items", url).await?;
        Ok(ItemsPage {
            items: convert::media_items(&result.items),
            total_record_count: result.total_record_count,
            start_index: result.start_index.or(start_index).unwrap_or(0),
            limit,
        })
    }

    /// `GET /Items/{itemId}?userId=…` -> one item with `MediaSources` and `MediaStreams`.
    pub async fn item(&self, user_id: &UserId, item_id: &ItemId) -> Result<MediaItem, ApiError> {
        let url = endpoints::item_details(&self.base, self.route_style, user_id, item_id)?;
        let dto: wire::BaseItemDto = self.get_json("item details", url).await?;
        convert::media_item(&dto)
            .ok_or_else(|| ApiError::decode("item details", "response has no Id".into()))
    }

    /// `GET /Items/{itemId}/SpecialFeatures?userId=…` (trailers, featurettes).
    pub async fn special_features(
        &self,
        user_id: &UserId,
        item_id: &ItemId,
    ) -> Result<Vec<MediaItem>, ApiError> {
        let url = endpoints::special_features(&self.base, user_id, item_id)?;
        let items: Vec<wire::BaseItemDto> = self.get_json("special features", url).await?;
        Ok(convert::media_items(&items))
    }

    // ---------------------------------------------------------------------------------------
    // Playstate
    // ---------------------------------------------------------------------------------------

    /// `POST /UserFavoriteItems/{itemId}` / `DELETE` the same path.
    pub async fn set_favorite(
        &self,
        user_id: &UserId,
        item_id: &ItemId,
        favorite: bool,
    ) -> Result<UserItemData, ApiError> {
        let url = endpoints::favorite_item(&self.base, self.route_style, user_id, item_id)?;
        let operation = if favorite {
            "add favourite"
        } else {
            "remove favourite"
        };
        let dto: wire::UserItemDataDto = self
            .send_json(operation, self.post_or_delete(url, favorite))
            .await?;
        Ok(convert::user_item_data(&dto))
    }

    /// `POST /UserPlayedItems/{itemId}` / `DELETE` the same path.
    pub async fn set_played(
        &self,
        user_id: &UserId,
        item_id: &ItemId,
        played: bool,
    ) -> Result<UserItemData, ApiError> {
        let url = endpoints::played_item(&self.base, self.route_style, user_id, item_id)?;
        let operation = if played {
            "mark played"
        } else {
            "mark unplayed"
        };
        let dto: wire::UserItemDataDto = self
            .send_json(operation, self.post_or_delete(url, played))
            .await?;
        Ok(convert::user_item_data(&dto))
    }

    // ---------------------------------------------------------------------------------------
    // Playback
    // ---------------------------------------------------------------------------------------

    /// `POST /Items/{itemId}/PlaybackInfo` -> the renditions the server will serve.
    pub async fn playback_info(
        &self,
        item_id: &ItemId,
        query: &PlaybackInfoQuery,
    ) -> Result<PlaybackInfo, ApiError> {
        let url = endpoints::playback_info(&self.base, item_id)?;
        let response: wire::PlaybackInfoResponse = self
            .post_json("playback info", url, &query.to_wire())
            .await?;
        Ok(PlaybackInfo {
            media_sources: convert::media_sources(&response.media_sources),
            play_session_id: response.play_session_id,
            error_code: response.error_code,
        })
    }

    /// `POST /Sessions/Playing`.
    pub async fn report_playback_start(&self, report: &PlaybackReport) -> Result<(), ApiError> {
        let url = endpoints::sessions_playing(&self.base)?;
        let fields = report.common_fields();
        let body = wire::PlaybackStartInfo {
            item_id: report.item_id.to_string(),
            media_source_id: fields.media_source_id,
            play_session_id: fields.play_session_id,
            position_ticks: fields.position_ticks,
            audio_stream_index: fields.audio_stream_index,
            subtitle_stream_index: fields.subtitle_stream_index,
            play_method: report.play_method.map(play_method_name),
            can_seek: Some(true),
        };
        self.post_empty("playback start", url, &body).await
    }

    /// `POST /Sessions/Playing/Progress`.
    pub async fn report_playback_progress(&self, report: &PlaybackReport) -> Result<(), ApiError> {
        let url = endpoints::sessions_progress(&self.base)?;
        let fields = report.common_fields();
        let body = wire::PlaybackProgressInfo {
            item_id: report.item_id.to_string(),
            media_source_id: fields.media_source_id,
            play_session_id: fields.play_session_id,
            position_ticks: fields.position_ticks,
            audio_stream_index: fields.audio_stream_index,
            subtitle_stream_index: fields.subtitle_stream_index,
            is_paused: Some(report.is_paused),
            is_muted: Some(report.is_muted),
            play_method: report.play_method.map(play_method_name),
            volume_level: None,
            can_seek: Some(true),
        };
        self.post_empty("playback progress", url, &body).await
    }

    /// `POST /Sessions/Playing/Stopped`.
    pub async fn report_playback_stopped(&self, report: &PlaybackReport) -> Result<(), ApiError> {
        let url = endpoints::sessions_stopped(&self.base)?;
        let fields = report.common_fields();
        let body = wire::PlaybackStopInfo {
            item_id: report.item_id.to_string(),
            media_source_id: fields.media_source_id,
            play_session_id: fields.play_session_id,
            position_ticks: fields.position_ticks,
            failed: Some(false),
        };
        self.post_empty("playback stop", url, &body).await
    }

    // ---------------------------------------------------------------------------------------
    // Transfers (URL building only — the download queue and the engine perform the transfer)
    // ---------------------------------------------------------------------------------------

    /// `GET /Items/{itemId}/Download` as a request the caller can execute with its own client.
    pub fn download_target(&self, item_id: &ItemId) -> Result<HttpRequestTarget, ApiError> {
        let url = endpoints::download(&self.base, item_id)?;
        Ok(self.target(url))
    }

    /// The stream URL for `source` in `mode`.
    ///
    /// * `DirectPlay` -> `/Videos/{itemId}/stream?static=true&mediaSourceId=…` (the static route
    ///   is anonymous on Ferrofin, but the `Authorization` header is attached anyway so a
    ///   server that does require it works too).
    /// * `DirectStream`/`Transcode` -> the server-provided `TranscodingUrl` when playback info
    ///   returned one, otherwise `/Videos/{itemId}/stream.{container}` with the source and play
    ///   session ids.
    ///
    /// No token is placed in the URL: the token travels in the `Authorization` header.
    pub fn stream_target(
        &self,
        item_id: &ItemId,
        source: &MediaSource,
        mode: PlaybackMode,
        play_session_id: Option<&str>,
    ) -> Result<HttpRequestTarget, ApiError> {
        if mode == PlaybackMode::DirectPlay {
            let mut pairs = vec![("static".to_owned(), "true".to_owned())];
            pairs.extend(source_pairs(source, play_session_id));
            let url = endpoints::video_stream(&self.base, item_id, &pairs)?;
            return Ok(self.target(url));
        }

        if let Some(transcoding_url) = source.transcoding_url.as_deref() {
            return Ok(self.target(self.resolve_url(transcoding_url)?));
        }

        let container = source
            .container
            .as_deref()
            .unwrap_or(DEFAULT_STREAM_CONTAINER);
        let url = endpoints::video_stream_container(
            &self.base,
            item_id,
            container,
            &source_pairs(source, play_session_id),
        )?;
        Ok(self.target(url))
    }

    /// Resolves a server-supplied URL (usually root-relative, such as a `TranscodingUrl`)
    /// against this client's base URL, falling back to parsing it as absolute.
    fn resolve_url(&self, raw: &str) -> Result<Url, ApiError> {
        self.base
            .join(raw)
            .or_else(|_| Url::parse(raw))
            .map_err(|err| ApiError::InvalidBaseUrl {
                reason: format!("unusable transcoding URL: {err}"),
            })
    }

    /// Builds an artwork URL against this client's server.
    pub fn image_url(&self, request: &ImageRequest) -> Result<Url, ApiError> {
        images::image_url(&self.base, request)
    }

    fn target(&self, url: Url) -> HttpRequestTarget {
        let mut headers = Vec::new();
        if let Some(token) = self.token.as_ref().filter(|token| !token.is_empty()) {
            headers.push((
                AUTHORIZATION.as_str().to_owned(),
                self.device.authorization_header(Some(token)),
            ));
        }
        HttpRequestTarget { url, headers }
    }

    // ---------------------------------------------------------------------------------------
    // Transport
    // ---------------------------------------------------------------------------------------

    /// `POST` when `enabled`, `DELETE` otherwise: the two endpoints that toggle a flag by verb
    /// (`/UserFavoriteItems/{id}`, `/UserPlayedItems/{id}`) send no body either way.
    fn post_or_delete(&self, url: Url, enabled: bool) -> reqwest::RequestBuilder {
        if enabled {
            self.http.post(url)
        } else {
            self.http.delete(url)
        }
    }

    async fn execute(
        &self,
        operation: &'static str,
        request: reqwest::RequestBuilder,
    ) -> Result<Response, ApiError> {
        let request = request
            .header(
                AUTHORIZATION,
                self.device.authorization_header(self.token.as_ref()),
            )
            .header(ACCEPT, "application/json");
        request.send().await.map_err(|err| classify(operation, err))
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        operation: &'static str,
        url: Url,
    ) -> Result<T, ApiError> {
        let request = self.http.get(url);
        self.send_json(operation, request).await
    }

    async fn get_text(&self, operation: &'static str, url: Url) -> Result<String, ApiError> {
        let request = self.http.get(url);
        self.send_text(operation, request).await
    }

    async fn post_json<T: DeserializeOwned, B: Serialize + ?Sized>(
        &self,
        operation: &'static str,
        url: Url,
        body: &B,
    ) -> Result<T, ApiError> {
        let request = self.http.post(url).json(body);
        self.send_json(operation, request).await
    }

    async fn post_empty<B: Serialize + ?Sized>(
        &self,
        operation: &'static str,
        url: Url,
        body: &B,
    ) -> Result<(), ApiError> {
        let request = self.http.post(url).json(body);
        self.send_text(operation, request).await.map(|_| ())
    }

    async fn send_json<T: DeserializeOwned>(
        &self,
        operation: &'static str,
        request: reqwest::RequestBuilder,
    ) -> Result<T, ApiError> {
        let body = self.send_text(operation, request).await?;
        serde_json::from_str(&body).map_err(|err| ApiError::decode(operation, err.to_string()))
    }

    async fn send_text(
        &self,
        operation: &'static str,
        request: reqwest::RequestBuilder,
    ) -> Result<String, ApiError> {
        let response = self.execute(operation, request).await?;
        let status = response.status();
        let path = response.url().path().to_owned();
        let body = response
            .text()
            .await
            .map_err(|err| classify(operation, err))?;
        if !status.is_success() {
            return Err(ApiError::from_status(status.as_u16(), &path, &body));
        }
        Ok(body)
    }
}

/// Maps a `reqwest` failure onto the API error enum. `reqwest` is the only crate that knows
/// whether a timeout, a connect failure or a body error happened, so this is the only place
/// that inspects it.
///
/// The URL is stripped before the text is kept. `reqwest` embeds the full request URL — query
/// string included — in its `Display`, so a search term would otherwise end up in
/// [`ApiError::Connectivity`] and, through it, in a log line. Only operation names and the
/// transport cause are kept.
fn classify(operation: &'static str, err: reqwest::Error) -> ApiError {
    if err.is_timeout() {
        return ApiError::Timeout { operation };
    }
    ApiError::Connectivity {
        operation,
        detail: crate::error::sanitise(&describe(err.without_url())),
    }
}

/// `reqwest`'s `Display` plus its cause chain, with the request URL already removed by
/// [`classify`].
fn describe(err: reqwest::Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(&err);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Only same-host redirects are followed, and only a few of them.
fn redirect_policy(host: String) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        match attempt.url().host_str() {
            Some(next_host) if next_host.eq_ignore_ascii_case(&host) => attempt.follow(),
            _ => attempt.error("refusing a redirect to another host"),
        }
    })
}

/// The query pairs every stream route needs: which rendition, and (when known) which play
/// session the server should attribute the read to.
fn source_pairs(source: &MediaSource, play_session_id: Option<&str>) -> Vec<(String, String)> {
    let mut pairs = vec![("mediaSourceId".to_owned(), source.id.clone())];
    if let Some(session) = play_session_id {
        pairs.push(("playSessionId".to_owned(), session.to_owned()));
    }
    pairs
}

fn play_method_name(mode: PlaybackMode) -> String {
    match mode {
        PlaybackMode::DirectPlay => "DirectPlay",
        PlaybackMode::DirectStream => "DirectStream",
        PlaybackMode::Transcode => "Transcode",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_info_query_serialises_the_documented_body() {
        let mut query = PlaybackInfoQuery::new("user-1")
            .at(30_000_000)
            .with_bitrate(20_000_000)
            .with_direct_play(true, true, false);
        query.audio_stream_index = Some(1);
        query.subtitle_stream_index = Some(3);
        query.media_source_id = Some("src".into());
        let json = serde_json::to_value(query.to_wire()).expect("serialise");
        assert_eq!(json["UserId"], "user-1");
        assert_eq!(json["StartTimeTicks"], 30_000_000_i64);
        assert_eq!(json["MaxStreamingBitrate"], 20_000_000);
        assert_eq!(json["AudioStreamIndex"], 1);
        assert_eq!(json["SubtitleStreamIndex"], 3);
        assert_eq!(json["MediaSourceId"], "src");
        assert_eq!(json["EnableDirectPlay"], true);
        assert_eq!(json["EnableTranscoding"], false);
    }

    #[test]
    fn play_method_names_match_the_contract() {
        assert_eq!(play_method_name(PlaybackMode::DirectPlay), "DirectPlay");
        assert_eq!(play_method_name(PlaybackMode::DirectStream), "DirectStream");
        assert_eq!(play_method_name(PlaybackMode::Transcode), "Transcode");
    }

    #[test]
    fn target_debug_never_prints_header_values() {
        let target = HttpRequestTarget {
            url: Url::parse("https://media.example.com/Items/1/Download").unwrap(),
            headers: vec![(
                "authorization".to_owned(),
                "MediaBrowser Client=\"RustFlix\", Token=\"secret\"".to_owned(),
            )],
        };
        let rendered = format!("{target:?}");
        assert!(rendered.contains("Items/1/Download"));
        assert!(rendered.contains("authorization"));
        assert!(!rendered.contains("secret"));
    }

    #[test]
    fn server_built_stream_urls_are_redacted_in_debug() {
        // A server-chosen transcoding URL embeds the token as `ApiKey`; the target must not
        // print it.
        let client = FerrofinClientBuilder::new("https://media.example.com")
            .token(ApiToken::new("top-secret"))
            .build()
            .expect("client");
        let mut source = MediaSource::new("src-1");
        source.transcoding_url =
            Some("/videos/mv-1/master.m3u8?MediaSourceId=src-1&ApiKey=top-secret".into());
        let target = client
            .stream_target(&ItemId::new("mv-1"), &source, PlaybackMode::Transcode, None)
            .expect("target");
        // The URL itself is what the engine must fetch…
        assert!(target.url.as_str().contains("ApiKey=top-secret"));
        // …but it never reaches a log line.
        let rendered = format!("{target:?}");
        assert!(!rendered.contains("top-secret"));
        assert!(rendered.contains("ApiKey=redacted"));
        assert!(rendered.contains("MediaSourceId=src-1"));
    }

    #[test]
    fn urls_without_credentials_are_printed_verbatim() {
        let url =
            Url::parse("https://media.example.com/Items/1/Download?mediaSourceId=src").unwrap();
        assert_eq!(redacted_url(&url), url.as_str());
        let lower = Url::parse("https://media.example.com/x?api_key=abc&mediaSourceId=s").unwrap();
        let redacted = redacted_url(&lower);
        assert!(redacted.contains("api_key=redacted"));
        assert!(redacted.contains("mediaSourceId=s"));
    }

    #[test]
    fn client_debug_and_public_surface_do_not_leak_the_token() {
        let client = FerrofinClientBuilder::new("https://media.example.com")
            .token(ApiToken::new("top-secret"))
            .build()
            .expect("client");
        assert!(client.has_token());
        assert!(!format!("{client:?}").contains("top-secret"));
        assert_eq!(client.base_url().as_str(), "https://media.example.com/");
        assert_eq!(client.route_style(), RouteStyle::Modern);
        assert!(!FerrofinClient::new("https://media.example.com")
            .expect("client")
            .has_token());
    }

    #[test]
    fn stream_targets_never_embed_the_token() {
        let client = FerrofinClientBuilder::new("https://media.example.com")
            .token(ApiToken::new("top-secret"))
            .build()
            .expect("client");
        let item = ItemId::new("item-1");

        let mut source = MediaSource::new("src-1");
        source.container = Some("mkv".into());
        let direct = client
            .stream_target(&item, &source, PlaybackMode::DirectPlay, Some("play-1"))
            .expect("direct play target");
        assert_eq!(direct.url.path(), "/Videos/item-1/stream");
        assert!(direct
            .url
            .query()
            .unwrap_or_default()
            .contains("static=true"));
        assert!(!direct.url.as_str().contains("top-secret"));
        assert!(direct.header("Authorization").is_some());
        assert!(!format!("{direct:?}").contains("top-secret"));

        // Without a server-provided transcoding URL the container route is used.
        let transcoded = client
            .stream_target(&item, &source, PlaybackMode::Transcode, None)
            .expect("transcode target");
        assert_eq!(transcoded.url.path(), "/Videos/item-1/stream.mkv");

        // A server-provided URL wins and is resolved against the base.
        source.transcoding_url = Some("/videos/item-1/master.m3u8?MediaSourceId=src-1".into());
        let server_plan = client
            .stream_target(&item, &source, PlaybackMode::Transcode, None)
            .expect("transcode target");
        assert_eq!(
            server_plan.url.as_str(),
            "https://media.example.com/videos/item-1/master.m3u8?MediaSourceId=src-1"
        );

        let download = client.download_target(&item).expect("download target");
        assert_eq!(download.url.path(), "/Items/item-1/Download");
        assert!(!download.url.as_str().contains("top-secret"));
    }

    #[test]
    fn download_target_without_a_token_has_no_authorization_header() {
        let client = FerrofinClient::new("https://media.example.com").expect("client");
        let target = client
            .download_target(&ItemId::new("x"))
            .expect("download target");
        assert!(target.headers.is_empty());
        assert!(target.header("Authorization").is_none());
    }

    #[test]
    fn playback_report_builders_and_playback_info_selection() {
        let report = PlaybackReport::new("item-1", 12)
            .for_source("src")
            .for_play_session("session")
            .paused(true)
            .with_tracks(Some(1), Some(2))
            .with_method(PlaybackMode::DirectStream);
        assert_eq!(report.position_ticks, 12);
        assert!(report.is_paused);
        assert_eq!(report.audio_stream_index, Some(1));
        assert_eq!(report.play_method, Some(PlaybackMode::DirectStream));

        let info = PlaybackInfo {
            media_sources: vec![MediaSource::new("a"), MediaSource::new("b")],
            play_session_id: Some("s".into()),
            error_code: None,
        };
        assert_eq!(info.primary_source().expect("primary").id, "a");
        assert_eq!(info.source("b").expect("b").id, "b");
        assert!(info.source("missing").is_none());
        assert!(PlaybackInfo::default().primary_source().is_none());
    }

    #[test]
    fn builder_rejects_bad_base_urls() {
        assert!(matches!(
            FerrofinClientBuilder::new("not a url").build(),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            FerrofinClient::from_url(
                Url::parse("ftp://media.example.com").unwrap(),
                DeviceInfo::default()
            ),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
        let from_url = FerrofinClient::from_url(
            Url::parse("https://media.example.com/jellyfin").unwrap(),
            DeviceInfo::default(),
        )
        .expect("client");
        assert_eq!(
            from_url.base_url().as_str(),
            "https://media.example.com/jellyfin/"
        );
        assert_eq!(from_url.device().client, "RustFlix");
    }
}
