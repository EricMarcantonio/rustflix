//! Offline file handling against a real database.
//!
//! The invariant under test: `delete_offline` may only ever remove files the download manager
//! owns, i.e. direct children of the app download directory.

use std::path::PathBuf;

use rustflix_app_core::{AppCore, AppPaths, ConnectRequest};
use rustflix_domain::{ItemId, MediaKind, OfflineMediaItem};
use rustflix_ferrofin_api::testing::{MockResponse, MockServer};
use rustflix_storage::{Database, DownloadRepo};
use serde_json::json;

/// A core with an active session, so offline rows can be keyed to a real server id.
async fn connected_core() -> (AppCore, tempfile::TempDir) {
    let server = MockServer::start().await;
    server
        .route(
            "GET",
            "/System/Info/Public",
            MockResponse::json(
                200,
                json!({ "ServerName": "Ferrofin", "Version": "10.9.0" }),
            ),
        )
        .route("GET", "/System/Ping", MockResponse::text(200, "Pong"))
        .route(
            "POST",
            "/Users/AuthenticateByName",
            MockResponse::json(
                200,
                json!({ "AccessToken": "t", "User": { "Id": "u", "Name": "eric" } }),
            ),
        );
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open(AppPaths::from_root(dir.path().join("app")))
        .await
        .unwrap();
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .unwrap();
    (core, dir)
}

/// Second connection to the same database, used to seed rows the manager would have written.
fn repo(core: &AppCore) -> DownloadRepo {
    DownloadRepo::new(Database::open(core.paths().database_path()).expect("open the same database"))
}

fn offline_row(core: &AppCore, file_path: PathBuf) -> OfflineMediaItem {
    let profile = core.active_profile().expect("connected session");
    OfflineMediaItem {
        item_id: ItemId::new("movie-1"),
        server_id: profile.id,
        name: "Arrival".into(),
        kind: MediaKind::Movie,
        series_name: None,
        season_name: None,
        index_number: None,
        parent_index_number: None,
        production_year: Some(2016),
        run_time_ticks: Some(0),
        file_path,
        size_bytes: 4,
        container: Some("mkv".into()),
        downloaded_at_unix: 0,
        resume_position_ticks: 0,
    }
}

#[tokio::test]
async fn deleting_an_offline_item_removes_the_app_owned_file() {
    let (core, _dir) = connected_core().await;
    let file = core
        .paths()
        .download_dir()
        .join("2f6a0fd7-0000-4000-8000-000000000000-Arrival.mkv");
    std::fs::write(&file, b"data").unwrap();
    repo(&core)
        .upsert_offline(&offline_row(&core, file.clone()))
        .unwrap();

    assert!(core
        .delete_offline(&ItemId::new("movie-1"), true)
        .await
        .unwrap());
    assert!(!file.exists(), "the downloaded file should be gone");
    assert!(core.offline_items().unwrap().is_empty());
}

#[tokio::test]
async fn deleting_an_offline_item_leaves_files_outside_the_download_dir_alone() {
    let (core, dir) = connected_core().await;
    let outside = dir.path().join("outside.mkv");
    std::fs::write(&outside, b"keep").unwrap();
    repo(&core)
        .upsert_offline(&offline_row(&core, outside.clone()))
        .unwrap();

    assert!(core
        .delete_offline(&ItemId::new("movie-1"), true)
        .await
        .unwrap());
    assert!(
        outside.exists(),
        "a file outside the download directory must never be deleted"
    );
    // The row still goes away: refusing to delete the file must not strand the item.
    assert!(core.offline_items().unwrap().is_empty());
}

#[tokio::test]
async fn a_download_path_with_a_parent_reference_is_not_deleted() {
    let (core, dir) = connected_core().await;
    // `app/downloads/../escape.mkv` resolves to `app/escape.mkv`, i.e. outside the download dir
    // while still passing a plain `starts_with(download_dir)` check.
    let escaped = core.paths().download_dir().join("../escape.mkv");
    let resolved = dir.path().join("app/escape.mkv");
    std::fs::write(&resolved, b"keep").unwrap();
    repo(&core)
        .upsert_offline(&offline_row(&core, escaped))
        .unwrap();

    assert!(core
        .delete_offline(&ItemId::new("movie-1"), true)
        .await
        .unwrap());
    assert!(
        resolved.exists(),
        "a path that traverses out of the download directory must not be deleted"
    );
}
