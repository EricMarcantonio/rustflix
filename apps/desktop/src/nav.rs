//! Screens, routing state and the top navigation bar.
//!
//! Routing is deliberately a small enum plus an explicit back stack instead of URL routing: the
//! desktop shell has no address bar and `app-core` will drive navigation from application events.
//! The `router` feature of Dioxus stays enabled for later deep-link work, but nothing here depends
//! on it.

use dioxus::prelude::*;
use rustflix_domain::input::{FocusGraph, InputAction, LayoutMode};

use crate::theme;

/// A top-level destination of the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Screen {
    /// Server connection / sign-in.
    Connect,
    /// Home with hero and curated rows.
    Home,
    /// Movie library grid.
    Movies,
    /// Series library grid.
    Series,
    /// Search.
    Search,
    /// Download queue.
    Downloads,
    /// Offline (downloaded) library.
    Offline,
    /// Settings.
    Settings,
    /// Item details (movie or series). The selected item is held by the app, not the route.
    Details,
    /// Playback surface and transport controls.
    Player,
}

impl Screen {
    /// Tabs shown in the navigation bar, in focus order.
    pub const PRIMARY: [Screen; 6] = [
        Screen::Home,
        Screen::Movies,
        Screen::Series,
        Screen::Search,
        Screen::Downloads,
        Screen::Settings,
    ];

    /// Human label used by the nav bar and screen titles.
    pub fn label(self) -> &'static str {
        match self {
            Self::Connect => "Connect",
            Self::Home => "Home",
            Self::Movies => "Movies",
            Self::Series => "Series",
            Self::Search => "Search",
            Self::Downloads => "Downloads",
            Self::Offline => "Offline",
            Self::Settings => "Settings",
            Self::Details => "Details",
            Self::Player => "Now Playing",
        }
    }

    /// Stable identifier used in focus ids and logs.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Home => "home",
            Self::Movies => "movies",
            Self::Series => "series",
            Self::Search => "search",
            Self::Downloads => "downloads",
            Self::Offline => "offline",
            Self::Settings => "settings",
            Self::Details => "details",
            Self::Player => "player",
        }
    }

    /// Parses [`Screen::slug`] back into a screen.
    pub fn from_slug(slug: &str) -> Option<Self> {
        [
            Self::Connect,
            Self::Home,
            Self::Movies,
            Self::Series,
            Self::Search,
            Self::Downloads,
            Self::Offline,
            Self::Settings,
            Self::Details,
            Self::Player,
        ]
        .into_iter()
        .find(|screen| screen.slug() == slug)
    }

    /// Whether this screen owns a tab in the navigation bar.
    pub fn is_primary(self) -> bool {
        Self::PRIMARY.contains(&self)
    }

    /// Whether the navigation bar is shown on this screen.
    pub fn shows_nav_bar(self) -> bool {
        // Connect is a modal first-run screen and the player owns the whole window.
        !matches!(self, Self::Connect | Self::Player)
    }

    /// Screen a successful connection lands on.
    pub fn after_connect() -> Self {
        Self::Home
    }

    /// Tab highlighted while this screen is open, or `None` when the navigation bar is hidden.
    pub fn nav_parent(self) -> Option<Self> {
        match self {
            Self::Connect => None,
            Self::Offline => Some(Self::Downloads),
            Self::Details => Some(Self::Home),
            other => Some(other),
        }
    }
}

/// Focus id of a navigation tab.
pub fn nav_focus_id(screen: Screen) -> String {
    format!("nav.{}", screen.slug())
}

/// Focus graph of the navigation bar on its own.
///
/// Left/right move between tabs and stop at both ends (no wrap-around, so a D-pad cannot cycle
/// past the last tab into nowhere). Vertical movement to and from page content is wired by
/// [`crate::focus::screen_graph`], which knows the content ids.
pub fn nav_focus_graph() -> FocusGraph {
    let mut graph = FocusGraph::new();
    for screen in Screen::PRIMARY {
        graph.register(nav_focus_id(screen));
    }
    for pair in Screen::PRIMARY.windows(2) {
        graph.link(
            nav_focus_id(pair[0]),
            InputAction::Right,
            nav_focus_id(pair[1]),
        );
        graph.link(
            nav_focus_id(pair[1]),
            InputAction::Left,
            nav_focus_id(pair[0]),
        );
    }
    graph
}

/// Navigation state: the current screen plus the stack that `Back` unwinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavState {
    current: Screen,
    stack: Vec<Screen>,
}

impl Default for NavState {
    fn default() -> Self {
        Self::new(Screen::Home)
    }
}

impl NavState {
    /// Largest number of screens `Back` can unwind.
    pub const MAX_DEPTH: usize = 16;

    pub fn new(current: Screen) -> Self {
        Self {
            current,
            stack: Vec::new(),
        }
    }

    pub fn current(&self) -> Screen {
        self.current
    }

    /// Screens available to `Back`, most recent last.
    pub fn stack(&self) -> &[Screen] {
        &self.stack
    }

    /// Moves to `screen`, remembering the current one unless it is already the target.
    pub fn navigate(&mut self, screen: Screen) {
        if self.current == screen {
            return;
        }
        self.stack.push(self.current);
        if self.stack.len() > Self::MAX_DEPTH {
            self.stack.remove(0);
        }
        self.current = screen;
    }

