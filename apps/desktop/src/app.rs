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
use crate::data::{DownloadAction, Loadable, ToastKind, ToastMessage};
use crate::fixtures::{details_for, session_snapshot};
use crate::focus::{FocusOutcome, FocusStore};
use crate::nav::{nav_bar, NavState, Screen};
use crate::routing::{activation_for, item_at, item_by_id, Activation};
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

/// Shell root component.
#[component]
pub fn App() -> Element {
    let layout = LayoutMode::Desktop;
    let nav = use_signal(|| NavState::new(Screen::Connect));
    let mut focus = use_signal(|| FocusStore::new(Screen::Connect, layout));
    let snapshot = use_signal(session_snapshot);
    let selected = use_signal(|| Option::<MediaItem>::None);
    let mut toasts = use_signal(Vec::<ToastMessage>::new);
    let next_toast_id = use_signal(|| 1_u64);
    let connect_status = use_signal(|| Loadable::<()>::Ready(()));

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

    let body = match screen {
        Screen::Connect => rsx! {
            crate::screens::connect::connect {
                server_label: snapshot_view.server_label.clone(),
                status: connect_status(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_submit: move |_request| {
                    push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Info,
                        "Connect is presentational until app-core lands.",
                    );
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
                on_retry: move |_| push_toast(
                    toasts,
                    next_toast_id,
                    ToastKind::Info,
                    "Reloading a shelf is not wired yet.",
                ),
            }
        },
        Screen::Movies => rsx! {
            crate::screens::library::library {
                title: "Movies".to_owned(),
                grid_name: "movies".to_owned(),
                data: snapshot_view.movies.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_chip: move |_chip| push_toast(
                    toasts,
                    next_toast_id,
                    ToastKind::Info,
                    "Library filters are not wired yet.",
                ),
                on_select: move |item: ItemId| match item_by_id(&snapshot(), &item) {
                    Some(found) => open_details(nav, focus, selected, found),
                    None => push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Error,
                        "That item is no longer available.",
                    ),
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
                on_chip: move |_chip| push_toast(
                    toasts,
                    next_toast_id,
                    ToastKind::Info,
                    "Library filters are not wired yet.",
                ),
                on_select: move |item: ItemId| match item_by_id(&snapshot(), &item) {
                    Some(found) => open_details(nav, focus, selected, found),
                    None => push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Error,
                        "That item is no longer available.",
                    ),
                },
            }
        },
        Screen::Search => rsx! {
            crate::screens::search::search {
                data: snapshot_view.search.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_query: move |_query| {},
                on_select: move |item: ItemId| match item_by_id(&snapshot(), &item) {
                    Some(found) => open_details(nav, focus, selected, found),
                    None => push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Error,
                        "That item is no longer available.",
                    ),
                },
            }
        },
        Screen::Downloads => rsx! {
            crate::screens::downloads::downloads {
                data: snapshot_view.downloads.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_action: move |(_job_id, action): (rustflix_domain::JobId, DownloadAction)|
                    push_toast(
                        toasts,
                        next_toast_id,
                        ToastKind::Info,
                        format!("{} is not wired yet: the download manager lands next.", action.label()),
                    ),
                on_open_offline: move |_| navigate_to(nav, focus, Screen::Offline),
            }
        },
        Screen::Offline => rsx! {
            crate::screens::offline::offline {
                data: snapshot_view.offline.clone(),
                focus_id: current_focus.clone(),
                layout: layout_mode,
                on_play: move |item: ItemId| push_toast(
                    toasts,
                    next_toast_id,
                    ToastKind::Info,
                    format!("Offline playback is not wired yet ({})", item.as_str()),
                ),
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
        Screen::Details => match selected
            .read()
            .clone()
            .or_else(|| item_at(&snapshot_view, "movies", 0))
        {
            Some(item) => {
                let data = details_for(item);
                rsx! {
                    crate::screens::details::details {
                        data,
                        focus_id: current_focus.clone(),
                        layout: layout_mode,
                        on_play: move |item: ItemId| push_toast(
                            toasts,
                            next_toast_id,
                            ToastKind::Info,
                            format!("Playback is not wired yet ({})", item.as_str()),
                        ),
                        on_download: move |item: ItemId| push_toast(
                            toasts,
                            next_toast_id,
                            ToastKind::Info,
                            format!("Download manager is not wired yet ({})", item.as_str()),
                        ),
                        on_episode: move |item: ItemId| push_toast(
                            toasts,
                            next_toast_id,
                            ToastKind::Info,
                            format!("Episode playback is not wired yet ({})", item.as_str()),
                        ),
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
                        Activation::Play => push_toast(
                            toasts,
                            next_toast_id,
                            ToastKind::Info,
                            "Playback is not wired yet.",
                        ),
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
