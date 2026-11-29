//! Service bridge between the Dioxus UI and `app-core`.
//!
//! The UI thread never blocks on network or SQLite work: requests go into a channel that a
//! dedicated thread owns (with its own Tokio runtime), and screen-ready updates come back the
//! same way. Every update carries a `Loadable`/message so a failed panel can render its own error
//! without taking the screen down.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use rustflix_app_core::{
    AppCore, AppPaths, ConnectRequest as CoreConnectRequest, ConnectedServer, HomeSections,
};
use rustflix_domain::{ItemId, MediaKind};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::data::{
    ConnectRequest, DetailsData, DownloadAction, DownloadsData, FilterChip, HomeData, LibraryData,
    Loadable, OfflineData, RowState, SearchData, SeasonGroup,
};

/// Work the UI asks the service layer to perform.
///
/// Named `ServiceRequest` rather than `Request` so the import site says which request it is: the
/// UI has three of them (`data::ConnectRequest`, `app_core::ConnectRequest` and this one).
#[derive(Clone, Debug)]
pub enum ServiceRequest {
    Connect(ConnectRequest),
    LoadHome,
    LoadLibrary {
        kind: MediaKind,
    },
    Search(String),
    OpenItem(ItemId),
    Play(ItemId),
    Pause,
    Resume,
    SeekTo(i64),
    Stop,
    /// Downloads the server's original file for this item.
    DownloadItem(ItemId),
    LoadDownloads,
    DownloadAction {
        job_id: rustflix_domain::JobId,
        action: DownloadAction,
    },
    LoadOffline,
    /// Plays a downloaded file with no network access.
    PlayOffline(ItemId),
    /// Polls playback state, the download queue and pending download events.
    PollStatus,
}

/// Screen-ready result of one request.
///
/// One variant per thing that can arrive from the service thread; each carries enough for a single
/// panel to re-render, so a failure never has to blank the whole screen.
#[derive(Clone, Debug)]
pub enum ServiceUpdate {
    Connected { server: String, user: String },
    ConnectFailed(String),
    Home(Box<HomeData>),
    HomeFailed(String),
    Library { kind: MediaKind, data: LibraryData },
    Search { query: String, data: SearchData },
    Details(Box<DetailsData>),
    PlaybackState(Option<crate::screens::playback::PlaybackView>),
    Playback(String),
    Downloads(Box<DownloadsData>),
    Offline(Box<OfflineData>),
    DownloadNote(String),
    Error(String),
}

/// Handle used by the UI. Cloneable and non-blocking.
#[derive(Clone)]
pub struct Service {
    requests: UnboundedSender<ServiceRequest>,
    updates: Arc<Mutex<Receiver<ServiceUpdate>>>,
}

impl Service {
    /// Starts the service thread. If the runtime cannot start, updates report the failure
    /// instead of the UI silently doing nothing.
    pub fn start() -> Self {
        let (request_tx, request_rx) = unbounded_channel();
        let (update_tx, update_rx) = std::sync::mpsc::channel();
        let updates = Arc::new(Mutex::new(update_rx));

        let spawn = std::thread::Builder::new()
            .name("rustflix-service".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(err) => {
                        let _ = update_tx.send(ServiceUpdate::Error(format!(
                            "The background service could not start: {err}"
                        )));
                        return;
                    }
                };
                runtime.block_on(run_service(request_rx, update_tx));
            });

        if spawn.is_err() {
            // The service thread could not start (resource exhaustion). Hand back a handle whose
            // channel is closed: requests are dropped and the UI keeps running.
            let (dead_requests, _dead_receiver) = unbounded_channel();
            let (_dead_updates, closed_updates) = std::sync::mpsc::channel();
            return Self {
                requests: dead_requests,
                updates: Arc::new(Mutex::new(closed_updates)),
            };
        }
        Self {
            requests: request_tx,
            updates,
        }
    }

    /// Queues a request for the service thread.
    ///
    /// Fire and forget: a request lost because the service thread is gone is not reported back, and
    /// the UI keeps running on the state it already has.
    pub fn send(&self, request: ServiceRequest) {
        let _ = self.requests.send(request);
    }

    /// Non-blocking drain of pending updates.
    pub fn drain(&self) -> Vec<ServiceUpdate> {
        let mut out = Vec::new();
        let Ok(receiver) = self.updates.lock() else {
            return out;
        };
        // `try_recv` also fails once the service thread is gone; treating that like "no updates"
        // leaves the UI on its last snapshot instead of blocking or spinning.
        while let Ok(update) = receiver.try_recv() {
            out.push(update);
        }
        out
    }
}

