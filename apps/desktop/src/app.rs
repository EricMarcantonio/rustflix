//! Application root: navigation, focus store, toast host and screen dispatch.
//!
//! This is the composition root of the shell. It owns UI state (current screen, focus, transient
//! messages, the selected item) and forwards user intent through callbacks. Network, storage and
//! playback are never called here: those arrive with `app-core`, which replaces
//! [`crate::fixtures::session_snapshot`] and the callback bodies.
//!
//! State is held in `Signal`s of plain values and every mutation goes through one of the small
//! helper functions below, so the same intent can be triggered by a mouse click or a key press.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::{ItemId, MediaItem};

use crate::components::empty_state::empty_state;
use crate::components::toast::toast_host;
use crate::data::{DetailsData, DownloadAction, Loadable, ToastKind, ToastMessage};
use crate::fixtures::SessionSnapshot;
use crate::focus::{FocusOutcome, FocusStore};
use crate::nav::{nav_bar, NavState, Screen};
use crate::routing::{activation_for, item_at, item_by_id, Activation, PlayerControl};
use crate::screens::playback::PlaybackView;
use crate::service::{Request as ServiceRequest, Service, Update};
use crate::theme;

/// Window title of the desktop shell.
pub const WINDOW_TITLE: &str = "RustFlix";
/// Default window width in logical pixels.
pub const WINDOW_WIDTH: f64 = 1440.0;
/// Default window height in logical pixels.
pub const WINDOW_HEIGHT: f64 = 900.0;
/// Keyboard hint shown in the status bar.
pub const KEYBOARD_HINT: &str = "Arrow keys move focus · Enter selects · Esc goes back";

fn push_toast(
    mut toasts: Signal<Vec<ToastMessage>>,
    mut next_id: Signal<u64>,
    kind: ToastKind,
    text: impl Into<String>,
) {
    let id = next_id();
    next_id.set(id + 1);
    toasts.write().push(ToastMessage {
        id,
        kind,
        text: text.into(),
    });
}

fn navigate_to(mut nav: Signal<NavState>, mut focus: Signal<FocusStore>, screen: Screen) {
    focus.write().enter_screen(screen);
    nav.write().open_tab(screen);
}

fn go_back(
    mut nav: Signal<NavState>,
    mut focus: Signal<FocusStore>,
    mut selected: Signal<Option<MediaItem>>,
) {
    let previous = nav.write().back();
    match previous {
        Some(screen) => {
            focus.write().return_to_parent(screen);
            if screen != Screen::Details {
                selected.set(None);
            }
        }
        None => {
            let current = nav.read().current();
            focus.write().enter_screen(current);
        }
    }
}

fn open_details(
    mut nav: Signal<NavState>,
    mut focus: Signal<FocusStore>,
    mut selected: Signal<Option<MediaItem>>,
    item: MediaItem,
) {
    selected.set(Some(item));
    nav.write().navigate(Screen::Details);
    focus.write().enter_child_screen(Screen::Details);
}

/// Applies one service update to the UI signals.
///
/// Kept as a free function so every branch is reachable from a unit test without a renderer.
/// Handles the update pump mutates. `Signal` is `Copy`, so this stays a cheap value and keeps
/// `apply_update` to one data parameter instead of nine.
#[derive(Clone, Copy)]
struct UiContext {
    snapshot: Signal<SessionSnapshot>,
    selected: Signal<Option<MediaItem>>,
    connect_status: Signal<Loadable<()>>,
    details: Signal<Option<DetailsData>>,
    playback_view: Signal<PlaybackView>,
    toasts: Signal<Vec<ToastMessage>>,
    next_toast_id: Signal<u64>,
    nav: Signal<NavState>,
    focus: Signal<FocusStore>,
}

