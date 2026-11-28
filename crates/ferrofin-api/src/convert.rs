//! Wire -> domain conversion.
//!
//! The API crate is the only crate that knows both shapes (ADR-0002). Conversion is total and
//! lossy by design: fields the domain does not model are dropped, unknown enum values become
//! `Unknown`, and anything the contract marks as optional stays `Option` instead of being
//! replaced by a made-up value.

use rustflix_domain::{
    MediaItem, MediaKind, MediaSource, MediaStream, MediaStreamKind, ServerInfo, UserItemData,
};

use crate::wire;

/// Converts one `BaseItemDto`. Returns `None` when the payload has no `Id`, because an item
/// without an id cannot be opened, played or downloaded.
pub fn media_item(dto: &wire::BaseItemDto) -> Option<MediaItem> {
    let id = dto.id.as_deref().filter(|id| !id.is_empty())?;
    let kind = MediaKind::parse(dto.item_type.as_deref().unwrap_or_default());
    let mut item = MediaItem::new(id, dto.name.clone().unwrap_or_default(), kind);
    item.overview = dto.overview.clone();
    item.production_year = dto.production_year;
    item.run_time_ticks = dto.run_time_ticks;
    item.community_rating = dto.community_rating;
    item.official_rating = dto.official_rating.clone();
    item.parent_id = dto.parent_id.as_deref().map(Into::into);
    item.series_id = dto.series_id.as_deref().map(Into::into);
    item.season_id = dto.season_id.as_deref().map(Into::into);
    item.series_name = dto.series_name.clone();
    item.season_name = dto.season_name.clone();
    item.index_number = dto.index_number;
    item.parent_index_number = dto.parent_index_number;
    item.primary_image_tag = dto.image_tags.get("Primary").cloned();
    item.backdrop_image_tags = dto.backdrop_image_tags.clone();
    item.user_data = dto
        .user_data
        .as_ref()
        .map(user_item_data)
        .unwrap_or_default();
    item.is_folder = dto.is_folder.unwrap_or_else(|| kind.is_container());
    item.collection_type = dto.collection_type.clone();
    item.media_sources = media_sources(&dto.media_sources);
    Some(item)
}

/// Converts a list, dropping entries the contract cannot describe (no `Id`).
pub fn media_items(items: &[wire::BaseItemDto]) -> Vec<MediaItem> {
    items.iter().filter_map(media_item).collect()
}

pub fn user_item_data(dto: &wire::UserItemDataDto) -> UserItemData {
    UserItemData {
        played: dto.played.unwrap_or(false),
        favorite: dto.is_favorite.unwrap_or(false),
        playback_position_ticks: dto.playback_position_ticks.unwrap_or_default(),
        played_percentage: dto.played_percentage,
        unplayed_item_count: dto.unplayed_item_count,
    }
}

pub fn media_sources(sources: &[wire::MediaSourceInfo]) -> Vec<MediaSource> {
    sources.iter().filter_map(media_source).collect()
}

/// Converts one `MediaSourceInfo`. The server's `Id` identifies the rendition in playback and
/// download requests; a source without one (or without a name to fall back to) is unusable and
/// is dropped.
pub fn media_source(source: &wire::MediaSourceInfo) -> Option<MediaSource> {
    let id = source
        .id
        .clone()
        .or_else(|| source.name.clone())
        .filter(|id| !id.is_empty())?;
    let mut converted = MediaSource::new(id);
    converted.name = source.name.clone();
    converted.container = source.container.clone();
    converted.size_bytes = source.size.and_then(|size| u64::try_from(size).ok());
    converted.bitrate = source
        .bitrate
        .and_then(|bitrate| u64::try_from(bitrate).ok());
    converted.supports_direct_play = source.supports_direct_play;
    converted.supports_direct_stream = source.supports_direct_stream;
    converted.supports_transcoding = source.supports_transcoding;
    converted.transcoding_url = source.transcoding_url.clone();
    // `MediaSourceInfo` has no direct-stream URL field: Jellyfin builds the static URL client
    // side from the item id (`/Videos/{id}/stream?static=true`). The client exposes that
    // through `FerrofinClient::stream_url`/`stream_target` rather than inventing a domain value.
    converted.direct_stream_url = None;
    converted.streams = source
        .media_streams
        .iter()
        .filter_map(media_stream)
        .collect();
    converted.is_local = false;
    Some(converted)
}

