//! Client tests against a loopback mock server.
//!
//! These are the tests that matter for the wire contract: they assert what the client puts on
//! the socket (path, query, headers, JSON body) and how it maps the answer back into domain
//! types. They live inside the library (rather than in `tests/`) so they can use the
//! `testing::mock_server` fixture without enabling a feature.

#![cfg(test)]

use std::time::Duration;

use serde_json::json;

use rustflix_domain::{ImageKind, ItemId, MediaKind, MediaStreamKind, PlaybackMode, UserId};

use crate::client::{
    AuthSession, FerrofinClient, FerrofinClientBuilder, PlaybackInfoQuery, PlaybackReport,
};
use crate::device::DeviceInfo;
use crate::endpoints::{ItemsQuery, SortOrder};
use crate::error::ApiError;
use crate::images::ImageRequest;
use crate::secrets::{ApiToken, Password};
use crate::testing::mock_server::{MockResponse, MockServer, QueryMatch};

fn client_for(server: &MockServer) -> FerrofinClient {
    FerrofinClientBuilder::new(server.base_url())
        .device(DeviceInfo::new("RustFlix", "TestMac", "device-42", "0.1.0"))
        .build()
        .expect("client")
}

fn authed_client_for(server: &MockServer) -> FerrofinClient {
    client_for(server).with_token(ApiToken::new("token-abc"))
}

fn user() -> UserId {
    UserId::new("user-1")
}

#[tokio::test]
async fn health_probe_returns_system_info_and_ping_status() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/System/Info/Public",
        MockResponse::json(
            200,
            json!({"ServerName": "Ferrofin", "Version": "10.11.8", "Id": "srv-1"}),
        ),
    );
    server.route("GET", "/System/Ping", MockResponse::text(200, "Pong"));

    let health = client_for(&server).health().await.expect("health");

    assert_eq!(health.info.name, "Ferrofin");
    assert_eq!(health.info.version, "10.11.8");
    assert_eq!(health.info.server_id.as_deref(), Some("srv-1"));
    assert!(health.ping_ok);

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let authorization = requests[0]
        .header("authorization")
        .expect("authorization header");
    assert!(authorization.starts_with("MediaBrowser "));
    assert!(authorization.contains("Client=\"RustFlix\""));
    assert!(authorization.contains("DeviceId=\"device-42\""));
    // Unauthenticated client: no token in the header and none in the URL.
    assert!(!authorization.contains("Token="));
    assert!(!requests[0].query.contains("api_key"));
    assert_eq!(requests[0].header("accept"), Some("application/json"));
}

#[tokio::test]
async fn a_failed_ping_does_not_fail_the_probe() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/System/Info/Public",
        MockResponse::json(200, json!({"ServerName": "Ferrofin", "Version": "1"})),
    );
    server.route("GET", "/System/Ping", MockResponse::text(500, "boom"));

    let health = client_for(&server).health().await.expect("health");
    assert!(!health.ping_ok);
    assert_eq!(health.info.name, "Ferrofin");
}

#[tokio::test]
async fn unreachable_system_info_is_a_connectivity_error() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/System/Info/Public",
        MockResponse::text(503, "down"),
    );
    let err = client_for(&server)
        .server_info()
        .await
        .expect_err("must fail");
    match err {
        ApiError::ServerError { status, message } => {
            assert_eq!(status, 503);
            assert_eq!(message, "down");
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn authenticate_sends_the_documented_body_and_returns_a_session() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::json(
            200,
            json!({
                "AccessToken": "token-abc",
                "ServerId": "srv-1",
                "User": {"Id": "user-1", "Name": "alice"}
            }),
        ),
    );

    let session = client_for(&server)
        .authenticate("alice", &Password::new("s3cret"))
        .await
        .expect("session");

    assert_eq!(session.token.expose_secret(), "token-abc");
    assert_eq!(session.user_id.as_str(), "user-1");
    assert_eq!(session.user_name, "alice");
    assert_eq!(session.server_id.as_deref(), Some("srv-1"));
    assert!(!format!("{session:?}").contains("token-abc"));

    let request = server.only_request();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/Users/AuthenticateByName");
    assert_eq!(request.json_body()["Username"], "alice");
    assert_eq!(request.json_body()["Pw"], "s3cret");
    assert_eq!(
        request.header("content-type"),
        Some("application/json"),
        "the authenticate body must be JSON"
    );
}

