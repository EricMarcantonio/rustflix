//! One builder per screen.
//!
//! Each function reads the signals it needs from [`UiContext`], wires the screen's callbacks to
//! the helpers in [`crate::app`] and returns the screen element. Keeping them separate is what
//! makes `App` a composition root rather than a god component; nothing here holds state of its
//! own beyond what the screen components already own.

use dioxus::prelude::*;
use rustflix_domain::{ItemId, MediaKind};

use crate::components::empty_state::empty_state;
use crate::data::{DetailsData, DownloadAction, Loadable};
use crate::nav::Screen;
use crate::routing::item_at;
use crate::service::{Service, ServiceRequest};

use super::{go_back, navigate_to, open_item_by_id, push_toast, UiContext};

/// Connect / sign-in screen.
pub(super) fn connect_view(mut ui: UiContext, service: Service) -> Element {
    rsx! {
        crate::screens::connect::connect {
            server_label: (ui.snapshot)().server_label.clone(),
            status: (ui.connect_status)(),
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_submit: move |request| {
                ui.connect_status.set(Loadable::Loading);
                service.send(ServiceRequest::Connect(request));
            },
        }
    }
}

/// Home screen: hero plus the curated rows.
pub(super) fn home_view(ui: UiContext, service: Service) -> Element {
    let retry_service = service.clone();
    rsx! {
        crate::screens::home::home {
            data: (ui.snapshot)().home.clone(),
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_play: move |item: ItemId| push_toast(
                ui,
                crate::data::ToastKind::Info,
                format!("Playback is not wired yet ({}).", item.as_str()),
            ),
            on_details: move |item: ItemId| open_item_by_id(ui, &item),
            on_select: move |item: ItemId| open_item_by_id(ui, &item),
            on_retry: move |_| retry_service.send(ServiceRequest::LoadHome),
        }
    }
}

/// Movies or Series grid. `kind` picks the title, the focus group and the data slice.
pub(super) fn library_view(ui: UiContext, service: Service, kind: MediaKind) -> Element {
    let (title, grid_name) = match kind {
        MediaKind::Movie => ("Movies", "movies"),
        _ => ("Series", "series"),
    };
    let snapshot = (ui.snapshot)();
    let data = match kind {
        MediaKind::Movie => snapshot.movies.clone(),
        _ => snapshot.series.clone(),
    };
    let chip_service = service.clone();

    rsx! {
        crate::screens::library::library {
            title: title.to_owned(),
            grid_name: grid_name.to_owned(),
            data,
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_chip: move |_chip| chip_service.send(ServiceRequest::LoadLibrary { kind }),
            on_select: move |item: ItemId| service.send(ServiceRequest::OpenItem(item)),
        }
    }
}

/// Search screen.
pub(super) fn search_view(ui: UiContext, service: Service) -> Element {
    rsx! {
        crate::screens::search::search {
            data: (ui.snapshot)().search.clone(),
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_query: {
                let service = service.clone();
                move |query: String| {
                    if !query.trim().is_empty() {
                        service.send(ServiceRequest::Search(query));
                    }
                }
            },
            on_select: move |item: ItemId| service.send(ServiceRequest::OpenItem(item)),
        }
    }
}

/// Download queue screen.
pub(super) fn downloads_view(ui: UiContext, service: Service) -> Element {
    let action_service = service.clone();
    let offline_service = service.clone();

    rsx! {
        crate::screens::downloads::downloads {
            data: (ui.snapshot)().downloads.clone(),
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_action: move |(job_id, action): (rustflix_domain::JobId, DownloadAction)| {
                action_service.send(ServiceRequest::DownloadAction { job_id, action });
            },
            on_open_offline: move |_| {
                offline_service.send(ServiceRequest::LoadOffline);
                navigate_to(ui, Screen::Offline);
            },
        }
    }
}

/// Offline library screen.
pub(super) fn offline_view(ui: UiContext, service: Service) -> Element {
    rsx! {
        crate::screens::offline::offline {
            data: (ui.snapshot)().offline.clone(),
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_play: move |item: ItemId| service.send(ServiceRequest::PlayOffline(item)),
            on_open_downloads: move |_| navigate_to(ui, Screen::Downloads),
        }
    }
}

/// Settings screen. Every control is presentational, so it only needs the back callback.
pub(super) fn settings_view(ui: UiContext) -> Element {
    let snapshot = (ui.snapshot)();
    rsx! {
        crate::screens::settings::settings {
            server_label: snapshot.server_label,
            user_label: snapshot.user_label,
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_back: move |_| go_back(ui),
        }
    }
}

/// Playback surface. The view model comes from the last service poll.
pub(super) fn player_view(ui: UiContext, service: Service) -> Element {
    let view = (ui.playback_view)();
    let is_playing = view.is_playing();
    let position_ticks = view.position_ticks;
    let pause_service = service.clone();
    let seek_back_service = service.clone();
    let seek_forward_service = service.clone();
    let stop_service = service.clone();
    let back_service = service;

    rsx! {
        crate::screens::playback::playback {
            view: view.clone(),
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_play_pause: move |_| {
                if is_playing {
                    pause_service.send(ServiceRequest::Pause);
                } else {
                    pause_service.send(ServiceRequest::Resume);
                }
            },
            on_seek_back: move |delta: i64| {
                seek_back_service.send(ServiceRequest::SeekTo((position_ticks + delta).max(0)))
            },
            on_seek_forward: move |delta: i64| {
                seek_forward_service.send(ServiceRequest::SeekTo(position_ticks + delta))
            },
            on_stop: move |_| stop_service.send(ServiceRequest::Stop),
            on_back: move |_| {
                back_service.send(ServiceRequest::Pause);
                go_back(ui);
            },
        }
    }
}

/// Item details.
///
/// Falls back to the selected item with no season list when no details payload has arrived yet,
/// so the screen renders its header immediately instead of blocking on the request.
pub(super) fn details_view(ui: UiContext, service: Service) -> Element {
    let snapshot = (ui.snapshot)();
    let selected = (ui.selected)();
    let Some(item) = selected.or_else(|| item_at(&snapshot, "movies", 0)) else {
        return rsx! {
            empty_state {
                title: "No item selected".to_owned(),
                body: "Choose a title from Home or a library.".to_owned(),
            }
        };
    };
    let data = (ui.details)
        .read()
        .as_ref()
        .filter(|found| found.item.id == item.id)
        .cloned()
        .unwrap_or(DetailsData {
            resume_ticks: Some(item.user_data.playback_position_ticks).filter(|ticks| *ticks > 0),
            item,
            seasons: Vec::new(),
            downloaded: false,
        });
    let play_service = service.clone();
    let download_service = service.clone();
    let episode_service = service;

    rsx! {
        crate::screens::details::details {
            data,
            focus_id: ui.focus_id(),
            layout: ui.layout(),
            on_play: move |item: ItemId| play_service.send(ServiceRequest::Play(item)),
            on_download: move |item: ItemId| download_service.send(ServiceRequest::DownloadItem(item)),
            on_episode: move |item: ItemId| episode_service.send(ServiceRequest::Play(item)),
            on_back: move |_| go_back(ui),
        }
    }
}
