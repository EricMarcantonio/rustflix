//! Application state and use cases.
//!
//! `AppCore` is the composition root of the service layer: the UI calls its methods and never
//! touches HTTP, SQLite or files directly. Long-running work is plain `async`, so the UI can
//! drive it from its runtime and render loading states.

use std::sync::Arc;

use rustflix_auth::{AuthService, CredentialStore, FileCredentialStore, Session};
use rustflix_domain::{
    EngineCapabilities, ImageKind, ItemId, LibraryId, MediaItem, MediaKind, PlaybackRequest,
    PlaybackSource, ServerId, ServerInfo, ServerProfile, Ticks, TrackSelection, UserId,
};
use rustflix_ferrofin_api::{
    DeviceInfo, FerrofinClient, ImageRequest, ItemsPage, ItemsQuery, Password, PlaybackInfo,
    SortOrder,
};
use rustflix_playback_core::{PlaybackController, PlaybackError, PlaybackSnapshot};
use rustflix_storage::{
    Database, DownloadRepo, LibraryRecord, LibraryRepo, MediaCacheRepo, ServerProfileRepo,
    SettingsRepo,
};
use tokio::sync::{Mutex, RwLock};
use url::Url;

use crate::error::AppError;
use crate::home::HomeSections;
use crate::paths::AppPaths;
use crate::playback::{select_source_plan, PreparedPlayback};

/// Default page size for grids.
pub const PAGE_SIZE: u32 = 60;
/// Upper bound on seasons fetched for one series (keeps focus graphs and requests bounded).
pub const MAX_SEASONS: usize = 20;
/// Upper bound on episodes fetched per season.
pub const MAX_EPISODES: usize = 200;
/// Artwork width requested for poster cards.
pub const POSTER_WIDTH: u32 = 400;

/// Ordering field for name-sorted grids.
const SORT_BY_NAME: &str = "SortName";
/// Ordering field that keeps seasons and episodes in server order.
const SORT_BY_INDEX: &str = "IndexNumber";
/// Search hits shown at once; search is a type-ahead, so one page is enough.
const SEARCH_PAGE_SIZE: u32 = 50;

const CLIENT_NAME: &str = "RustFlix";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEVICE_ID_KEY: &str = "device.id";

/// Connection request from the first-run screen.
#[derive(Clone)]
pub struct ConnectRequest {
    pub server_url: String,
    pub display_name: String,
    pub username: String,
    /// Never logged, never persisted; redacted in `Debug`.
    pub password: String,
    pub allow_insecure_http: bool,
}

impl std::fmt::Debug for ConnectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectRequest")
            .field("server_url", &self.server_url)
            .field("display_name", &self.display_name)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("allow_insecure_http", &self.allow_insecure_http)
            .finish()
    }
}

impl ConnectRequest {
    pub fn new(
        server_url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            server_url: server_url.into(),
            display_name: String::new(),
            username: username.into(),
            password: password.into(),
            allow_insecure_http: false,
        }
    }

    pub fn with_display_name(mut self, name: impl Into<String>) -> Self {
        self.display_name = name.into();
        self
    }

    pub fn allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }
}

/// What the UI needs after a successful sign-in.
#[derive(Clone, Debug)]
pub struct ConnectedServer {
    pub profile: ServerProfile,
    pub info: ServerInfo,
    pub user_id: UserId,
    pub user_name: String,
}

struct ActiveSession {
    profile: ServerProfile,
    user_id: UserId,
    user_name: String,
    client: FerrofinClient,
}

/// Long-lived state behind the `Arc`; `AppCore` is the cheap handle.
struct AppCoreState {
    paths: AppPaths,
    profiles: ServerProfileRepo,
    libraries: LibraryRepo,
    media: MediaCacheRepo,
    settings: SettingsRepo,
    download_repo: DownloadRepo,
    downloads: crate::downloads::Downloads,
    credentials: Arc<dyn CredentialStore>,
    device: DeviceInfo,
    active: RwLock<Option<ActiveSession>>,
    playback: Mutex<Option<PlaybackController>>,
}

/// Handle to the application service layer. Cheap to clone.
#[derive(Clone)]
pub struct AppCore {
    inner: Arc<AppCoreState>,
}

