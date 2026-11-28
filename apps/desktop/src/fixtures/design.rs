//! Design fixtures. **Not production data.**
//!
//! Only compiled in debug builds (`#[cfg(debug_assertions)]` in the parent module). Every value
//! here is a hand-written shape for reviewing layout, not a server response.

use rustflix_domain::time::TICKS_PER_SECOND;
use rustflix_domain::{
    DownloadJob, DownloadOptions, DownloadProgress, DownloadState, MediaItem, MediaKind,
    OfflineMediaItem, ServerId,
};

use crate::data::{
    DetailsData, DownloadsData, FilterChip, HomeData, LibraryData, Loadable, OfflineData, RowState,
    SearchData, SeasonGroup,
};
use crate::fixtures::SessionSnapshot;

fn movie(id: &str, name: &str, year: i32, minutes: i64, rating: f32) -> MediaItem {
    let mut item = MediaItem::new(id, name, MediaKind::Movie);
    item.production_year = Some(year);
    item.run_time_ticks = Some(minutes * 60 * TICKS_PER_SECOND);
    item.community_rating = Some(rating);
    item.overview = Some(format!("Design fixture overview for {name}."));
    item
}

fn episode(id: &str, series: &str, season: i32, index: i32, name: &str) -> MediaItem {
    let mut item = MediaItem::new(id, name, MediaKind::Episode);
    item.series_name = Some(series.to_owned());
    item.parent_index_number = Some(season);
    item.index_number = Some(index);
    item.run_time_ticks = Some(47 * 60 * TICKS_PER_SECOND);
    item
}

/// Continue-watching row: three movies with resume positions.
pub fn design_fixture_continue_watching() -> Vec<MediaItem> {
    let mut items = vec![
        movie("fx-cw-1", "Nightfall Divide", 2022, 118, 8.1),
        movie("fx-cw-2", "The Cartographer", 2019, 104, 7.4),
        movie("fx-cw-3", "Signal Drift", 2023, 132, 8.6),
    ];
    for (index, item) in items.iter_mut().enumerate() {
        let runtime = item.run_time_ticks.unwrap_or_default();
        item.user_data.playback_position_ticks = runtime / 3 + index as i64 * TICKS_PER_SECOND;
    }
    items
}

/// Recently added movies row.
pub fn design_fixture_recent_movies() -> Vec<MediaItem> {
    vec![
        movie("fx-m-1", "Harbour Lights", 2021, 96, 7.9),
        movie("fx-m-2", "Cold Orbit", 2024, 121, 8.3),
        movie("fx-m-3", "Paper Empires", 2018, 108, 6.8),
        movie("fx-m-4", "Tidewater", 2020, 99, 7.1),
        movie("fx-m-5", "Second Sun", 2023, 143, 8.8),
        movie("fx-m-6", "Quiet Machines", 2017, 88, 7.6),
        movie("fx-m-7", "Low Country", 2022, 112, 8.0),
    ]
}

/// Recently added episodes row.
pub fn design_fixture_recent_episodes() -> Vec<MediaItem> {
    vec![
        episode("fx-e-1", "Ferrofin", 2, 4, "Cold Start"),
        episode("fx-e-2", "Ferrofin", 2, 5, "Retry Budget"),
        episode("fx-e-3", "Northern Line", 1, 1, "Departures"),
        episode("fx-e-4", "Northern Line", 1, 2, "Interchange"),
        episode("fx-e-5", "Quiet Machines", 3, 8, "Servo"),
    ]
}

/// Series library item used by the details fixture.
pub fn design_fixture_series() -> MediaItem {
    let mut item = MediaItem::new("fx-s-1", "Ferrofin", MediaKind::Series);
    item.production_year = Some(2021);
    item.community_rating = Some(8.4);
    item.overview = Some("Design fixture series overview.".to_owned());
    item
}

/// Library grids: movies and series.
pub fn design_fixture_library(kind: MediaKind) -> LibraryData {
    let items = match kind {
        MediaKind::Series => vec![
            design_fixture_series(),
            {
                let mut item = MediaItem::new("fx-s-2", "Northern Line", MediaKind::Series);
                item.production_year = Some(2020);
                item.community_rating = Some(7.7);
                item
            },
            {
                let mut item = MediaItem::new("fx-s-3", "Quiet Machines", MediaKind::Series);
                item.production_year = Some(2019);
                item.community_rating = Some(8.0);
                item
            },
        ],
        _ => design_fixture_recent_movies(),
    };
    LibraryData {
        chips: vec![
            FilterChip {
                id: "all",
                label: "All",
            },
            FilterChip {
                id: "unplayed",
                label: "Unplayed",
            },
            FilterChip {
                id: "favourites",
                label: "Favourites",
            },
            FilterChip {
                id: "recent",
                label: "Recently added",
            },
            FilterChip {
                id: "hdr",
                label: "HDR",
            },
        ],
        active_chip: "all",
        items: Loadable::Ready(items),
    }
}

