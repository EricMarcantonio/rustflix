//! Input abstraction and focus navigation shared by keyboard, D-pad, gamepad and TV remotes.
//!
//! Screens describe *what* is focusable and how focus moves; they never handle raw keys. This
//! keeps keyboard, mouse, touch and remote behaviour consistent and testable without a renderer.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Normalised input action. Platform adapters map physical inputs to these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InputAction {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    PlayPause,
    SeekBack,
    SeekForward,
    VolumeUp,
    VolumeDown,
    Fullscreen,
}

impl InputAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Select => "select",
            Self::Back => "back",
            Self::PlayPause => "play_pause",
            Self::SeekBack => "seek_back",
            Self::SeekForward => "seek_forward",
            Self::VolumeUp => "volume_up",
            Self::VolumeDown => "volume_down",
            Self::Fullscreen => "fullscreen",
        }
    }

    /// Maps a keyboard key name (`winit`-style) to an action.
    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "ArrowUp" | "KeyW" => Self::Up,
            "ArrowDown" | "KeyS" => Self::Down,
            "ArrowLeft" | "KeyA" => Self::Left,
            "ArrowRight" | "KeyD" => Self::Right,
            "Enter" | "NumpadEnter" | "Space" => Self::Select,
            "Escape" | "Backspace" => Self::Back,
            "MediaPlayPause" | "KeyK" => Self::PlayPause,
            "MediaTrackPrevious" | "KeyJ" => Self::SeekBack,
            "MediaTrackNext" | "KeyL" => Self::SeekForward,
            "AudioVolumeUp" | "Equal" => Self::VolumeUp,
            "AudioVolumeDown" | "Minus" => Self::VolumeDown,
            "KeyF" => Self::Fullscreen,
            _ => return None,
        })
    }
}

/// Layout scale hint. The same screens are reused; only density changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutMode {
    #[default]
    Desktop,
    Touch,
    Tv,
}

impl LayoutMode {
    /// Base scale factor applied to spacing/typography by the UI.
    pub fn scale(self) -> f32 {
        match self {
            Self::Desktop => 1.0,
            Self::Touch => 1.15,
            Self::Tv => 1.45,
        }
    }

    pub fn from_platform(is_tv: bool, is_touch_primary: bool) -> Self {
        if is_tv {
            Self::Tv
        } else if is_touch_primary {
            Self::Touch
        } else {
            Self::Desktop
        }
    }
}

/// Focusable node id, unique per screen.
pub type FocusId = String;

/// Directional focus map for one screen.
///
/// Explicit edges win; when an edge is missing the graph falls back to registration order for
/// vertical moves and returns `None` for horizontal moves, which callers treat as "stay put".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusGraph {
    nodes: Vec<FocusId>,
    edges: HashMap<FocusId, HashMap<InputAction, FocusId>>,
}

impl FocusGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, id: impl Into<FocusId>) {
        let id = id.into();
        if !self.nodes.contains(&id) {
            self.nodes.push(id);
        }
    }

    pub fn nodes(&self) -> &[FocusId] {
        &self.nodes
    }

    pub fn link(&mut self, from: impl Into<FocusId>, action: InputAction, to: impl Into<FocusId>) {
        let from: FocusId = from.into();
        let to: FocusId = to.into();
        self.register(from.clone());
        self.register(to.clone());
        self.edges.entry(from).or_default().insert(action, to);
    }

    /// Allowed movement from `current`. Returns `None` when the move is not available.
    pub fn resolve(&self, current: &str, action: InputAction) -> Option<&FocusId> {
        if let Some(target) = self.edges.get(current).and_then(|moves| moves.get(&action)) {
            return Some(target);
        }
        let index = self.nodes.iter().position(|node| node == current)?;
        match action {
            InputAction::Up if index > 0 => self.nodes.get(index - 1),
            InputAction::Down => self.nodes.get(index + 1),
            _ => None,
        }
    }
}

/// Focus state including a restore stack ("open details, go back to the card").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusState {
    current: Option<FocusId>,
    stack: Vec<FocusId>,
}

impl FocusState {
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn focus(&mut self, id: impl Into<FocusId>) {
        self.current = Some(id.into());
    }

    /// Pushes the current focus and focuses `id`.
    pub fn push_focus(&mut self, id: impl Into<FocusId>) {
        if let Some(current) = self.current.take() {
            self.stack.push(current);
        }
        self.current = Some(id.into());
    }