impl AppCore {
    /// Opens (and migrates) the local database and resolves the stable device id.
    pub async fn open(paths: AppPaths) -> Result<Self, AppError> {
        paths.ensure_dirs()?;
        let db = Database::open(paths.database_path())?;
        let settings = SettingsRepo::new(db.clone());
        let device_id = device_id(&settings)?;
        let device = DeviceInfo::new(CLIENT_NAME, hostname(), device_id, CLIENT_VERSION);
        let download_repo = DownloadRepo::new(db.clone());
        let downloads = crate::downloads::Downloads::new(
            paths.download_dir.clone(),
            rustflix_storage::SqliteDownloadStore::shared(download_repo.clone()),
            reqwest::Client::new(),
        );
        let inner = AppCoreState {
            profiles: ServerProfileRepo::new(db.clone()),
            libraries: LibraryRepo::new(db.clone()),
            media: MediaCacheRepo::new(db),
            settings,
            download_repo,
            downloads,
            credentials: Arc::new(FileCredentialStore::new(paths.data_dir.clone())),
            paths,
            device,
            active: RwLock::new(None),
            playback: Mutex::new(None),
        };
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Opens with the platform default layout (or `RUSTFLIX_DATA_DIR`).
    pub async fn open_default() -> Result<Self, AppError> {
        Self::open(AppPaths::resolve()?).await
    }

    pub fn paths(&self) -> &AppPaths {
        &self.inner.paths
    }

    pub(crate) fn inner_downloads(&self) -> &crate::downloads::Downloads {
        &self.inner.downloads
    }

    pub(crate) fn inner_download_repo(&self) -> &DownloadRepo {
        &self.inner.download_repo
    }

    pub fn device(&self) -> &DeviceInfo {
        &self.inner.device
    }

    pub fn active_profile(&self) -> Option<ServerProfile> {
        self.inner
            .active
            .try_read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.profile.clone()))
    }

    pub fn active_user(&self) -> Option<(UserId, String)> {
        self.inner.active.try_read().ok().and_then(|guard| {
            guard
                .as_ref()
                .map(|active| (active.user_id.clone(), active.user_name.clone()))
        })
    }

    pub(crate) fn client(&self) -> Result<FerrofinClient, AppError> {
        self.inner
            .active
            .try_read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.client.clone()))
            .ok_or(AppError::NotConnected)
    }

    pub(crate) fn user_id(&self) -> Result<UserId, AppError> {
        self.inner
            .active
            .try_read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.user_id.clone()))
            .ok_or(AppError::NotConnected)
    }

    /// Client for a server address that has no session yet.
    fn base_client(&self, url: &Url) -> Result<FerrofinClient, AppError> {
        Ok(FerrofinClient::builder(url.as_str())
            .device(self.inner.device.clone())
            .build()?)
    }

    fn auth(&self, client: FerrofinClient) -> AuthService {
        AuthService::new(client, Arc::clone(&self.inner.credentials))
    }

    /// Public system info + ping, used to verify a server before asking for credentials.
    pub async fn probe_server(
        &self,
        server_url: &str,
        allow_insecure_http: bool,
    ) -> Result<(Url, ServerInfo), AppError> {
        let url = ServerProfile::from_url_str(server_url, allow_insecure_http)?;
        let client = self.base_client(&url)?;
        let info = health_check(&client).await?;
        Ok((url, info))
    }

    /// URL → health check → login → persisted profile/token → active session.
    pub async fn connect(&self, request: ConnectRequest) -> Result<ConnectedServer, AppError> {
        let ConnectRequest {
            server_url,
            display_name,
            username,
            password,
            allow_insecure_http,
        } = request;
        let url = ServerProfile::from_url_str(&server_url, allow_insecure_http)?;
        let base = self.base_client(&url)?;
        let info = health_check(&base).await?;
        let profile = ServerProfile::new(display_name, url, allow_insecure_http)?;

        let session = self
            .auth(base.clone())
            .login(profile.id, &username, &Password::new(password))
            .await?;
        let client = base.with_token(session.token.clone());
        let profile = self.adopt_session(profile, &session, client).await?;

        Ok(ConnectedServer {
            profile,
            info,
            user_id: session.user_id,
            user_name: session.user_name,
        })
    }

    /// Restores the most recently used profile and its stored token, without a password prompt.
    pub async fn restore(&self) -> Result<Option<ConnectedServer>, AppError> {
        let Some(profile) = self.list_profiles()?.into_iter().next() else {
            return Ok(None);
        };
        let base = self.base_client(&profile.base_url)?;
        let Some(session) = self.auth(base.clone()).session(profile.id).await? else {
            return Ok(None);
        };
        let client = base.with_token(session.token.clone());
        let profile = self
            .adopt_session(profile, &session, client.clone())
            .await?;

        let info = match client.server_info().await {
            Ok(info) => info,
            Err(err) if err.is_auth_failure() => {
                // The stored token is dead: drop the session so the UI shows the sign-in screen.
                self.sign_out(false).await?;
                return Err(err.into());
            }
            // A stale cache of server info is not worth failing the restore over.
            Err(_) => ServerInfo::default(),
        };
        Ok(Some(ConnectedServer {
            profile,
            info,
            user_id: session.user_id,
            user_name: session.user_name,
        }))
    }

    /// Stamps `session` onto `profile`, persists it and makes it the active session.
    async fn adopt_session(
        &self,
        mut profile: ServerProfile,
        session: &Session,
        client: FerrofinClient,
    ) -> Result<ServerProfile, AppError> {
        profile.user_id = Some(session.user_id.clone());
        profile.user_name = Some(session.user_name.clone());
        profile.last_connected_unix = Some(now_unix());
        self.save_profile(&profile)?;
        self.activate(&profile, session, client).await;
        Ok(profile)
    }

    /// Makes `profile` the active session. Awaits the write lock so a concurrent reader can
    /// never turn activation into a panic.
    async fn activate(&self, profile: &ServerProfile, session: &Session, client: FerrofinClient) {
        let mut guard = self.inner.active.write().await;
        *guard = Some(ActiveSession {
            profile: profile.clone(),
            user_id: session.user_id.clone(),
            user_name: session.user_name.clone(),
            client,
        });
    }

    /// Clears the active session; `forget_credential` also deletes the stored token.
    ///
    /// Returns whether a stored credential was removed.
    pub async fn sign_out(&self, forget_credential: bool) -> Result<bool, AppError> {
        let Some(profile) = self.take_active_profile().await else {
            return Ok(false);
        };
        if !forget_credential {
            return Ok(false);
        }
        // The credential store is synchronous underneath, so sign-out has no await point that
        // could leave a half-cleared session behind.
        self.inner.credentials.remove(profile.id)?;
        Ok(true)
    }

    async fn take_active_profile(&self) -> Option<ServerProfile> {
        self.inner
            .active
            .write()
            .await
            .take()
            .map(|active| active.profile)
    }

    pub fn list_profiles(&self) -> Result<Vec<ServerProfile>, AppError> {
        Ok(self.inner.profiles.list()?)
    }

    pub fn save_profile(&self, profile: &ServerProfile) -> Result<(), AppError> {
        Ok(self.inner.profiles.upsert(profile)?)
    }

    /// Deletes a saved profile and its stored token.
    ///
    /// Removing the credential is best effort: an unreadable credential file must not keep the
    /// profile row alive, and without the row the token is unreachable anyway.
    pub fn remove_profile(&self, id: ServerId) -> Result<bool, AppError> {
        let _ = self.inner.credentials.remove(id);
        Ok(self.inner.profiles.delete(id)?)
    }

    pub async fn libraries(&self) -> Result<Vec<LibraryRecord>, AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        let views = client.user_views(&user_id).await?;
        let records: Vec<LibraryRecord> = views.into_iter().map(library_record).collect();
        self.persist_libraries(&records).await;
        Ok(records)
    }

    /// One page of a library. Items are written through to the metadata cache.
    pub async fn library_items(
        &self,
        library: &LibraryId,
        kind: Option<MediaKind>,
        sort: Option<(&str, SortOrder)>,
        start_index: u32,
    ) -> Result<ItemsPage, AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        let query = paged_children_query(library.as_str(), kind, sort, start_index);
        let page = client.items(&user_id, &query).await?;
        self.cache_items(&page.items).await;
        Ok(page)
    }

    pub async fn home(&self) -> Result<HomeSections, AppError> {
        crate::home::load(self).await
    }

    pub async fn search(
        &self,
        term: &str,
        kind: Option<MediaKind>,
    ) -> Result<Vec<MediaItem>, AppError> {
        let term = term.trim();
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let client = self.client()?;
        let user_id = self.user_id()?;
        let kinds = match kind {
            Some(kind) => vec![kind],
            // Searches are for things you can open and play, not for internal folders.
            None => vec![MediaKind::Movie, MediaKind::Series],
        };
        let query = ItemsQuery::new()
            .search(term)
            .page(0, SEARCH_PAGE_SIZE)
            .with_sort(SORT_BY_NAME, SortOrder::Ascending)
            .of_types(type_filter(&kinds));
        let page = client.items(&user_id, &query).await?;
        self.cache_items(&page.items).await;
        Ok(page.items)
    }

    /// Item details straight from the server, written through to the cache.
    ///
    /// Always asks the server; [`Self::cached_item`] is what serves an instant first paint.
    pub async fn item(&self, item_id: &ItemId) -> Result<MediaItem, AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        let item = client.item(&user_id, item_id).await?;
        self.cache_items(std::slice::from_ref(&item)).await;
        Ok(item)
    }

    /// Cached copy, if any (used for instant screen paint).
    pub fn cached_item(&self, item_id: &ItemId) -> Result<Option<MediaItem>, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(None);
        };
        Ok(self.inner.media.get(profile.id, item_id)?)
    }

    pub async fn set_favorite(&self, item_id: &ItemId, favorite: bool) -> Result<(), AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        client.set_favorite(&user_id, item_id, favorite).await?;
        Ok(())
    }

    pub async fn set_played(&self, item_id: &ItemId, played: bool) -> Result<(), AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        client.set_played(&user_id, item_id, played).await?;
        Ok(())
    }

    /// Seasons of a series, each with its episodes in server order.
    ///
    /// Both levels page the same way [`Self::season_episodes`] does, and both are bounded -
    /// [`MAX_SEASONS`] seasons of at most [`MAX_EPISODES`] episodes - so one pathological series
    /// cannot issue an unbounded number of requests or blow up the focus graph. Neither bound is
    /// reached by asking for a single page and hoping it was the whole list.
    pub async fn series_children(
        &self,
        series_id: &ItemId,
    ) -> Result<Vec<(MediaItem, Vec<MediaItem>)>, AppError> {
        let seasons = self
            .fetch_children_up_to(series_id, MediaKind::Season, MAX_SEASONS)
            .await?;
        let mut out = Vec::with_capacity(seasons.len());
        for season in seasons {
            let episodes = self
                .fetch_children_up_to(&season.id, MediaKind::Episode, MAX_EPISODES)
                .await?;
            out.push((season, episodes));
        }
        Ok(out)
    }

    /// Episodes of a single season (used when a season is opened directly).
    ///
    /// Reads page by page up to [`MAX_EPISODES`]: one [`PAGE_SIZE`] page is not the whole season,
    /// so returning the first page alone would drop the tail of a long season without a word.
    pub async fn season_episodes(&self, season_id: &ItemId) -> Result<Vec<MediaItem>, AppError> {
        self.fetch_children_up_to(season_id, MediaKind::Episode, MAX_EPISODES)
            .await
    }

    /// Direct children of `parent` in server order, read page by page up to `max_items`.
    ///
    /// The one place that turns a bounded list of children into requests: seasons of a series and
    /// episodes of a season are the same read, so they share it instead of agreeing by hand. Every
    /// page goes through [`Self::library_items`], so the write-through cache has one owner.
    ///
    /// `max_items` is a ceiling, never a target: the loop stops when [`next_page`] says there is no
    /// page left to read, so a bound larger than the server's list returns the whole list, and a
    /// list longer than the bound returns exactly the bound.
    async fn fetch_children_up_to(
        &self,
        parent: &ItemId,
        kind: MediaKind,
        max_items: usize,
    ) -> Result<Vec<MediaItem>, AppError> {
        let mut items: Vec<MediaItem> = Vec::new();
        let mut start_index = 0;
        loop {
            // `library_items` names its parent parameter `LibraryId`, and a season or series item
            // is exactly what a parent is here, so the id is passed through unchanged.
            let page = self
                .library_items(
                    &LibraryId::new(parent.as_str()),
                    Some(kind),
                    Some((SORT_BY_INDEX, SortOrder::Ascending)),
                    start_index,
                )
                .await?;
            let room = max_items.saturating_sub(items.len());
            items.extend(page.items.iter().take(room).cloned());
            match next_page(max_items, items.len(), &page) {
                Some(next) => start_index = next,
                None => return Ok(items),
            }
        }
    }

    /// Artwork URL for an item.
    ///
    /// `tag` makes the URL immutable so an image cache can key on it. Returns `None` instead of
    /// an error when there is no session or the item has no artwork: a card that cannot find its
    /// poster must still render.
    pub fn image_url(
        &self,
        item_id: &ItemId,
        kind: ImageKind,
        tag: Option<&str>,
        width: Option<u32>,
    ) -> Result<Option<Url>, AppError> {
        let Ok(client) = self.client() else {
            return Ok(None);
        };
        let mut request = ImageRequest::new(item_id.clone(), kind);
        if let Some(tag) = tag.filter(|tag| !tag.is_empty()) {
            request = request.with_tag(tag);
        }
        if let Some(width) = width {
            request = request.max_width(width);
        }
        match client.image_url(&request) {
            Ok(url) => Ok(Some(url)),
            // A missing image tag is not an error worth failing a screen over.
            Err(_) => Ok(None),
        }
    }

    /// Resolves playback info → delivery mode → stream target for the attached engine.
    pub async fn prepare_playback(
        &self,
        item_id: &ItemId,
        capabilities: &EngineCapabilities,
    ) -> Result<PreparedPlayback, AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        let item = self.item(item_id).await?;
        let start_position = item.user_data.playback_position_ticks.max(0);

        let info = client
            .playback_info(
                item_id,
                &rustflix_ferrofin_api::PlaybackInfoQuery::new(user_id)
                    .at(start_position)
                    .with_direct_play(true, true, true),
            )
            .await?;

        let plan = select_source_plan(&info.media_sources, capabilities)
            .ok_or_else(|| no_compatible_source(&info, item_id))?;
        // A plan can only name a source the response carried; this branch is defensive.
        let source = info
            .source(&plan.media_source_id)
            .ok_or(AppError::NotConnected)?;
        let target =
            client.stream_target(item_id, source, plan.mode, info.play_session_id.as_deref())?;

        Ok(PreparedPlayback {
            request: PlaybackRequest {
                item_id: item_id.clone(),
                title: item.name.clone(),
                source: PlaybackSource::Remote {
                    item_id: item_id.clone(),
                    media_source_id: plan.media_source_id.clone(),
                    url: target.url,
                    headers: target.headers,
                },
                mode: plan.mode,
                start_position_ticks: start_position,
                duration_ticks: item.run_time_ticks,
                tracks: TrackSelection {
                    audio_index: source.default_audio_index(),
                    subtitle_index: source.default_subtitle_index(),
                },
            },
            play_session_id: info.play_session_id,
            media_source_id: plan.media_source_id,
            mode: plan.mode,
            duration_ticks: item.run_time_ticks,
            resume_position_ticks: start_position,
        })
    }

    /// Installs the platform engine's controller. Called once by the desktop composition root.
    pub async fn attach_playback(&self, controller: PlaybackController) {
        let mut guard = self.inner.playback.lock().await;
        *guard = Some(controller);
    }

    pub async fn playback_snapshot(&self) -> Option<PlaybackSnapshot> {
        let guard = self.inner.playback.lock().await;
        guard.as_ref().map(PlaybackController::snapshot)
    }

    /// Plays a downloaded file with no network access at all.
    pub async fn play_offline(&self, item_id: &ItemId) -> Result<(), AppError> {
        let Some(item) = self.offline_item(item_id)? else {
            return Err(AppError::InvalidInput {
                field: "offline item",
                message: "this item is not downloaded; download it before playing offline"
                    .to_owned(),
            });
        };
        let request = crate::playback::offline_request(
            item.item_id.clone(),
            item.display_name(),
            item.file_path.clone(),
            item.run_time_ticks,
            item.resume_position_ticks,
        );
        self.play(request).await
    }

    pub async fn start_playback(&self, prepared: PreparedPlayback) -> Result<(), AppError> {
        self.play(prepared.request).await
    }

    pub async fn pause_playback(&self) -> Result<(), AppError> {
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        controller.pause().await?;
        Ok(())
    }

    pub async fn resume_playback(&self) -> Result<(), AppError> {
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        controller.resume().await?;
        Ok(())
    }

    pub async fn seek_playback(&self, ticks: Ticks) -> Result<Ticks, AppError> {
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        Ok(controller.seek_to(ticks).await?)
    }

    pub async fn stop_playback(&self) -> Result<(), AppError> {
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        controller.stop().await?;
        Ok(())
    }

    /// Applies outstanding engine events and reports progress; the UI calls this on its tick.
    pub async fn pump_playback(&self) {
        let mut guard = self.inner.playback.lock().await;
        if let Some(controller) = guard.as_mut() {
            while let Some(event) = controller.try_next_event() {
                if controller.handle_event(event).await.is_err() {
                    break;
                }
            }
            controller.tick().await;
        }
    }

    /// Hands one request to the attached controller.
    async fn play(&self, request: PlaybackRequest) -> Result<(), AppError> {
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        controller.play(request).await?;
        Ok(())
    }

    /// Writes items through to the metadata cache for offline and instant first paint.
    pub(crate) async fn cache_items(&self, items: &[MediaItem]) {
        if items.is_empty() {
            return;
        }
        let Some(profile) = self.active_profile() else {
            return;
        };
        let repo = self.inner.media.clone();
        let items = items.to_vec();
        let now = now_unix();
        write_through_cache(move || repo.put_many(profile.id, &items, now)).await;
    }

    /// Writes the library list through to SQLite so the sidebar can paint before the network.
    async fn persist_libraries(&self, records: &[LibraryRecord]) {
        let Some(profile) = self.active_profile() else {
            return;
        };
        let repo = self.inner.libraries.clone();
        let records = records.to_vec();
        let now = now_unix();
        write_through_cache(move || repo.replace_for_server(profile.id, &records, now)).await;
    }

    /// Reads a typed setting; `None` when it was never written.
    pub fn get_setting<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, AppError> {
        Ok(self.inner.settings.get::<T>(key)?)
    }

    /// Writes a typed setting.
    pub fn set_setting<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<(), AppError> {
        Ok(self.inner.settings.set(key, value)?)
    }
}

