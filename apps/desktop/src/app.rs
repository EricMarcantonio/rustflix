//! Application root: navigation, focus store, toast host and screen dispatch.
//!
//! This is the composition root of the shell. It owns UI state (current screen, focus, transient
//! messages, the selected item) and forwards user intent through callbacks. Network, storage and
//! playback are never called here: those arrive with `app-core`, which replaces
//! [`crate::fixtures::session_snapshot`] and the callback bodies.
//!
//! State is held in `Signal`s of plain values and every mutation goes through one of the small
//! helper functions below, so the same intent can be triggered by a mouse click or a key press.
//!
//! Module layout:
//!
//! - [`UiContext`] — the signal bundle shared by views, key handling and update handling, so none
//!   of them needs a nine-parameter signature.
//! - [`views`] — one builder per screen. [`App`] only dispatches to them.
//! - [`keys`] — keyboard activation: focus id → intent.
//! - [`update`] — service updates → signal mutations.

use std::time::Duration;

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;
use rustflix_domain::{ItemId, MediaItem, MediaKind};

use crate::components::toast::toast_host;
use crate::data::{DetailsData, Loadable, ToastKind, ToastMessage};
use crate::fixtures::SessionSnapshot;
use crate::focus::FocusStore;
use crate::nav::{nav_bar, NavState, Screen};
use crate::routing::item_by_id;
use crate::screens::playback::PlaybackView;
use crate::service::{Service, ServiceRequest};
use crate::theme;

mod keys;
mod update;
mod views;

/// Window title of the desktop shell.
pub const WINDOW_TITLE: &str = "RustFlix";
/// Default window width in logical pixels.
pub const WINDOW_WIDTH: f64 = 1440.0;
/// Default window height in logical pixels.
pub const WINDOW_HEIGHT: f64 = 900.0;
/// Keyboard hint shown in the status bar.
pub const KEYBOARD_HINT: &str = "Arrow keys move focus · Enter selects · Esc goes back";

/// Toast text for a focus id that no longer resolves to an item (stale card, refreshed library).
const MISSING_ITEM: &str = "That item is no longer available.";

/// How often the update pump wakes to drain the service channel.
///
/// The pump polls because `app-core` exposes no UI-facing event stream yet. Ten drains per second
/// costs a mutex acquisition and an empty `try_recv` each time, and is imperceptible next to the
/// network latency the updates report on. Draining is not the same thing as polling the service:
/// most of these wakes carry nothing, and the request that makes the service produce anything on
/// its own is [`PollClock`]'s, once per [`PLAYBACK_POLL_INTERVAL`]. Replace the loop with a
/// subscription when `app-core` grows one.
const SERVICE_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// How often the pump asks the service for the state that nothing else pushes.
///
/// Playback progress, the download queue and the drained download events have no other source:
/// without `ServiceRequest::PollStatus` no `ServiceUpdate::PlaybackState` is ever produced, so the
/// player screen cannot open and the queue and offline panels keep their first snapshot forever.
///
/// One second: the coarsest rate at which a position readout still looks live (the seek step is ten
/// seconds), and a tenth of the drain rate, so most wakes carry no request at all. Each poll costs
/// one channel send, one `playback_snapshot()` read and one queue snapshot — against a service
/// thread that is otherwise idle. Drop it to a subscription when `app-core` grows an event stream.
const PLAYBACK_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Decides when the drain loop owes the service a `PollStatus`.
///
/// The loop wakes every [`SERVICE_POLL_INTERVAL`] so updates arrive promptly, but only one wake in
/// ten should ask the service for anything. Holding that decision in a counter rather than in
/// `tokio::time::interval` keeps the cadence a pure function of the tick length, so it is testable
/// without a runtime, a timer or a renderer.
#[derive(Debug)]
struct PollClock {
    /// Time accumulated since the last wake that was due.
    since_poll: Duration,
}

impl PollClock {
    /// A clock that is not due yet: the first poll happens one interval after the pump starts.
    const fn new() -> Self {
        Self {
            since_poll: Duration::ZERO,
        }
    }

