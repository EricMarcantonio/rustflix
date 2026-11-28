//! End-to-end service tests against a loopback mock server.
//!
//! These exercise the real `AppCore` stack: URL validation → health → login → SQLite profile and
//! cache → browsing → playback preparation. No live server is required.

use rustflix_app_core::{AppCore, AppPaths, ConnectRequest};
use rustflix_domain::{EngineCapabilities, MediaKind, PlaybackMode};
use rustflix_ferrofin_api::testing::{MockResponse, MockServer};
use serde_json::json;

fn item(id: &str, name: &str, kind: &str) -> serde_json::Value {
    json!({
        "Id": id,
        "Name": name,
        "Type": kind,
        "IsFolder": kind == "Series",
        "RunTimeTicks": 6_000_000_000_i64,
        "ProductionYear": 2021,
        "UserData": { "PlaybackPositionTicks": 1_000_000_000_i64, "Played": false },
        "ImageTags": { "Primary": "tag-1" }
    })
}

async fn server() -> MockServer {
    let server = MockServer::start().await;
    server
        .route(
            "GET",
            "/System/Info/Public",
            MockResponse::json(
                200,
                json!({
                    "ServerName": "Ferrofin",
                    "Version": "10.9.0",
                    "Id": "srv-1",
                    "OperatingSystem": "linux"
                }),
            ),
        )
        .route("GET", "/System/Ping", MockResponse::text(200, "Pong"))
        .route(
            "POST",
            "/Users/AuthenticateByName",
            MockResponse::json(
                200,
                json!({
                    "AccessToken": "token-abc",
                    "ServerId": "srv-1",
                    "User": { "Id": "user-1", "Name": "eric" }
                }),
            ),
        )
        .route(
            "GET",
            "/UserViews",
            MockResponse::json(
                200,
                json!({
                    "Items": [{
                        "Id": "lib-1",
                        "Name": "Movies",
                        "Type": "UserView",
                        "CollectionType": "movies",
                        "ImageTags": { "Primary": "lib-tag" }
                    }],
                    "TotalRecordCount": 1
                }),
            ),
        )
        .route(
            "GET",
            "/UserItems/Resume",
            MockResponse::json(
                200,
                json!({
                    "Items": [item("ep-1", "Pilot", "Episode")],
                    "TotalRecordCount": 1
                }),
            ),
        )
        .route(
            "GET",
            "/Items/Latest",
            MockResponse::json(
                200,
                json!([item("movie-1", "Arrival", "Movie"), item("ep-2", "Second", "Episode")]),
            ),
        )
        .route(
            "GET",
            "/Items/movie-1",
            MockResponse::json(200, item("movie-1", "Arrival", "Movie")),
        )
        .route(
            "POST",
            "/Items/movie-1/PlaybackInfo",
            MockResponse::json(
                200,
                json!({
                    "PlaySessionId": "session-1",
                    "MediaSources": [{
                        "Id": "src-1",
                        "Container": "mkv",
                        "SupportsDirectPlay": true,
                        "SupportsDirectStream": true,
                        "SupportsTranscoding": true,
                        "MediaStreams": [
                            { "Index": 0, "Type": "Video", "Codec": "h264" },
                            { "Index": 1, "Type": "Audio", "Codec": "aac", "IsDefault": true, "Channels": 2 }
                        ]
                    }]
                }),
            ),
        )
        .route("POST", "/Sessions/Playing", MockResponse::text(204, ""))
    ;
    server
}

fn caps() -> EngineCapabilities {
    EngineCapabilities {
        containers: vec!["mkv".into()],
        video_codecs: vec!["h264".into()],
        audio_codecs: vec!["aac".into()],
        seek: true,
        ..EngineCapabilities::default()
    }
}

async fn core_with_tempdir() -> (AppCore, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open(AppPaths::from_root(dir.path().join("app")))
        .await
        .unwrap();
    (core, dir)
}

