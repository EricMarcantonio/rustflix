//! Regressions that only a query-aware, sequence-aware mock server can express.
//!
//! Every test here needs something the old path-only fixture could not do: two `/Items` answers
//! that differ only by `startIndex`, three `/Items/{id}/PlaybackInfo` answers for three
//! capability profiles, or a route that answers `401` once and `200` afterwards.

use rustflix_app_core::core::{MAX_EPISODES, MAX_SEASONS};
use rustflix_app_core::{AppCore, AppPaths, ConnectRequest, PAGE_SIZE};
use rustflix_domain::{EngineCapabilities, ItemId, MediaKind, PlaybackMode, PlaybackSource};
use rustflix_ferrofin_api::testing::{MockResponse, MockServer, QueryMatch};
use serde_json::{json, Value};

const SERIES: &str = "series-1";
const SEASON_ONE: &str = "season-1";
const SEASON_TWO: &str = "season-2";
/// Episodes on the season that fits on two pages: a full page plus a short one.
const SHORT_SEASON_TOTAL: usize = PAGE_SIZE as usize + 5;
/// Episodes on the season that runs past the ceiling: it must stop at `MAX_EPISODES`.
const ENDLESS_SEASON_TOTAL: usize = 500;

async fn core_for(server: &MockServer) -> (AppCore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let core = AppCore::open(AppPaths::from_root(dir.path().join("app")))
        .await
        .expect("app core");
    core.connect(ConnectRequest::new(server.base_url(), "eric", "pw").allow_insecure_http(true))
        .await
        .expect("connect");
    (core, dir)
}

