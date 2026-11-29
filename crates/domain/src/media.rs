//! Media catalogue types shared by every consumer (UI, cache, downloads, playback).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::ItemId;
use crate::time::Ticks;

/// Kind of catalogue entry. Unknown server kinds degrade to [`MediaKind::Unknown`] instead of
/// failing a whole response.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum MediaKind {
    Movie,
    Series,
    Season,
    Episode,
    Collection,
    Folder,
    #[default]
    Unknown,
}

impl MediaKind {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "Movie" => Self::Movie,
            "Series" => Self::Series,
            "Season" => Self::Season,
            "Episode" => Self::Episode,
            "BoxSet" | "Collection" => Self::Collection,
            "Folder" | "CollectionFolder" | "UserView" => Self::Folder,
            _ => Self::Unknown,
        }
    }

    /// Whether items of this kind can be played directly.
    pub fn is_playable(self) -> bool {
        matches!(self, Self::Movie | Self::Episode)
    }

    /// Whether items of this kind contain other items.
    pub fn is_container(self) -> bool {
        matches!(
            self,
            Self::Series | Self::Season | Self::Collection | Self::Folder
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "Movie",
            Self::Series => "Series",
            Self::Season => "Season",
            Self::Episode => "Episode",
            Self::Collection => "BoxSet",
            Self::Folder => "Folder",
            Self::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for MediaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Artwork flavours the server can expose per item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum ImageKind {
    Primary,
    Backdrop,
    Logo,
    Thumb,
    Banner,
}

impl ImageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "Primary",
            Self::Backdrop => "Backdrop",
            Self::Logo => "Logo",
            Self::Thumb => "Thumb",
            Self::Banner => "Banner",
        }
    }
}

/// Per-user state attached to an item (watched/favourite/resume).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UserItemData {
    pub played: bool,
    pub favorite: bool,
    pub playback_position_ticks: Ticks,
    /// Server-provided completion percentage; preferred over local derivation when present.
    pub played_percentage: Option<f64>,
    pub unplayed_item_count: Option<i32>,
}

/// A catalogue entry. `media_sources` is only populated for detail responses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: ItemId,
    pub name: String,
    pub kind: MediaKind,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    pub run_time_ticks: Option<Ticks>,
    pub community_rating: Option<f32>,
    pub official_rating: Option<String>,
    pub parent_id: Option<ItemId>,
    pub series_id: Option<ItemId>,
    pub season_id: Option<ItemId>,
    pub series_name: Option<String>,
    pub season_name: Option<String>,
    /// 1-based episode number inside its season.
    pub index_number: Option<i32>,
    /// 1-based season number inside its series.
    pub parent_index_number: Option<i32>,
    pub primary_image_tag: Option<String>,
    pub backdrop_image_tags: Vec<String>,
    pub user_data: UserItemData,
    pub is_folder: bool,
    /// `CollectionType` for library views (`movies`, `tvshows`, …). `None` for ordinary items.
    #[serde(default)]
    pub collection_type: Option<String>,
    #[serde(default)]
    pub media_sources: Vec<MediaSource>,
}

impl MediaItem {
    pub fn new(id: impl Into<ItemId>, name: impl Into<String>, kind: MediaKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            overview: None,
            production_year: None,
            run_time_ticks: None,
            community_rating: None,
            official_rating: None,
            parent_id: None,
            series_id: None,
            season_id: None,
            series_name: None,
            season_name: None,
            index_number: None,
            parent_index_number: None,
            primary_image_tag: None,
            backdrop_image_tags: Vec::new(),
            user_data: UserItemData::default(),
            is_folder: kind.is_container(),
            collection_type: None,
            media_sources: Vec::new(),
        }
    }

    /// Season/episode label such as `S1E4`, when the server reported index numbers.
    pub fn episode_label(&self) -> Option<String> {
        format_episode_label(self.parent_index_number, self.index_number)
    }

    /// Resume progress in `0.0..=1.0`, or `None` when nothing has been watched.
    pub fn progress_fraction(&self) -> Option<f32> {
        if let Some(percentage) = self.user_data.played_percentage {
            if percentage > 0.0 {
                return Some((percentage / 100.0).clamp(0.0, 1.0) as f32);
            }
        }
        let position = self.user_data.playback_position_ticks;
        let runtime = self.run_time_ticks?;
        if position <= 0 || runtime <= 0 {
            return None;
        }
        Some((position as f64 / runtime as f64).clamp(0.0, 1.0) as f32)
    }

    /// Secondary line for cards: `2021 · 1h 42m` / `S2E5 · 45m`.
    pub fn subtitle_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(label) = self.episode_label() {
            parts.push(label);
        }
        if let Some(year) = self.production_year {
            parts.push(year.to_string());
        }
        if let Some(runtime) = self.run_time_ticks.filter(|ticks| *ticks > 0) {
            parts.push(crate::time::format_runtime(runtime));
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum MediaStreamKind {
    Video,
    Audio,
    Subtitle,
    #[default]
    Unknown,
}

impl MediaStreamKind {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "Video" => Self::Video,
            "Audio" => Self::Audio,
            "Subtitle" => Self::Subtitle,
            _ => Self::Unknown,
        }
    }
}

