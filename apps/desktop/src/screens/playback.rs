//! Playback screen: the surface the engine renders into plus transport controls.
//!
//! The video surface itself belongs to the engine (ADR-0003). Until an engine is attached this
//! screen shows an explicit "no engine" state instead of a black rectangle pretending to play.

use dioxus::prelude::*;
use rustflix_domain::format_position;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::PlaybackState;

use crate::focus::ids;
use crate::theme;

/// Step applied by the ±10 s transport buttons, in 100 ns ticks.
pub const SEEK_STEP_TICKS: i64 = 10 * rustflix_domain::time::TICKS_PER_SECOND;

/// Everything the playback screen renders.
///
/// The controller's [`PlaybackState`] is carried as-is rather than pre-rendered into a label, so
/// "is it playing" and "is it worth showing the player" are answered by the domain state machine
/// instead of by matching display strings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackView {
    /// Title of the playing item.
    pub title: String,
    /// Controller state.
    pub state: PlaybackState,
    /// Current position in ticks.
    pub position_ticks: i64,
    /// Duration in ticks, when known.
    pub duration_ticks: Option<i64>,
    /// Engine warning (e.g. a failed progress report), shown but not fatal.
    pub warning: Option<String>,
}

impl Default for PlaybackView {
    fn default() -> Self {
        Self {
            title: "Nothing playing".to_owned(),
            state: PlaybackState::Idle,
            position_ticks: 0,
            duration_ticks: None,
            warning: None,
        }
    }
}

impl PlaybackView {
    /// Progress fraction in `0.0..=1.0` when the duration is known and positive.
    pub fn progress(&self) -> Option<f32> {
        let duration = self.duration_ticks?;
        if duration <= 0 {
            return None;
        }
        Some((self.position_ticks.max(0) as f64 / duration as f64).clamp(0.0, 1.0) as f32)
    }

    /// `1:03:07 / 2:14:00`, or just the position when the duration is unknown.
    pub fn time_label(&self) -> String {
        match self.duration_ticks {
            Some(duration) => format!(
                "{} / {}",
                format_position(self.position_ticks),
                format_position(duration)
            ),
            None => format_position(self.position_ticks),
        }
    }

    /// Whether the controller is playing right now (drives the play/pause label).
    pub fn is_playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    /// Label for the primary transport button.
    pub fn play_pause_label(&self) -> &'static str {
        if self.is_playing() {
            "Pause"
        } else {
            "Play"
        }
    }
}

fn transport_button(focused: bool) -> String {
    format!(
        "padding:{pad} {pad_x};background:{surface};color:{text};border:1px solid {border};\
         border-radius:{radius};cursor:pointer;font-size:{size}px;{ring}",
        pad = theme::space(2),
        pad_x = theme::space(3),
        surface = theme::ELEVATED,
        text = theme::TEXT_PRIMARY,
        border = theme::BORDER,
        radius = theme::RADIUS_MD,
        size = theme::FS_SMALL,
        ring = theme::focus_ring(focused),
    )
}