fn apply_update(mut ui: UiContext, update: Update) {
    match update {
        Update::Connected { server, user } => {
            {
                let mut current = ui.snapshot.write();
                current.server_label = server;
                current.user_label = user;
            }
            ui.connect_status.set(Loadable::Ready(()));
            navigate_to(ui.nav, ui.focus, Screen::Home);
        }
        Update::ConnectFailed(message) => {
            ui.connect_status.set(Loadable::failed(message.clone()));
            push_toast(ui.toasts, ui.next_toast_id, ToastKind::Error, message);
        }
        Update::Home(data) => {
            ui.snapshot.write().home = *data;
        }
        Update::HomeFailed(message) => {
            ui.snapshot.write().home = crate::data::HomeData {
                hero: Loadable::failed(message.clone()),
                rows: Vec::new(),
            };
            push_toast(ui.toasts, ui.next_toast_id, ToastKind::Error, message);
        }
        Update::Library { kind, data } => match kind {
            rustflix_domain::MediaKind::Movie => ui.snapshot.write().movies = data,
            rustflix_domain::MediaKind::Series => ui.snapshot.write().series = data,
            _ => {}
        },
        Update::Search { data, .. } => {
            ui.snapshot.write().search = data;
        }
        Update::Details(found) => {
            let item = found.item.clone();
            ui.details.set(Some(*found));
            open_details(ui.nav, ui.focus, ui.selected, item);
        }
        Update::PlaybackState(Some(view)) => {
            let active = view.state_label != "idle"
                && view.state_label != "ended"
                && view.state_label != "failed";
            ui.playback_view.set(view);
            if active && ui.nav.read().current() != Screen::Player {
                navigate_to(ui.nav, ui.focus, Screen::Player);
            }
        }
        Update::PlaybackState(None) => {}
        Update::Downloads(data) => {
            ui.snapshot.write().downloads = *data;
        }
        Update::Offline(data) => {
            ui.snapshot.write().offline = *data;
        }
        Update::DownloadNote(note) => {
            push_toast(ui.toasts, ui.next_toast_id, ToastKind::Info, note);
        }
        Update::Playback(message) => {
            push_toast(ui.toasts, ui.next_toast_id, ToastKind::Info, message);
        }
        Update::Error(message) => {
            push_toast(ui.toasts, ui.next_toast_id, ToastKind::Error, message);
        }
    }
}