async fn run_service(mut requests: UnboundedReceiver<ServiceRequest>, updates: UpdateSender) {
    let core = match AppCore::open(
        AppPaths::resolve().unwrap_or_else(|_| AppPaths::from_root("rustflix-data")),
    )
    .await
    {
        Ok(core) => core,
        Err(err) => {
            notify(&updates, ServiceUpdate::Error(err.user_message()));
            return;
        }
    };

    match core.restore().await {
        Ok(Some(connected)) => load_session(&core, &connected, &updates).await,
        Ok(None) => {}
        Err(err) => {
            // A stale token is not fatal: the user is sent back to the connect screen.
            notify(&updates, ServiceUpdate::ConnectFailed(err.user_message()));
        }
    }

    while let Some(request) = requests.recv().await {
        dispatch(&core, request, &updates).await;
    }
}

/// Channel the service thread answers on.
type UpdateSender = std::sync::mpsc::Sender<ServiceUpdate>;

/// Sends one update. A closed receiver (UI gone) is not an error worth propagating.
fn notify(updates: &UpdateSender, update: ServiceUpdate) {
    let _ = updates.send(update);
}

/// Routes one request to the smallest helper that can serve it.
async fn dispatch(core: &AppCore, request: ServiceRequest, updates: &UpdateSender) {
    match request {
        ServiceRequest::Connect(request) => connect(core, request, updates).await,
        ServiceRequest::LoadHome => send_home(core, updates).await,
        ServiceRequest::LoadLibrary { kind } => send_library(core, kind, updates).await,
        ServiceRequest::Search(query) => search(core, query, updates).await,
        ServiceRequest::OpenItem(item_id) => open_item(core, item_id, updates).await,
        playback @ (ServiceRequest::Play(_)
        | ServiceRequest::Pause
        | ServiceRequest::Resume
        | ServiceRequest::SeekTo(_)
        | ServiceRequest::Stop
        | ServiceRequest::PlayOffline(_)
        | ServiceRequest::PollStatus) => playback_request(core, playback, updates).await,
        download @ (ServiceRequest::DownloadItem(_)
        | ServiceRequest::LoadDownloads
        | ServiceRequest::DownloadAction { .. }
        | ServiceRequest::LoadOffline) => download_request(core, download, updates).await,
    }
}

/// URL → health → login → session, then the screens that need a session.
async fn connect(core: &AppCore, request: ConnectRequest, updates: &UpdateSender) {
    let core_request =
        CoreConnectRequest::new(request.server_url, request.username, request.password)
            .allow_insecure_http(request.insecure_ack);
    match core.connect(core_request).await {
        Ok(connected) => load_session(core, &connected, updates).await,
        Err(err) => notify(updates, ServiceUpdate::ConnectFailed(err.user_message())),
    }
}

/// Announces a session and loads the screens that need one.
///
/// Both the restore path and the connect path land here, so a successful sign-in and a restored
/// token always open the same set of screens.
async fn load_session(core: &AppCore, connected: &ConnectedServer, updates: &UpdateSender) {
    notify(
        updates,
        ServiceUpdate::Connected {
            server: connected.profile.name.clone(),
            user: connected.user_name.clone(),
        },
    );
    send_home(core, updates).await;
    for kind in [MediaKind::Movie, MediaKind::Series] {
        send_library(core, kind, updates).await;
    }
}

async fn search(core: &AppCore, query: String, updates: &UpdateSender) {
    let data = match core.search(&query, None).await {
        Ok(items) => SearchData {
            query: query.clone(),
            results: Loadable::Ready(items),
        },
        Err(err) => SearchData {
            query: query.clone(),
            results: Loadable::failed(err.user_message()),
        },
    };
    notify(updates, ServiceUpdate::Search { query, data });
}