/// One elementary stream inside a media source. `index` is the server-side stream index that
/// must be echoed back when selecting a track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaStream {
    pub index: i32,
    pub kind: MediaStreamKind,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub channels: Option<u32>,
    pub video_range: Option<String>,
}

impl MediaStream {
    pub fn new(index: i32, kind: MediaStreamKind) -> Self {
        Self {
            index,
            kind,
            codec: None,
            language: None,
            title: None,
            is_default: false,
            is_forced: false,
            is_external: false,
            width: None,
            height: None,
            channels: None,
            video_range: None,
        }
    }

    /// Human label used by track menus: `English · AAC · Stereo · Default`.
    pub fn display_title(&self) -> String {
        let mut parts = Vec::new();
        if let Some(title) = self.title.as_deref().filter(|t| !t.trim().is_empty()) {
            parts.push(title.to_owned());
        }
        if let Some(language) = self.language.as_deref().filter(|l| !l.trim().is_empty()) {
            parts.push(language.to_owned());
        }
        if let Some(codec) = self.codec.as_deref().filter(|c| !c.trim().is_empty()) {
            parts.push(codec.to_uppercase());
        }
        if let Some(channels) = self.channels {
            parts.push(match channels {
                1 => "Mono".to_owned(),
                2 => "Stereo".to_owned(),
                6 => "5.1".to_owned(),
                8 => "7.1".to_owned(),
                other => format!("{other} ch"),
            });
        }
        if self.is_default {
            parts.push("Default".to_owned());
        }
        if self.is_forced {
            parts.push("Forced".to_owned());
        }
        if self.is_external {
            parts.push("External".to_owned());
        }
        if parts.is_empty() {
            format!("{:?} {}", self.kind, self.index)
        } else {
            parts.join(" · ")
        }
    }

    pub fn is_hdr(&self) -> bool {
        self.video_range
            .as_deref()
            .is_some_and(|range| !range.eq_ignore_ascii_case("SDR"))
    }
}

/// A playable rendition of an item as described by the server's playback info.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaSource {
    pub id: String,
    pub name: Option<String>,
    pub container: Option<String>,
    pub size_bytes: Option<u64>,
    pub bitrate: Option<u64>,
    pub supports_direct_play: bool,
    pub supports_direct_stream: bool,
    pub supports_transcoding: bool,
    pub direct_stream_url: Option<String>,
    pub transcoding_url: Option<String>,
    pub streams: Vec<MediaStream>,
    /// True when the source lives on the client (already downloaded).
    pub is_local: bool,
}

impl MediaSource {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: None,
            container: None,
            size_bytes: None,
            bitrate: None,
            supports_direct_play: true,
            supports_direct_stream: true,
            supports_transcoding: false,
            direct_stream_url: None,
            transcoding_url: None,
            streams: Vec::new(),
            is_local: false,
        }
    }

    pub fn streams_of(&self, kind: MediaStreamKind) -> impl Iterator<Item = &MediaStream> {
        self.streams.iter().filter(move |s| s.kind == kind)
    }

    pub fn video_stream(&self) -> Option<&MediaStream> {
        self.streams_of(MediaStreamKind::Video).next()
    }

    pub fn audio_streams(&self) -> Vec<&MediaStream> {
        self.streams_of(MediaStreamKind::Audio).collect()
    }

    pub fn subtitle_streams(&self) -> Vec<&MediaStream> {
        self.streams_of(MediaStreamKind::Subtitle).collect()
    }

    pub fn default_audio_index(&self) -> Option<i32> {
        self.streams_of(MediaStreamKind::Audio)
            .find(|stream| stream.is_default)
            .or_else(|| self.streams_of(MediaStreamKind::Audio).next())
            .map(|stream| stream.index)
    }

    pub fn default_subtitle_index(&self) -> Option<i32> {
        self.streams_of(MediaStreamKind::Subtitle)
            .find(|stream| stream.is_default && !stream.is_forced)
            .map(|stream| stream.index)
    }
}