#[tokio::test]
async fn authenticate_maps_a_failed_login_to_unauthorized() {
    let server = MockServer::start().await;
    // Ferrofin answers `401` with a plain-text body for a failed login.
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::text(401, "Error processing request."),
    );

    let err = client_for(&server)
        .authenticate("alice", &Password::new("wrong"))
        .await
        .expect_err("must fail");
    assert!(matches!(err, ApiError::Unauthorized));
    assert!(err.is_auth_failure());
    let rendered = format!("{err:?} {err}");
    assert!(!rendered.contains("wrong"));
}

#[tokio::test]
async fn authenticate_maps_malformed_json_to_decode() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::raw_json(200, "{\"AccessToken\": "),
    );
    let err = client_for(&server)
        .authenticate("alice", &Password::new("pw"))
        .await
        .expect_err("must fail");
    match err {
        ApiError::Decode { context, .. } => assert_eq!(context, "authenticate"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn a_response_without_a_token_or_user_is_a_decode_error() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::json(200, json!({"User": {"Id": "user-1", "Name": "alice"}})),
    );
    let err = client_for(&server)
        .authenticate("alice", &Password::new("pw"))
        .await
        .expect_err("must fail");
    assert!(matches!(err, ApiError::Decode { .. }), "{err:?}");

    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::json(200, json!({"AccessToken": "t", "User": {}})),
    );
    let err = client_for(&server)
        .authenticate("alice", &Password::new("pw"))
        .await
        .expect_err("must fail");
    assert!(matches!(err, ApiError::Decode { .. }), "{err:?}");
}

#[tokio::test]
async fn authenticated_calls_carry_the_token_in_the_header_only() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/UserViews",
        MockResponse::json(
            200,
            json!({"Items": [
                {"Id": "lib-1", "Name": "Movies", "Type": "CollectionFolder", "CollectionType": "movies"},
                {"Id": "lib-2", "Name": "Shows", "Type": "CollectionFolder"}
            ], "TotalRecordCount": 2, "StartIndex": 0}),
        ),
    );

    let libraries = authed_client_for(&server)
        .user_views(&user())
        .await
        .expect("libraries");
    assert_eq!(libraries.len(), 2);
    assert_eq!(libraries[0].id.as_str(), "lib-1");
    assert_eq!(libraries[0].kind, MediaKind::Folder);
    assert!(libraries[0].is_folder);

    let request = server.only_request();
    assert_eq!(request.path, "/UserViews");
    assert_eq!(
        request.query_map().get("userId").map(String::as_str),
        Some("user-1")
    );
    let authorization = request.header("authorization").expect("authorization");
    assert!(authorization.contains("Token=\"token-abc\""));
    assert!(authorization.contains("Client=\"RustFlix\""));
    // Nothing secret in the URL, so request paths stay loggable.
    assert!(!request.query.contains("token-abc"));
    assert!(!request.query.contains("api_key"));
}

