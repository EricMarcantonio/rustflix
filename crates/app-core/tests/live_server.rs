//! Live-server compatibility tests.
//!
//! These are **not** part of the default suite: they need a running Jellyfin-compatible server
//! (primary target: the Ferrofin release pinned by `scripts/lab/`, v1.5.3) and credentials for it.
//!
//! The lab generates both:
//!
//! ```bash
//! scripts/lab/start.sh && scripts/lab/seed.sh
//! set -a; . .lab/credentials.env; . .lab/seed.env; set +a
//! export CARGO_TARGET_DIR=/Users/eric/Developer/RustFlix/target CARGO_BUILD_JOBS=2
//! cargo test -p rustflix-app-core --test live_server -- --ignored --nocapture
//! ```
//!
//! Optional environment (written by `scripts/lab/seed.sh`):
//! `RUSTFLIX_LIVE_MOVIES` — movie count the seeded library must report;
//! `LAB_ALPHA_MOVIE_ID` — id of the fixture known as `Alpha Lab Movie (2021)`.
//!
//! What is asserted here is only what the seed can create deterministically. Results that depend
//! on watch state (resume) are recorded, not asserted: see `docs/production/PLATFORM_SUPPORT.md`
//! for the measured behaviour and the difference from the contract.

use std::collections::HashSet;
use std::env;

use rustflix_app_core::{AppCore, AppPaths, ConnectRequest, PAGE_SIZE};
use rustflix_domain::{EngineCapabilities, ImageKind, ItemId, LibraryId, MediaKind, PlaybackMode};
use rustflix_ferrofin_api::{
    DeviceInfo, FerrofinClient, ImageRequest, ItemsQuery, Password, PlaybackInfoQuery, RouteStyle,
    SortOrder,
};

/// Fixture name prefix of the primary movie (`Alpha Lab Movie (2021).mp4`).
const ALPHA_NAME: &str = "Alpha Lab Movie";
/// Duration of the generated fixtures, in 100 ns ticks (60 s, produced by ffmpeg).
const ALPHA_RUNTIME_TICKS: i64 = 600_000_000;
/// The lab user the tests log in as; `RUSTFLIX_LIVE_USER` overrides.
const DEFAULT_CLIENT_NAME: &str = "RustFlixLab";

struct LiveTarget {
    server: String,
    user: String,
    password: String,
}

fn live_target() -> Option<LiveTarget> {
    let server = env::var("RUSTFLIX_LIVE_SERVER").ok()?;
    let user = env::var("RUSTFLIX_LIVE_USER").ok()?;
    let password = env::var("RUSTFLIX_LIVE_PASSWORD").ok()?;
    Some(LiveTarget {
        server,
        user,
        password,
    })
}

fn seeded_movie_count() -> Option<u32> {
    env::var("RUSTFLIX_LIVE_MOVIES")
        .ok()
        .and_then(|value| value.parse().ok())
}

/// Capabilities the fixture files actually need: MP4/H.264/AAC and MKV/HEVC/AAC.
fn engine_capabilities() -> EngineCapabilities {
    EngineCapabilities {
        containers: vec!["mp4".to_owned(), "mkv".to_owned()],
        video_codecs: vec!["h264".to_owned(), "hevc".to_owned()],
        audio_codecs: vec!["aac".to_owned()],
        subtitle_codecs: vec!["subrip".to_owned()],
        seek: true,
        ..EngineCapabilities::default()
    }
}

fn find_alpha(items: &[rustflix_domain::MediaItem]) -> Option<ItemId> {
    items
        .iter()
        .find(|item| item.name.starts_with(ALPHA_NAME))
        .map(|item| item.id.clone())
}