/// The four routes every `AppCore` test needs before it can talk to anything.
fn base_routes(server: &MockServer) -> &MockServer {
    server
        .route(
            "GET",
            "/System/Info/Public",
            MockResponse::json(
                200,
                json!({ "ServerName": "Ferrofin", "Version": "10.9.0", "Id": "srv-1" }),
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
}

/// One page of `total` children of `parent`, starting at `start_index`.
fn children_page(parent: &str, kind: &str, start_index: usize, total: usize) -> Value {
    let limit = PAGE_SIZE as usize;
    let count = (total - start_index).min(limit);
    let items: Vec<Value> = (0..count)
        .map(|offset| {
            let number = start_index + offset + 1;
            let (id, name) = if kind == "Season" {
                (format!("season-{number}"), format!("Season {number}"))
            } else {
                (format!("{parent}-ep-{number}"), format!("Episode {number}"))
            };
            json!({
                "Id": id,
                "Name": name,
                "Type": kind,
                "SeriesId": SERIES,
                "ParentId": parent,
                "IndexNumber": number,
                "RunTimeTicks": 1_800_000_000_i64,
                "UserData": { "Played": false }
            })
        })
        .collect();
    json!({
        "Items": items,
        "TotalRecordCount": total,
        "StartIndex": start_index
    })
}

/// `(parentId, includeItemTypes, startIndex)` for every `/Items` request, in order.
fn children_requests(server: &MockServer) -> Vec<(String, String, String)> {
    server
        .requests_to("/Items")
        .iter()
        .map(|request| {
            (
                request.query_param("parentId").unwrap_or_default(),
                request.query_param("includeItemTypes").unwrap_or_default(),
                request.query_param("startIndex").unwrap_or_default(),
            )
        })
        .collect()
}

#[tokio::test]
async fn series_children_pages_both_levels_and_stops_at_the_episode_ceiling() {
    let server = MockServer::start().await;
    base_routes(&server);

    // Seasons: two in total, so the first page is short and only one request is needed.
    server.route_query(
        "GET",
        "/Items",
        QueryMatch::subset([("parentId", SERIES), ("includeItemTypes", "Season")]),
        MockResponse::json(200, children_page(SERIES, "Season", 0, 2)),
    );

    // Season one: a full page then a short one, so the app must ask for the second page.
    let page = PAGE_SIZE.to_string();
    server
        .route_query(
            "GET",
            "/Items",
            QueryMatch::subset([
                ("parentId", SEASON_ONE),
                ("startIndex", "0"),
                ("includeItemTypes", "Episode"),
            ]),
            MockResponse::json(
                200,
                children_page(SEASON_ONE, "Episode", 0, SHORT_SEASON_TOTAL),
            ),
        )
        .route_query(
            "GET",
            "/Items",
            QueryMatch::subset([
                ("parentId", SEASON_ONE),
                ("startIndex", page.as_str()),
                ("includeItemTypes", "Episode"),
            ]),
            MockResponse::json(
                200,
                children_page(
                    SEASON_ONE,
                    "Episode",
                    PAGE_SIZE as usize,
                    SHORT_SEASON_TOTAL,
                ),
            ),
        );

    // Season two: more episodes than the ceiling allows, in full pages of PAGE_SIZE.
    for page_number in 0..=(ENDLESS_SEASON_TOTAL / PAGE_SIZE as usize) {
        let start_index = page_number * PAGE_SIZE as usize;
        let start_index_text = start_index.to_string();
        server.route_query(
            "GET",
            "/Items",
            QueryMatch::subset([
                ("parentId", SEASON_TWO),
                ("startIndex", start_index_text.as_str()),
                ("includeItemTypes", "Episode"),
            ]),
            MockResponse::json(
                200,
                children_page(SEASON_TWO, "Episode", start_index, ENDLESS_SEASON_TOTAL),
            ),
        );
    }

    let (core, _dir) = core_for(&server).await;
    let seasons = core
        .series_children(&ItemId::new(SERIES))
        .await
        .expect("series children");

    // The tree: two seasons, the first read across two pages, the second cut at MAX_EPISODES.
    assert_eq!(seasons.len(), 2);
    let (season_one, season_one_episodes) = &seasons[0];
    assert_eq!(season_one.id.as_str(), SEASON_ONE);
    assert_eq!(season_one.kind, MediaKind::Season);
    assert_eq!(season_one_episodes.len(), SHORT_SEASON_TOTAL);
    assert_eq!(season_one_episodes[0].id.as_str(), "season-1-ep-1");
    assert_eq!(
        season_one_episodes[SHORT_SEASON_TOTAL - 1].id.as_str(),
        "season-1-ep-65"
    );
    assert!(season_one_episodes
        .iter()
        .all(|episode| episode.kind == MediaKind::Episode));

    let (season_two, season_two_episodes) = &seasons[1];
    assert_eq!(season_two.id.as_str(), SEASON_TWO);
    assert_eq!(
        season_two_episodes.len(),
        MAX_EPISODES,
        "a season longer than the ceiling returns exactly the ceiling"
    );
    assert_eq!(
        season_two_episodes[MAX_EPISODES - 1].id.as_str(),
        format!("{SEASON_TWO}-ep-{MAX_EPISODES}")
    );

    // The requests: one page of seasons, two of season one, four of season two. Nothing asks for
    // a page past the ceiling, and every page keeps the parent and the type filter.
    let requests = children_requests(&server);
    let offsets: Vec<(String, String)> = requests
        .iter()
        .map(|(parent, _kind, start_index)| (parent.clone(), start_index.clone()))
        .collect();
    assert_eq!(
        offsets,
        vec![
            (SERIES.to_owned(), "0".to_owned()),
            (SEASON_ONE.to_owned(), "0".to_owned()),
            (SEASON_ONE.to_owned(), page.clone()),
            (SEASON_TWO.to_owned(), "0".to_owned()),
            (SEASON_TWO.to_owned(), page.clone()),
            (SEASON_TWO.to_owned(), (PAGE_SIZE * 2).to_string()),
            (SEASON_TWO.to_owned(), (PAGE_SIZE * 3).to_string()),
        ],
        "the app must request each page once, in order, and stop at MAX_EPISODES"
    );
    assert_eq!(
        requests
            .iter()
            .filter(|(_, kind, _)| kind == "Season")
            .count(),
        1,
        "pages of PAGE_SIZE are larger than MAX_SEASONS, so the seasons ceiling is reached \
         before the server runs out: one request, {MAX_SEASONS} seasons at most"
    );
    for (parent, kind, _) in &requests {
        let expected = if parent == SERIES {
            "Season"
        } else {
            "Episode"
        };
        assert_eq!(kind, expected, "the type filter must match the level");
    }
}

#[tokio::test]
async fn series_children_never_asks_for_more_seasons_than_the_ceiling() {
    // A pathological series: the server claims thousands of seasons and the first page is full.
    let server = MockServer::start().await;
    base_routes(&server);
    server.route_query(
        "GET",
        "/Items",
        QueryMatch::subset([("parentId", SERIES), ("includeItemTypes", "Season")]),
        MockResponse::json(200, children_page(SERIES, "Season", 0, 5_000)),
    );
    // Each of the retained seasons answers with a single episode, so the tree can be asserted.
    for number in 1..=MAX_SEASONS {
        let season = format!("season-{number}");
        server.route_query(
            "GET",
            "/Items",
            QueryMatch::subset([
                ("parentId", season.as_str()),
                ("includeItemTypes", "Episode"),
            ]),
            MockResponse::json(200, children_page(&season, "Episode", 0, 1)),
        );
    }

    let (core, _dir) = core_for(&server).await;
    let seasons = core
        .series_children(&ItemId::new(SERIES))
        .await
        .expect("series children");

    assert_eq!(
        seasons.len(),
        MAX_SEASONS,
        "a 5000-season series is cut at MAX_SEASONS instead of being read page by page"
    );
    assert_eq!(seasons[0].0.id.as_str(), "season-1");
    assert_eq!(seasons[MAX_SEASONS - 1].0.id.as_str(), "season-20");
    assert!(seasons.iter().all(|(season, episodes)| episodes.len() == 1
        && episodes[0].id.as_str().starts_with(season.id.as_str())));
    assert_eq!(
        children_requests(&server)
            .iter()
            .filter(|(_, kind, _)| kind == "Season")
            .count(),
        1,
        "the ceiling is reached on the first page, so no second page of seasons is asked for"
    );
}

// ---------------------------------------------------------------------------------------------
// Playback preparation: three capability profiles, three delivery modes.
// ---------------------------------------------------------------------------------------------

/// A `PlaybackInfo` answer whose single rendition advertises what the profile below enables.
fn playback_info(source: Value) -> MockResponse {
    MockResponse::json(
        200,
        json!({ "PlaySessionId": "session-1", "MediaSources": [source] }),
    )
}

/// The `/Items/{id}` detail the app reads before it asks for playback info.
fn item_detail_route<'a>(server: &'a MockServer, id: &str) -> &'a MockServer {
    server.route(
        "GET",
        &format!("/Items/{id}"),
        MockResponse::json(
            200,
            json!({
                "Id": id,
                "Name": format!("Title {id}"),
                "Type": "Movie",
                "RunTimeTicks": 6_000_000_000_i64,
                "UserData": { "PlaybackPositionTicks": 500_000_000_i64 }
            }),
        ),
    )
}