/// Public system info of a server, after a successful ping.
async fn health_check(client: &FerrofinClient) -> Result<ServerInfo, AppError> {
    Ok(client.health().await?.info)
}

/// Item-type restriction in the form the API expects (`IncludeItemTypes`).
fn type_filter(kinds: &[MediaKind]) -> Vec<String> {
    kinds.iter().map(|kind| kind.as_str().to_owned()).collect()
}

/// One page of `parent`'s children, name-sorted unless the caller asked otherwise.
fn paged_children_query(
    parent: &str,
    kind: Option<MediaKind>,
    sort: Option<(&str, SortOrder)>,
    start_index: u32,
) -> ItemsQuery {
    let (field, order) = sort.unwrap_or((SORT_BY_NAME, SortOrder::Ascending));
    let query = ItemsQuery::in_parent(ItemId::new(parent))
        .page(start_index, PAGE_SIZE)
        .with_sort(field, order);
    match kind {
        Some(kind) => query.of_types(type_filter(&[kind])),
        None => query,
    }
}

/// Offset of the page to read next, or `None` when the caller's children have been read out.
///
/// `max_items` is the caller's ceiling ([`MAX_SEASONS`] for a series' seasons, [`MAX_EPISODES`] for
/// a season's episodes), counted in items already accumulated. Three ways to stop: the ceiling is
/// reached, the server returned no items, or the server cannot offer a following page (short
/// page, or the total it reported is reached). A *full* page whose total the server did not report
/// keeps going: [`ItemsPage::has_more`] answers `false` for "unknown", so that decision rests on
/// [`ItemsPage::next_start_index`], which only promises a page after one that could be followed by
/// another.
fn next_page(max_items: usize, accumulated: usize, page: &ItemsPage) -> Option<u32> {
    if accumulated >= max_items || page.items.is_empty() {
        return None;
    }
    page.next_start_index()
}