#[tokio::test]
async fn items_pagination_builds_the_query_and_reports_the_next_page() {
    let server = MockServer::start().await;
    let mut items = Vec::new();
    for index in 0..20 {
        items.push(json!({
            "Id": format!("item-{index}"),
            "Name": format!("Movie {index}"),
            "Type": "Movie",
            "ProductionYear": 2021,
            "RunTimeTicks": 6_000_000_000_i64,
            "UserData": {"Played": false, "IsFavorite": index == 0, "PlaybackPositionTicks": 1_000}
        }));
    }
    server.route(
        "GET",
        "/Items",
        MockResponse::json(
            200,
            json!({"Items": items, "TotalRecordCount": 105, "StartIndex": 40}),
        ),
    );

    let query = ItemsQuery::in_parent("lib-1")
        .page(40, 20)
        .with_sort("SortName", SortOrder::Ascending)
        .of_types(["Movie"]);
    let page = authed_client_for(&server)
        .items(&user(), &query)
        .await
        .expect("items");

    assert_eq!(page.len(), 20);
    assert_eq!(page.total_record_count, Some(105));
    assert_eq!(page.start_index, 40);
    assert!(page.has_more());
    assert_eq!(page.next_start_index(), Some(60));
    assert_eq!(page.items[0].kind, MediaKind::Movie);
    assert_eq!(page.items[0].production_year, Some(2021));
    assert!(page.items[0].user_data.favorite);
    assert_eq!(page.items[0].user_data.playback_position_ticks, 1_000);
    let fraction = page.items[0].progress_fraction().expect("resume progress");
    assert!(
        fraction > 0.0 && fraction < 0.001,
        "fraction was {fraction}"
    );

    let next = page.next_page_query(&query).expect("next page query");
    assert_eq!(next.start_index, Some(60));
    assert_eq!(next.limit, Some(20));
    assert_eq!(next.parent_id.as_ref().map(AsRef::as_ref), Some("lib-1"));

    let request = server.only_request();
    assert_eq!(request.path, "/Items");
    let params = request.query_map();
    assert_eq!(params.get("userId").map(String::as_str), Some("user-1"));
    assert_eq!(params.get("parentId").map(String::as_str), Some("lib-1"));
    assert_eq!(
        params.get("includeItemTypes").map(String::as_str),
        Some("Movie")
    );
    assert_eq!(params.get("recursive").map(String::as_str), Some("false"));
    assert_eq!(params.get("sortBy").map(String::as_str), Some("SortName"));
    assert_eq!(
        params.get("sortOrder").map(String::as_str),
        Some("Ascending")
    );
    assert_eq!(params.get("startIndex").map(String::as_str), Some("40"));
    assert_eq!(params.get("limit").map(String::as_str), Some("20"));
}

#[tokio::test]
async fn latest_and_resume_rows_are_converted() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items/Latest",
        MockResponse::json(
            200,
            json!([
                {"Id": "ep-1", "Name": "Pilot", "Type": "Episode", "SeriesName": "Show",
                 "ParentIndexNumber": 1, "IndexNumber": 1},
                {"Id": "mv-1", "Name": "Dune", "Type": "Movie"}
            ]),
        ),
    );
    server.route(
        "GET",
        "/UserItems/Resume",
        MockResponse::json(
            200,
            json!({
                "Items": [{"Id": "mv-2", "Name": "Arrival", "Type": "Movie",
                           "RunTimeTicks": 10_000_000_000_i64,
                           "UserData": {"PlaybackPositionTicks": 2_500_000_000_i64}}],
                "TotalRecordCount": 1,
                "StartIndex": 0
            }),
        ),
    );

    let client = authed_client_for(&server);
    let latest = client
        .latest_items(&user(), Some(&ItemId::new("lib-1")), Some(2))
        .await
        .expect("latest");
    assert_eq!(latest.len(), 2);
    assert_eq!(latest[0].kind, MediaKind::Episode);
    assert_eq!(latest[0].episode_label().as_deref(), Some("S1E1"));

    let resume = client
        .resume_items(&user(), None, Some(10))
        .await
        .expect("resume");
    assert_eq!(resume.len(), 1);
    assert_eq!(resume.items[0].progress_fraction(), Some(0.25));
    assert!(!resume.has_more());

    let requests = server.requests();
    let latest_params = requests[0].query_map();
    assert_eq!(
        latest_params.get("parentId").map(String::as_str),
        Some("lib-1")
    );
    assert_eq!(latest_params.get("limit").map(String::as_str), Some("2"));
    assert_eq!(requests[1].path, "/UserItems/Resume");
    assert_eq!(
        requests[1].query_map().get("limit").map(String::as_str),
        Some("10")
    );
}