#[tokio::test]
async fn connect_persists_profile_and_token_but_not_password() {
    let server = server().await;
    let (core, dir) = core_with_tempdir().await;

    let request = ConnectRequest::new(server.base_url(), "eric", "super-secret")
        .with_display_name("Home")
        .allow_insecure_http(true);
    assert!(!format!("{request:?}").contains("super-secret"));

    let connected = core.connect(request).await.unwrap();
    assert_eq!(connected.info.name, "Ferrofin");
    assert_eq!(connected.user_name, "eric");
    assert_eq!(core.active_profile().unwrap().name, "Home");
    assert_eq!(
        core.active_profile().unwrap().user_name.as_deref(),
        Some("eric")
    );

    // Profile survives in SQLite; the token lives only in the credential file.
    let profiles = core.list_profiles().unwrap();
    assert_eq!(profiles.len(), 1);
    let credential_dir = dir.path().join("app/credentials");
    let entries: Vec<_> = std::fs::read_dir(&credential_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries.len(), 1);
    let stored = std::fs::read_to_string(&entries[0]).unwrap();
    assert!(stored.contains("token-abc"));
    assert!(!stored.contains("super-secret"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&entries[0]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "credential file must be owner-only");
    }
}

#[tokio::test]
async fn browsing_search_and_caching_use_the_real_client() {
    let server = server().await;
    let (core, _dir) = core_with_tempdir().await;
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .unwrap();

    let libraries = core.libraries().await.unwrap();
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0].name, "Movies");
    assert_eq!(libraries[0].collection_type.as_deref(), Some("movies"));

    let home = core.home().await.unwrap();
    assert!(home.continue_watching.error.is_none());
    assert_eq!(home.continue_watching.items.len(), 1);
    assert_eq!(home.hero.as_ref().unwrap().id.as_str(), "ep-1");
    assert_eq!(home.recent_movies.items[0].kind, MediaKind::Movie);
    assert_eq!(home.recent_episodes.items[0].id.as_str(), "ep-2");
    assert_eq!(home.libraries.len(), 1);

    let item = core
        .item(&rustflix_domain::ItemId::new("movie-1"))
        .await
        .unwrap();
    assert_eq!(item.name, "Arrival");
    let cached = core
        .cached_item(&rustflix_domain::ItemId::new("movie-1"))
        .unwrap();
    assert_eq!(cached.unwrap().name, "Arrival");

    let url = core
        .image_url(
            &rustflix_domain::ItemId::new("movie-1"),
            rustflix_domain::ImageKind::Primary,
            Some("tag-1"),
            Some(400),
        )
        .unwrap()
        .unwrap();
    assert!(url.as_str().contains("/Items/movie-1/Images/Primary"));
}

#[tokio::test]
async fn home_sections_fail_independently() {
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
        )
        .route(
            "GET",
            "/UserViews",
            MockResponse::json(500, json!({ "error": "boom" })),
        )
        .route("GET", "/UserItems/Resume", MockResponse::text(500, "nope"))
        .route(
            "GET",
            "/Items/Latest",
            MockResponse::json(200, json!([item("movie-9", "Solaris", "Movie")])),
        );

    let (core, _dir) = core_with_tempdir().await;
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .unwrap();

    let home = core.home().await.unwrap();
    assert!(home.continue_watching.error.is_some());
    assert!(home.libraries_error.is_some());
    assert_eq!(home.recent_movies.items.len(), 1);
    assert_eq!(home.recent_episodes.items.len(), 0);
    assert_eq!(home.populated(), 1);
}

#[tokio::test]
async fn playback_preparation_chooses_direct_play_and_keeps_the_resume_point() {
    let server = server().await;
    let (core, _dir) = core_with_tempdir().await;
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .unwrap();

    let prepared = core
        .prepare_playback(&rustflix_domain::ItemId::new("movie-1"), &caps())
        .await
        .unwrap();
    assert_eq!(prepared.mode, PlaybackMode::DirectPlay);
    assert_eq!(prepared.media_source_id, "src-1");
    assert_eq!(prepared.play_session_id.as_deref(), Some("session-1"));
    assert_eq!(prepared.resume_position_ticks, 1_000_000_000);
    assert_eq!(prepared.request.tracks.audio_index, Some(1));
    match &prepared.request.source {
        rustflix_domain::PlaybackSource::Remote { headers, url, .. } => {
            assert!(url.as_str().contains("/Videos/movie-1/stream"));
            assert!(headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("authorization")));
            assert!(!url.as_str().contains("token-abc"));
        }
        other => panic!("expected a remote source, got {other:?}"),
    }

    // No compatible engine -> explicit failure, never a silent fallback.
    let err = core
        .prepare_playback(
            &rustflix_domain::ItemId::new("movie-1"),
            &EngineCapabilities::default(),
        )
        .await
        .unwrap_err();
    assert!(err.user_message().to_lowercase().contains("stream"));
}