/// The failure to report when no offered rendition matches what the engine can decode.
fn no_compatible_source(info: &PlaybackInfo, item_id: &ItemId) -> AppError {
    AppError::Playback(PlaybackError::NoCompatibleSource {
        source_id: info
            .primary_source()
            .map(|source| source.id.clone())
            .unwrap_or_else(|| item_id.to_string()),
    })
}

fn library_record(item: MediaItem) -> LibraryRecord {
    LibraryRecord {
        id: LibraryId::new(item.id.as_str()),
        name: item.name,
        collection_type: item.collection_type,
        image_tag: item.primary_image_tag,
    }
}

/// Runs a synchronous store write off the async executor.
///
/// A cache write that fails must never fail a screen that already has its data, so the outcome -
/// including a panicking writer, which surfaces as a `JoinError` - is deliberately dropped: the
/// cache is an optimisation, not a source of truth.
async fn write_through_cache<T: Send + 'static>(write: impl FnOnce() -> T + Send + 'static) {
    let _ = tokio::task::spawn_blocking(write).await;
}

fn device_id(settings: &SettingsRepo) -> Result<String, AppError> {
    if let Some(existing) = settings.get::<String>(DEVICE_ID_KEY)? {
        if !existing.trim().is_empty() {
            return Ok(existing);
        }
    }
    let generated = uuid::Uuid::new_v4().to_string();
    settings.set(DEVICE_ID_KEY, &generated)?;
    Ok(generated)
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "RustFlix device".to_owned())
}

