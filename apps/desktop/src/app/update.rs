//! Service updates → signal mutations.
//!
//! One function per concern would be overkill: every arm is a different shape of the same
//! mapping, and keeping them together makes it obvious which update touches which signal.

use dioxus::prelude::*;

use crate::data::{Loadable, ToastKind};
use crate::nav::Screen;
use crate::service::ServiceUpdate;

use super::{navigate_to, open_details, push_toast, UiContext};

/// Applies one service update to the UI signals.
pub(super) fn apply_update(mut ui: UiContext, service_update: ServiceUpdate) {
    match service_update {
        ServiceUpdate::Connected { server, user } => {
            {
                let mut current = ui.snapshot.write();
                current.server_label = server;
                current.user_label = user;
            }
            ui.connect_status.set(Loadable::Ready(()));
            navigate_to(ui, Screen::after_connect());
        }
        ServiceUpdate::ConnectFailed(message) => {
            ui.connect_status.set(Loadable::failed(message.clone()));
            push_toast(ui, ToastKind::Error, message);
        }
        ServiceUpdate::Home(data) => {
            ui.snapshot.write().home = *data;
        }
        ServiceUpdate::HomeFailed(message) => {
            ui.snapshot.write().home = crate::data::HomeData {
                hero: Loadable::failed(message.clone()),
                rows: Vec::new(),
            };
            push_toast(ui, ToastKind::Error, message);
        }
        ServiceUpdate::Library { kind, data } => match kind {
            rustflix_domain::MediaKind::Movie => ui.snapshot.write().movies = data,
            rustflix_domain::MediaKind::Series => ui.snapshot.write().series = data,
            _ => {}
        },
        ServiceUpdate::Search { data, .. } => {
            ui.snapshot.write().search = data;
        }
        ServiceUpdate::Details(found) => {
            let item = found.item.clone();
            ui.details.set(Some(*found));
            open_details(ui, item);
        }
        ServiceUpdate::PlaybackState(Some(view)) => {
            let active = view.state.is_active();
            ui.playback_view.set(view);
            if active && ui.nav.read().current() != Screen::Player {
                navigate_to(ui, Screen::Player);
            }
        }
        ServiceUpdate::PlaybackState(None) => {}
        ServiceUpdate::Downloads(data) => {
            ui.snapshot.write().downloads = *data;
        }
        ServiceUpdate::Offline(data) => {
            ui.snapshot.write().offline = *data;
        }
        ServiceUpdate::DownloadNote(note) => {
            push_toast(ui, ToastKind::Info, note);
        }
        ServiceUpdate::Playback(message) => {
            push_toast(ui, ToastKind::Info, message);
        }
        ServiceUpdate::Error(message) => {
            push_toast(ui, ToastKind::Error, message);
        }
    }
}
