//! Home screen composition: four independent sections, each with its own error.
//!
//! A failing section renders an inline error with a retry affordance instead of taking the whole
//! screen down (blueprint §14 "progressive loading").

use rustflix_domain::{ItemId, MediaItem, MediaKind};
use rustflix_storage::LibraryRecord;

use crate::core::AppCore;
use crate::error::AppError;

/// Items one home rail requests and shows.
const MAX_RAIL_ITEMS: usize = 20;
/// Wider page for the latest feed, which is split into the movie and episode rails.
const LATEST_FEED_SIZE: usize = 40;

/// Per-section failure, reduced to what the UI may show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionError {
    pub message: String,
    pub retryable: bool,
}

impl SectionError {
    pub fn from_error(err: &AppError) -> Self {
        Self {
            message: err.user_message(),
            retryable: err.is_retryable(),
        }
    }
}

/// One horizontal rail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeSection {
    pub items: Vec<MediaItem>,
    pub error: Option<SectionError>,
}

impl HomeSection {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.error.is_none()
    }

    fn loaded(items: Vec<MediaItem>) -> Self {
        Self { items, error: None }
    }

    fn failed(err: &AppError) -> Self {
        Self {
            items: Vec::new(),
            error: Some(SectionError::from_error(err)),
        }
    }
}

/// Everything the home screen renders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeSections {
    pub hero: Option<MediaItem>,
    pub continue_watching: HomeSection,
    pub recent_movies: HomeSection,
    pub recent_episodes: HomeSection,
    pub libraries: Vec<LibraryRecord>,
    pub libraries_error: Option<SectionError>,
}

impl HomeSections {
    /// The hero is the most useful item available: a resume candidate, else a recent movie.
    pub fn pick_hero(mut self) -> Self {
        self.hero = self
            .continue_watching
            .items
            .first()
            .or_else(|| self.recent_movies.items.first())
            .or_else(|| self.recent_episodes.items.first())
            .cloned();
        self
    }

    /// Sections that returned data, in display order (used by the UI to render rails).
    pub fn populated(&self) -> usize {
        [
            &self.continue_watching,
            &self.recent_movies,
            &self.recent_episodes,
        ]
        .into_iter()
        .filter(|section| !section.items.is_empty())
        .count()
    }
}

/// Loads every home section concurrently. Each failure is captured locally.
pub async fn load(core: &AppCore) -> Result<HomeSections, AppError> {
    // `client()`/`user_id()` failing means we are not connected: that is a screen-level error,
    // not a per-section one.
    let client = core.client()?;
    let user_id = core.user_id()?;

    let (resume, latest, libraries) = tokio::join!(
        client.resume_items(&user_id, Some(0), Some(MAX_RAIL_ITEMS as u32)),
        client.latest_items(&user_id, None, Some(LATEST_FEED_SIZE as u32)),
        core.libraries(),
    );
    let (recent_movies, recent_episodes) = match latest {
        Ok(items) => split_latest(items),
        Err(err) => {
            let err: AppError = err.into();
            (HomeSection::failed(&err), HomeSection::failed(&err))
        }
    };

    let continue_watching = match resume {
        Ok(page) => HomeSection::loaded(page.items),
        Err(err) => HomeSection::failed(&err.into()),
    };
    let (libraries, libraries_error) = match libraries {
        Ok(libraries) => (libraries, None),
        Err(err) => (Vec::new(), Some(SectionError::from_error(&err))),
    };

    for section in [&continue_watching, &recent_movies, &recent_episodes] {
        core.cache_items(&section.items).await;
    }

    Ok(HomeSections {
        hero: None,
        continue_watching,
        recent_movies,
        recent_episodes,
        libraries,
        libraries_error,
    }
    .pick_hero())
}

/// Splits the latest-items feed into a movie rail and an episode rail.
///
/// `latest_items` takes no item-type filter on the wire, so both rails come from one wider page.
fn split_latest(items: Vec<MediaItem>) -> (HomeSection, HomeSection) {
    let mut movies = Vec::new();
    let mut episodes = Vec::new();
    for item in items {
        match item.kind {
            MediaKind::Movie if movies.len() < MAX_RAIL_ITEMS => movies.push(item),
            MediaKind::Episode if episodes.len() < MAX_RAIL_ITEMS => episodes.push(item),
            _ => {}
        }
    }
    (HomeSection::loaded(movies), HomeSection::loaded(episodes))
}

/// Resume position for a hero item, clamped so the UI can show a progress bar.
pub fn resume_fraction(item: &MediaItem) -> Option<f32> {
    item.progress_fraction()
}

/// Whether the item can be played right now (movies/episodes with a known id).
pub fn is_playable(item: &MediaItem) -> bool {
    item.kind.is_playable() && !item.id.as_str().is_empty()
}

/// Item ids of a section, convenient for focus graphs.
pub fn section_ids(section: &HomeSection) -> Vec<ItemId> {
    section.items.iter().map(|item| item.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: MediaKind) -> MediaItem {
        MediaItem::new(id, id.to_uppercase(), kind)
    }

    #[test]
    fn hero_prefers_continue_watching_then_movies() {
        let empty = HomeSections::default();
        assert_eq!(empty.clone().pick_hero().hero, None);

        let with_movie = HomeSections {
            recent_movies: HomeSection {
                items: vec![item("m1", MediaKind::Movie)],
                error: None,
            },
            ..HomeSections::default()
        };
        assert_eq!(
            with_movie.clone().pick_hero().hero.unwrap().id.as_str(),
            "m1"
        );

        let with_resume = HomeSections {
            continue_watching: HomeSection {
                items: vec![item("r1", MediaKind::Episode)],
                error: None,
            },
            ..with_movie
        };
        assert_eq!(with_resume.pick_hero().hero.unwrap().id.as_str(), "r1");
    }

    #[test]
    fn section_errors_keep_the_screen_renderable() {
        let sections = HomeSections {
            recent_movies: HomeSection::failed(&AppError::NotConnected),
            continue_watching: HomeSection {
                items: vec![item("r1", MediaKind::Movie)],
                error: None,
            },
            recent_episodes: HomeSection::default(),
            ..HomeSections::default()
        };
        assert_eq!(sections.populated(), 1);
        assert!(sections.recent_movies.error.is_some());
        assert!(sections.recent_episodes.is_empty());
        assert_eq!(sections.pick_hero().hero.unwrap().id.as_str(), "r1");
    }

    #[test]
    fn helpers_report_playability_and_ids() {
        let movie = item("m", MediaKind::Movie);
        let series = item("s", MediaKind::Series);
        assert!(is_playable(&movie));
        assert!(!is_playable(&series));
        assert_eq!(resume_fraction(&movie), None);
        let section = HomeSection {
            items: vec![movie, series],
            error: None,
        };
        assert_eq!(section_ids(&section).len(), 2);
    }
}
