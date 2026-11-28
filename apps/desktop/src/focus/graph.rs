//! Focus ids, per-screen focus groups and the graph builder.
//!
//! Ids and the per-screen limits live together so the rendered widgets and the graph can never
//! drift apart: a screen stops rendering a group at the same limit the graph registers.

use rustflix_domain::input::{FocusGraph, FocusId, InputAction};

use crate::nav::{nav_focus_graph, nav_focus_id, Screen};

/// Focus ids.
///
/// Ids are plain strings owned by the UI; they are stable across renders so a restored focus
/// still matches after a screen rebuild.
pub mod ids {
    /// Hero "Play" button.
    pub fn hero_play() -> String {
        "home.hero.play".to_owned()
    }

    /// Hero "Details" button.
    pub fn hero_details() -> String {
        "home.hero.details".to_owned()
    }

    /// A card inside a home row.
    pub fn row_card(row: usize, index: usize) -> String {
        format!("home.row{row}.card{index}")
    }

    /// A single-focus list row (offline items).
    pub fn list_row(name: &str, index: usize) -> String {
        format!("list.{name}.row{index}")
    }

    /// A library filter chip.
    pub fn chip(index: usize) -> String {
        format!("library.chip{index}")
    }

    /// A library / search grid cell.
    pub fn grid(name: &str, index: usize) -> String {
        format!("{name}.cell{index}")
    }

    /// The search query field.
    pub fn search_query() -> String {
        "search.query".to_owned()
    }

    /// An action button inside a download row.
    pub fn download_action(index: usize, action: &str) -> String {
        format!("downloads.row{index}.{action}")
    }

    /// A named action button on a screen (`"details.play"`).
    pub fn action(screen: &str, name: &str) -> String {
        format!("{screen}.{name}")
    }

    /// An episode row in the details screen.
    pub fn episode(index: usize) -> String {
        format!("details.episode{index}")
    }

    /// A settings section control.
    pub fn settings_section(index: usize) -> String {
        format!("settings.section{index}")
    }
}

/// Number of curated rows on the home screen (continue watching + two "recently added" rows).
pub const HOME_ROW_COUNT: usize = 3;
/// Cards rendered per home row.
pub const ROW_CARD_LIMIT: usize = 8;
/// Library filter chips.
pub const LIBRARY_CHIP_COUNT: usize = 5;
/// Library grid cells.
pub const LIBRARY_CELL_LIMIT: usize = 18;
/// Library grid columns.
pub const LIBRARY_COLUMNS: usize = 6;
/// Search result cells.
pub const SEARCH_RESULT_LIMIT: usize = 12;
/// Download rows rendered in the queue.
pub const DOWNLOAD_ROW_LIMIT: usize = 4;
/// Settings sections.
pub const SETTINGS_SECTION_COUNT: usize = 5;
/// Episodes listed for a season.
pub const DETAILS_EPISODE_LIMIT: usize = 20;
/// Offline library rows.
pub const OFFLINE_ROW_LIMIT: usize = 4;

/// Everything focusable on one screen, in reading order, grouped into rows.
///
/// Groups are the visual rows: left/right move inside a group and stop at its edges, up/down
/// follow the registration order and therefore move between groups.
pub fn focus_groups(screen: Screen) -> Vec<Vec<FocusId>> {
    match screen {
        Screen::Connect => vec![
            vec![ids::action("connect", "server")],
            vec![ids::action("connect", "username")],
            vec![ids::action("connect", "password")],
            vec![ids::action("connect", "insecure_ack")],
            vec![ids::action("connect", "submit")],
        ],
        Screen::Home => {
            let mut groups = vec![vec![ids::hero_play(), ids::hero_details()]];
            for row in 0..HOME_ROW_COUNT {
                groups.push((0..ROW_CARD_LIMIT).map(|i| ids::row_card(row, i)).collect());
            }
            groups
        }
        Screen::Movies => grid_groups("movies", LIBRARY_CELL_LIMIT),
        Screen::Series => grid_groups("series", LIBRARY_CELL_LIMIT),
        Screen::Search => {
            let mut groups = vec![vec![ids::search_query()]];
            groups.extend(grid_groups("search", SEARCH_RESULT_LIMIT));
            groups
        }
        Screen::Downloads => (0..DOWNLOAD_ROW_LIMIT)
            .map(|index| {
                vec![
                    ids::download_action(index, "primary"),
                    ids::download_action(index, "remove"),
                ]
            })
            .collect(),
        Screen::Offline => (0..OFFLINE_ROW_LIMIT)
            .map(|index| vec![ids::list_row("offline", index)])
            .collect(),
        Screen::Settings => (0..SETTINGS_SECTION_COUNT)
            .map(|index| vec![ids::settings_section(index)])
            .collect(),
        Screen::Player => vec![vec![
            ids::action("player", "seek_back"),
            ids::action("player", "play_pause"),
            ids::action("player", "seek_forward"),
            ids::action("player", "stop"),
            ids::action("player", "back"),
        ]],
        Screen::Details => {
            let mut groups = vec![vec![
                ids::action("details", "play"),
                ids::action("details", "download"),
            ]];
            for chunk_start in (0..DETAILS_EPISODE_LIMIT).step_by(5) {
                groups.push(
                    (chunk_start..(chunk_start + 5).min(DETAILS_EPISODE_LIMIT))
                        .map(ids::episode)
                        .collect(),
                );
            }
            groups
        }
    }
}