/// End-to-end app-core flow: connect, library views, paging, home, search, details, artwork,
/// playback preparation.
#[tokio::test]
#[ignore = "requires RUSTFLIX_LIVE_SERVER, RUSTFLIX_LIVE_USER and RUSTFLIX_LIVE_PASSWORD (see scripts/lab/)"]
async fn connect_browse_paginate_and_search_against_a_live_server() {
    let Some(target) = live_target() else {
        eprintln!("live server environment is not set; nothing verified");
        return;
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let core = AppCore::open(AppPaths::from_root(dir.path().join("app")))
        .await
        .expect("open app data");

    // --- login + public system info -----------------------------------------------------------
    let connected = core
        .connect(
            ConnectRequest::new(
                target.server.clone(),
                target.user.clone(),
                target.password.clone(),
            )
            .allow_insecure_http(true),
        )
        .await
        .expect("connect to the live server");
    eprintln!(
        "connected to {} (reported version {}) as {}",
        connected.info.name, connected.info.version, connected.user_name
    );
    assert!(
        !connected.info.version.is_empty(),
        "the server must report a version; the compatibility matrix is recorded against it"
    );

    // --- user views ---------------------------------------------------------------------------
    let libraries = core.libraries().await.expect("list libraries");
    eprintln!(
        "{} libraries: {:?}",
        libraries.len(),
        libraries
            .iter()
            .map(|library| (library.name.as_str(), library.collection_type.as_deref()))
            .collect::<Vec<_>>()
    );
    assert!(!libraries.is_empty(), "the seeded lab exposes a library");
    let movies_library = libraries
        .iter()
        .find(|library| library.collection_type.as_deref() == Some("movies"))
        .expect("the seeded lab exposes a 'movies' library");
    let library_id = LibraryId::new(movies_library.id.as_str());

    // --- items, with paging -------------------------------------------------------------------
    let first_page = core
        .library_items(&library_id, Some(MediaKind::Movie), None, 0)
        .await
        .expect("first page of movies");
    let total = first_page
        .total_record_count
        .expect("the server reports TotalRecordCount");
    assert_eq!(first_page.start_index, 0, "the first page starts at 0");
    assert_eq!(
        first_page.items.len() as u32,
        PAGE_SIZE.min(total),
        "a page is PAGE_SIZE items, or everything when the library is smaller"
    );
    eprintln!(
        "page 0: {} of {} movies (requested limit {PAGE_SIZE})",
        first_page.items.len(),
        total
    );
    if let Some(expected) = seeded_movie_count() {
        assert_eq!(
            total, expected,
            "RUSTFLIX_LIVE_MOVIES disagrees with the server; re-run scripts/lab/seed.sh"
        );
    }

    if total > PAGE_SIZE {
        let second_page = core
            .library_items(&library_id, Some(MediaKind::Movie), None, PAGE_SIZE)
            .await
            .expect("second page of movies");
        assert_eq!(
            second_page.start_index, PAGE_SIZE,
            "the server echoes the startIndex it was asked for"
        );
        assert_eq!(
            second_page.items.len() as u32,
            total - PAGE_SIZE,
            "the second page holds the remainder"
        );
        let first_ids: HashSet<&str> = first_page
            .items
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        assert!(
            second_page
                .items
                .iter()
                .all(|item| !first_ids.contains(item.id.as_str())),
            "pages must not overlap"
        );
        eprintln!(
            "page {PAGE_SIZE}: {} movies, no overlap with page 0",
            second_page.items.len()
        );
    } else {
        eprintln!(
            "only {total} movies seeded; a second page cannot be requested (LAB_FILLER_MOVIES)"
        );
    }

    // --- item details, artwork, cached write-through ------------------------------------------
    let alpha_id = find_alpha(&first_page.items)
        .or_else(|| env::var("LAB_ALPHA_MOVIE_ID").ok().map(ItemId::new))
        .unwrap_or_else(|| {
            panic!("'{ALPHA_NAME}' not found in the library; run scripts/lab/seed.sh")
        });
    let alpha = core.item(&alpha_id).await.expect("item details");
    assert_eq!(alpha.kind, MediaKind::Movie);
    assert_eq!(
        alpha.run_time_ticks,
        Some(ALPHA_RUNTIME_TICKS),
        "RunTimeTicks comes back in 100 ns ticks, not seconds"
    );
    assert!(
        alpha.primary_image_tag.is_some(),
        "the seeded poster.jpg is exposed as ImageTags.Primary"
    );
    assert!(
        core.cached_item(&alpha_id)
            .expect("read the metadata cache")
            .is_some(),
        "item details are written through to the cache"
    );
    eprintln!(
        "details: {:?} {:?} ticks, primary tag {:?}, {} media sources, streams {:?}",
        alpha.name,
        alpha.run_time_ticks,
        alpha.primary_image_tag,
        alpha.media_sources.len(),
        alpha.media_sources.first().map(|source| source
            .streams
            .iter()
            .map(|stream| (stream.kind, stream.codec.clone()))
            .collect::<Vec<_>>())
    );

    // --- artwork is fetchable ---------------------------------------------------------------
    let image_url = core
        .image_url(
            &alpha_id,
            ImageKind::Primary,
            alpha.primary_image_tag.as_deref(),
            Some(280),
        )
        .expect("build the image URL")
        .expect("the seeded item has artwork");
    let response = reqwest::get(image_url.clone())
        .await
        .expect("fetch the artwork");
    assert_eq!(
        response.status(),
        200,
        "GET {image_url} (artwork needs no token)"
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        content_type.starts_with("image/"),
        "artwork content type was {content_type:?}"
    );
    let bytes = response.bytes().await.expect("artwork body");
    assert!(!bytes.is_empty(), "artwork body is not empty");
    eprintln!(
        "artwork: {content_type}, {} bytes from {image_url}",
        bytes.len()
    );

    // --- search ------------------------------------------------------------------------------
    let hits = core
        .search(ALPHA_NAME, Some(MediaKind::Movie))
        .await
        .expect("search");
    eprintln!(
        "search '{ALPHA_NAME}': {:?}",
        hits.iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        hits.iter().any(|item| item.id == alpha_id),
        "searchTerm= must find the seeded movie by name"
    );

    // --- home: resume, latest, libraries ------------------------------------------------------
    let home = core.home().await.expect("home sections");
    eprintln!(
        "home: {} populated sections; continue watching {}, recent movies {}, recent episodes {}",
        home.populated(),
        home.continue_watching.items.len(),
        home.recent_movies.items.len(),
        home.recent_episodes.items.len()
    );
    assert!(
        home.libraries_error.is_none(),
        "the libraries rail answered: {:?}",
        home.libraries_error
    );
    assert!(
        home.continue_watching.error.is_none(),
        "GET /UserItems/Resume answered: {:?}",
        home.continue_watching.error
    );
    assert!(
        !home.recent_movies.items.is_empty(),
        "GET /Items/Latest carries the seeded movies"
    );
    // Not asserted: a populated resume row. v1.5.3 marks an item played as soon as reported
    // progress passes 5% of its runtime and discards the position, so the seed cannot create
    // resumable state. Recorded in docs/production/PLATFORM_SUPPORT.md.

    // --- playback preparation ----------------------------------------------------------------
    // The fixture is MP4/H.264/AAC, which the capabilities below claim, so the plan must be
    // DirectPlay. This is the end-to-end answer to "can RustFlix prepare playback against a real
    // server": yes, when the engine's capabilities cover the file.
    let prepared = core
        .prepare_playback(&alpha_id, &engine_capabilities())
        .await
        .expect("prepare playback for the seeded MP4");
    eprintln!(
        "playback plan for {:?}: {:?} (source {})",
        alpha.name, prepared.mode, prepared.media_source_id
    );
    assert_eq!(prepared.mode, PlaybackMode::DirectPlay);
    assert!(
        prepared.play_session_id.is_some(),
        "the plan carries the PlaySessionId the session reports must echo"
    );
    assert_eq!(prepared.duration_ticks, Some(ALPHA_RUNTIME_TICKS));
}

/// Wire-level expectations, checked against the raw API surface the app-core tests only cover
/// indirectly: routes, query parameters, media flags, artwork anonymity and byte transfers.
#[tokio::test]
#[ignore = "requires RUSTFLIX_LIVE_SERVER, RUSTFLIX_LIVE_USER and RUSTFLIX_LIVE_PASSWORD (see scripts/lab/)"]
async fn wire_contract_against_a_live_server() {
    let Some(target) = live_target() else {
        eprintln!("live server environment is not set; nothing verified");
        return;
    };

    // --- public system info ------------------------------------------------------------------
    let device = DeviceInfo::new(
        DEFAULT_CLIENT_NAME,
        "rustflix-lab",
        "rustflix-live-wire-contract",
        "0.0.0-lab",
    );
    let anon = FerrofinClient::builder(target.server.clone())
        .device(device.clone())
        .build()
        .expect("build client");
    let info = anon.server_info().await.expect("public system info");
    eprintln!(
        "public system info: name {:?}, version {:?}",
        info.name, info.version
    );
    assert!(
        !info.version.is_empty(),
        "GET /System/Info/Public reports a version"
    );

    // --- login, then everything authenticated ------------------------------------------------
    let session = anon
        .authenticate(&target.user, &Password::new(target.password.clone()))
        .await
        .expect("authenticate");
    let user_id = session.user_id.clone();
    let authed = anon.with_token(session.token.clone());

    // user views: the modern route is the only one Ferrofin implements.
    let views = authed.user_views(&user_id).await.expect("user views");
    let movies = views
        .iter()
        .find(|view| view.collection_type.as_deref() == Some("movies"))
        .expect("a 'movies' library in the seeded lab");
    let library_id = ItemId::new(movies.id.as_str());

    // Route style: v1.5.3 serves *both* families, so `RouteStyle::Legacy` is usable. The client's
    // module docs claim Ferrofin answers 404 for the 10.8 aliases; that is wrong for v1.5.3 (see
    // PLATFORM_SUPPORT.md), so this asserts the observed behaviour instead of the documented one.
    let legacy = FerrofinClient::builder(target.server.clone())
        .device(device.clone())
        .route_style(RouteStyle::Legacy)
        .build()
        .expect("build legacy client")
        .with_token(session.token.clone());
    let legacy_views = legacy
        .user_views(&user_id)
        .await
        .expect("the 10.8-era /Users/{userId}/Views alias answers on v1.5.3");
    let mut modern_ids: Vec<&str> = views.iter().map(|view| view.id.as_str()).collect();
    let mut legacy_ids: Vec<&str> = legacy_views.iter().map(|view| view.id.as_str()).collect();
    modern_ids.sort_unstable();
    legacy_ids.sort_unstable();
    assert_eq!(
        modern_ids, legacy_ids,
        "GET /UserViews?userId=… and GET /Users/{{userId}}/Views must name the same libraries"
    );
    eprintln!("legacy route style: both families answer and agree on the library set");

    // --- items with paging and a type filter --------------------------------------------------
    let first_page = authed
        .items(
            &user_id,
            &ItemsQuery::in_parent(library_id.clone())
                .of_types(["Movie"])
                .with_sort("SortName", SortOrder::Ascending)
                .page(0, PAGE_SIZE),
        )
        .await
        .expect("items page 0");
    let total = first_page.total_record_count.expect("TotalRecordCount");
    assert_eq!(first_page.start_index, 0);
    assert_eq!(first_page.items.len() as u32, PAGE_SIZE.min(total));

    if total > PAGE_SIZE {
        let second_page = authed
            .items(
                &user_id,
                &ItemsQuery::in_parent(library_id.clone())
                    .of_types(["Movie"])
                    .with_sort("SortName", SortOrder::Ascending)
                    .page(PAGE_SIZE, PAGE_SIZE),
            )
            .await
            .expect("items page 1");
        assert_eq!(
            second_page.start_index, PAGE_SIZE,
            "startIndex is echoed, so paging is server-side, not client-side slicing"
        );
        assert_eq!(second_page.items.len() as u32, total - PAGE_SIZE);
    } else {
        eprintln!("only {total} movies seeded; paging past the first page was not exercised");
    }

    // --- latest ------------------------------------------------------------------------------
    let latest = authed
        .latest_items(&user_id, Some(&library_id), Some(10))
        .await
        .expect("latest items");
    assert!(
        !latest.is_empty(),
        "GET /Items/Latest returns the seeded movies"
    );
    assert!(
        latest.iter().all(|item| item.kind == MediaKind::Movie),
        "latest items from a movies library are movies"
    );
    eprintln!(
        "latest: {} items, newest {:?}",
        latest.len(),
        latest.first().map(|item| item.name.as_str())
    );

    // --- resume ------------------------------------------------------------------------------
    let resume = authed
        .resume_items(&user_id, Some(0), Some(12))
        .await
        .expect("resume items");
    assert!(
        resume.total_record_count.is_some(),
        "GET /UserItems/Resume answers with the query-result envelope"
    );
    eprintln!(
        "resume: {} items (0 expected on v1.5.3: reported progress past 5% is treated as finished)",
        resume.items.len()
    );

    // --- search -----------------------------------------------------------------------------
    let hits = authed
        .items(
            &user_id,
            &ItemsQuery::new()
                .search(ALPHA_NAME)
                .of_types(["Movie", "Series"])
                .with_sort("SortName", SortOrder::Ascending)
                .page(0, 50),
        )
        .await
        .expect("search");
    let alpha = find_alpha(&hits.items)
        .or_else(|| env::var("LAB_ALPHA_MOVIE_ID").ok().map(ItemId::new))
        .unwrap_or_else(|| panic!("'{ALPHA_NAME}' not found; run scripts/lab/seed.sh"));
    eprintln!(
        "search: {:?}",
        hits.items
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
    );

    // --- item details and its media streams -------------------------------------------------
    let detail = authed.item(&user_id, &alpha).await.expect("item details");
    assert_eq!(detail.run_time_ticks, Some(ALPHA_RUNTIME_TICKS));
    let source = detail
        .media_sources
        .first()
        .expect("GET /Items/{id} carries MediaSources");
    let codecs: Vec<(String, Option<String>)> = source
        .streams
        .iter()
        .map(|stream| (format!("{:?}", stream.kind), stream.codec.clone()))
        .collect();
    eprintln!("detail streams: {codecs:?}");
    assert!(
        source
            .streams
            .iter()
            .any(|stream| { stream.codec.as_deref() == Some("subrip") }),
        "the external .srt fixture is exposed as a subtitle stream"
    );

    // --- playback info ----------------------------------------------------------------------
    let playback = authed
        .playback_info(
            &alpha,
            &PlaybackInfoQuery::new(user_id.clone()).with_direct_play(true, true, true),
        )
        .await
        .expect("playback info");
    assert_eq!(
        playback.media_sources.len(),
        1,
        "one media source for a single-file movie"
    );
    let playback_source = playback.primary_source().expect("a primary source");
    assert_eq!(playback_source.container.as_deref(), Some("mp4"));
    assert!(
        playback.play_session_id.is_some(),
        "PlaySessionId must be echoed in the /Sessions/Playing* reports"
    );
    eprintln!(
        "playback info: container {:?}, size {:?} bytes, play session {:?}, \
         direct play {}, direct stream {}, transcode {}",
        playback_source.container,
        playback_source.size_bytes,
        playback.play_session_id,
        playback_source.supports_direct_play,
        playback_source.supports_direct_stream,
        playback_source.supports_transcoding
    );
    // v1.5.3 answers permissively when the request carries no DeviceProfile: every delivery
    // mode is reported as available, so `prepare_playback` can reach a DirectPlay plan. A server
    // that instead derived the flags from the (absent) profile would report all three as false.
    assert!(
        playback_source.supports_direct_play,
        "v1.5.3 reports direct play for a request without a DeviceProfile"
    );

    // --- artwork, with and without a token ---------------------------------------------------
    let image_url = authed
        .image_url(
            &ImageRequest::primary(alpha.clone())
                .with_tag(detail.primary_image_tag.clone().unwrap_or_default())
                .max_width(280),
        )
        .expect("build the image URL");
    let with_token = reqwest::Client::new()
        .get(image_url.clone())
        .send()
        .await
        .expect("fetch artwork with a token");
    assert_eq!(with_token.status(), 200);
    let anonymous = reqwest::Client::new()
        .get(image_url.clone())
        .send()
        .await
        .expect("fetch artwork without a token");
    assert_eq!(
        anonymous.status(),
        200,
        "artwork is anonymous on v1.5.3; the client must not have to attach a token"
    );
    let bytes = anonymous.bytes().await.expect("artwork body");
    assert!(
        bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(b"\x89PNG"),
        "artwork decodes as JPEG or PNG"
    );
    eprintln!("artwork: {} bytes from {image_url}", bytes.len());

    // --- download target --------------------------------------------------------------------
    let download = authed.download_target(&alpha).expect("download target");
    assert!(
        download
            .url
            .path()
            .ends_with(&format!("/Items/{alpha}/Download")),
        "download URL shape was {}",
        download.url
    );
    let expected_bytes = playback_source.size_bytes.expect("the source reports Size");
    let response = send_with(&download).await;
    assert_eq!(response.status(), 200);
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        content_type.starts_with("video/"),
        "download content type was {content_type:?}"
    );
    let body = response.bytes().await.expect("download body");
    assert_eq!(
        body.len() as u64,
        expected_bytes,
        "the download is the whole file, byte for byte"
    );
    eprintln!("download: {content_type}, {} bytes", body.len());

    // --- resume-capable transfer: a Range request must answer 206 (the queue depends on it) ---
    let mut request = reqwest::Client::new()
        .get(download.url.clone())
        .header(reqwest::header::RANGE, "bytes=0-99");
    for (name, value) in &download.headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let ranged = request.send().await.expect("ranged download");
    assert_eq!(
        ranged.status(),
        206,
        "GET with Range must answer 206 Partial Content"
    );
    assert!(
        ranged
            .headers()
            .contains_key(reqwest::header::CONTENT_RANGE),
        "a 206 carries Content-Range"
    );
    assert_eq!(ranged.bytes().await.expect("range body").len(), 100);
    eprintln!("ranged download: 206 with Content-Range");

    // --- direct-play stream target ----------------------------------------------------------
    let stream = authed
        .stream_target(
            &alpha,
            playback_source,
            PlaybackMode::DirectPlay,
            playback.play_session_id.as_deref(),
        )
        .expect("direct-play stream target");
    let query = stream.url.query().unwrap_or_default().to_owned();
    assert!(
        stream.url.path().contains("/Videos/") && query.contains("static=true"),
        "direct play uses /Videos/{{id}}/stream?static=true, got {}",
        stream.url
    );
    let response = send_with(&stream).await;
    assert_eq!(response.status(), 200, "GET {}", stream.url);
    let streamed = response.bytes().await.expect("stream body");
    assert_eq!(
        streamed.len() as u64,
        expected_bytes,
        "static streaming returns the file unchanged"
    );
    eprintln!("direct-play stream: {} bytes, no transcode", streamed.len());

    // --- direct-stream (remux) target -------------------------------------------------------
    // Reached whenever the container is unknown to the engine but the codecs are not: the client
    // asks for /Videos/{id}/stream.{container} with static=false.
    let remux = authed
        .stream_target(
            &alpha,
            playback_source,
            PlaybackMode::DirectStream,
            playback.play_session_id.as_deref(),
        )
        .expect("direct-stream target");
    assert!(
        remux.url.path().contains("/Videos/") && !remux.url.path().contains("/stream/"),
        "direct stream uses /Videos/{{id}}/stream.{{container}}, got {}",
        remux.url
    );
    let response = send_with(&remux).await;
    let status = response.status();
    let remuxed = response.bytes().await.unwrap_or_default();
    eprintln!(
        "direct-stream target {} -> {status}, {} bytes",
        remux.url,
        remuxed.len()
    );
    assert_eq!(status, 200, "GET {}", remux.url);
    assert!(!remuxed.is_empty(), "the remuxed body is not empty");

    // --- a server-supplied transcode URL carries the access token ---------------------------
    // The client never asks for a transcode profile today (PlaybackInfoQuery has no DeviceProfile
    // field), so this documents the server's own behaviour for the record: when a transcode
    // profile *is* requested, v1.5.3 answers with an HLS playlist URL under /videos/ that carries
    // `ApiKey=<token>`. Anything that logs or persists that URL leaks the token.
    let transcode_body = format!(
        r#"{{"UserId":"{user_id}","EnableDirectPlay":false,"EnableDirectStream":false,"EnableTranscoding":true,"DeviceProfile":{{"MaxStreamingBitrate":4000000,"DirectPlayProfiles":[],"TranscodingProfiles":[{{"Container":"ts","Type":"Video","VideoCodec":"h264","AudioCodec":"aac","Protocol":"hls"}}]}}}}"#
    );
    let response = reqwest::Client::new()
        .post(format!("{}/Items/{alpha}/PlaybackInfo", target.server))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(
            reqwest::header::AUTHORIZATION,
            authorization(&session.token),
        )
        .body(transcode_body)
        .send()
        .await
        .expect("request playback info with a transcode profile");
    assert_eq!(response.status(), 200);
    let raw: serde_json::Value = response.json().await.expect("playback info JSON");
    let transcoding_url = raw["MediaSources"]
        .get(0)
        .and_then(|source| source.get("TranscodingUrl"))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned();
    eprintln!("transcode URL shape: {}", redact_api_key(&transcoding_url));
    assert!(
        transcoding_url.contains("ApiKey="),
        "if this no longer holds, revisit the token-in-URL risk in PLATFORM_SUPPORT.md"
    );
    assert!(
        transcoding_url.starts_with("/videos/"),
        "version-sensitive: v1.5.3 serves transcodes under /videos/{{id}}/…, not /Videos/"
    );
}

/// Masks the `ApiKey` query value so a lab token never reaches the test log.
fn redact_api_key(url: &str) -> String {
    match url.split_once("ApiKey=") {
        Some((head, rest)) => {
            let tail = rest
                .split_once('&')
                .map(|(_, tail)| tail)
                .unwrap_or_default();
            format!("{head}ApiKey=<redacted>&{tail}")
        }
        None => url.to_owned(),
    }
}

/// The `MediaBrowser` header for a hand-built request, using the same device identity as `anon`.
fn authorization(token: &rustflix_ferrofin_api::ApiToken) -> String {
    DeviceInfo::new(
        DEFAULT_CLIENT_NAME,
        "rustflix-lab",
        "rustflix-live-wire-contract",
        "0.0.0-lab",
    )
    .authorization_header(Some(token))
}

async fn send_with(target: &rustflix_ferrofin_api::HttpRequestTarget) -> reqwest::Response {
    let mut request = reqwest::Client::new().get(target.url.clone());
    for (name, value) in &target.headers {
        request = request.header(name.as_str(), value.as_str());
    }
    request.send().await.expect("send the built request")
}