/// Seconds since the Unix epoch, or `0` when the system clock predates it.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Re-exported for the UI so it never needs `rustflix_ferrofin_api` directly.
pub use rustflix_ferrofin_api::SortOrder as UserSortOrder;

#[cfg(test)]
mod tests {
    use super::*;

    /// One server page of `count` episodes, as the client would hand it back.
    fn page(count: usize, start_index: u32, total: Option<u32>) -> ItemsPage {
        ItemsPage {
            items: (0..count)
                .map(|index| {
                    MediaItem::new(
                        format!("ep-{index}"),
                        format!("Episode {index}"),
                        MediaKind::Episode,
                    )
                })
                .collect(),
            total_record_count: total,
            start_index,
            limit: Some(PAGE_SIZE),
        }
    }

    fn full_page(total: Option<u32>) -> ItemsPage {
        page(PAGE_SIZE as usize, 0, total)
    }

    #[test]
    fn paging_stops_at_the_episode_limit() {
        let endless = full_page(Some(10_000));
        assert_eq!(next_page(MAX_EPISODES, MAX_EPISODES, &endless), None);
        assert_eq!(next_page(MAX_EPISODES, MAX_EPISODES + 1, &endless), None);
        // One short of the limit still asks for the page that fills it.
        assert_eq!(
            next_page(MAX_EPISODES, MAX_EPISODES - 1, &endless),
            Some(PAGE_SIZE)
        );
    }

