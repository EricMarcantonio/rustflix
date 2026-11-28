//! Pure routing: what a focus id means, and where a card's data lives.
//!
//! These functions hold no state and touch no renderer, so keyboard activation, mouse clicks and
//! tests all resolve intent the same way.

use rustflix_domain::{ItemId, MediaItem};

use crate::fixtures::SessionSnapshot;
use crate::focus::ids;
use crate::nav::Screen;

/// What a focus id means when the user presses `Enter` on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activation {
    /// Switch to a screen (navigation tab).
    Navigate(Screen),
    /// Open the details screen for the item at `group[index]`.
    OpenDetails {
        /// Content group the card belongs to (`home.row0`, `movies`, `search`, `offline`).
        group: String,
        /// Index inside that group.
        index: usize,
    },
    /// Start playback of the item on screen.
    Play,
    /// Start a download for the item on screen.
    Download,
    /// Queue action on the download row at this index.
    DownloadRow(usize),
    /// A transport control on the playback screen.
    PlayerControl(PlayerControl),
    /// Nothing routable (form fields, settings controls).
    None,
}

/// Transport controls on the playback screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerControl {
    PlayPause,
    SeekBack,
    SeekForward,
    Stop,
    Back,
}

/// Maps a focus id to the action `Enter` performs.
///
/// Ids are produced by [`crate::focus::ids`]; this is the only place that turns them back into
/// intent, so adding a screen means adding an arm here.
pub fn activation_for(id: &str) -> Activation {
    if let Some(slug) = id.strip_prefix("nav.") {
        return match Screen::from_slug(slug) {
            Some(screen) => Activation::Navigate(screen),
            None => Activation::None,
        };
    }
    if let Some(name) = id.strip_prefix("player.") {
        return match name {
            "play_pause" => Activation::PlayerControl(PlayerControl::PlayPause),
            "seek_back" => Activation::PlayerControl(PlayerControl::SeekBack),
            "seek_forward" => Activation::PlayerControl(PlayerControl::SeekForward),
            "stop" => Activation::PlayerControl(PlayerControl::Stop),
            "back" => Activation::PlayerControl(PlayerControl::Back),
            _ => Activation::None,
        };
    }
    if id == ids::hero_play().as_str() || id == "details.play" {
        return Activation::Play;
    }
    if id == "details.download" {
        return Activation::Download;
    }
    if let Some(rest) = id.strip_prefix("downloads.row") {
        if let Some((index, action)) = rest.split_once('.') {
            if action == "primary" || action == "remove" {
                if let Ok(index) = index.parse::<usize>() {
                    return Activation::DownloadRow(index);
                }
            }
        }
        return Activation::None;
    }
    if let Some(rest) = id.strip_prefix("home.row") {
        if let Some((row, card)) = rest.split_once(".card") {
            if let (Ok(row), Ok(card)) = (row.parse::<usize>(), card.parse::<usize>()) {
                return Activation::OpenDetails {
                    group: format!("home.row{row}"),
                    index: card,
                };
            }
        }
        return Activation::None;
    }
    for group in ["movies", "series", "search"] {
        if let Some(index) = id
            .strip_prefix(group)
            .and_then(|rest| rest.strip_prefix(".cell"))
        {
            if let Ok(index) = index.parse::<usize>() {
                return Activation::OpenDetails {
                    group: group.to_owned(),
                    index,
                };
            }
        }
    }
    if let Some(index) = id
        .strip_prefix("list.offline.row")
        .and_then(|index| index.parse::<usize>().ok())
    {
        return Activation::OpenDetails {
            group: "offline".to_owned(),
            index,
        };
    }
    Activation::None
}