    /// Restores the previous focus, if any.
    pub fn pop_focus(&mut self) -> Option<FocusId> {
        self.current = self.stack.pop();
        self.current.clone()
    }

    /// Applies an action to the graph. `Select`/`Back` carry no movement and return `None`.
    pub fn apply(&mut self, graph: &FocusGraph, action: InputAction) -> Option<FocusId> {
        let current = match self.current.as_deref() {
            Some(current) => current.to_owned(),
            None => {
                let first = graph.nodes().first()?.clone();
                self.current = Some(first.clone());
                return Some(first);
            }
        };
        let target = graph.resolve(&current, action)?.clone();
        self.current = Some(target.clone());
        Some(target)
    }

    /// Ensures focus has a value when a screen mounts, without stealing an existing one.
    pub fn ensure_focus(&mut self, graph: &FocusGraph) -> Option<&str> {
        if self.current.is_none() {
            self.current = graph.nodes().first().cloned();
        }
        self.current.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_mapping_covers_navigation_and_media() {
        assert_eq!(InputAction::from_key("ArrowLeft"), Some(InputAction::Left));
        assert_eq!(InputAction::from_key("KeyD"), Some(InputAction::Right));
        assert_eq!(InputAction::from_key("Enter"), Some(InputAction::Select));
        assert_eq!(
            InputAction::from_key("MediaPlayPause"),
            Some(InputAction::PlayPause)
        );
        assert_eq!(InputAction::from_key("F13"), None);
    }

    #[test]
    fn explicit_edges_win_and_fallbacks_are_directional() {
        let mut graph = FocusGraph::new();
        graph.register("hero");
        graph.register("row1");
        graph.register("row2");
        graph.link("row1", InputAction::Down, "row2");
        graph.link("row2", InputAction::Down, "hero");
        assert_eq!(graph.resolve("row1", InputAction::Down).unwrap(), "row2");
        assert_eq!(graph.resolve("row2", InputAction::Down).unwrap(), "hero");
        assert_eq!(graph.resolve("hero", InputAction::Left), None);
        assert_eq!(graph.resolve("missing", InputAction::Up), None);
    }

    #[test]
    fn focus_moves_restores_and_initialises() {
        let mut graph = FocusGraph::new();
        graph.register("a");
        graph.register("b");
        graph.link("a", InputAction::Down, "b");
        let mut state = FocusState::default();
        assert_eq!(state.ensure_focus(&graph), Some("a"));
        assert_eq!(state.apply(&graph, InputAction::Down).as_deref(), Some("b"));
        state.push_focus("details");
        assert_eq!(state.current(), Some("details"));
        assert_eq!(state.pop_focus().as_deref(), Some("b"));
        assert_eq!(state.apply(&graph, InputAction::Select), None);
    }

    #[test]
    fn layout_scale_is_monotonic() {
        assert!(LayoutMode::Tv.scale() > LayoutMode::Touch.scale());
        assert!(LayoutMode::Touch.scale() > LayoutMode::Desktop.scale());
        assert_eq!(LayoutMode::from_platform(true, false), LayoutMode::Tv);
        assert_eq!(LayoutMode::from_platform(false, true), LayoutMode::Touch);
    }

    #[test]
    fn actions_have_stable_names() {
        assert_eq!(InputAction::PlayPause.as_str(), "play_pause");
        assert_eq!(InputAction::SeekForward.as_str(), "seek_forward");
        assert_eq!(InputAction::Fullscreen.as_str(), "fullscreen");
    }

    #[test]
    fn relinking_an_edge_replaces_the_previous_target() {
        let mut graph = FocusGraph::new();
        graph.link("a", InputAction::Down, "b");
        graph.link("a", InputAction::Down, "c");
        assert_eq!(graph.resolve("a", InputAction::Down).unwrap(), "c");
        // Both targets stay registered even though only one edge survives.
        assert_eq!(graph.nodes().len(), 3);
    }

    #[test]
    fn focus_can_be_set_without_touching_the_stack() {
        let mut state = FocusState::default();
        assert_eq!(state.current(), None);
        state.focus("card");
        assert_eq!(state.current(), Some("card"));
        // Nothing was pushed, so popping has nothing to restore.
        assert_eq!(state.pop_focus(), None);
        assert_eq!(state.current(), None);
    }

    #[test]
    fn an_empty_graph_has_nothing_to_focus() {
        let graph = FocusGraph::new();
        let mut state = FocusState::default();
        assert_eq!(state.ensure_focus(&graph), None);
        assert_eq!(state.apply(&graph, InputAction::Select), None);
    }
}
