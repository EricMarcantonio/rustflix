//! Keyboard activation: focus id → intent.
//!
//! The focus store decides *what* is focused; [`crate::routing::activation_for`] decides what
//! activating it means; this module performs that intent. It is the keyboard twin of the click
//! handlers wired in [`super::views`], which is why both go through the same helpers in
//! [`super`].

use dioxus::prelude::*;

use crate::data::ToastKind;
use crate::focus::FocusOutcome;
use crate::routing::{activation_for, item_at, Activation, PlayerControl};
use crate::screens::playback::SEEK_STEP_TICKS;
use crate::service::{Request as ServiceRequest, Service};

use super::{go_back, navigate_to, open_details, push_toast, UiContext, MISSING_ITEM};

/// Applies one keyboard event to the focus store and performs the resulting intent.
pub(super) fn handle_key_event(ui: UiContext, service: Service, event: &KeyboardEvent) {
    let mut focus = ui.focus;
    let outcome = focus.write().handle_event(event);
    match outcome {
        FocusOutcome::Activated(id) => activate(ui, service, &id),
        FocusOutcome::Back => go_back(ui),
        FocusOutcome::Moved(_) | FocusOutcome::Ignored => {}
    }
}

/// Performs the intent behind one focus id.
fn activate(ui: UiContext, service: Service, id: &str) {
    match activation_for(id) {
        Activation::Navigate(target) => navigate_to(ui, target),
        Activation::OpenDetails { group, index } => {
            match item_at(&(ui.snapshot)(), &group, index) {
                Some(item) => open_details(ui, item),
                None => push_toast(ui, ToastKind::Error, MISSING_ITEM),
            }
        }
        Activation::Play => {
            let selected = (ui.selected)();
            if let Some(item) = selected.map(|item| item.id) {
                service.send(ServiceRequest::Play(item));
            }
        }
        Activation::Download => {
            push_toast(ui, ToastKind::Info, "Download manager is not wired yet.")
        }
        Activation::DownloadRow(index) => push_toast(
            ui,
            ToastKind::Info,
            format!("Queue action on row {index} is not wired yet."),
        ),
        Activation::PlayerControl(control) => match control {
            PlayerControl::PlayPause => service.send(ServiceRequest::Pause),
            PlayerControl::SeekBack => service.send(ServiceRequest::SeekTo(
                ((ui.playback_view)().position_ticks - SEEK_STEP_TICKS).max(0),
            )),
            PlayerControl::SeekForward => service.send(ServiceRequest::SeekTo(
                (ui.playback_view)().position_ticks + SEEK_STEP_TICKS,
            )),
            PlayerControl::Stop => service.send(ServiceRequest::Stop),
            PlayerControl::Back => go_back(ui),
        },
        Activation::None => {}
    }
}