#[tokio::test]
async fn unauthenticated_operations_report_not_connected() {
    let (core, _dir) = core_with_tempdir().await;
    assert!(matches!(
        core.libraries().await,
        Err(rustflix_app_core::AppError::NotConnected)
    ));
    assert!(core.home().await.is_err());
    assert!(core.active_profile().is_none());
    assert!(core.restore().await.unwrap().is_none());
}

#[tokio::test]
async fn sign_out_can_forget_the_stored_credential() {
    let server = server().await;
    let (core, _dir) = core_with_tempdir().await;
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .unwrap();
    assert!(core.sign_out(true).await.unwrap());
    assert!(core.active_profile().is_none());
    assert!(core.restore().await.unwrap().is_none());
}

#[tokio::test]
async fn plain_http_requires_explicit_acknowledgement() {
    let server = server().await;
    let (core, _dir) = core_with_tempdir().await;
    let request = ConnectRequest::new(server.base_url(), "eric", "pw");
    let err = core.connect(request).await.unwrap_err();
    assert!(
        err.user_message().contains("unencrypted")
            || err.user_message().contains("trust")
            || err.user_message().contains("http")
    );
}

#[tokio::test]
async fn download_round_trip_persists_a_job_and_an_offline_entry() {
    let server = MockServer::start().await;
    let media: &str = "fake-mkv-bytes-for-the-download-test";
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
        )
        .route(
            "GET",
            "/Items/movie-1",
            MockResponse::json(
                200,
                json!({
                    "Id": "movie-1",
                    "Name": "Arrival",
                    "Type": "Movie",
                    "RunTimeTicks": 6_000_000_000_i64,
                    "MediaSources": [{
                        "Id": "src-1",
                        "Container": "mkv",
                        "Size": media.len(),
                        "SupportsDirectPlay": true,
                        "MediaStreams": [{ "Index": 0, "Type": "Video", "Codec": "h264" }]
                    }]
                }),
            ),
        )
        .route(
            "GET",
            "/Items/movie-1/Download",
            MockResponse::new(200, "application/octet-stream", media),
        );

    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open(AppPaths::from_root(dir.path().join("app")))
        .await
        .unwrap();
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .unwrap();

    let job_id = core
        .enqueue_download(&rustflix_domain::ItemId::new("movie-1"))
        .await
        .expect("queue a download");

    // Wait for the worker to finish; the manager runs its own task.
    let mut completed = false;
    for _ in 0..100 {
        let jobs = core.download_jobs();
        if jobs
            .iter()
            .any(|job| job.id == job_id && job.state == rustflix_domain::DownloadState::Completed)
        {
            completed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        completed,
        "download did not complete: {:?}",
        core.download_jobs()
    );

    let offline = core.offline_items().unwrap();
    assert_eq!(offline.len(), 1);
    assert_eq!(offline[0].size_bytes as usize, media.len());
    let contents = std::fs::read_to_string(&offline[0].file_path).unwrap();
    assert_eq!(contents, media);
    assert!(offline[0]
        .file_path
        .starts_with(core.paths().download_dir()));

    // Duplicate enqueue returns the existing job instead of downloading twice.
    let again = core
        .enqueue_download(&rustflix_domain::ItemId::new("movie-1"))
        .await
        .unwrap();
    assert_eq!(again, job_id);

    // Offline playback resolves a local source; without an engine it fails explicitly.
    let err = core
        .play_offline(&rustflix_domain::ItemId::new("movie-1"))
        .await
        .unwrap_err();
    assert!(matches!(err, rustflix_app_core::AppError::NoPlaybackEngine));

    // Removing with `delete_file` deletes only the app-owned file.
    assert!(core
        .delete_offline(&rustflix_domain::ItemId::new("movie-1"), true)
        .await
        .unwrap());
    assert!(!offline[0].file_path.exists());
    assert!(core.offline_items().unwrap().is_empty());
}