#[tokio::test]
async fn item_details_returns_media_sources_and_streams() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items/mv-1",
        MockResponse::json(
            200,
            json!({
                "Id": "mv-1",
                "Name": "Dune",
                "Type": "Movie",
                "MediaSources": [{
                    "Id": "src-1",
                    "Container": "mkv",
                    "RunTimeTicks": 9_000_000_000_i64,
                    "SupportsDirectPlay": true,
                    "MediaStreams": [
                        {"Index": 0, "Type": "Video", "Codec": "hevc", "Width": 3840, "Height": 2160,
                         "VideoRange": "HDR10"},
                        {"Index": 1, "Type": "Audio", "Codec": "eac3", "Channels": 6, "IsDefault": true}
                    ]
                }]
            }),
        ),
    );

    let item = authed_client_for(&server)
        .item(&user(), &ItemId::new("mv-1"))
        .await
        .expect("item");
    assert_eq!(item.name, "Dune");
    assert_eq!(item.media_sources.len(), 1);
    let source = &item.media_sources[0];
    assert_eq!(source.id, "src-1");
    assert_eq!(source.container.as_deref(), Some("mkv"));
    assert!(source.supports_direct_play);
    let video = source.video_stream().expect("video stream");
    assert_eq!(video.kind, MediaStreamKind::Video);
    assert_eq!(video.height, Some(2160));
    assert!(video.is_hdr());
    assert_eq!(source.default_audio_index(), Some(1));

    let request = server.only_request();
    assert_eq!(request.path, "/Items/mv-1");
    assert_eq!(
        request.query_map().get("userId").map(String::as_str),
        Some("user-1")
    );
}

#[tokio::test]
async fn playback_info_posts_the_body_and_converts_the_plan() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Items/mv-1/PlaybackInfo",
        MockResponse::json(
            200,
            json!({
                "PlaySessionId": "play-1",
                "MediaSources": [{
                    "Id": "src-1",
                    "Container": "mkv",
                    "Bitrate": 8_000_000,
                    "SupportsDirectPlay": true,
                    "SupportsDirectStream": true,
                    "SupportsTranscoding": true,
                    "MediaStreams": [
                        {"Index": 0, "Type": "Video", "Codec": "hevc"},
                        {"Index": 1, "Type": "Audio", "Codec": "eac3", "IsDefault": true}
                    ]
                }]
            }),
        ),
    );

    let query = PlaybackInfoQuery::new("user-1")
        .at(60_000_000)
        .with_bitrate(20_000_000)
        .with_direct_play(true, true, false);
    let info = authed_client_for(&server)
        .playback_info(&ItemId::new("mv-1"), &query)
        .await
        .expect("playback info");

    assert_eq!(info.play_session_id.as_deref(), Some("play-1"));
    assert!(info.error_code.is_none());
    let source = info.primary_source().expect("primary source");
    assert_eq!(source.id, "src-1");
    assert_eq!(source.bitrate, Some(8_000_000));
    assert_eq!(source.default_audio_index(), Some(1));

    let request = server.only_request();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/Items/mv-1/PlaybackInfo");
    let body = request.json_body();
    assert_eq!(body["UserId"], "user-1");
    assert_eq!(body["StartTimeTicks"], 60_000_000_i64);
    assert_eq!(body["MaxStreamingBitrate"], 20_000_000);
    assert_eq!(body["EnableDirectPlay"], true);
    assert_eq!(body["EnableTranscoding"], false);
}

#[tokio::test]
async fn playback_info_surfaces_a_server_refusal() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Items/mv-1/PlaybackInfo",
        MockResponse::json(200, json!({"MediaSources": [], "ErrorCode": "NotAllowed"})),
    );
    let info = authed_client_for(&server)
        .playback_info(&ItemId::new("mv-1"), &PlaybackInfoQuery::new("user-1"))
        .await
        .expect("playback info");
    assert!(info.primary_source().is_none());
    assert_eq!(info.error_code.as_deref(), Some("NotAllowed"));
}