/// Item details plus, for a series or season, its episode tree.
async fn open_item(core: &AppCore, item_id: ItemId, updates: &UpdateSender) {
    let item = match core.item(&item_id).await {
        Ok(item) => item,
        Err(err) => {
            notify(updates, ServiceUpdate::Error(err.user_message()));
            return;
        }
    };
    let seasons = match item.kind {
        MediaKind::Series => match core.series_children(&item.id).await {
            Ok(seasons) => season_groups(&seasons),
            Err(err) => {
                // The series itself still renders; the season list stays empty and says why.
                notify(updates, ServiceUpdate::Error(err.user_message()));
                Vec::new()
            }
        },
        MediaKind::Season => match core.season_episodes(&item.id).await {
            Ok(episodes) => vec![SeasonGroup {
                season: item.index_number.unwrap_or(1),
                name: Some(item.name.clone()),
                episodes,
            }],
            Err(err) => {
                notify(updates, ServiceUpdate::Error(err.user_message()));
                Vec::new()
            }
        },
        _ => Vec::new(),
    };
    notify(
        updates,
        ServiceUpdate::Details(Box::new(DetailsData {
            resume_ticks: Some(item.user_data.playback_position_ticks).filter(|ticks| *ticks > 0),
            item,
            seasons,
            downloaded: false,
        })),
    );
}

async fn playback_request(core: &AppCore, request: ServiceRequest, updates: &UpdateSender) {
    match request {
        ServiceRequest::Play(item_id) => play(core, item_id, updates).await,
        ServiceRequest::PollStatus => poll_status(core, updates).await,
        transport => {
            let message = transport_message(core, transport).await;
            notify(updates, ServiceUpdate::Playback(message));
        }
    }
}

/// Runs one transport command and returns the line to report for it.
///
/// Every transport command reports the same way — a success label or the error's user-facing
/// message — so they share one table instead of five copies of the same `match`.
async fn transport_message(core: &AppCore, request: ServiceRequest) -> String {
    let result = match request {
        ServiceRequest::Pause => core.pause_playback().await.map(|()| "Paused".to_owned()),
        ServiceRequest::Resume => core.resume_playback().await.map(|()| "Playing".to_owned()),
        ServiceRequest::SeekTo(ticks) => core
            .seek_playback(ticks)
            .await
            .map(|position| format!("Position {}", rustflix_domain::format_position(position))),
        ServiceRequest::Stop => core.stop_playback().await.map(|()| "Stopped".to_owned()),
        ServiceRequest::PlayOffline(item_id) => core
            .play_offline(&item_id)
            .await
            .map(|()| "Playing from local storage…".to_owned()),
        other => unreachable!("dispatch routed {other:?} to the playback handler"),
    };
    match result {
        Ok(message) => message,
        Err(err) => err.user_message(),
    }
}

/// Playback state, pending download events and the queue, in one poll.
async fn poll_status(core: &AppCore, updates: &UpdateSender) {
    let view = core.playback_snapshot().await.map(playback_view);
    notify(updates, ServiceUpdate::PlaybackState(view));
    for event in core.drain_download_events() {
        if let Some(note) = download_note(&event) {
            notify(updates, ServiceUpdate::DownloadNote(note));
        }
    }
    send_downloads(core, updates);
}

async fn play(core: &AppCore, item_id: ItemId, updates: &UpdateSender) {
    if core.playback_snapshot().await.is_none() {
        notify(
            updates,
            ServiceUpdate::Playback(
                "Playback is not available in this build yet (no engine attached — see docs/ADR/0003)."
                    .to_owned(),
            ),
        );
        return;
    }
    let capabilities = rustflix_domain::EngineCapabilities::default();
    let outcome = match core.prepare_playback(&item_id, &capabilities).await {
        Ok(prepared) => core
            .start_playback(prepared)
            .await
            .map(|()| "Preparing playback…".to_owned()),
        Err(err) => Err(err),
    };
    notify(
        updates,
        match outcome {
            Ok(message) => ServiceUpdate::Playback(message),
            Err(err) => ServiceUpdate::Playback(err.user_message()),
        },
    );
}

async fn download_request(core: &AppCore, request: ServiceRequest, updates: &UpdateSender) {
    match request {
        ServiceRequest::DownloadItem(item_id) => match core.enqueue_download(&item_id).await {
            Ok(job) => notify(
                updates,
                ServiceUpdate::DownloadNote(format!("Queued download {job}.")),
            ),
            Err(err) => notify(updates, ServiceUpdate::DownloadNote(err.user_message())),
        },
        ServiceRequest::LoadDownloads => send_downloads(core, updates),
        ServiceRequest::DownloadAction { job_id, action } => {
            let result = match action {
                DownloadAction::Pause => core.pause_download(job_id).await,
                DownloadAction::Resume => core.resume_download(job_id).await,
                DownloadAction::Cancel => core.cancel_download(job_id).await,
                DownloadAction::Retry => core.retry_download(job_id).await,
                DownloadAction::Remove => core.remove_download(job_id, false).await,
            };
            let note = match result {
                Ok(()) => format!("{} applied.", action.label()),
                Err(err) => err.user_message(),
            };
            notify(updates, ServiceUpdate::DownloadNote(note));
            send_downloads(core, updates);
        }
        ServiceRequest::LoadOffline => send_offline(core, updates),
        other => unreachable!("dispatch routed {other:?} to the download handler"),
    }
}

