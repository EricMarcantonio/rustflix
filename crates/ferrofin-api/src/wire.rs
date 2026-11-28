//! Serde models that mirror the Jellyfin JSON contract field for field.
//!
//! These types exist only so the API crate can decode responses; the rest of the application
//! never sees them (ADR-0002). Rules:
//!
//! * `#[serde(rename_all = "PascalCase")]` reproduces the wire casing exactly.
//! * Every struct is `#[serde(default)]`-tolerant: a missing field degrades to `None`/empty
//!   rather than failing the whole response, and unknown fields are ignored by Serde.
//! * No enum types for server enums: those are decoded as `Option<String>` and mapped with the
//!   domain `parse` helpers, so a new server-side value degrades to `Unknown`.
//!
//! Field lists are taken from the vendored Jellyfin 10.11.8 OpenAPI schema (see
//! `ENDPOINTS.md`); only the fields the client actually consumes are modelled.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// `GET /System/Info/Public` -> `PublicSystemInfo`.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PublicSystemInfo {
    pub local_address: Option<String>,
    pub server_name: Option<String>,
    pub version: Option<String>,
    pub product_name: Option<String>,
    pub operating_system: Option<String>,
    pub id: Option<String>,
    pub startup_wizard_completed: Option<bool>,
}

impl fmt::Debug for PublicSystemInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublicSystemInfo")
            .field("server_name", &self.server_name)
            .field("version", &self.version)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Request body of `POST /Users/AuthenticateByName` (`AuthenticateUserByName`).
#[derive(Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AuthenticateUserByName {
    pub username: String,
    pub pw: String,
}

impl AuthenticateUserByName {
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            pw: password.into(),
        }
    }
}

impl fmt::Debug for AuthenticateUserByName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthenticateUserByName")
            .field("username", &self.username)
            .field("pw", &"<redacted>")
            .finish()
    }
}

/// `POST /Users/AuthenticateByName` -> `AuthenticationResult`.
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AuthenticationResult {
    pub user: Option<UserDto>,
    pub access_token: Option<String>,
    pub server_id: Option<String>,
}

impl fmt::Debug for AuthenticationResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthenticationResult")
            .field("user", &self.user)
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "<redacted>"),
            )
            .field("server_id", &self.server_id)
            .finish()
    }
}

/// `UserDto` (subset).
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserDto {
    pub id: Option<String>,
    pub name: Option<String>,
    pub server_id: Option<String>,
    pub primary_image_tag: Option<String>,
    pub has_password: Option<bool>,
}

impl fmt::Debug for UserDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserDto")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// `BaseItemDtoQueryResult`: the paged envelope used by `/Items`, `/UserViews`,
/// `/UserItems/Resume`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct BaseItemDtoQueryResult {
    pub items: Vec<BaseItemDto>,
    pub total_record_count: Option<u32>,
    pub start_index: Option<u32>,
}

/// `BaseItemDto` (subset used by the UI, downloads and playback).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct BaseItemDto {
    pub id: Option<String>,
    pub name: Option<String>,
    /// `Type` (Jellyfin `BaseItemKind`), kept as a string so unknown kinds degrade.
    #[serde(rename = "Type")]
    pub item_type: Option<String>,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    pub run_time_ticks: Option<i64>,
    pub community_rating: Option<f32>,
    pub official_rating: Option<String>,
    pub parent_id: Option<String>,
    pub series_id: Option<String>,
    pub season_id: Option<String>,
    pub series_name: Option<String>,
    pub season_name: Option<String>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub image_tags: HashMap<String, String>,
    pub backdrop_image_tags: Vec<String>,
    pub user_data: Option<UserItemDataDto>,
    pub is_folder: Option<bool>,
    /// `CollectionType` on library views (`movies`, `tvshows`, …).
    pub collection_type: Option<String>,
    pub media_sources: Vec<MediaSourceInfo>,
    pub media_streams: Vec<MediaStream>,
}

/// `UserItemDataDto` (subset).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserItemDataDto {
    pub played_percentage: Option<f64>,
    pub unplayed_item_count: Option<i32>,
    pub playback_position_ticks: Option<i64>,
    pub play_count: Option<i32>,
    pub is_favorite: Option<bool>,
    pub played: Option<bool>,
    pub last_played_date: Option<String>,
}

/// `MediaSourceInfo` (subset).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSourceInfo {
    pub id: Option<String>,
    pub name: Option<String>,
    pub container: Option<String>,
    pub size: Option<i64>,
    pub bitrate: Option<i64>,
    pub run_time_ticks: Option<i64>,
    pub supports_direct_play: bool,
    pub supports_direct_stream: bool,
    pub supports_transcoding: bool,
    pub transcoding_url: Option<String>,
    pub path: Option<String>,
    pub protocol: Option<String>,
    pub etag: Option<String>,
    pub required_http_headers: HashMap<String, String>,
    pub media_streams: Vec<MediaStream>,
}