#[tokio::test]
async fn favourites_and_playstate_use_post_and_delete() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/UserFavoriteItems/mv-1",
        MockResponse::json(200, json!({"IsFavorite": true, "Played": false})),
    );
    server.route(
        "DELETE",
        "/UserFavoriteItems/mv-1",
        MockResponse::json(200, json!({"IsFavorite": false, "Played": false})),
    );
    server.route(
        "POST",
        "/UserPlayedItems/mv-1",
        MockResponse::json(
            200,
            json!({"IsFavorite": false, "Played": true, "PlaybackPositionTicks": 0}),
        ),
    );
    server.route(
        "DELETE",
        "/UserPlayedItems/mv-1",
        MockResponse::json(200, json!({"IsFavorite": false, "Played": false})),
    );

    let client = authed_client_for(&server);
    let item = ItemId::new("mv-1");
    assert!(
        client
            .set_favorite(&user(), &item, true)
            .await
            .expect("fav")
            .favorite
    );
    assert!(
        !client
            .set_favorite(&user(), &item, false)
            .await
            .expect("unfav")
            .favorite
    );
    assert!(
        client
            .set_played(&user(), &item, true)
            .await
            .expect("played")
            .played
    );
    assert!(
        !client
            .set_played(&user(), &item, false)
            .await
            .expect("unplayed")
            .played
    );

    let requests = server.requests();
    let calls: Vec<(String, String)> = requests
        .iter()
        .map(|request| (request.method.clone(), request.path.clone()))
        .collect();
    assert_eq!(
        calls,
        vec![
            ("POST".to_owned(), "/UserFavoriteItems/mv-1".to_owned()),
            ("DELETE".to_owned(), "/UserFavoriteItems/mv-1".to_owned()),
            ("POST".to_owned(), "/UserPlayedItems/mv-1".to_owned()),
            ("DELETE".to_owned(), "/UserPlayedItems/mv-1".to_owned()),
        ]
    );
    for request in &requests {
        assert_eq!(
            request.query_map().get("userId").map(String::as_str),
            Some("user-1")
        );
    }
}

#[tokio::test]
async fn session_reports_send_the_documented_bodies() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Sessions/Playing",
        MockResponse::new(204, "text/plain", ""),
    );
    server.route(
        "POST",
        "/Sessions/Playing/Progress",
        MockResponse::new(204, "text/plain", ""),
    );
    server.route(
        "POST",
        "/Sessions/Playing/Stopped",
        MockResponse::new(204, "text/plain", ""),
    );

    let client = authed_client_for(&server);
    let report = PlaybackReport::new("mv-1", 30_000_000)
        .for_source("src-1")
        .for_play_session("play-1")
        .with_tracks(Some(1), Some(2))
        .with_method(PlaybackMode::DirectPlay);

    client.report_playback_start(&report).await.expect("start");
    client
        .report_playback_progress(&report.clone().paused(true))
        .await
        .expect("progress");
    client
        .report_playback_stopped(&report)
        .await
        .expect("stopped");

    let requests = server.requests();
    assert_eq!(requests.len(), 3);

    let start = requests[0].json_body();
    assert_eq!(start["ItemId"], "mv-1");
    assert_eq!(start["MediaSourceId"], "src-1");
    assert_eq!(start["PlaySessionId"], "play-1");
    assert_eq!(start["PositionTicks"], 30_000_000_i64);
    assert_eq!(start["AudioStreamIndex"], 1);
    assert_eq!(start["SubtitleStreamIndex"], 2);
    assert_eq!(start["PlayMethod"], "DirectPlay");

    let progress = requests[1].json_body();
    assert_eq!(progress["IsPaused"], true);
    assert_eq!(progress["ItemId"], "mv-1");

    let stopped = requests[2].json_body();
    assert_eq!(stopped["PositionTicks"], 30_000_000_i64);
    assert_eq!(stopped["MediaSourceId"], "src-1");

    for request in &requests {
        let authorization = request.header("authorization").expect("authorization");
        assert!(authorization.contains("Token=\"token-abc\""));
    }
}