fn send_offline(core: &AppCore, updates: &UpdateSender) {
    let data = match core.offline_items() {
        Ok(items) => {
            let used = items.iter().map(|item| item.size_bytes).sum();
            OfflineData {
                items: Loadable::Ready(items),
                used_bytes: used,
            }
        }
        Err(err) => OfflineData {
            items: Loadable::failed(err.user_message()),
            used_bytes: 0,
        },
    };
    notify(updates, ServiceUpdate::Offline(Box::new(data)));
}

pub fn season_groups(
    seasons: &[(rustflix_domain::MediaItem, Vec<rustflix_domain::MediaItem>)],
) -> Vec<SeasonGroup> {
    seasons
        .iter()
        .map(|(season, episodes)| SeasonGroup {
            season: season.index_number.unwrap_or(0),
            name: Some(season.name.clone()),
            episodes: episodes.clone(),
        })
        .collect()
}

fn send_downloads(core: &AppCore, updates: &UpdateSender) {
    let jobs = core.download_jobs();
    let (used, free) = core.download_storage();
    notify(
        updates,
        ServiceUpdate::Downloads(Box::new(DownloadsData {
            jobs: Loadable::Ready(jobs),
            used_bytes: used,
            total_bytes: used.saturating_add(free),
        })),
    );
}

/// Turns a download event into a short, token-free line for the toast host.
pub fn download_note(event: &rustflix_domain::DownloadEvent) -> Option<String> {
    match event {
        rustflix_domain::DownloadEvent::Queued { item_name, .. } => {
            Some(format!("Queued {item_name}."))
        }
        rustflix_domain::DownloadEvent::StateChanged { state, .. } => {
            Some(format!("Download {}.", state.label().to_lowercase()))
        }
        rustflix_domain::DownloadEvent::Progress { progress, .. } => progress
            .fraction()
            .map(|fraction| format!("Downloading {:.0}%", fraction * 100.0)),
        rustflix_domain::DownloadEvent::Completed { offline, .. } => {
            Some(format!("Downloaded {}.", offline.display_name()))
        }
        rustflix_domain::DownloadEvent::Failed { reason, .. } => {
            Some(format!("Download failed: {reason}"))
        }
        rustflix_domain::DownloadEvent::Removed { .. } => Some("Download removed.".to_owned()),
    }
}

/// Maps a controller snapshot to the playback screen's view model.
pub fn playback_view(
    snapshot: rustflix_app_core::PlaybackSnapshot,
) -> crate::screens::playback::PlaybackView {
    let item_title = snapshot
        .current
        .as_ref()
        .map(|current| current.title.clone())
        .unwrap_or_else(|| "Nothing playing".to_owned());
    crate::screens::playback::PlaybackView {
        title: item_title,
        state_label: snapshot.state.label().to_owned(),
        position_ticks: snapshot.position_ticks,
        duration_ticks: snapshot.duration_ticks,
        is_playing: matches!(snapshot.state, rustflix_domain::PlaybackState::Playing),
        warning: snapshot.warning,
    }
}

async fn send_home(core: &AppCore, updates: &UpdateSender) {
    let update = match core.home().await {
        Ok(sections) => ServiceUpdate::Home(Box::new(home_data(&sections))),
        Err(err) => ServiceUpdate::HomeFailed(err.user_message()),
    };
    notify(updates, update);
}

async fn send_library(core: &AppCore, kind: MediaKind, updates: &UpdateSender) {
    let libraries = core.libraries().await;
    let data = match libraries {
        Ok(libraries) => {
            let Some(library) = libraries
                .iter()
                .find(|library| library_matches(library.collection_type.as_deref(), kind))
            else {
                return;
            };
            let parent = rustflix_domain::LibraryId::new(library.id.as_str());
            match core.library_items(&parent, Some(kind), None, 0).await {
                Ok(page) => library_data(kind, Loadable::Ready(page.items)),
                Err(err) => library_data(kind, Loadable::failed(err.user_message())),
            }
        }
        Err(err) => library_data(kind, Loadable::failed(err.user_message())),
    };
    notify(updates, ServiceUpdate::Library { kind, data });
}

