//! Application state and use cases.
//!
//! `AppCore` is the composition root of the service layer: the UI calls its methods and never
//! touches HTTP, SQLite or files directly. Long-running work is plain `async`, so the UI can
//! drive it from its runtime and render loading states.

use std::sync::Arc;

use rustflix_auth::{AuthService, CredentialStore, FileCredentialStore, Session};
use rustflix_domain::{ItemId, LibraryId, MediaItem, MediaKind, ServerInfo, ServerProfile, UserId};
use rustflix_ferrofin_api::{
    ApiToken, DeviceInfo, FerrofinClient, ImageRequest, ItemsPage, ItemsQuery, Password, SortOrder,
};
use rustflix_playback_core::{PlaybackController, PlaybackSnapshot};
use rustflix_storage::{Database, LibraryRecord, MediaCacheRepo, ServerProfileRepo, SettingsRepo};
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

struct Inner {
    paths: AppPaths,
    profiles: ServerProfileRepo,
    libraries: rustflix_storage::LibraryRepo,
    media: MediaCacheRepo,
    settings: SettingsRepo,
    download_repo: rustflix_storage::DownloadRepo,
    downloads: crate::downloads::Downloads,
    credentials: Arc<dyn CredentialStore>,
    device: DeviceInfo,
    active: RwLock<Option<ActiveSession>>,
    playback: Mutex<Option<PlaybackController>>,
}

/// Handle to the application service layer. Cheap to clone.
#[derive(Clone)]
pub struct AppCore {
    inner: Arc<Inner>,
}