fn grid_groups(name: &str, cells: usize) -> Vec<Vec<FocusId>> {
    (0..cells)
        .step_by(LIBRARY_COLUMNS)
        .map(|start| {
            (start..(start + LIBRARY_COLUMNS).min(cells))
                .map(|index| ids::grid(name, index))
                .collect()
        })
        .collect()
}

/// Builds the focus graph of one screen: content in reading order, then the navigation bar.
pub fn screen_graph(screen: Screen) -> FocusGraph {
    let groups = focus_groups(screen);
    let mut graph = FocusGraph::new();

    for group in &groups {
        for id in group {
            graph.register(id.clone());
        }
    }
    for group in &groups {
        for pair in group.windows(2) {
            graph.link(pair[0].clone(), InputAction::Right, pair[1].clone());
            graph.link(pair[1].clone(), InputAction::Left, pair[0].clone());
        }
    }
    // Vertical movement is explicit and column-aware: down keeps the column when the next group
    // is wide enough and falls back to its first node otherwise. Leaving it to the graph's
    // registration-order fallback would move horizontally through a row instead of leaving it.
    for window in groups.windows(2) {
        let (current, next) = (&window[0], &window[1]);
        for (column, id) in current.iter().enumerate() {
            let target = next
                .get(column)
                .or_else(|| next.first())
                .expect("groups are never empty");
            graph.link(id.clone(), InputAction::Down, target.clone());
        }
        for (column, id) in next.iter().enumerate() {
            let target = current
                .get(column)
                .or_else(|| current.last())
                .expect("groups are never empty");
            graph.link(id.clone(), InputAction::Up, target.clone());
        }
    }

    if let Some(active) = screen.nav_parent() {
        let nav = nav_focus_graph();
        for id in nav.nodes() {
            graph.register(id.clone());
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
        if let Some(first) = groups.first().and_then(|group| group.first()) {
            graph.link(nav_focus_id(active), InputAction::Down, first.clone());
            graph.link(first.clone(), InputAction::Up, nav_focus_id(active));
        }
        // Down from the last content row lands on the navigation bar, so keyboard users can
        // always reach it without leaving the content order.
        if let Some(last) = groups.last() {
            for id in last {
                graph.link(id.clone(), InputAction::Down, nav_focus_id(active));
            }
        }
    }

    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_screen_has_at_least_one_focusable_node() {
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
            let graph = screen_graph(screen);
            assert!(!graph.nodes().is_empty(), "{screen:?} has no focus nodes");
            assert_eq!(graph.nodes()[0], focus_groups(screen)[0][0]);
        }
    }

    #[test]
    fn vertical_movement_keeps_the_column_and_reaches_the_nav_bar() {
        let graph = screen_graph(Screen::Home);
        assert_eq!(
            graph.resolve(&ids::row_card(0, 3), InputAction::Down),
            Some(&ids::row_card(1, 3))
        );
        assert_eq!(
            graph.resolve(&ids::row_card(1, 3), InputAction::Up),
            Some(&ids::row_card(0, 3))
        );
        assert_eq!(
            graph.resolve(&ids::row_card(2, 0), InputAction::Down),
            Some(&nav_focus_id(Screen::Home))
        );
    }

    #[test]
    fn grid_groups_respect_column_count() {
        let groups = focus_groups(Screen::Movies);
        assert_eq!(groups.len(), LIBRARY_CELL_LIMIT / LIBRARY_COLUMNS);
        assert!(groups.iter().all(|group| group.len() <= LIBRARY_COLUMNS));
        let last = groups.last().unwrap();
        assert_eq!(
            last.last().unwrap(),
            &ids::grid("movies", LIBRARY_CELL_LIMIT - 1)
        );
    }
}
