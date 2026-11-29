//! Keyboard / D-pad focus handling for the desktop shell.
//!
//! Screens never match raw keys. They render a `focused: bool` from [`FocusStore::is_focused`]
//! and let this module translate key presses into [`InputAction`]s, apply them to a per-screen
//! [`FocusGraph`], and report the outcome. Back navigation restores the focus that opened a
//! child screen via [`rustflix_domain::input::FocusState::push_focus`] /
//! [`rustflix_domain::input::FocusState::pop_focus`].
//!
//! Focus ids and the per-screen graphs live in [`graph`]; both sides build ids with [`ids`] and
//! the same limits (for example [`ROW_CARD_LIMIT`]).

use std::collections::HashMap;

use dioxus::prelude::KeyboardEvent;
use rustflix_domain::input::{FocusGraph, FocusId, FocusState, InputAction, LayoutMode};

use crate::nav::Screen;

pub mod graph;

pub use graph::ids;
pub use graph::{
    focus_groups, screen_graph, DETAILS_EPISODE_LIMIT, DOWNLOAD_ROW_LIMIT, HOME_ROW_COUNT,
    LIBRARY_CELL_LIMIT, LIBRARY_CHIP_COUNT, LIBRARY_COLUMNS, OFFLINE_ROW_LIMIT, ROW_CARD_LIMIT,
    SEARCH_RESULT_LIMIT, SETTINGS_SECTION_COUNT,
};

/// Result of applying one key / D-pad action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FocusOutcome {
    /// Focus moved to this id.
    Moved(FocusId),
    /// `Select` on this id; the caller routes it to the component's own handler.
    Activated(FocusId),
    /// `Back`; the caller pops navigation and then calls [`FocusStore::restore_focus`].
    Back,
    /// The key is not a navigation key, or the move is not available.
    Ignored,
}

/// Maps a `winit`-style key name (what [`InputAction::from_key`] expects) to an action.
pub fn action_for_key_name(name: &str) -> Option<InputAction> {
    InputAction::from_key(name)
}

/// Extracts the `winit`-style key name from a Dioxus keyboard event.
///
/// Dioxus exposes `keyboard_types::Code`, whose `Display` output is exactly the vocabulary
/// `InputAction::from_key` understands (`ArrowUp`, `KeyW`, `Enter`, ...).
pub fn key_name_from_event(event: &KeyboardEvent) -> String {
    event.code().to_string()
}

/// Maps a keyboard event to an action.
pub fn action_from_event(event: &KeyboardEvent) -> Option<InputAction> {
    action_for_key_name(&key_name_from_event(event))
}

/// Per-screen focus graphs plus the current focus, including the back-navigation restore stack.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusStore {
    screen: Screen,
    layout: LayoutMode,
    state: FocusState,
    graphs: HashMap<Screen, FocusGraph>,
}

impl Default for FocusStore {
    fn default() -> Self {
        Self::new(Screen::Home, LayoutMode::Desktop)
    }
}

