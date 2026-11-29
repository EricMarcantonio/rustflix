//! Capability filtering: what the engine claims, fed into `playback-core`'s source selection.
//!
//! These tests need no media engine and no media file. They exist because the fixture set in
//! `scripts/media/make-media.sh` was built to cover exactly these branches: the direct-play
//! baseline (MP4/H.264/AAC), the container-only difference (Matroska and MPEG-TS), and a codec the
//! engine may or may not have. If this file passes, the capability set the adapter reports really
//! does drive direct play → direct stream → transcode.

use rustflix_domain::{MediaSource, MediaStream, MediaStreamKind, PlaybackMode};
use rustflix_playback_core::select_plan;
use rustflix_playback_desktop::{declared_capabilities, narrow_containers, null_capabilities};

/// A source shaped like the server's answer for one of the generated fixtures.
fn fixture(container: &str, video: &str, audio: &[&str]) -> MediaSource {
    let mut source = MediaSource::new("src");
    source.container = Some(container.to_owned());
    source.supports_direct_play = true;
    source.supports_direct_stream = true;
    source.supports_transcoding = true;
    source.transcoding_url = Some("/videos/item/master.m3u8".to_owned());
    let mut video_stream = MediaStream::new(0, MediaStreamKind::Video);
    video_stream.codec = Some(video.to_owned());
    source.streams.push(video_stream);
    for (index, codec) in audio.iter().enumerate() {
        let mut stream = MediaStream::new(index as i32 + 1, MediaStreamKind::Audio);
        stream.codec = Some((*codec).to_owned());
        stream.is_default = index == 0;
        source.streams.push(stream);
    }
    source
}

#[test]
fn the_generated_mp4_direct_plays_with_the_declared_engine() {
    let plan = select_plan(&fixture("mp4", "h264", &["aac"]), &declared_capabilities()).unwrap();
    assert_eq!(plan.mode, PlaybackMode::DirectPlay);
}

#[test]
fn the_generated_matroska_and_webm_fixtures_also_direct_play() {
    for (container, video, audio) in [("mkv", "hevc", "aac"), ("webm", "vp9", "opus")] {
        let plan = select_plan(
            &fixture(container, video, &[audio]),
            &declared_capabilities(),
        );
        assert_eq!(
            plan.map(|plan| plan.mode),
            Some(PlaybackMode::DirectPlay),
            "{container} should direct-play with the declared capability set"
        );
    }
}

#[test]
fn the_awkward_container_direct_streams_instead_of_direct_playing() {
    let source = fixture("ts", "h264", &["aac"]);
    // An engine whose demuxer list has no MPEG-TS: the container is unknown, the codecs are not,
    // so the server must remux. This is exactly the failure the `awkward.mpegts` fixture
    // exercises on a limited engine.
    let narrowed = rustflix_domain::EngineCapabilities {
        containers: narrow_containers(&["mov".to_owned(), "matroska".to_owned()]),
        ..declared_capabilities()
    };
    let plan = select_plan(&source, &narrowed).unwrap();
    assert_eq!(plan.mode, PlaybackMode::DirectStream);
    // With the un-narrowed declaration the same file direct-plays: the container, not the codec,
    // was the difference.
    assert_eq!(
        select_plan(&source, &declared_capabilities()).unwrap().mode,
        PlaybackMode::DirectPlay
    );
}

#[test]
fn a_codec_the_engine_lacks_forces_a_transcode() {
    // TrueHD is not in a typical limited engine's audio set; the declared libmpv set has it.
    let source = fixture("mkv", "h264", &["aac", "pcm_bluray"]);
    assert_eq!(
        select_plan(&source, &declared_capabilities()).unwrap().mode,
        PlaybackMode::Transcode
    );
}

#[test]
fn the_null_engine_never_direct_plays_anything() {
    let caps = null_capabilities();
    for source in [
        fixture("mp4", "h264", &["aac"]),
        fixture("mkv", "hevc", &["eac3"]),
        fixture("webm", "vp9", &["opus"]),
        fixture("ts", "h264", &["aac"]),
    ] {
        let plan = select_plan(&source, &caps);
        assert!(
            !matches!(plan, Some(ref plan) if plan.mode == PlaybackMode::DirectPlay),
            "the null engine must never be offered a direct-play source"
        );
    }
}