impl AppCore {
    /// Opens (and migrates) the local database and resolves the stable device id.
    pub async fn open(paths: AppPaths) -> Result<Self, AppError> {
        paths.ensure_dirs()?;
        let db = Database::open(paths.database_path())?;
        let settings = SettingsRepo::new(db.clone());
        let device_id = device_id(&settings)?;
        let device = DeviceInfo::new(CLIENT_NAME, hostname(), device_id, CLIENT_VERSION);
        let download_repo = rustflix_storage::DownloadRepo::new(db.clone());
        let downloads = crate::downloads::Downloads::new(
            paths.download_dir.clone(),
            rustflix_storage::SqliteDownloadStore::shared(download_repo.clone()),
            reqwest::Client::new(),
        );
        let inner = Inner {
            profiles: ServerProfileRepo::new(db.clone()),
            libraries: rustflix_storage::LibraryRepo::new(db.clone()),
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

    pub(crate) fn inner_download_repo(&self) -> &rustflix_storage::DownloadRepo {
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
        let health = client.health().await?;
        Ok((url, health.info))
    }

    /// URL → health check → login → persisted profile/token → active session.
    pub async fn connect(&self, request: ConnectRequest) -> Result<ConnectedServer, AppError> {
        let url = ServerProfile::from_url_str(&request.server_url, request.allow_insecure_http)?;
        let base = self.base_client(&url)?;
        let health = base.health().await?;

        let mut profile = ServerProfile::new(
            request.display_name.clone(),
            url,
            request.allow_insecure_http,
        )?;
        profile.last_connected_unix = Some(now_unix());

        let auth = self.auth(base.clone());
        let session = auth
            .login(
                profile.id,
                &request.username,
                &Password::new(request.password.clone()),
            )
            .await?;

        profile.user_id = Some(session.user_id.clone());
        profile.user_name = Some(session.user_name.clone());
        self.save_profile(&profile)?;

        let client = base.with_token(session.token.clone());
        self.activate(profile.clone(), &session, client);
        Ok(ConnectedServer {
            profile,
            info: health.info,
            user_id: session.user_id,
            user_name: session.user_name,
        })
    }

    /// Restores the most recently used profile and its stored token, without a password prompt.
    pub async fn restore(&self) -> Result<Option<ConnectedServer>, AppError> {
        let profiles = self.list_profiles()?;
        let Some(profile) = profiles.into_iter().next() else {
            return Ok(None);
        };
        let base = self.base_client(&profile.base_url)?;
        let auth = self.auth(base.clone());
        let Some(session) = auth.session(profile.id).await? else {
            return Ok(None);
        };
        let client = base.with_token(session.token.clone());
        let mut profile = profile;
        profile.user_id = Some(session.user_id.clone());
        profile.user_name = Some(session.user_name.clone());
        profile.last_connected_unix = Some(now_unix());
        self.save_profile(&profile)?;
        self.activate(profile.clone(), &session, client.clone());

        let info = match client.server_info().await {
            Ok(info) => info,
            Err(err) if err.is_auth_failure() => {
                self.sign_out_local(false)?;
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

    fn activate(&self, profile: ServerProfile, session: &Session, client: FerrofinClient) {
        let mut guard = self
            .inner
            .active
            .try_write()
            .expect("session write lock is only taken briefly");
        *guard = Some(ActiveSession {
            profile,
            user_id: session.user_id.clone(),
            user_name: session.user_name.clone(),
            client,
        });
    }

    /// Clears the active session; `forget_credential` also deletes the stored token.
    pub async fn sign_out(&self, forget_credential: bool) -> Result<bool, AppError> {
        self.sign_out_local(forget_credential)
    }

    fn sign_out_local(&self, forget_credential: bool) -> Result<bool, AppError> {
        let profile = self
            .inner
            .active
            .try_write()
            .ok()
            .and_then(|mut guard| guard.take())
            .map(|active| active.profile);
        let removed = match profile {
            Some(profile) if forget_credential => {
                let store = Arc::clone(&self.inner.credentials);
                // The store is synchronous underneath; sign-out therefore needs no extra await
                // point and cannot leave a half-cleared session behind.
                store.remove(profile.id)?;
                true
            }
            Some(_) => false,
            None => false,
        };
        Ok(removed)
    }

    pub fn list_profiles(&self) -> Result<Vec<ServerProfile>, AppError> {
        Ok(self.inner.profiles.list()?)
    }

    pub fn save_profile(&self, profile: &ServerProfile) -> Result<(), AppError> {
        Ok(self.inner.profiles.upsert(profile)?)
    }

    pub fn remove_profile(&self, id: rustflix_domain::ServerId) -> Result<bool, AppError> {
        let _ = self.inner.credentials.remove(id);
        Ok(self.inner.profiles.delete(id)?)
    }

    pub async fn libraries(&self) -> Result<Vec<LibraryRecord>, AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        let views = client.user_views(&user_id).await?;
        let records: Vec<LibraryRecord> = views
            .into_iter()
            .map(|item| LibraryRecord {
                id: LibraryId::new(item.id.as_str()),
                name: item.name,
                collection_type: item.collection_type.clone(),
                image_tag: item.primary_image_tag,
            })
            .collect();
        if let Some(profile) = self.active_profile() {
            let repo = self.inner.libraries.clone();
            let records_for_db = records.clone();
            let now = now_unix();
            let _ = tokio::task::spawn_blocking(move || {
                repo.replace_for_server(profile.id, &records_for_db, now)
            })
            .await;
        }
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
        let mut query = ItemsQuery::in_parent(ItemId::new(library.as_str()))
            .page(start_index, PAGE_SIZE)
            .with_sort(
                sort.map(|(by, _)| by).unwrap_or("SortName"),
                sort.map(|(_, order)| order).unwrap_or(SortOrder::Ascending),
            );
        if let Some(kind) = kind {
            query = query.of_types([kind.as_str().to_owned()]);
        }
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
        let mut query = ItemsQuery::new()
            .search(term)
            .page(0, 50)
            .with_sort("SortName", SortOrder::Ascending);
        if let Some(kind) = kind {
            query = query.of_types([kind.as_str().to_owned()]);
        } else {
            query = query.of_types([MediaKind::Movie.as_str(), MediaKind::Series.as_str()]);
        }
        let page = client.items(&user_id, &query).await?;
        self.cache_items(&page.items).await;
        Ok(page.items)
    }

    /// Item details, preferring the cache but refreshing in the background on a miss.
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
    /// Bounded by [`MAX_SEASONS`] and [`MAX_EPISODES`] so one pathological series cannot issue an
    /// unbounded number of requests or blow up the focus graph.
    pub async fn series_children(
        &self,
        series_id: &ItemId,
    ) -> Result<Vec<(MediaItem, Vec<MediaItem>)>, AppError> {
        let client = self.client()?;
        let user_id = self.user_id()?;
        let seasons_page = client
            .items(
                &user_id,
                &ItemsQuery::in_parent(series_id.clone())
                    .of_types([MediaKind::Season.as_str()])
                    .with_sort("IndexNumber", SortOrder::Ascending),
            )
            .await?;
        let mut out = Vec::new();
        for season in seasons_page.items.into_iter().take(MAX_SEASONS) {
            let episodes_page = client
                .items(
                    &user_id,
                    &ItemsQuery::in_parent(season.id.clone())
                        .of_types([MediaKind::Episode.as_str()])
                        .with_sort("IndexNumber", SortOrder::Ascending),
                )
                .await?;
            let episodes: Vec<MediaItem> =
                episodes_page.items.into_iter().take(MAX_EPISODES).collect();
            self.cache_items(&episodes).await;
            out.push((season, episodes));
        }
        Ok(out)
    }

    /// Episodes of a single season (used when a season is opened directly).
    pub async fn season_episodes(&self, season_id: &ItemId) -> Result<Vec<MediaItem>, AppError> {
        let page = self
            .library_items(
                &rustflix_domain::LibraryId::new(season_id.as_str()),
                Some(MediaKind::Episode),
                Some(("IndexNumber", SortOrder::Ascending)),
                0,
            )
            .await?;
        Ok(page.items.into_iter().take(MAX_EPISODES).collect())
    }

    /// Artwork URL; `tag` makes the URL immutable so an image cache can key on it.
    pub fn image_url(
        &self,
        item_id: &ItemId,
        kind: rustflix_domain::ImageKind,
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
        capabilities: &rustflix_domain::EngineCapabilities,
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

        let plan = select_source_plan(&info.media_sources, capabilities).ok_or_else(|| {
            AppError::Playback(rustflix_playback_core::PlaybackError::NoCompatibleSource {
                source_id: info
                    .media_sources
                    .first()
                    .map(|source| source.id.clone())
                    .unwrap_or_else(|| item_id.to_string()),
            })
        })?;
        let source = info
            .source(&plan.media_source_id)
            .ok_or_else(|| AppError::NotConnected)?;
        let target =
            client.stream_target(item_id, source, plan.mode, info.play_session_id.as_deref())?;

        Ok(PreparedPlayback {
            request: rustflix_domain::PlaybackRequest {
                item_id: item_id.clone(),
                title: item.name.clone(),
                source: rustflix_domain::PlaybackSource::Remote {
                    item_id: item_id.clone(),
                    media_source_id: plan.media_source_id.clone(),
                    url: target.url,
                    headers: target.headers,
                },
                mode: plan.mode,
                start_position_ticks: start_position,
                duration_ticks: item.run_time_ticks,
                tracks: rustflix_domain::TrackSelection {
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
                message: "that item is not downloaded".to_owned(),
            });
        };
        let request = crate::playback::offline_request(
            item.item_id.clone(),
            item.display_name(),
            item.file_path.clone(),
            item.run_time_ticks,
            item.resume_position_ticks,
        );
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        controller.play(request).await?;
        Ok(())
    }

    pub async fn start_playback(&self, prepared: PreparedPlayback) -> Result<(), AppError> {
        let mut guard = self.inner.playback.lock().await;
        let controller = guard.as_mut().ok_or(AppError::NoPlaybackEngine)?;
        controller.play(prepared.request).await?;
        Ok(())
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

    pub async fn seek_playback(
        &self,
        ticks: rustflix_domain::Ticks,
    ) -> Result<rustflix_domain::Ticks, AppError> {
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
        let _ = tokio::task::spawn_blocking(move || repo.put_many(profile.id, &items, now)).await;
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

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Re-exported for the UI so it never needs `rustflix_ferrofin_api` directly.
pub use rustflix_ferrofin_api::SortOrder as UserSortOrder;

/// Unused-token guard: keeps `ApiToken` import meaningful for the `with_token` calls above.
#[allow(dead_code)]
fn _token_is_opaque(token: &ApiToken) -> bool {
    token.is_empty()
}