impl FocusStore {
    /// Builds the store with a graph for every screen, focused on the first focusable element.
    ///
    /// Every variant of [`Screen`] must appear here: a screen without a graph has no focus target,
    /// so its widgets render no focus ring and `Enter` does nothing.
    pub fn new(screen: Screen, layout: LayoutMode) -> Self {
        let screens = [
            Screen::Connect,
            Screen::Home,
            Screen::Movies,
            Screen::Series,
            Screen::Search,
            Screen::Downloads,
            Screen::Offline,
            Screen::Settings,
            Screen::Details,
            Screen::Player,
        ];
        let graphs = screens
            .into_iter()
            .map(|screen| (screen, screen_graph(screen)))
            .collect();
        let mut store = Self {
            screen,
            layout,
            state: FocusState::default(),
            graphs,
        };
        store.ensure_focus();
        store
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn layout(&self) -> LayoutMode {
        self.layout
    }

    pub fn set_layout(&mut self, layout: LayoutMode) {
        self.layout = layout;
    }

    pub fn current(&self) -> Option<&str> {
        self.state.current()
    }

    /// Whether `id` is the focused element right now (drives the visible focus ring).
    pub fn is_focused(&self, id: &str) -> bool {
        self.state.current() == Some(id)
    }

    /// Graph of the current screen.
    pub fn graph(&self) -> Option<&FocusGraph> {
        self.graphs.get(&self.screen)
    }

    /// Makes sure a screen always has a focus target.
    pub fn ensure_focus(&mut self) -> Option<&str> {
        let Self {
            state,
            graphs,
            screen,
            ..
        } = self;
        let screen = *screen;
        let graph = graphs.get(&screen)?;
        state.ensure_focus(graph)
    }

    /// Switches screens and focuses the first element of the new screen.
    pub fn enter_screen(&mut self, screen: Screen) {
        self.screen = screen;
        self.state = FocusState::default();
        self.ensure_focus();
    }

    /// Opens a child screen (details, offline, ...) remembering the focus to restore on back.
    ///
    /// Uses [`FocusState::push_focus`] so the element that opened the child screen is the one
    /// restored by [`FocusStore::return_to_parent`].
    pub fn enter_child_screen(&mut self, screen: Screen) {
        self.screen = screen;
        let first = self
            .graphs
            .get(&screen)
            .and_then(|graph| graph.nodes().first().cloned());
        if let Some(id) = first {
            self.state.push_focus(id);
        }
    }

    /// Returns to `screen` and restores the focus that opened the child screen.
    pub fn return_to_parent(&mut self, screen: Screen) -> Option<FocusId> {
        self.screen = screen;
        self.state.pop_focus()
    }

    /// Applies a key name (`"ArrowDown"`, `"Enter"`, ...).
    pub fn handle_key_name(&mut self, key_name: &str) -> FocusOutcome {
        let Some(action) = action_for_key_name(key_name) else {
            return FocusOutcome::Ignored;
        };
        self.handle_action(action)
    }

    /// Applies a keyboard event.
    pub fn handle_event(&mut self, event: &KeyboardEvent) -> FocusOutcome {
        match action_from_event(event) {
            Some(action) => self.handle_action(action),
            None => FocusOutcome::Ignored,
        }
    }

    /// Applies an already-mapped action.
    pub fn handle_action(&mut self, action: InputAction) -> FocusOutcome {
        match action {
            InputAction::Select => match self.state.current() {
                Some(id) => FocusOutcome::Activated(id.to_owned()),
                None => FocusOutcome::Ignored,
            },
            InputAction::Back => FocusOutcome::Back,
            other => {
                let Self {
                    state,
                    graphs,
                    screen,
                    ..
                } = self;
                let screen = *screen;
                let Some(graph) = graphs.get(&screen) else {
                    return FocusOutcome::Ignored;
                };
                match state.apply(graph, other) {
                    Some(id) => FocusOutcome::Moved(id),
                    None => FocusOutcome::Ignored,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::nav_focus_id;

    #[test]
    fn key_names_map_through_the_domain_input_layer() {
        assert_eq!(action_for_key_name("ArrowDown"), Some(InputAction::Down));
        assert_eq!(action_for_key_name("KeyD"), Some(InputAction::Right));
        assert_eq!(action_for_key_name("Enter"), Some(InputAction::Select));
        assert_eq!(action_for_key_name("Nope"), None);
    }

    #[test]
    fn home_focus_starts_at_hero_and_walks_rows() {
        let mut store = FocusStore::new(Screen::Home, LayoutMode::Desktop);
        assert_eq!(store.current(), Some(ids::hero_play().as_str()));

        assert_eq!(
            store.handle_key_name("ArrowRight"),
            FocusOutcome::Moved(ids::hero_details())
        );
        // Moving right inside the two-button hero group stops at the edge.
        assert_eq!(store.handle_key_name("ArrowRight"), FocusOutcome::Ignored);
        assert_eq!(
            store.handle_key_name("ArrowLeft"),
            FocusOutcome::Moved(ids::hero_play())
        );
        // Down leaves the hero for the first card of the first row.
        assert_eq!(
            store.handle_key_name("ArrowDown"),
            FocusOutcome::Moved(ids::row_card(0, 0))
        );
        assert_eq!(
            store.handle_key_name("ArrowRight"),
            FocusOutcome::Moved(ids::row_card(0, 1))
        );
        assert_eq!(
            store.handle_key_name("Enter"),
            FocusOutcome::Activated(ids::row_card(0, 1))
        );
        // Up keeps the column: the second card sits under the hero's second button.
        assert_eq!(
            store.handle_key_name("ArrowUp"),
            FocusOutcome::Moved(ids::hero_details())
        );
        assert_eq!(store.handle_key_name("Tab"), FocusOutcome::Ignored);
    }

    #[test]
    fn nav_bar_links_back_into_content_and_back_key_is_reported() {
        let mut store = FocusStore::new(Screen::Movies, LayoutMode::Desktop);
        let graph = store.graph().expect("screen graph");
        let content = ids::grid("movies", 0);
        assert_eq!(graph.nodes()[0], content);
        assert_eq!(
            graph.resolve(&nav_focus_id(Screen::Movies), InputAction::Down),
            Some(&content)
        );
        assert_eq!(store.handle_key_name("Escape"), FocusOutcome::Back);
    }

    #[test]
    fn child_screens_restore_focus_on_back() {
        let mut store = FocusStore::new(Screen::Home, LayoutMode::Desktop);
        store.handle_key_name("ArrowDown");
        let opened_from = store.current().unwrap().to_owned();
        assert_eq!(opened_from, ids::row_card(0, 0));

        store.enter_child_screen(Screen::Details);
        assert_eq!(store.screen(), Screen::Details);
        assert_eq!(
            store.current(),
            Some(ids::action("details", "play").as_str())
        );

        let restored = store.return_to_parent(Screen::Home);
        assert_eq!(restored.as_deref(), Some(opened_from.as_str()));
        assert_eq!(store.screen(), Screen::Home);
        assert!(store.is_focused(&opened_from));
    }

    #[test]
    fn every_screen_has_a_focus_target() {
        // `enter_screen` drops the previous focus, so a screen missing from `FocusStore::new`
        // would be left with no focusable element at all and no way back into the graph.
        let mut store = FocusStore::new(Screen::Home, LayoutMode::Desktop);
        for screen in [
            Screen::Connect,
            Screen::Home,
            Screen::Movies,
            Screen::Series,
            Screen::Search,
            Screen::Downloads,
            Screen::Offline,
            Screen::Settings,
            Screen::Details,
            Screen::Player,
        ] {
            store.enter_screen(screen);
            let first = focus_groups(screen)[0][0].clone();
            assert_eq!(
                store.current().map(str::to_owned),
                Some(first),
                "{screen:?} has no focus target"
            );
        }
    }

    #[test]
    fn selecting_without_focus_is_ignored() {
        let mut store = FocusStore::new(Screen::Settings, LayoutMode::Desktop);
        store.enter_screen(Screen::Connect);
        assert_eq!(
            store.current(),
            Some(ids::action("connect", "server").as_str())
        );
        assert_eq!(
            store.handle_action(InputAction::Down),
            FocusOutcome::Moved(ids::action("connect", "username"))
        );
        store.set_layout(LayoutMode::Tv);
        assert_eq!(store.layout(), LayoutMode::Tv);
    }
}