    /// Returns to the previous screen, if any. Tab-to-tab navigation does not push, so pressing
    /// back from a tab returns to whatever opened it rather than walking the tab history.
    pub fn back(&mut self) -> Option<Screen> {
        let previous = self.stack.pop()?;
        self.current = previous;
        Some(previous)
    }

    /// Navigates to `screen` and forgets the history.
    ///
    /// Used wherever the destination is a fixed entry point rather than a step in a chain: the
    /// navigation bar, landing on Home after a session, opening the player, and the
    /// downloads/offline pair.
    pub fn open_tab(&mut self, screen: Screen) {
        self.stack.clear();
        self.current = screen;
    }
}

/// Props of [`nav_bar`].
#[derive(Props, Clone, PartialEq)]
pub struct NavBarProps {
    /// Currently active screen.
    pub active: Screen,
    /// Focus store id of the focused element, if any.
    #[props(default)]
    pub focus_id: Option<String>,
    /// Layout scale hint.
    #[props(default)]
    pub layout: LayoutMode,
    /// Called with the tab the user activated.
    pub on_navigate: EventHandler<Screen>,
}

/// Top navigation bar: brand, primary tabs, and a keyboard-focusable tab order.
#[component]
pub fn nav_bar(props: NavBarProps) -> Element {
    let NavBarProps {
        active,
        focus_id,
        layout,
        on_navigate,
    } = props;
    let bar = format!(
        "display:flex;flex-direction:row;align-items:center;gap:{};padding:{} {};\
         background:{elevated};border-bottom:1px solid {border};",
        theme::space(2),
        theme::scale_px(10, layout),
        theme::scale_px(24, layout),
        elevated = theme::ELEVATED,
        border = theme::BORDER,
    );
    let brand = format!(
        "{}margin-right:{};letter-spacing:0.12em;text-transform:uppercase;",
        theme::text(theme::FS_SMALL, theme::FW_SEMIBOLD, theme::ACCENT),
        theme::space(5)
    );

    rsx! {
        nav { style: "{bar}", "aria-label": "Primary",
            span { style: "{brand}", "RustFlix" }
            for screen in Screen::PRIMARY {
                {
                    let focused = focus_id.as_deref() == Some(nav_focus_id(screen).as_str());
                    let is_active = screen == active;
                    let style = format!(
                        "{base}{ring}",
                        base = theme::chip(is_active),
                        ring = theme::focus_ring(focused),
                    );
                    let aria_current = if is_active { "page" } else { "false" };
                    rsx! {
                        button {
                            key: "{screen.slug()}",
                            style: "{style}",
                            "aria-current": "{aria_current}",
                            onclick: move |_| on_navigate.call(screen),
                            "{screen.label()}"
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_tabs_are_the_documented_six() {
        let labels: Vec<&str> = Screen::PRIMARY
            .iter()
            .map(|screen| screen.label())
            .collect();
        assert_eq!(
            labels,
            vec![
                "Home",
                "Movies",
                "Series",
                "Search",
                "Downloads",
                "Settings"
            ]
        );
        assert!(Screen::PRIMARY.iter().all(|screen| screen.shows_nav_bar()));
        assert!(!Screen::Connect.shows_nav_bar());
        assert!(!Screen::Details.is_primary());
    }

    #[test]
    fn slugs_round_trip() {
        for screen in
            Screen::PRIMARY
                .into_iter()
                .chain([Screen::Connect, Screen::Offline, Screen::Details])
        {
            assert_eq!(Screen::from_slug(screen.slug()), Some(screen));
            assert_eq!(nav_focus_id(screen), format!("nav.{}", screen.slug()));
        }
        assert_eq!(Screen::from_slug("bogus"), None);
    }

    #[test]
    fn navigation_pushes_and_back_restores() {
        let mut nav = NavState::new(Screen::Home);
        nav.navigate(Screen::Details);
        assert_eq!(nav.current(), Screen::Details);
        assert_eq!(nav.stack(), &[Screen::Home]);
        assert_eq!(nav.back(), Some(Screen::Home));
        assert_eq!(nav.current(), Screen::Home);
        assert_eq!(nav.back(), None);

        // Navigating to the current screen is a no-op, not a stack push.
        nav.navigate(Screen::Home);
        assert!(nav.stack().is_empty());
    }

    #[test]
    fn navigation_stack_is_bounded() {
        let mut nav = NavState::new(Screen::Home);
        for _ in 0..(NavState::MAX_DEPTH + 8) {
            nav.navigate(Screen::Details);
            nav.navigate(Screen::Home);
        }
        assert!(nav.stack().len() <= NavState::MAX_DEPTH);
        nav.open_tab(Screen::Search);
        assert_eq!(nav.current(), Screen::Search);
        assert!(nav.stack().is_empty());
    }

    #[test]
    fn nav_graph_moves_horizontally_and_stops_at_the_edges() {
        let graph = nav_focus_graph();
        assert_eq!(graph.nodes().len(), Screen::PRIMARY.len());
        assert_eq!(
            graph.resolve(&nav_focus_id(Screen::Home), InputAction::Right),
            Some(&nav_focus_id(Screen::Movies))
        );
        assert_eq!(
            graph.resolve(&nav_focus_id(Screen::Movies), InputAction::Left),
            Some(&nav_focus_id(Screen::Home))
        );
        assert_eq!(
            graph.resolve(&nav_focus_id(Screen::Home), InputAction::Left),
            None
        );
        assert_eq!(
            graph.resolve(&nav_focus_id(Screen::Settings), InputAction::Right),
            None
        );
    }
}
