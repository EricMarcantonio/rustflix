//! Design fixtures and the placeholder session snapshot.
//!
//! **These are not production data.** Everything under [`design`] exists so the shell can be
//! laid out and reviewed before `app-core` is wired in. Fixtures are named `design_fixture_*`,
//! live behind `#[cfg(debug_assertions)]`, and are never reachable from a release build: in a
//! release build the same seam returns explicit empty/loading states instead.
//!
//! The coordinator replaces [`session_snapshot`] with an `app-core` snapshot; screens do not know
//! where their data comes from.

use rustflix_domain::MediaItem;

use crate::data::{
    DetailsData, DownloadsData, FilterChip, HomeData, LibraryData, Loadable, OfflineData,
    SearchData,
};

#[cfg(debug_assertions)]
pub mod design;

/// Everything one screen tree needs to render, produced at the application seam.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSnapshot {
    /// Human label of the connected server.
    pub server_label: String,
    /// Human label of the signed-in user.
    pub user_label: String,
    /// Home screen data.
    pub home: HomeData,
    /// Movies library.
    pub movies: LibraryData,
    /// Series library.
    pub series: LibraryData,
    /// Search screen data.
    pub search: SearchData,
    /// Download queue.
    pub downloads: DownloadsData,
    /// Offline library.
    pub offline: OfflineData,
}

impl SessionSnapshot {
    /// Snapshot used when no server session exists yet: nothing is connected, every panel is in
    /// its own empty or loading state.
    pub fn disconnected() -> Self {
        let chips = vec![FilterChip {
            id: "all",
            label: "All",
        }];
        Self {
            server_label: "Not connected".to_owned(),
            user_label: String::new(),
            home: HomeData {
                hero: Loadable::Ready(None),
                rows: Vec::new(),
            },
            movies: LibraryData {
                chips: chips.clone(),
                active_chip: "all",
                items: Loadable::Ready(Vec::new()),
            },
            series: LibraryData {
                chips,
                active_chip: "all",
                items: Loadable::Ready(Vec::new()),
            },
            search: SearchData::default(),
            downloads: DownloadsData::default(),
            offline: OfflineData::default(),
        }
    }
}

/// The current session snapshot.
///
/// Debug builds show design fixtures; release builds show a disconnected snapshot. Replacing this
/// function body with an `app-core` subscription is the coordinator's integration step.
pub fn session_snapshot() -> SessionSnapshot {
    #[cfg(debug_assertions)]
    {
        design::design_fixture_session()
    }
    #[cfg(not(debug_assertions))]
    {
        SessionSnapshot::disconnected()
    }
}

/// Details data for one item.
pub fn details_for(item: MediaItem) -> DetailsData {
    #[cfg(debug_assertions)]
    {
        design::design_fixture_details(item)
    }
    #[cfg(not(debug_assertions))]
    {
        DetailsData {
            item,
            seasons: Vec::new(),
            downloaded: false,
            resume_ticks: None,
        }
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[test]
    fn fixtures_fill_every_panel() {
        let snapshot = design::design_fixture_session();
        assert_eq!(snapshot.home.rows.len(), 3);
        assert!(snapshot
            .home
            .hero
            .ready()
            .and_then(|hero| hero.as_ref())
            .is_some());
        assert_eq!(
            snapshot.movies.items.ready().map(Vec::len),
            Some(7),
            "movie library has fixture items"
        );
        assert!(snapshot.downloads.jobs.ready().is_some());
        assert!(snapshot.offline.items.ready().is_some());
        assert!(snapshot.server_label.contains("fixture"));
    }

    #[test]
    fn fixtures_never_carry_empty_titles() {
        let snapshot = design::design_fixture_session();
        let rows = snapshot.home.rows.iter().flat_map(|row| {
            row.state
                .ready()
                .map(|items| items.to_vec())
                .unwrap_or_default()
        });
        let mut count = 0;
        for item in rows {
            assert!(!item.name.trim().is_empty());
            assert!(!item.id.as_str().trim().is_empty());
            count += 1;
        }
        assert!(count > 0);
    }

    #[test]
    fn snapshot_seam_returns_fixtures_in_debug_builds() {
        let snapshot = session_snapshot();
        assert!(!snapshot.home.rows.is_empty());
        assert!(snapshot.downloads.used_bytes > 0);
    }

    #[test]
    fn details_fixture_splits_movies_and_series() {
        let series = design::design_fixture_series();
        let series_details = details_for(series);
        assert_eq!(series_details.seasons.len(), 2);
        assert_eq!(series_details.seasons[0].episodes.len(), 5);

        let movie_item = design::design_fixture_recent_movies()
            .into_iter()
            .next()
            .expect("movie fixture");
        let movie_details = details_for(movie_item);
        assert!(movie_details.seasons.is_empty());
        assert!(movie_details.resume_ticks.is_some());
    }
}