#[tokio::test]
async fn not_found_and_unauthorized_map_to_distinct_errors() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items/missing",
        MockResponse::text(404, "no such item"),
    );
    server.route("GET", "/Items/denied", MockResponse::text(403, "forbidden"));

    let client = authed_client_for(&server);
    let missing = client
        .item(&user(), &ItemId::new("missing"))
        .await
        .expect_err("404");
    match missing {
        ApiError::NotFound { path } => assert_eq!(path, "/Items/missing"),
        other => panic!("unexpected: {other:?}"),
    }

    let denied = client
        .item(&user(), &ItemId::new("denied"))
        .await
        .expect_err("403");
    assert!(denied.is_auth_failure());
}

#[tokio::test]
async fn a_slow_server_becomes_a_timeout_error() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/System/Info/Public",
        MockResponse::json(200, json!({"ServerName": "slow"})).delay(Duration::from_millis(400)),
    );

    let client = FerrofinClientBuilder::new(server.base_url())
        .timeouts(Duration::from_millis(50), Duration::from_millis(50))
        .build()
        .expect("client");
    let err = client.server_info().await.expect_err("must time out");
    match err {
        ApiError::Timeout { operation } => assert_eq!(operation, "server info"),
        other => panic!("unexpected: {other:?}"),
    }
    assert!(err.is_retryable());
}

#[tokio::test]
async fn a_cross_host_redirect_is_refused() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/System/Info/Public",
        MockResponse::text(302, "")
            .header("Location", "https://evil.example.com/System/Info/Public"),
    );

    let err = client_for(&server)
        .server_info()
        .await
        .expect_err("must refuse the redirect");
    assert!(matches!(err, ApiError::Connectivity { .. }), "{err:?}");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn transport_error_details_do_not_carry_the_request_url() {
    // `reqwest` embeds the full request URL (query string included) in its error text, and that
    // text is kept in `Connectivity.detail`, which can reach a log. The client strips it: an
    // error detail may never echo a search term or a path back to the caller.
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items",
        MockResponse::text(302, "").header("Location", "https://evil.example.com/Items"),
    );
    let err = authed_client_for(&server)
        .items(
            &user(),
            &ItemsQuery::default().search("private search term"),
        )
        .await
        .expect_err("must refuse the redirect");
    match err {
        ApiError::Connectivity { detail, .. } => {
            assert!(!detail.contains("searchTerm"), "{detail}");
            assert!(!detail.contains("127.0.0.1"), "{detail}");
            assert!(!detail.contains("evil.example.com"), "{detail}");
            assert!(!detail.is_empty(), "the cause must survive as text");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test]
async fn image_urls_and_transfer_targets_need_no_network_call() {
    let server = MockServer::start().await;
    let client = authed_client_for(&server);

    let url = client
        .image_url(&ImageRequest::new("mv-1", ImageKind::Backdrop).with_tag("tag-1"))
        .expect("image url");
    assert_eq!(url.path(), "/Items/mv-1/Images/Backdrop/0");
    assert_eq!(url.query(), Some("tag=tag-1"));

    let download = client
        .download_target(&ItemId::new("mv-1"))
        .expect("download target");
    assert_eq!(
        download.url.as_str(),
        format!("{}/Items/mv-1/Download", server.base_url())
    );
    let authorization = download.header("Authorization").expect("authorization");
    assert!(authorization.contains("Token=\"token-abc\""));

    // Building URLs must not hit the network: the download crate performs the transfer.
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn special_features_are_listed_for_an_item() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items/mv-1/SpecialFeatures",
        MockResponse::json(
            200,
            json!([{"Id": "trailer-1", "Name": "Trailer", "Type": "Trailer", "IsFolder": false}]),
        ),
    );
    let features = authed_client_for(&server)
        .special_features(&user(), &ItemId::new("mv-1"))
        .await
        .expect("special features");
    assert_eq!(features.len(), 1);
    assert_eq!(features[0].id.as_str(), "trailer-1");
    assert_eq!(features[0].kind, MediaKind::Unknown);
    let request = server.only_request();
    assert_eq!(request.path, "/Items/mv-1/SpecialFeatures");
    assert_eq!(
        request.query_map().get("userId").map(String::as_str),
        Some("user-1")
    );
}