/// Converts one `MediaStream`. A stream without an `Index` cannot be selected in playback, so
/// it is dropped rather than assigned a fabricated index.
pub fn media_stream(stream: &wire::MediaStream) -> Option<MediaStream> {
    let index = stream.index?;
    let kind = MediaStreamKind::parse(stream.stream_type.as_deref().unwrap_or_default());
    let mut converted = MediaStream::new(index, kind);
    converted.codec = stream.codec.clone();
    converted.language = stream.language.clone();
    converted.title = stream
        .title
        .clone()
        .or_else(|| stream.display_title.clone());
    converted.is_default = stream.is_default;
    converted.is_forced = stream.is_forced;
    converted.is_external = stream.is_external;
    converted.width = stream.width.and_then(|width| u32::try_from(width).ok());
    converted.height = stream.height.and_then(|height| u32::try_from(height).ok());
    converted.channels = stream
        .channels
        .and_then(|channels| u32::try_from(channels).ok());
    converted.video_range = stream
        .video_range
        .clone()
        .or_else(|| stream.video_range_type.clone());
    Some(converted)
}

/// `PublicSystemInfo` -> the domain's `ServerInfo`.
pub fn server_info(info: &wire::PublicSystemInfo) -> ServerInfo {
    ServerInfo {
        name: info.server_name.clone().unwrap_or_default(),
        version: info.version.clone().unwrap_or_default(),
        server_id: info.id.clone(),
        operating_system: info.operating_system.clone(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn dto(raw: serde_json::Value) -> wire::BaseItemDto {
        serde_json::from_value(raw).expect("decode dto")
    }

    #[test]
    fn episode_conversion_preserves_presentation_fields() {
        let item = media_item(&dto(json!({
            "Id": "ep-1",
            "Name": "Pilot",
            "Type": "Episode",
            "Overview": "First one",
            "ProductionYear": 2019,
            "RunTimeTicks": 27_000_000_000_i64,
            "CommunityRating": 8.5,
            "OfficialRating": "TV-14",
            "ParentId": "season-1",
            "SeriesId": "series-1",
            "SeasonId": "season-1",
            "SeriesName": "Show",
            "SeasonName": "Season 1",
            "IndexNumber": 1,
            "ParentIndexNumber": 1,
            "ImageTags": { "Primary": "tag-primary" },
            "BackdropImageTags": ["bd-1", "bd-2"],
            "IsFolder": false,
            "UserData": {
                "Played": true,
                "IsFavorite": true,
                "PlaybackPositionTicks": 100,
                "PlayedPercentage": 12.5,
                "UnplayedItemCount": 3
            }
        })))
        .expect("item");

        assert_eq!(item.id.as_str(), "ep-1");
        assert_eq!(item.kind, MediaKind::Episode);
        assert_eq!(item.overview.as_deref(), Some("First one"));
        assert_eq!(item.production_year, Some(2019));
        assert_eq!(item.run_time_ticks, Some(27_000_000_000));
        assert_eq!(item.community_rating, Some(8.5));
        assert_eq!(item.series_id.as_ref().map(AsRef::as_ref), Some("series-1"));
        assert_eq!(item.index_number, Some(1));
        assert_eq!(item.primary_image_tag.as_deref(), Some("tag-primary"));
        assert_eq!(item.backdrop_image_tags.len(), 2);
        assert!(item.user_data.played);
        assert!(item.user_data.favorite);
        assert_eq!(item.user_data.playback_position_ticks, 100);
        assert_eq!(item.user_data.played_percentage, Some(12.5));
        assert_eq!(item.user_data.unplayed_item_count, Some(3));
        assert!(!item.is_folder);
        assert_eq!(item.episode_label().as_deref(), Some("S1E1"));
    }

    #[test]
    fn missing_optionals_stay_none_and_unknown_kinds_degrade() {
        let item = media_item(&dto(json!({
            "Id": "x-1",
            "Name": "Mystery",
            "Type": "SomethingNewFromTheServer"
        })))
        .expect("item");
        assert_eq!(item.kind, MediaKind::Unknown);
        assert!(item.overview.is_none());
        assert!(item.run_time_ticks.is_none());
        assert!(item.primary_image_tag.is_none());
        assert!(!item.user_data.played);
        assert!(!item.is_folder);
    }

    #[test]
    fn items_without_ids_are_dropped_not_fabricated() {
        assert!(media_item(&dto(json!({"Name": "no id"}))).is_none());
        let items = media_items(&[
            dto(json!({"Id": "a", "Name": "A", "Type": "Movie"})),
            dto(json!({"Name": "no id"})),
        ]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id.as_str(), "a");
    }

    #[test]
    fn folder_defaults_follow_the_kind() {
        let series =
            media_item(&dto(json!({"Id": "s", "Name": "Show", "Type": "Series"}))).expect("item");
        assert!(series.is_folder);
        let movie =
            media_item(&dto(json!({"Id": "m", "Name": "Movie", "Type": "Movie"}))).expect("item");
        assert!(!movie.is_folder);
    }

    #[test]
    fn playback_info_converts_sources_and_streams() {
        let response: wire::PlaybackInfoResponse = serde_json::from_value(json!({
            "PlaySessionId": "session-1",
            "MediaSources": [{
                "Id": "src-1",
                "Name": "1080p",
                "Container": "mkv",
                "Size": 4_000_000_000_i64,
                "Bitrate": 8_000_000_i64,
                "SupportsDirectPlay": true,
                "SupportsDirectStream": true,
                "SupportsTranscoding": true,
                "TranscodingUrl": "/videos/1/master.m3u8?MediaSourceId=src-1",
                "MediaStreams": [
                    {"Index": 0, "Type": "Video", "Codec": "hevc", "Width": 1920, "Height": 1080, "VideoRange": "HDR10"},
                    {"Index": 1, "Type": "Audio", "Codec": "eac3", "Channels": 6, "IsDefault": true, "Language": "eng"},
                    {"Index": 2, "Type": "Subtitle", "Codec": "subrip", "IsExternal": true, "IsForced": false},
                    {"Type": "Audio", "Codec": "aac"}
                ]
            }]
        }))
        .expect("playback info");

        let sources = media_sources(&response.media_sources);
        assert_eq!(sources.len(), 1);
        let source = &sources[0];
        assert_eq!(source.id, "src-1");
        assert_eq!(source.container.as_deref(), Some("mkv"));
        assert_eq!(source.size_bytes, Some(4_000_000_000));
        assert_eq!(source.bitrate, Some(8_000_000));
        assert!(source.supports_direct_play);
        assert!(source.supports_transcoding);
        assert_eq!(
            source.transcoding_url.as_deref(),
            Some("/videos/1/master.m3u8?MediaSourceId=src-1")
        );
        assert!(source.direct_stream_url.is_none());
        // The index-less stream is dropped, not given index 0.
        assert_eq!(source.streams.len(), 3);
        let video = source.video_stream().expect("video");
        assert_eq!(video.width, Some(1920));
        assert!(video.is_hdr());
        assert_eq!(video.kind, MediaStreamKind::Video);
        assert_eq!(source.default_audio_index(), Some(1));
        assert!(source.default_subtitle_index().is_none());
        assert_eq!(response.play_session_id.as_deref(), Some("session-1"));
    }

    #[test]
    fn source_without_identifier_is_dropped() {
        let source: wire::MediaSourceInfo =
            serde_json::from_value(json!({"Container": "mkv"})).expect("source");
        assert!(media_source(&source).is_none());
        let named: wire::MediaSourceInfo =
            serde_json::from_value(json!({"Name": "Fallback"})).expect("source");
        assert_eq!(media_source(&named).expect("source").id, "Fallback");
    }

    #[test]
    fn server_info_conversion() {
        let info: wire::PublicSystemInfo = serde_json::from_value(json!({
            "ServerName": "Ferrofin",
            "Version": "10.11.8",
            "Id": "server-uuid",
            "OperatingSystem": "Linux"
        }))
        .expect("info");
        let converted = server_info(&info);
        assert_eq!(converted.name, "Ferrofin");
        assert_eq!(converted.version, "10.11.8");
        assert_eq!(converted.server_id.as_deref(), Some("server-uuid"));
        assert_eq!(converted.display_label(), "Ferrofin 10.11.8");

        let empty = server_info(&wire::PublicSystemInfo::default());
        assert_eq!(empty.display_label(), "Unknown server");
    }
}