    /// `series_children` pages two levels with two different ceilings; the seasons one is small
    /// enough that the limit, not the server, is what stops it.
    #[test]
    fn paging_uses_the_callers_limit_not_a_fixed_one() {
        // A series with more seasons than the cap: stop after MAX_SEASONS, before the server runs
        // out. The same page under the episode ceiling would keep going, so the limit is what
        // decides.
        let many_seasons = full_page(Some(5_000));
        assert_eq!(next_page(MAX_SEASONS, MAX_SEASONS, &many_seasons), None);
        assert_eq!(
            next_page(MAX_SEASONS, MAX_SEASONS - 1, &many_seasons),
            Some(PAGE_SIZE)
        );
        assert_eq!(
            next_page(MAX_EPISODES, MAX_SEASONS - 1, &many_seasons),
            Some(PAGE_SIZE)
        );
        // A series that fits in one page is returned whole however small the ceiling is: the
        // bound is a ceiling, not a target, so no season is dropped to reach it.
        let all_seasons = page(3, 0, Some(3));
        assert_eq!(next_page(MAX_SEASONS, 3, &all_seasons), None);
    }

    #[test]
    fn paging_stops_on_an_empty_page() {
        let empty = page(0, PAGE_SIZE, Some(10_000));
        assert_eq!(next_page(MAX_EPISODES, 0, &empty), None);
    }

    #[test]
    fn paging_stops_when_the_server_has_no_more() {
        let all_in_one_page = full_page(Some(PAGE_SIZE));
        assert!(!all_in_one_page.has_more());
        assert_eq!(next_page(MAX_EPISODES, 0, &all_in_one_page), None);

        let short_page = page(3, 0, Some(PAGE_SIZE));
        assert!(!short_page.has_more());
        assert_eq!(next_page(MAX_EPISODES, 0, &short_page), None);
    }

    #[test]
    fn paging_continues_after_a_full_page_of_unknown_length() {
        let unknown_total = full_page(None);
        // "Unknown" is not a claim of more, so the page shape alone has to keep the loop going.
        assert!(!unknown_total.has_more());
        assert_eq!(next_page(MAX_EPISODES, 0, &unknown_total), Some(PAGE_SIZE));
    }
}