#[tokio::test]
async fn server_side_path_and_query_are_percent_encoded() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items/weird%2Fid%20with%20space",
        MockResponse::json(200, json!({"Id": "weird/id with space", "Name": "Odd"})),
    );
    let item = authed_client_for(&server)
        .item(&user(), &ItemId::new("weird/id with space"))
        .await
        .expect("item");
    assert_eq!(item.name, "Odd");
    assert_eq!(
        server.only_request().path,
        "/Items/weird%2Fid%20with%20space"
    );
}

#[tokio::test]
async fn auth_session_is_reusable_as_a_token_for_a_new_client() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::json(
            200,
            json!({"AccessToken": "t-1", "User": {"Id": "u-1", "Name": "alice"}}),
        ),
    );
    server.route(
        "GET",
        "/Items",
        MockResponse::json(
            200,
            json!({"Items": [], "TotalRecordCount": 0, "StartIndex": 0}),
        ),
    );

    let login_client = client_for(&server);
    let AuthSession { token, user_id, .. } = login_client
        .authenticate("alice", &Password::new("pw"))
        .await
        .expect("login");
    let client = login_client.with_token(token);

    let page = client
        .items(&user_id, &ItemsQuery::default())
        .await
        .expect("items");
    assert!(page.is_empty());
    assert!(!page.has_more());

    let items_request = server.last_request_to("/Items").expect("items request");
    assert!(items_request
        .header("authorization")
        .expect("authorization")
        .contains("Token=\"t-1\""));
}

// -------------------------------------------------------------------------------------------
// Query-aware routing, sequencing: the behaviours the path-only fixture could not express.
// -------------------------------------------------------------------------------------------

/// One page of the `/Items` result with `count` items starting at `start_index`.
fn items_page(start_index: u32, count: u32, total: u32) -> serde_json::Value {
    let items: Vec<serde_json::Value> = (0..count)
        .map(|offset| {
            json!({
                "Id": format!("item-{}", start_index + offset),
                "Name": format!("Movie {}", start_index + offset),
                "Type": "Movie"
            })
        })
        .collect();
    json!({ "Items": items, "TotalRecordCount": total, "StartIndex": start_index })
}

#[tokio::test]
async fn query_aware_routes_serve_two_pages_of_the_same_endpoint() {
    let server = MockServer::start().await;
    server
        .route_query(
            "GET",
            "/Items",
            QueryMatch::param("startIndex", "0"),
            MockResponse::json(200, items_page(0, 60, 65)),
        )
        .route_query(
            "GET",
            "/Items",
            QueryMatch::param("startIndex", "60"),
            MockResponse::json(200, items_page(60, 5, 65)),
        );

    let client = authed_client_for(&server);
    let first = client
        .items(&user(), &ItemsQuery::in_parent("lib-1").page(0, 60))
        .await
        .expect("page 1");
    assert_eq!(first.len(), 60);
    assert_eq!(first.items[0].id.as_str(), "item-0");
    assert!(first.has_more());

    let second_query = first.next_page_query(&ItemsQuery::in_parent("lib-1").page(0, 60));
    let second = client
        .items(&user(), &second_query.expect("next page query"))
        .await
        .expect("page 2");
    assert_eq!(second.len(), 5, "the second page is a different route");
    assert_eq!(second.items[0].id.as_str(), "item-60");
    assert!(!second.has_more());
    assert_ne!(first.items[0].id, second.items[0].id);

    let start_indexes: Vec<String> = server
        .requests_to("/Items")
        .iter()
        .map(|request| request.query_param("startIndex").unwrap_or_default())
        .collect();
    assert_eq!(start_indexes, vec!["0".to_owned(), "60".to_owned()]);
}