/// Looks up the item a card refers to.
///
/// Returns `None` when the group is unknown or the index is out of range, so a stale focus id can
/// never panic.
pub fn item_at(snapshot: &SessionSnapshot, group: &str, index: usize) -> Option<MediaItem> {
    if group == "offline" {
        let item = snapshot.offline.items.ready()?.get(index)?;
        return Some(MediaItem::new(
            item.item_id.clone(),
            item.name.clone(),
            item.kind,
        ));
    }
    if let Some(row) = group.strip_prefix("home.row") {
        let row = row.parse::<usize>().ok()?;
        let state = snapshot.home.rows.get(row)?;
        return state.state.ready()?.get(index).cloned();
    }
    let items = match group {
        "movies" => snapshot.movies.items.ready()?,
        "series" => snapshot.series.items.ready()?,
        "search" => snapshot.search.results.ready()?,
        _ => return None,
    };
    items.get(index).cloned()
}

/// Finds an item anywhere in the snapshot by id.
pub fn item_by_id(snapshot: &SessionSnapshot, id: &ItemId) -> Option<MediaItem> {
    let home_items = snapshot
        .home
        .rows
        .iter()
        .filter_map(|row| row.state.ready())
        .flatten();
    let library_items = [
        snapshot.movies.items.ready(),
        snapshot.series.items.ready(),
        snapshot.search.results.ready(),
    ]
    .into_iter()
    .flatten()
    .flatten();
    home_items
        .chain(library_items)
        .find(|item| &item.id == id)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::session_snapshot;

    #[test]
    fn nav_ids_route_to_screens() {
        assert_eq!(
            activation_for("nav.home"),
            Activation::Navigate(Screen::Home)
        );
        assert_eq!(
            activation_for("nav.downloads"),
            Activation::Navigate(Screen::Downloads)
        );
        assert_eq!(activation_for("nav.bogus"), Activation::None);
    }

    #[test]
    fn card_ids_route_to_details() {
        assert_eq!(
            activation_for(&ids::row_card(2, 4)),
            Activation::OpenDetails {
                group: "home.row2".to_owned(),
                index: 4
            }
        );
        assert_eq!(
            activation_for(&ids::grid("series", 7)),
            Activation::OpenDetails {
                group: "series".to_owned(),
                index: 7
            }
        );
        assert_eq!(
            activation_for(&ids::list_row("offline", 1)),
            Activation::OpenDetails {
                group: "offline".to_owned(),
                index: 1
            }
        );
        assert_eq!(activation_for("home.row9.cardX"), Activation::None);
    }

    #[test]
    fn action_ids_route_to_playback_and_downloads() {
        assert_eq!(activation_for(&ids::hero_play()), Activation::Play);
        assert_eq!(activation_for("details.play"), Activation::Play);
        assert_eq!(activation_for("details.download"), Activation::Download);
        assert_eq!(
            activation_for(&ids::download_action(2, "primary")),
            Activation::DownloadRow(2)
        );
        assert_eq!(
            activation_for(&ids::download_action(2, "remove")),
            Activation::DownloadRow(2)
        );
        assert_eq!(activation_for("downloads.row2.unknown"), Activation::None);
        assert_eq!(activation_for("connect.submit"), Activation::None);
        assert_eq!(activation_for("settings.section0"), Activation::None);
    }

    #[test]
    fn item_lookup_is_bounds_checked() {
        let snapshot = session_snapshot();
        assert!(item_at(&snapshot, "home.row0", 0).is_some());
        assert!(item_at(&snapshot, "home.row0", 9_999).is_none());
        assert!(item_at(&snapshot, "home.row99", 0).is_none());
        assert!(item_at(&snapshot, "nope", 0).is_none());
        assert!(item_at(&snapshot, "movies", 0).is_some());
        assert!(item_at(&snapshot, "offline", 0).is_some());
    }

    #[test]
    fn item_lookup_by_id_finds_catalogue_items() {
        let snapshot = session_snapshot();
        let first = item_at(&snapshot, "movies", 0).expect("movie fixture");
        let found = item_by_id(&snapshot, &first.id).expect("lookup by id");
        assert_eq!(found.id, first.id);
        assert!(item_by_id(&snapshot, &ItemId::new("missing")).is_none());
    }
}