/// Playback screen with a placeholder surface and real controls.
#[component]
pub fn playback(
    view: PlaybackView,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_play_pause: EventHandler<()>,
    on_seek_back: EventHandler<i64>,
    on_seek_forward: EventHandler<i64>,
    on_stop: EventHandler<()>,
    on_back: EventHandler<()>,
) -> Element {
    let focused = |name: &str| focus_id.as_deref() == Some(ids::action("player", name).as_str());

    let page_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};flex:1 1 auto;",
        gap = theme::space(4),
        padding = theme::scale_px(theme::PAGE_PADDING_PX, layout),
    );
    let surface_style = format!(
        "display:flex;flex-direction:column;align-items:center;justify-content:center;\
         min-height:{min_h}px;background:{bg};border:1px solid {border};border-radius:{radius};\
         color:{muted};gap:{gap};",
        min_h = theme::scale_px(360, layout),
        bg = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_LG,
        muted = theme::TEXT_TERTIARY,
        gap = theme::space(2),
    );
    let title_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let meta_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let warning_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::WARNING);
    let bar_style = format!(
        "display:flex;flex-direction:row;align-items:center;gap:{gap};flex-wrap:wrap;",
        gap = theme::space(2)
    );
    let progress_outer = format!(
        "height:4px;background:{track};border-radius:{radius};overflow:hidden;width:100%;",
        track = theme::ELEVATED,
        radius = theme::RADIUS_SM,
    );
    let fill = view
        .progress()
        .map(|fraction| fraction * 100.0)
        .unwrap_or(0.0);
    let progress_inner = format!(
        "width:{fill:.2}%;height:100%;background:{accent};",
        accent = theme::ACCENT
    );
    let state_label = view.state.label();

    rsx! {
        section { style: "{page_style}",
            div { style: "{surface_style}",
                span { style: "{title_style}", "{view.title}" }
                span { style: "{meta_style}", "Video surface attaches here once a playback engine is available (ADR-0003)." }
            }
            div { style: "{progress_outer}", div { style: "{progress_inner}" } }
            div { style: "{bar_style}",
                span { style: "{meta_style}", "{view.time_label()}" }
                span { style: "{meta_style}", " · {state_label}" }
            }
            div { style: "{bar_style}",
                button {
                    style: "{transport_button(focused(\"seek_back\"))}",
                    onclick: move |_| on_seek_back.call(-SEEK_STEP_TICKS),
                    "−10s"
                }
                button {
                    style: "{transport_button(focused(\"play_pause\"))}",
                    onclick: move |_| on_play_pause.call(()),
                    "{view.play_pause_label()}"
                }
                button {
                    style: "{transport_button(focused(\"seek_forward\"))}",
                    onclick: move |_| on_seek_forward.call(SEEK_STEP_TICKS),
                    "+10s"
                }
                button {
                    style: "{transport_button(focused(\"stop\"))}",
                    onclick: move |_| on_stop.call(()),
                    "Stop"
                }
                button {
                    style: "{transport_button(focused(\"back\"))}",
                    onclick: move |_| on_back.call(()),
                    "Back"
                }
            }
            if let Some(warning) = view.warning.clone() {
                span { style: "{warning_style}", "{warning}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::PlaybackState;

    fn view_with(state: PlaybackState) -> PlaybackView {
        PlaybackView {
            state,
            ..PlaybackView::default()
        }
    }

    #[test]
    fn progress_and_labels() {
        let mut view = PlaybackView {
            title: "Arrival".into(),
            position_ticks: 90 * 10_000_000,
            duration_ticks: Some(180 * 10_000_000),
            ..PlaybackView::default()
        };
        assert_eq!(view.progress(), Some(0.5));
        assert_eq!(view.time_label(), "1:30 / 3:00");
        assert_eq!(view.play_pause_label(), "Play");
        view.state = PlaybackState::Playing;
        assert_eq!(view.play_pause_label(), "Pause");
        view.position_ticks = -5;
        assert_eq!(view.progress(), Some(0.0));
        view.duration_ticks = None;
        assert_eq!(view.progress(), None);
        assert_eq!(view.time_label(), "0:00");
        view.duration_ticks = Some(0);
        assert_eq!(view.progress(), None);
    }

    #[test]
    fn playing_is_decided_by_the_controller_state() {
        assert!(view_with(PlaybackState::Playing).is_playing());
        for idle in [
            PlaybackState::Idle,
            PlaybackState::Paused,
            PlaybackState::Buffering,
            PlaybackState::Preparing,
            PlaybackState::Ended,
        ] {
            assert!(!view_with(idle.clone()).is_playing(), "{idle:?}");
        }
        assert_eq!(PlaybackView::default().state, PlaybackState::Idle);
    }
}