#[tokio::test]
async fn an_expired_token_is_reported_once_and_never_retried() {
    let server = MockServer::start().await;
    server.route_sequence(
        "GET",
        "/UserViews",
        vec![
            MockResponse::text(401, "token expired"),
            MockResponse::json(200, json!({ "Items": [], "TotalRecordCount": 0 })),
        ],
    );

    let client = authed_client_for(&server);
    let err = client.user_views(&user()).await.expect_err("expired token");
    assert!(err.is_auth_failure(), "{err:?}");
    assert!(!err.is_retryable());
    assert_eq!(
        err.user_message(),
        "Your session has expired. Sign in again."
    );

    // One request, not a loop: the client never re-sends a 401 with the same token. The scripted
    // `200` is therefore still waiting, which is what makes the next call succeed.
    assert_eq!(server.requests_to("/UserViews").len(), 1);

    let libraries = client
        .user_views(&user())
        .await
        .expect("the second response is a success");
    assert!(libraries.is_empty());
    assert_eq!(server.requests_to("/UserViews").len(), 2);
}

#[tokio::test]
async fn a_truncated_body_is_a_connectivity_error_not_a_silent_empty_page() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items",
        MockResponse::json(200, items_page(0, 60, 65))
            .declared_length(64 * 1024)
            .abort_after(200),
    );

    let err = authed_client_for(&server)
        .items(&user(), &ItemsQuery::in_parent("lib-1"))
        .await
        .expect_err("a short body must not be read as a page");
    match &err {
        ApiError::Connectivity { operation, detail } => {
            assert_eq!(*operation, "items");
            assert!(!detail.is_empty());
            assert!(!detail.contains("127.0.0.1"), "{detail}");
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert!(err.is_retryable(), "a truncated body is worth retrying");
}

#[tokio::test]
async fn a_body_delimited_by_the_connection_close_is_decoded_normally() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items",
        MockResponse::json(200, items_page(0, 2, 2)).without_content_length(),
    );

    let page = authed_client_for(&server)
        .items(&user(), &ItemsQuery::in_parent("lib-1"))
        .await
        .expect("close-delimited body");
    assert_eq!(page.len(), 2);
    assert_eq!(page.total_record_count, Some(2));
}

#[tokio::test]
async fn a_foreign_redirect_is_refused_and_never_carries_the_token_off_host() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items",
        MockResponse::redirect(302, "https://evil.example.com/Items?startIndex=0"),
    );

    let err = authed_client_for(&server)
        .items(&user(), &ItemsQuery::in_parent("lib-1"))
        .await
        .expect_err("a cross-host redirect must be refused");

    // The redirect was not followed: exactly one request reached the configured host.
    assert_eq!(server.request_count(), 1);
    let attempt = server.only_request();
    assert!(attempt
        .header("authorization")
        .expect("authorization")
        .contains("Token=\"token-abc\""));
    assert!(!attempt.query.contains("token-abc"));

    // Nothing the caller can log or render repeats the token or the foreign host.
    let rendered = format!("{err:?} {err} {}", err.user_message());
    for forbidden in ["token-abc", "evil.example.com", "Authorization"] {
        assert!(!rendered.contains(forbidden), "{forbidden} in {rendered}");
    }
    match err {
        ApiError::Connectivity { operation, detail } => {
            assert_eq!(operation, "items");
            assert!(!detail.is_empty(), "the transport cause must survive");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test]
async fn a_500_html_error_page_becomes_a_server_error_without_markup_in_the_ui() {
    let server = MockServer::start().await;
    server.route(
        "GET",
        "/Items",
        MockResponse::html(500, "<html><body><h1>502 Bad Gateway</h1></body></html>"),
    );

    let err = authed_client_for(&server)
        .items(&user(), &ItemsQuery::in_parent("lib-1"))
        .await
        .expect_err("500");
    match &err {
        ApiError::ServerError { status, message } => {
            assert_eq!(*status, 500);
            assert!(!message.contains('\n'), "the body is collapsed to one line");
        }
        other => panic!("unexpected: {other:?}"),
    }
    let ui = err.user_message();
    assert!(ui.contains("server"), "{ui}");
    assert!(!ui.contains('<'), "markup must never reach the UI: {ui}");
    assert!(err.is_retryable());
}
