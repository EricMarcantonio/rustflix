//! Pure source-selection logic: direct play -> direct stream -> transcode.
//!
//! Kept free of I/O so every rule in `docs/PLAYBACK.md` is unit-testable.

use rustflix_domain::{EngineCapabilities, MediaSource, PlaybackMode};

/// A source plus the delivery mode chosen for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourcePlan {
    pub media_source_id: String,
    pub mode: PlaybackMode,
}

fn codecs_supported(source: &MediaSource, caps: &EngineCapabilities) -> bool {
    let video_ok = match source.video_stream() {
        Some(stream) => stream
            .codec
            .as_deref()
            .filter(|codec| !codec.is_empty())
            .is_some_and(|codec| caps.supports_video_codec(codec)),
        None => true,
    };
    let audio_ok = source.audio_streams().iter().all(|stream| {
        stream
            .codec
            .as_deref()
            .filter(|codec| !codec.is_empty())
            .is_some_and(|codec| caps.supports_audio_codec(codec))
    });
    video_ok && audio_ok
}

fn container_supported(source: &MediaSource, caps: &EngineCapabilities) -> bool {
    source
        .container
        .as_deref()
        .filter(|container| !container.is_empty())
        .is_some_and(|container| caps.supports_container(container))
}

/// Chooses a delivery mode.
///
/// * both container and codecs supported and the server permits direct play -> `DirectPlay`;
/// * codecs supported but the container is not (remux keeps the tracks) -> `DirectStream`;
/// * otherwise the server must transcode, when it says it can.
pub fn select_plan(source: &MediaSource, caps: &EngineCapabilities) -> Option<SourcePlan> {
    let codecs_ok = codecs_supported(source, caps);
    let container_ok = container_supported(source, caps);

    let mode = if codecs_ok && container_ok && source.supports_direct_play {
        PlaybackMode::DirectPlay
    } else if codecs_ok && source.supports_direct_stream {
        PlaybackMode::DirectStream
    } else if source.supports_transcoding && source.transcoding_url.is_some() {
        PlaybackMode::Transcode
    } else {
        return None;
    };

    Some(SourcePlan {
        media_source_id: source.id.clone(),
        mode,
    })
}

/// Picks the first source the engine can play, preferring remote originals and then local files.
pub fn select_best(sources: &[MediaSource], caps: &EngineCapabilities) -> Option<SourcePlan> {
    sources
        .iter()
        .filter(|source| !source.is_local)
        .find_map(|source| select_plan(source, caps))
        .or_else(|| sources.iter().find_map(|source| select_plan(source, caps)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{MediaStream, MediaStreamKind};

    fn caps() -> EngineCapabilities {
        EngineCapabilities {
            containers: vec!["mp4".into(), "mkv".into()],
            video_codecs: vec!["h264".into()],
            audio_codecs: vec!["aac".into()],
            subtitle_codecs: vec!["subrip".into()],
            seek: true,
            ..EngineCapabilities::default()
        }
    }

    fn source(container: &str, video: &str, audio: &str) -> MediaSource {
        let mut source = MediaSource::new("src");
        source.container = Some(container.into());
        let mut v = MediaStream::new(0, MediaStreamKind::Video);
        v.codec = Some(video.into());
        let mut a = MediaStream::new(1, MediaStreamKind::Audio);
        a.codec = Some(audio.into());
        a.is_default = true;
        source.streams = vec![v, a];
        source
    }

    #[test]
    fn direct_play_when_everything_matches() {
        let plan = select_plan(&source("mkv", "h264", "aac"), &caps()).unwrap();
        assert_eq!(plan.mode, PlaybackMode::DirectPlay);
        assert_eq!(plan.media_source_id, "src");
    }

    #[test]
    fn direct_stream_when_only_the_container_is_unknown() {
        let mut s = source("avi", "h264", "aac");
        s.supports_direct_stream = true;
        assert_eq!(
            select_plan(&s, &caps()).unwrap().mode,
            PlaybackMode::DirectStream
        );
    }

    #[test]
    fn transcode_when_only_the_server_can_help() {
        let mut s = source("avi", "hevc", "aac");
        assert!(select_plan(&s, &caps()).is_none());
        s.supports_transcoding = true;
        assert!(select_plan(&s, &caps()).is_none(), "no transcoding url");
        s.transcoding_url = Some("/videos/x/master.m3u8".into());
        assert_eq!(
            select_plan(&s, &caps()).unwrap().mode,
            PlaybackMode::Transcode
        );
    }

    #[test]
    fn unknown_codecs_are_never_optimistically_direct_played() {
        let mut s = source("mkv", "h264", "aac");
        s.streams[0].codec = None;
        s.supports_direct_stream = false;
        s.supports_transcoding = true;
        s.transcoding_url = Some("/v.m3u8".into());
        assert_eq!(
            select_plan(&s, &caps()).unwrap().mode,
            PlaybackMode::Transcode
        );
    }

    #[test]
    fn direct_play_requires_server_permission() {
        let mut s = source("mkv", "h264", "aac");
        s.supports_direct_play = false;
        s.supports_direct_stream = false;
        s.transcoding_url = Some("/v.m3u8".into());
        s.supports_transcoding = true;
        assert_eq!(
            select_plan(&s, &caps()).unwrap().mode,
            PlaybackMode::Transcode
        );
    }

    #[test]
    fn remote_sources_are_preferred_over_local_ones() {
        let mut local = source("mkv", "h264", "aac");
        local.id = "local".into();
        local.is_local = true;
        let remote = source("mkv", "h264", "aac");
        let plan = select_best(&[local, remote], &caps()).unwrap();
        assert_eq!(plan.media_source_id, "src");
    }
}