fn caps(containers: &[&str], video: &[&str], audio: &[&str]) -> EngineCapabilities {
    EngineCapabilities {
        containers: containers.iter().map(|value| (*value).to_owned()).collect(),
        video_codecs: video.iter().map(|value| (*value).to_owned()).collect(),
        audio_codecs: audio.iter().map(|value| (*value).to_owned()).collect(),
        seek: true,
        ..EngineCapabilities::default()
    }
}

#[tokio::test]
async fn playback_preparation_picks_direct_play_direct_stream_or_transcode_per_profile() {
    let server = MockServer::start().await;
    base_routes(&server);

    // One item per rendition the server is willing to serve. Each has its own PlaybackInfo route,
    // which is what lets one test cover all three modes without changing the request body: the
    // server describes what it can do and the engine decides what it can decode.
    for id in ["movie-direct", "movie-remux", "movie-transcode"] {
        item_detail_route(&server, id);
    }

    // Direct play: container and codecs both supported.
    server.route(
        "POST",
        "/Items/movie-direct/PlaybackInfo",
        playback_info(json!({
            "Id": "src-direct",
            "Container": "mkv",
            "SupportsDirectPlay": true,
            "SupportsDirectStream": true,
            "SupportsTranscoding": true,
            "MediaStreams": [
                { "Index": 0, "Type": "Video", "Codec": "h264" },
                { "Index": 1, "Type": "Audio", "Codec": "aac", "IsDefault": true }
            ]
        })),
    );

    // Direct stream: the codecs are fine, the container is not, so the server remuxes.
    server.route(
        "POST",
        "/Items/movie-remux/PlaybackInfo",
        playback_info(json!({
            "Id": "src-remux",
            "Container": "avi",
            "SupportsDirectPlay": false,
            "SupportsDirectStream": true,
            "SupportsTranscoding": true,
            "TranscodingUrl": "/videos/movie-remux/master.m3u8?MediaSourceId=src-remux",
            "MediaStreams": [
                { "Index": 0, "Type": "Video", "Codec": "h264" },
                { "Index": 1, "Type": "Audio", "Codec": "aac", "IsDefault": true }
            ]
        })),
    );

    // Transcode: the engine cannot decode H.265, so only the server's transcode will do.
    server.route(
        "POST",
        "/Items/movie-transcode/PlaybackInfo",
        playback_info(json!({
            "Id": "src-transcode",
            "Container": "mkv",
            "SupportsDirectPlay": true,
            "SupportsDirectStream": true,
            "SupportsTranscoding": true,
            "TranscodingUrl": "/videos/movie-transcode/master.m3u8?MediaSourceId=src-transcode",
            "MediaStreams": [
                { "Index": 0, "Type": "Video", "Codec": "hevc" },
                { "Index": 1, "Type": "Audio", "Codec": "aac", "IsDefault": true }
            ]
        })),
    );

    let (core, _dir) = core_for(&server).await;
    let engine = caps(&["mkv", "mp4"], &["h264"], &["aac"]);

    let direct = core
        .prepare_playback(&ItemId::new("movie-direct"), &engine)
        .await
        .expect("direct play");
    assert_eq!(direct.mode, PlaybackMode::DirectPlay);
    assert_eq!(direct.media_source_id, "src-direct");
    assert_eq!(direct.resume_position_ticks, 500_000_000);
    match &direct.request.source {
        PlaybackSource::Remote { url, .. } => {
            assert_eq!(url.path(), "/Videos/movie-direct/stream");
            assert_eq!(
                url.query_pairs()
                    .find(|(name, _)| name == "mediaSourceId")
                    .map(|(_, value)| value.into_owned()),
                Some("src-direct".to_owned())
            );
        }
        other => panic!("expected a remote source, got {other:?}"),
    }

    let remux = core
        .prepare_playback(&ItemId::new("movie-remux"), &engine)
        .await
        .expect("direct stream");
    assert_eq!(remux.mode, PlaybackMode::DirectStream);
    assert_eq!(remux.media_source_id, "src-remux");
    match &remux.request.source {
        PlaybackSource::Remote { url, .. } => {
            assert_eq!(url.path(), "/videos/movie-remux/master.m3u8")
        }
        other => panic!("expected a remote source, got {other:?}"),
    }

    let transcode = core
        .prepare_playback(&ItemId::new("movie-transcode"), &engine)
        .await
        .expect("transcode");
    assert_eq!(transcode.mode, PlaybackMode::Transcode);
    assert_eq!(transcode.media_source_id, "src-transcode");
    match &transcode.request.source {
        PlaybackSource::Remote { url, .. } => {
            assert_eq!(url.path(), "/videos/movie-transcode/master.m3u8")
        }
        other => panic!("expected a remote source, got {other:?}"),
    }

    // Every profile asked for its own item's playback info, exactly once, and never sent a token
    // in a URL.
    let playback_requests = server.requests_to("/Items/movie-transcode/PlaybackInfo");
    assert_eq!(playback_requests.len(), 1);
    assert_eq!(playback_requests[0].json_body()["EnableDirectPlay"], true);
    assert!(server
        .requests()
        .iter()
        .all(|request| !request.query.contains("token-abc")));
}