/// Shell root component.
#[component]
pub fn App() -> Element {
    let layout = LayoutMode::Desktop;
    let nav = use_signal(|| NavState::new(Screen::Connect));
    let mut focus = use_signal(|| FocusStore::new(Screen::Connect, layout));
    let snapshot = use_signal(SessionSnapshot::disconnected);
    let selected = use_signal(|| Option::<MediaItem>::None);
    let mut toasts = use_signal(Vec::<ToastMessage>::new);
    let next_toast_id = use_signal(|| 1_u64);
    let mut connect_status = use_signal(|| Loadable::<()>::Ready(()));
    let details = use_signal(|| Option::<DetailsData>::None);
    let playback_view = use_signal(PlaybackView::default);
    let service = use_signal(Service::start);

    let ui = UiContext {
        snapshot,
        selected,
        connect_status,
        details,
        playback_view,
        toasts,
        next_toast_id,
        nav,
        focus,
    };

    // Drain service updates without blocking the render thread. 100 ms is imperceptible next to
    // the network latency the updates report on.
    let update_service = service();
    use_future(move || {
        let service = update_service.clone();
        async move {
            loop {
                for update in service.drain() {
                    apply_update(ui, update);
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    });

    let snapshot_view = snapshot();
    let screen = nav.read().current();
    let current_focus = focus.read().current().map(str::to_owned);
    let layout_mode = focus.read().layout();

    let page_style = theme::page();
    let main_style = format!(
        "display:flex;flex-direction:column;flex:1 1 auto;overflow-y:auto;padding-bottom:{};",
        theme::space(6)
    );
    let status_padding = format!("{} {}", theme::space(2), theme::scale_px(24, layout_mode));
    let status_style = format!(
        "display:flex;flex-direction:row;justify-content:space-between;gap:{gap};padding:{pad};\
         border-top:1px solid {border};background:{surface};",
        gap = theme::space(4),
        pad = status_padding,
        border = theme::BORDER,
        surface = theme::SURFACE,
    );
    let status_text_style = theme::text(theme::FS_CAPTION, theme::FW_REGULAR, theme::TEXT_TERTIARY);

    let service_handle = service();
    let service_for_keys = service_handle.clone();
    let body = match screen {
        Screen::Connect => rsx! {
            crate::screens::connect::connect {
                server_label: snapshot_view.server_label.clone(),
                status: connect_status(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_submit: {
                    let service = service_handle.clone();
                    move |request| {
                        connect_status.set(Loadable::Loading);
                        service.send(ServiceRequest::Connect(request));
                    }
                },
            }
        },
        Screen::Home => rsx! {
            crate::screens::home::home {
                data: snapshot_view.home.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_play: move |item: ItemId| push_toast(
                    toasts,
                    next_toast_id,
                    ToastKind::Info,
                    format!("Playback is not wired yet ({}).", item.as_str()),
                ),
                on_details: move |item: ItemId| match item_by_id(&snapshot(), &item) {
                    Some(found) => open_details(nav, focus, selected, found),
                    None => push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Error,
                        "That item is no longer available.",
                    ),
                },
                on_select: move |item: ItemId| match item_by_id(&snapshot(), &item) {
                    Some(found) => open_details(nav, focus, selected, found),
                    None => push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Error,
                        "That item is no longer available.",
                    ),
                },
                on_retry: {
                    let service = service_handle.clone();
                    move |_| service.send(ServiceRequest::LoadHome)
                },
            }
        },
        Screen::Movies => rsx! {
            crate::screens::library::library {
                title: "Movies".to_owned(),
                grid_name: "movies".to_owned(),
                data: snapshot_view.movies.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_chip: {
                    let service = service_handle.clone();
                    move |_chip| service.send(ServiceRequest::LoadLibrary {
                        kind: rustflix_domain::MediaKind::Movie,
                    })
                },
                on_select: {
                    let service = service_handle.clone();
                    move |item: ItemId| service.send(ServiceRequest::OpenItem(item))
                },
            }
        },
        Screen::Series => rsx! {
            crate::screens::library::library {
                title: "Series".to_owned(),
                grid_name: "series".to_owned(),
                data: snapshot_view.series.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_chip: {
                    let service = service_handle.clone();
                    move |_chip| service.send(ServiceRequest::LoadLibrary {
                        kind: rustflix_domain::MediaKind::Series,
                    })
                },
                on_select: {
                    let service = service_handle.clone();
                    move |item: ItemId| service.send(ServiceRequest::OpenItem(item))
                },
            }
        },
        Screen::Search => rsx! {
            crate::screens::search::search {
                data: snapshot_view.search.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_query: {
                    let service = service_handle.clone();
                    move |query: String| {
                        if !query.trim().is_empty() {
                            service.send(ServiceRequest::Search(query));
                        }
                    }
                },
                on_select: {
                    let service = service_handle.clone();
                    move |item: ItemId| service.send(ServiceRequest::OpenItem(item))
                },
            }
        },
        Screen::Downloads => rsx! {
            crate::screens::downloads::downloads {
                data: snapshot_view.downloads.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_action: {
                    let service = service_handle.clone();
                    move |(job_id, action): (rustflix_domain::JobId, DownloadAction)| {
                        service.send(ServiceRequest::DownloadAction { job_id, action });
                    }
                },
                on_open_offline: {
                    let service = service_handle.clone();
                    move |_| {
                        service.send(ServiceRequest::LoadOffline);
                        navigate_to(nav, focus, Screen::Offline);
                    }
                },
            }
        },
        Screen::Offline => rsx! {
            crate::screens::offline::offline {
                data: snapshot_view.offline.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_play: {
                    let service = service_handle.clone();
                    move |item: ItemId| service.send(ServiceRequest::PlayOffline(item))
                },
                on_open_downloads: move |_| navigate_to(nav, focus, Screen::Downloads),
            }
        },
        Screen::Settings => rsx! {
            crate::screens::settings::settings {
                server_label: snapshot_view.server_label.clone(),
                user_label: snapshot_view.user_label.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_back: move |_| go_back(nav, focus, selected),
            }
        },
        Screen::Player => {
            let view = playback_view();
            let service_playback = service_handle.clone();
            rsx! {
                crate::screens::playback::playback {
                    view: view.clone(),
                    focus_id: current_focus.clone(),
                    layout: layout_mode,
                    on_play_pause: move |_| {
                        if view.is_playing {
                            service_playback.send(ServiceRequest::Pause);
                        } else {
                            service_playback.send(ServiceRequest::Resume);
                        }
                    },
                    on_seek_back: {
                        let service = service_handle.clone();
                        move |delta: i64| service.send(ServiceRequest::SeekTo((view.position_ticks + delta).max(0)))
                    },
                    on_seek_forward: {
                        let service = service_handle.clone();
                        move |delta: i64| service.send(ServiceRequest::SeekTo(view.position_ticks + delta))
                    },
                    on_stop: {
                        let service = service_handle.clone();
                        move |_| service.send(ServiceRequest::Stop)
                    },
                    on_back: {
                        let service = service_handle.clone();
                        move |_| {
                            service.send(ServiceRequest::Pause);
                            go_back(nav, focus, selected);
                        }
                    },
                }
            }
        }
        Screen::Details => match selected
            .read()
            .clone()
            .or_else(|| item_at(&snapshot_view, "movies", 0))
        {
            Some(item) => {
                let data = details
                    .read()
                    .as_ref()
                    .filter(|found| found.item.id == item.id)
                    .cloned()
                    .unwrap_or(DetailsData {
                        resume_ticks: Some(item.user_data.playback_position_ticks)
                            .filter(|ticks| *ticks > 0),
                        item,
                        seasons: Vec::new(),
                        downloaded: false,
                    });
                rsx! {
                    crate::screens::details::details {
                        data,
                        focus_id: current_focus.clone(),
                        layout: layout_mode,
                        on_play: {
                            let service = service_handle.clone();
                            move |item: ItemId| service.send(ServiceRequest::Play(item))
                        },
                        on_download: {
                            let service = service_handle.clone();
                            move |item: ItemId| service.send(ServiceRequest::DownloadItem(item))
                        },
                        on_episode: {
                            let service = service_handle.clone();
                            move |item: ItemId| service.send(ServiceRequest::Play(item))
                        },
                        on_back: move |_| go_back(nav, focus, selected),
                    }
                }
            }
            None => rsx! {
                empty_state {
                    title: "No item selected".to_owned(),
                    body: "Choose a title from Home or a library.".to_owned(),
                }
            },
        },
    };

    let nav_element = screen.shows_nav_bar().then(|| {
        rsx! {
            nav_bar {
                active: screen,
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_navigate: move |target: Screen| navigate_to(nav, focus, target),
            }
        }
    });

    rsx! {
        div {
            style: "{page_style}",
            tabindex: "0",
            onkeydown: move |event: KeyboardEvent| {
                let outcome = focus.write().handle_event(&event);
                match outcome {
                    FocusOutcome::Activated(id) => match activation_for(&id) {
                        Activation::Navigate(target) => navigate_to(nav, focus, target),
                        Activation::OpenDetails { group, index } => {
                            match item_at(&snapshot(), &group, index) {
                                Some(item) => open_details(nav, focus, selected, item),
                                None => push_toast(
                                    toasts,
                                    next_toast_id,
                                    ToastKind::Error,
                                    "That item is no longer available.",
                                ),
                            }
                        }
                        Activation::Play => {
                            if let Some(item) = selected.read().as_ref().map(|item| item.id.clone()) {
                                service_for_keys.send(ServiceRequest::Play(item));
                            }
                        }
                        Activation::Download => push_toast(
                            toasts,
                            next_toast_id,
                            ToastKind::Info,
                            "Download manager is not wired yet.",
                        ),
                        Activation::DownloadRow(index) => push_toast(
                            toasts,
                            next_toast_id,
                            ToastKind::Info,
                            format!("Queue action on row {index} is not wired yet."),
                        ),
                        Activation::PlayerControl(control) => match control {
                            PlayerControl::PlayPause => service_for_keys.send(ServiceRequest::Pause),
                            PlayerControl::SeekBack => service_for_keys.send(ServiceRequest::SeekTo(
                                (playback_view().position_ticks - 10 * 10_000_000).max(0),
                            )),
                            PlayerControl::SeekForward => service_for_keys.send(ServiceRequest::SeekTo(
                                playback_view().position_ticks + 10 * 10_000_000,
                            )),
                            PlayerControl::Stop => service_for_keys.send(ServiceRequest::Stop),
                            PlayerControl::Back => go_back(nav, focus, selected),
                        },
                        Activation::None => {}
                    },
                    FocusOutcome::Back => go_back(nav, focus, selected),
                    FocusOutcome::Moved(_) | FocusOutcome::Ignored => {}
                }
            },
            {nav_element}
            main { style: "{main_style}", {body} }
            footer { style: "{status_style}",
                span { style: "{status_text_style}", "{KEYBOARD_HINT}" }
                span { style: "{status_text_style}",
                    "{snapshot_view.server_label} · {snapshot_view.user_label}"
                }
            }
            toast_host {
                messages: toasts(),
                on_dismiss: move |id: u64| toasts.write().retain(|toast| toast.id != id),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_configuration_is_documented_and_usable() {
        // Compile-time checks: the documented window must stay a landscape desktop window that
        // can host the two-pane hero/row layout.
        const _: () = assert!(WINDOW_WIDTH >= 1024.0);
        const _: () = assert!(WINDOW_HEIGHT >= 640.0);
        const _: () = assert!(WINDOW_WIDTH > WINDOW_HEIGHT);
        assert_eq!(WINDOW_TITLE, "RustFlix");
        assert!(!KEYBOARD_HINT.is_empty());
    }
}
