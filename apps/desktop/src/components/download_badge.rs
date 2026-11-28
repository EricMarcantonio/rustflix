//! Download state badge: colour-coded pill for one job state.

use dioxus::prelude::*;
use rustflix_domain::DownloadState;

use crate::theme;

/// Colour used for a state, exposed so rows can tint their own progress fill consistently.
pub fn state_color(state: DownloadState) -> &'static str {
    match state {
        DownloadState::Queued => theme::TEXT_SECONDARY,
        DownloadState::Downloading => theme::ACCENT,
        DownloadState::Paused => theme::WARNING,
        DownloadState::Completed => theme::SUCCESS,
        DownloadState::Failed => theme::DANGER,
        DownloadState::Cancelled => theme::TEXT_TERTIARY,
    }
}

/// Pill showing the job state (`Downloading`, `Paused`, `Downloaded`, ...).
#[component]
pub fn download_badge(state: DownloadState) -> Element {
    let color = state_color(state);
    let style = format!(
        "background:{elevated};color:{color};border:1px solid {border};\
         border-radius:{radius};padding:2px 10px;font-family:{family};font-size:{size};\
         font-weight:{weight};letter-spacing:0.04em;text-transform:uppercase;",
        elevated = theme::ELEVATED,
        border = theme::BORDER,
        radius = theme::RADIUS_PILL,
        family = theme::FONT_FAMILY,
        size = theme::FS_CAPTION,
        weight = theme::FW_SEMIBOLD,
    );

    rsx! {
        span { style: "{style}", "{state.label()}" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_a_colour() {
        for state in [
            DownloadState::Queued,
            DownloadState::Downloading,
            DownloadState::Paused,
            DownloadState::Completed,
            DownloadState::Failed,
            DownloadState::Cancelled,
        ] {
            assert!(state_color(state).starts_with('#'));
        }
        assert_ne!(
            state_color(DownloadState::Completed),
            state_color(DownloadState::Failed)
        );
    }
}