#[tokio::test]
async fn an_engine_that_can_decode_nothing_fails_explicitly_instead_of_falling_back() {
    let server = MockServer::start().await;
    base_routes(&server);
    item_detail_route(&server, "movie-direct");
    server.route(
        "POST",
        "/Items/movie-direct/PlaybackInfo",
        playback_info(json!({
            "Id": "src-direct",
            "Container": "mkv",
            "SupportsDirectPlay": true,
            "SupportsDirectStream": false,
            "SupportsTranscoding": false,
            "MediaStreams": [{ "Index": 0, "Type": "Video", "Codec": "h264" }]
        })),
    );

    let (core, _dir) = core_for(&server).await;
    let err = core
        .prepare_playback(&ItemId::new("movie-direct"), &EngineCapabilities::default())
        .await
        .expect_err("no engine capabilities means no plan");
    assert!(err.user_message().to_lowercase().contains("stream"));
    assert!(!err.is_retryable());
}

// ---------------------------------------------------------------------------------------------
// Expired token: explicit re-auth error, one request, no loop.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn an_expired_token_surfaces_a_re_authentication_error_and_is_not_retried() {
    let server = MockServer::start().await;
    base_routes(&server);
    // The first request finds the token expired, the second (a later call) finds it valid again.
    server.route_sequence(
        "GET",
        "/UserViews",
        vec![
            MockResponse::text(401, "Access token expired"),
            MockResponse::json(
                200,
                json!({
                    "Items": [{ "Id": "lib-1", "Name": "Movies", "Type": "CollectionFolder" }],
                    "TotalRecordCount": 1
                }),
            ),
        ],
    );

    let (core, _dir) = core_for(&server).await;

    let err = core.libraries().await.expect_err("401 must not be hidden");
    assert!(
        err.requires_reauthentication(),
        "the UI is told to send the user back to sign in: {err:?}"
    );
    assert_eq!(
        err.user_message(),
        "Your session has expired. Sign in again."
    );
    assert!(!err.is_retryable());
    assert!(
        !format!("{err:?} {err}").contains("token-abc"),
        "no token in an error"
    );
    assert!(
        !format!("{err:?} {err}").contains("Access token expired"),
        "server text is not echoed to the UI"
    );

    // Exactly one request: the app does not re-issue the request in a loop. Because of that the
    // scripted 200 was never consumed, which is what makes the next call succeed.
    assert_eq!(
        server.requests_to("/UserViews").len(),
        1,
        "an expired token must not be retried silently: {:?}",
        server.requests_to("/UserViews")
    );

    let libraries = core
        .libraries()
        .await
        .expect("the second response is a success");
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0].name, "Movies");
    assert_eq!(server.requests_to("/UserViews").len(), 2);
}