/// `MediaStream` (subset).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaStream {
    /// `Index` is required by the contract; modelled as `Option` so a malformed stream can be
    /// skipped instead of fabricating index `0`.
    pub index: Option<i32>,
    /// `Type` (Jellyfin `MediaStreamType`), kept as a string so unknown kinds degrade.
    #[serde(rename = "Type")]
    pub stream_type: Option<String>,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub display_title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub channels: Option<i32>,
    pub bit_rate: Option<i64>,
    pub sample_rate: Option<i32>,
    pub video_range: Option<String>,
    pub video_range_type: Option<String>,
}

/// `POST /Items/{itemId}/PlaybackInfo` body (`PlaybackInfoDto`, subset).
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlaybackInfoRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_streaming_bitrate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_time_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_direct_play: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_direct_stream: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_transcoding: Option<bool>,
}

/// `POST /Items/{itemId}/PlaybackInfo` response (`PlaybackInfoResponse`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlaybackInfoResponse {
    pub media_sources: Vec<MediaSourceInfo>,
    pub play_session_id: Option<String>,
    pub error_code: Option<String>,
}

/// Body of `POST /Sessions/Playing` (`PlaybackStartInfo`, subset).
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlaybackStartInfo {
    pub item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_seek: Option<bool>,
}

/// Body of `POST /Sessions/Playing/Progress` (`PlaybackProgressInfo`, subset).
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlaybackProgressInfo {
    pub item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_level: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_seek: Option<bool>,
}

/// Body of `POST /Sessions/Playing/Stopped` (`PlaybackStopInfo`, subset).
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlaybackStopInfo {
    pub item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pascal_case_field_names_match_the_contract() {
        let request = PlaybackInfoRequest {
            user_id: Some("u".into()),
            start_time_ticks: Some(42),
            max_streaming_bitrate: Some(8_000_000),
            ..PlaybackInfoRequest::default()
        };
        let json = serde_json::to_value(&request).expect("serialise");
        assert_eq!(json["UserId"], "u");
        assert_eq!(json["StartTimeTicks"], 42);
        assert_eq!(json["MaxStreamingBitrate"], 8_000_000);
        assert!(json.get("AudioStreamIndex").is_none());

        let body = serde_json::to_value(AuthenticateUserByName::new("alice", "secret")).unwrap();
        assert_eq!(body["Username"], "alice");
        assert_eq!(body["Pw"], "secret");
        assert!(
            !format!("{:?}", AuthenticateUserByName::new("alice", "secret")).contains("secret")
        );
    }

    #[test]
    fn unknown_fields_and_missing_optionals_do_not_fail() {
        let raw = r#"{
            "Items": [{"Id": "abc", "Name": "Movie", "Type": "Movie", "UnknownFutureField": 3}],
            "TotalRecordCount": 1,
            "StartIndex": 0,
            "Extra": "ignored"
        }"#;
        let result: BaseItemDtoQueryResult = serde_json::from_str(raw).expect("decode");
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].id.as_deref(), Some("abc"));
        assert_eq!(result.items[0].item_type.as_deref(), Some("Movie"));
        assert_eq!(result.total_record_count, Some(1));
        assert!(result.items[0].overview.is_none());
    }

    #[test]
    fn empty_objects_decode_to_defaults() {
        let info: PublicSystemInfo = serde_json::from_str("{}").expect("decode");
        assert!(info.server_name.is_none());
        let dto: BaseItemDto = serde_json::from_str("{}").expect("decode");
        assert!(dto.id.is_none());
        assert!(!dto.is_folder.unwrap_or(false));
        let source: MediaSourceInfo = serde_json::from_str("{}").expect("decode");
        assert!(!source.supports_direct_play);
    }

    #[test]
    fn auth_result_debug_redacts_the_token() {
        let raw = r#"{"AccessToken": "token-value", "ServerId": "srv", "User": {"Id": "u1", "Name": "alice"}}"#;
        let result: AuthenticationResult = serde_json::from_str(raw).expect("decode");
        let rendered = format!("{result:?}");
        assert!(!rendered.contains("token-value"));
        assert!(rendered.contains("alice"));
        assert_eq!(result.access_token.as_deref(), Some("token-value"));
    }

    #[test]
    fn media_stream_type_keeps_raw_string() {
        let raw = r#"{"Index": 2, "Type": "EmbeddedImage", "Codec": "mjpeg"}"#;
        let stream: MediaStream = serde_json::from_str(raw).expect("decode");
        assert_eq!(stream.stream_type.as_deref(), Some("EmbeddedImage"));
        assert_eq!(stream.index, Some(2));
    }
}