/// Download queue rows covering every state the row can render.
pub fn design_fixture_downloads() -> DownloadsData {
    let server = ServerId::new();
    let options = DownloadOptions::default();
    let mut jobs = Vec::new();

    let mut running = DownloadJob::queued(
        server,
        "fx-dl-1".into(),
        "Second Sun",
        MediaKind::Movie,
        options.clone(),
        0,
    );
    running.state = DownloadState::Downloading;
    running.progress = DownloadProgress {
        downloaded_bytes: 1_400_000_000,
        total_bytes: Some(4_800_000_000),
        bytes_per_second: Some(24_000_000),
    };
    jobs.push(running);

    let mut paused = DownloadJob::queued(
        server,
        "fx-dl-2".into(),
        "Ferrofin",
        MediaKind::Episode,
        options.clone(),
        0,
    );
    paused.state = DownloadState::Paused;
    paused.progress = DownloadProgress {
        downloaded_bytes: 320_000_000,
        total_bytes: Some(1_100_000_000),
        bytes_per_second: None,
    };
    jobs.push(paused);

    let mut failed = DownloadJob::queued(
        server,
        "fx-dl-3".into(),
        "Cold Orbit",
        MediaKind::Movie,
        options.clone(),
        0,
    );
    failed.state = DownloadState::Failed;
    failed.last_error = Some("Connection closed before the transfer finished.".to_owned());
    jobs.push(failed);

    let mut completed = DownloadJob::queued(
        server,
        "fx-dl-4".into(),
        "Harbour Lights",
        MediaKind::Movie,
        options,
        0,
    );
    completed.state = DownloadState::Completed;
    completed.progress = DownloadProgress {
        downloaded_bytes: 2_100_000_000,
        total_bytes: Some(2_100_000_000),
        bytes_per_second: None,
    };
    jobs.push(completed);

    DownloadsData {
        jobs: Loadable::Ready(jobs),
        used_bytes: 12_400_000_000,
        total_bytes: 80_000_000_000,
    }
}

/// Offline library.
pub fn design_fixture_offline() -> OfflineData {
    let server = ServerId::new();
    let items = vec![
        OfflineMediaItem {
            item_id: "fx-off-1".into(),
            server_id: server,
            name: "Harbour Lights".into(),
            kind: MediaKind::Movie,
            series_name: None,
            season_name: None,
            index_number: None,
            parent_index_number: None,
            production_year: Some(2021),
            run_time_ticks: Some(96 * 60 * TICKS_PER_SECOND),
            file_path: "/downloads/harbour-lights.mkv".into(),
            size_bytes: 2_100_000_000,
            container: Some("mkv".into()),
            downloaded_at_unix: 0,
            resume_position_ticks: 0,
        },
        OfflineMediaItem {
            item_id: "fx-off-2".into(),
            server_id: server,
            name: "Cold Start".into(),
            kind: MediaKind::Episode,
            series_name: Some("Ferrofin".into()),
            season_name: Some("Season 2".into()),
            index_number: Some(4),
            parent_index_number: Some(2),
            production_year: Some(2021),
            run_time_ticks: Some(47 * 60 * TICKS_PER_SECOND),
            file_path: "/downloads/ferrofin-s02e04.mkv".into(),
            size_bytes: 1_100_000_000,
            container: Some("mkv".into()),
            downloaded_at_unix: 0,
            resume_position_ticks: 12 * 60 * TICKS_PER_SECOND,
        },
    ];
    OfflineData {
        items: Loadable::Ready(items),
        used_bytes: 3_200_000_000,
    }
}

/// Search results for the design fixture query.
pub fn design_fixture_search(query: &str) -> SearchData {
    let mut results = design_fixture_recent_movies();
    results.extend(design_fixture_recent_episodes());
    let lowered = query.trim().to_lowercase();
    if !lowered.is_empty() {
        results.retain(|item| item.name.to_lowercase().contains(&lowered));
    }
    SearchData {
        query: query.to_owned(),
        results: Loadable::Ready(results),
    }
}

/// Details fixture: series items get seasons and episodes, everything else is a movie.
pub fn design_fixture_details(item: MediaItem) -> DetailsData {
    if item.kind == MediaKind::Series {
        let seasons = vec![
            SeasonGroup {
                season: 1,
                name: Some("Season 1".to_owned()),
                episodes: (1..=5)
                    .map(|index| {
                        episode(
                            &format!("fx-s1e{index}"),
                            &item.name,
                            1,
                            index,
                            "Cold Start",
                        )
                    })
                    .collect(),
            },
            SeasonGroup {
                season: 2,
                name: Some("Season 2".to_owned()),
                episodes: (1..=4)
                    .map(|index| {
                        episode(
                            &format!("fx-s2e{index}"),
                            &item.name,
                            2,
                            index,
                            "Retry Budget",
                        )
                    })
                    .collect(),
            },
        ];
        DetailsData {
            item,
            seasons,
            downloaded: false,
            resume_ticks: None,
        }
    } else {
        DetailsData {
            item,
            seasons: Vec::new(),
            downloaded: false,
            resume_ticks: Some(30 * 60 * TICKS_PER_SECOND),
        }
    }
}

/// Full snapshot used by the shell in debug builds.
pub fn design_fixture_session() -> SessionSnapshot {
    SessionSnapshot {
        server_label: "Ferrofin 10.9.0 (fixture)".to_owned(),
        user_label: "Design preview".to_owned(),
        home: HomeData {
            hero: Loadable::Ready(Some(
                design_fixture_recent_movies()
                    .into_iter()
                    .find(|item| item.name == "Second Sun")
                    .unwrap_or_else(|| movie("fx-hero", "Second Sun", 2023, 143, 8.8)),
            )),
            rows: vec![
                RowState {
                    id: "continue",
                    title: "Continue Watching",
                    state: Loadable::Ready(design_fixture_continue_watching()),
                },
                RowState {
                    id: "movies",
                    title: "Recently Added Movies",
                    state: Loadable::Ready(design_fixture_recent_movies()),
                },
                RowState {
                    id: "episodes",
                    title: "Recently Added Episodes",
                    state: Loadable::Ready(design_fixture_recent_episodes()),
                },
            ],
        },
        movies: design_fixture_library(MediaKind::Movie),
        series: design_fixture_library(MediaKind::Series),
        search: SearchData {
            query: String::new(),
            results: Loadable::Ready(Vec::new()),
        },
        downloads: design_fixture_downloads(),
        offline: design_fixture_offline(),
    }
}