/// `S1E4`-style label from server index numbers, shared by every item type that shows one.
///
/// `None` means the server reported neither number, so there is nothing honest to render.
pub(crate) fn format_episode_label(
    parent_index_number: Option<i32>,
    index_number: Option<i32>,
) -> Option<String> {
    match (parent_index_number, index_number) {
        (Some(season), Some(episode)) => Some(format!("S{season}E{episode}")),
        (None, Some(episode)) => Some(format!("E{episode}")),
        (Some(season), None) => Some(format!("S{season}")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_kinds_degrade() {
        assert_eq!(MediaKind::parse("Video"), MediaKind::Unknown);
        assert_eq!(MediaKind::parse("BoxSet"), MediaKind::Collection);
        assert_eq!(MediaKind::parse("UserView"), MediaKind::Folder);
        assert!(MediaKind::Episode.is_playable());
        assert!(!MediaKind::Series.is_playable());
    }

    #[test]
    fn progress_prefers_server_percentage_and_clamps() {
        let mut item = MediaItem::new("a", "Movie", MediaKind::Movie);
        assert_eq!(item.progress_fraction(), None);
        item.run_time_ticks = Some(100 * crate::time::TICKS_PER_SECOND);
        item.user_data.playback_position_ticks = 25 * crate::time::TICKS_PER_SECOND;
        assert_eq!(item.progress_fraction(), Some(0.25));
        item.user_data.played_percentage = Some(250.0);
        assert_eq!(item.progress_fraction(), Some(1.0));
        item.user_data.played_percentage = Some(0.0);
        assert_eq!(item.progress_fraction(), Some(0.25));
    }

    #[test]
    fn episode_labels_and_subtitle_lines() {
        let mut item = MediaItem::new("e", "Pilot", MediaKind::Episode);
        item.parent_index_number = Some(1);
        item.index_number = Some(4);
        item.production_year = Some(2019);
        item.run_time_ticks = Some(45 * 60 * crate::time::TICKS_PER_SECOND);
        assert_eq!(item.episode_label().as_deref(), Some("S1E4"));
        assert_eq!(item.subtitle_line(), "S1E4 · 2019 · 45m");
    }

    #[test]
    fn stream_titles_and_defaults() {
        let mut source = MediaSource::new("src-1");
        let mut audio = MediaStream::new(1, MediaStreamKind::Audio);
        audio.language = Some("English".into());
        audio.codec = Some("aac".into());
        audio.channels = Some(2);
        audio.is_default = true;
        let mut video = MediaStream::new(0, MediaStreamKind::Video);
        video.video_range = Some("HDR10".into());
        let sub = MediaStream::new(2, MediaStreamKind::Subtitle);
        source.streams = vec![video, audio, sub];
        assert_eq!(source.default_audio_index(), Some(1));
        assert_eq!(
            source.streams[1].display_title(),
            "English · AAC · Stereo · Default"
        );
        assert!(source.video_stream().unwrap().is_hdr());
        assert_eq!(source.default_subtitle_index(), None);
    }

    #[test]
    fn episode_labels_cover_every_index_combination() {
        assert_eq!(
            format_episode_label(Some(2), Some(5)).as_deref(),
            Some("S2E5")
        );
        assert_eq!(format_episode_label(None, Some(5)).as_deref(), Some("E5"));
        assert_eq!(format_episode_label(Some(2), None).as_deref(), Some("S2"));
        assert_eq!(format_episode_label(None, None), None);
    }

    #[test]
    fn items_without_metadata_render_an_empty_subtitle() {
        let item = MediaItem::new("x", "Bare", MediaKind::Unknown);
        assert_eq!(item.episode_label(), None);
        assert_eq!(item.subtitle_line(), "");
    }

    #[test]
    fn kinds_round_trip_through_the_wire_names() {
        for kind in [
            MediaKind::Movie,
            MediaKind::Series,
            MediaKind::Season,
            MediaKind::Episode,
            MediaKind::Collection,
            MediaKind::Folder,
            MediaKind::Unknown,
        ] {
            assert_eq!(MediaKind::parse(kind.as_str()), kind);
            assert_eq!(kind.to_string(), kind.as_str());
        }
        assert!(MediaKind::Series.is_container());
        assert!(MediaKind::Folder.is_container());
        assert!(!MediaKind::Movie.is_container());
        assert!(!MediaKind::Unknown.is_container());
    }

    #[test]
    fn subtitle_defaults_skip_forced_tracks_and_hdr_ignores_sdr() {
        let mut source = MediaSource::new("src");
        let mut forced = MediaStream::new(2, MediaStreamKind::Subtitle);
        forced.is_default = true;
        forced.is_forced = true;
        let mut preferred = MediaStream::new(3, MediaStreamKind::Subtitle);
        preferred.is_default = true;
        let mut sdr = MediaStream::new(0, MediaStreamKind::Video);
        sdr.video_range = Some("SDR".into());
        source.streams = vec![sdr, forced, preferred];

        assert_eq!(source.default_subtitle_index(), Some(3));
        assert!(!source.video_stream().unwrap().is_hdr());
        assert!(!MediaStream::new(9, MediaStreamKind::Audio).is_hdr());
        assert_eq!(source.audio_streams().len(), 0);
        assert_eq!(source.subtitle_streams().len(), 2);
    }

    #[test]
    fn unnamed_streams_fall_back_to_kind_and_index() {
        let stream = MediaStream::new(3, MediaStreamKind::Audio);
        assert_eq!(stream.display_title(), "Audio 3");
        assert_eq!(
            MediaStreamKind::parse("Subtitle"),
            MediaStreamKind::Subtitle
        );
        assert_eq!(MediaStreamKind::parse("Data"), MediaStreamKind::Unknown);
    }
}