fn library_matches(collection_type: Option<&str>, kind: MediaKind) -> bool {
    match kind {
        MediaKind::Movie => matches!(collection_type, Some("movies")),
        MediaKind::Series => matches!(collection_type, Some("tvshows")),
        _ => false,
    }
}

/// Home sections → the screen's independent rows.
pub fn home_data(sections: &HomeSections) -> HomeData {
    let hero = sections
        .hero
        .clone()
        .map_or(Loadable::Ready(None), |item| Loadable::Ready(Some(item)));
    let rows = vec![
        RowState {
            id: "continue",
            title: "Continue Watching",
            state: section_state(&sections.continue_watching),
        },
        RowState {
            id: "recent_movies",
            title: "Recently Added Movies",
            state: section_state(&sections.recent_movies),
        },
        RowState {
            id: "recent_episodes",
            title: "Recently Added Episodes",
            state: section_state(&sections.recent_episodes),
        },
    ];
    HomeData { hero, rows }
}

fn section_state(
    section: &rustflix_app_core::HomeSection,
) -> Loadable<Vec<rustflix_domain::MediaItem>> {
    match &section.error {
        Some(error) => Loadable::failed(error.message.clone()),
        None => Loadable::Ready(section.items.clone()),
    }
}

/// Library grid data for one media kind.
pub fn library_data(
    kind: MediaKind,
    items: Loadable<Vec<rustflix_domain::MediaItem>>,
) -> LibraryData {
    let chip: &'static str = match kind {
        MediaKind::Movie => "movies",
        MediaKind::Series => "series",
        _ => "all",
    };
    LibraryData {
        chips: vec![FilterChip {
            id: chip,
            label: "All",
        }],
        active_chip: chip,
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_app_core::{HomeSection, SectionError};
    use rustflix_domain::MediaItem;

    fn item(id: &str) -> MediaItem {
        MediaItem::new(id, id.to_uppercase(), MediaKind::Movie)
    }

    #[test]
    fn season_groups_preserve_order_and_names() {
        let season = MediaItem {
            index_number: Some(2),
            ..MediaItem::new("s2", "Season 2", MediaKind::Season)
        };
        let episode = MediaItem::new("e1", "Pilot", MediaKind::Episode);
        let groups = season_groups(&[(season, vec![episode.clone()])]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].season, 2);
        assert_eq!(groups[0].name.as_deref(), Some("Season 2"));
        assert_eq!(groups[0].episodes, vec![episode]);

        let unnamed = MediaItem::new("s3", "Specials", MediaKind::Season);
        assert_eq!(season_groups(&[(unnamed, vec![])]).len(), 1);
    }

    #[test]
    fn home_rows_keep_per_section_errors() {
        let sections = HomeSections {
            hero: Some(item("h")),
            continue_watching: HomeSection {
                items: vec![item("c1")],
                error: None,
            },
            recent_movies: HomeSection {
                items: Vec::new(),
                error: Some(SectionError {
                    message: "Movies are unavailable.".into(),
                    retryable: true,
                }),
            },
            recent_episodes: HomeSection::default(),
            libraries: Vec::new(),
            libraries_error: None,
        };
        let data = home_data(&sections);
        assert_eq!(data.rows.len(), 3);
        assert!(matches!(data.hero, Loadable::Ready(Some(_))));
        assert!(matches!(data.rows[0].state, Loadable::Ready(ref items) if items.len() == 1));
        assert!(data.rows[1].state.error_message().is_some());
        assert!(matches!(data.rows[2].state, Loadable::Ready(ref items) if items.is_empty()));
    }

    #[test]
    fn library_mapping_matches_collection_types() {
        assert!(library_matches(Some("movies"), MediaKind::Movie));
        assert!(!library_matches(Some("tvshows"), MediaKind::Movie));
        assert!(library_matches(Some("tvshows"), MediaKind::Series));
        assert!(!library_matches(None, MediaKind::Series));
        let data = library_data(MediaKind::Series, Loadable::Ready(vec![item("s")]));
        assert_eq!(data.active_chip, "series");
        assert_eq!(data.chips.len(), 1);
    }
}