    /// Records one wake-up of `tick` and reports whether a poll is now due.
    ///
    /// A wake that does not reach the interval only accumulates. Draining is the common case and
    /// must not count as a poll that was sent, or the pump would poll on every tick.
    fn tick(&mut self, tick: Duration) -> bool {
        self.since_poll += tick;
        if self.since_poll < PLAYBACK_POLL_INTERVAL {
            return false;
        }
        // Subtract rather than reset, so a loop that wakes late cannot drift the cadence.
        self.since_poll = self.since_poll.saturating_sub(PLAYBACK_POLL_INTERVAL);
        true
    }
}

/// The signals every view, key handler and update handler shares.
///
/// `Signal` is `Copy`, so passing this by value is cheap and keeps each call site to one context
/// parameter instead of nine.
#[derive(Clone, Copy)]
pub(crate) struct UiContext {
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

impl UiContext {
    /// Focus id of the element that owns the focus ring, in the form the screens expect.
    fn focus_id(self) -> Option<String> {
        self.focus.read().current().map(str::to_owned)
    }

    /// Layout scale hint the focus store was built with.
    fn layout(self) -> LayoutMode {
        self.focus.read().layout()
    }
}

fn push_toast(ui: UiContext, kind: ToastKind, text: impl Into<String>) {
    let mut toasts = ui.toasts;
    let mut next_id = ui.next_toast_id;
    let id = next_id();
    next_id.set(id + 1);
    toasts.write().push(ToastMessage {
        id,
        kind,
        text: text.into(),
    });
}

fn navigate_to(ui: UiContext, screen: Screen) {
    let mut nav = ui.nav;
    let mut focus = ui.focus;
    focus.write().enter_screen(screen);
    nav.write().open_tab(screen);
}

fn go_back(ui: UiContext) {
    let mut nav = ui.nav;
    let mut focus = ui.focus;
    let mut selected = ui.selected;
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

fn open_details(ui: UiContext, item: MediaItem) {
    let mut nav = ui.nav;
    let mut focus = ui.focus;
    let mut selected = ui.selected;
    selected.set(Some(item));
    nav.write().navigate(Screen::Details);
    focus.write().enter_child_screen(Screen::Details);
}

/// Opens details for an item id, or reports that the catalogue moved on.
fn open_item_by_id(ui: UiContext, id: &ItemId) {
    match item_by_id(&(ui.snapshot)(), id) {
        Some(item) => open_details(ui, item),
        None => push_toast(ui, ToastKind::Error, MISSING_ITEM),
    }
}

/// Shell root component.
///
/// Owns the signals, the update pump, the keyboard handler and the window chrome (nav bar, status
/// bar, toast host). Each screen is built by [`views`].
#[component]
pub fn App() -> Element {
    let layout = LayoutMode::Desktop;
    let nav = use_signal(|| NavState::new(Screen::Connect));
    let focus = use_signal(|| FocusStore::new(Screen::Connect, layout));
    let snapshot = use_signal(SessionSnapshot::disconnected);
    let selected = use_signal(|| Option::<MediaItem>::None);
    let toasts = use_signal(Vec::<ToastMessage>::new);
    let next_toast_id = use_signal(|| 1_u64);
    let connect_status = use_signal(|| Loadable::<()>::Ready(()));
    let details = use_signal(|| Option::<DetailsData>::None);
    let playback_view = use_signal(PlaybackView::default);
    // The service handle never changes after the first render, so it is a hook value rather than
    // a `Signal`: there is nothing to subscribe to.
    let service = use_hook(Service::start);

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

    // Drain service updates without blocking the render thread, and ask the service for the state
    // nothing pushes (see `PLAYBACK_POLL_INTERVAL`).
    let pump_service = service.clone();
    use_future(move || {
        let service = pump_service.clone();
        async move {
            let mut poll = PollClock::new();
            loop {
                for service_update in service.drain() {
                    update::apply_update(ui, service_update);
                }
                if poll.tick(SERVICE_POLL_INTERVAL) {
                    service.send(ServiceRequest::PollStatus);
                }
                tokio::time::sleep(SERVICE_POLL_INTERVAL).await;
            }
        }
    });

    let screen = nav.read().current();
    let current_focus = ui.focus_id();

    let page_style = theme::page();
    let main_style = format!(
        "display:flex;flex-direction:column;flex:1 1 auto;overflow-y:auto;padding-bottom:{};",
        theme::space(6)
    );
    let status_padding = format!(
        "{} {}",
        theme::space(2),
        theme::scale_px(theme::PAGE_PADDING_PX, layout)
    );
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
        Screen::Connect => views::connect_view(ui, service.clone()),
        Screen::Home => views::home_view(ui, service.clone()),
        Screen::Movies => views::library_view(ui, service.clone(), MediaKind::Movie),
        Screen::Series => views::library_view(ui, service.clone(), MediaKind::Series),
        Screen::Search => views::search_view(ui, service.clone()),
        Screen::Downloads => views::downloads_view(ui, service.clone()),
        Screen::Offline => views::offline_view(ui, service.clone()),
        Screen::Settings => views::settings_view(ui),
        Screen::Player => views::player_view(ui, service.clone()),
        Screen::Details => views::details_view(ui, service.clone()),
    };

    let nav_element = screen.shows_nav_bar().then(|| {
        rsx! {
            nav_bar {
                active: screen,
                focus_id: current_focus.clone(),
                layout,
                on_navigate: move |target: Screen| navigate_to(ui, target),
            }
        }
    });

    let key_service = service.clone();
    let snapshot_view = snapshot();

    rsx! {
        div {
            style: "{page_style}",
            tabindex: "0",
            onkeydown: move |event: KeyboardEvent| {
                keys::handle_key_event(ui, key_service.clone(), &event)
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
                on_dismiss: move |id: u64| {
                    let mut toasts = ui.toasts;
                    toasts.write().retain(|toast| toast.id != id);
                },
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

    #[test]
    fn the_update_pump_polls_at_a_human_scale_interval() {
        // The pump must stay responsive without spinning: between one and fifty drains a second.
        assert!(SERVICE_POLL_INTERVAL >= Duration::from_millis(20));
        assert!(SERVICE_POLL_INTERVAL <= Duration::from_millis(500));
    }

    /// Wakes per playback poll, from the two documented constants rather than from a literal.
    fn ticks_per_poll() -> u32 {
        let ticks = PLAYBACK_POLL_INTERVAL.as_millis() / SERVICE_POLL_INTERVAL.as_millis();
        assert!(ticks > 0, "the playback poll must be slower than a drain");
        u32::try_from(ticks).expect("a sane poll interval fits in u32")
    }

    #[test]
    fn the_poll_clock_is_silent_until_one_playback_poll_interval_has_passed() {
        let mut clock = PollClock::new();
        let per_poll = ticks_per_poll();

        // One tick short of the interval: every drain in between must stay silent.
        for tick in 0..per_poll - 1 {
            assert!(
                !clock.tick(SERVICE_POLL_INTERVAL),
                "the clock asked for a poll after {tick} of {per_poll} ticks"
            );
        }
        // And the tick that reaches the interval must ask for exactly one.
        assert!(
            clock.tick(SERVICE_POLL_INTERVAL),
            "the poll never became due"
        );
    }

    #[test]
    fn a_drain_only_tick_does_not_count_as_a_sent_poll() {
        let mut clock = PollClock::new();
        let per_poll = ticks_per_poll();

        // Draining is the common case and must only accumulate: if a drain-only tick reset the
        // countdown, the pump would reach its interval and then restart it forever.
        for _ in 0..per_poll - 1 {
            clock.tick(SERVICE_POLL_INTERVAL);
        }
        assert!(clock.tick(SERVICE_POLL_INTERVAL));

        // The poll just sent restarts the countdown instead of firing again on the next wake.
        assert!(
            !clock.tick(SERVICE_POLL_INTERVAL),
            "one poll was counted twice"
        );
    }

    #[test]
    fn the_playback_poll_runs_at_about_one_hertz() {
        assert_eq!(PLAYBACK_POLL_INTERVAL, Duration::from_secs(1));
        assert!(PLAYBACK_POLL_INTERVAL > SERVICE_POLL_INTERVAL);
    }
}
