//! Capability probe for desktop playback engines.
//!
//! Two layers, deliberately separated:
//!
//! * [`declared_capabilities`] is a **pure statement** of what the libmpv adapter intends to
//!   support. It performs no I/O, so it is identical on every host and unit-testable everywhere.
//!   Nothing here observes a decoder: these are declarations, not measurements.
//! * the runtime confirmation inside `MpvEngine::new` (feature `libmpv`) asks the live mpv handle
//!   which demuxers it has and **narrows** the declared container list. Narrowing only ever
//!   removes; a missing answer never adds support.
//!
//! Everything the UI needs to decide direct play / direct stream / transcode goes through
//! [`EngineCapabilities`], the frozen contract in `rustflix-domain`.
//!
//! ## What this module does not know
//!
//! `hardware_decode`, `hdr` and `audio_passthrough` are *intentions*. Whether `--hwdec` actually
//! engages on a given host can only be observed during playback (`hwdec-current`), which is not
//! implemented here and is not claimed. See `docs/ADR/0003-playback-engine.md`.

use rustflix_domain::EngineCapabilities;

/// Which engine a [`CapabilityReport`] describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// [`crate::NullEngine`]: accepts commands, plays nothing.
    Null,
    /// libmpv via the `libmpv2` binding. Only reachable with the `libmpv` feature on.
    LibMpv,
}

impl EngineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::LibMpv => "libmpv",
        }
    }
}

/// How the container list was arrived at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerProbe {
    /// No engine instance was created, so nothing was asked: the list is the declared one.
    NotRun,
    /// A live mpv handle answered: the list is its answer narrowed by this crate's table.
    Confirmed,
    /// An mpv handle existed but could not answer; the declared list is used unchanged.
    Unavailable,
}

impl ContainerProbe {
    pub fn is_confirmed(self) -> bool {
        matches!(self, Self::Confirmed)
    }
}

/// What [`probe_capabilities`] (and `MpvEngine::new`) reports to the platform layer.
#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityReport {
    pub engine: EngineKind,
    pub capabilities: EngineCapabilities,
    pub containers: ContainerProbe,
    /// Engine version string as the engine self-reports it, for logs and the evidence section of
    /// ADR-0003. Never contains a URL.
    pub engine_version: Option<String>,
}

/// Container names, grouped by the demuxer that must exist for the engine to open them.
///
/// The names are the ones a Jellyfin-shaped server spells in `MediaSource.Container`, lower-cased
/// (`docs/PLAYBACK.md`). One family carries several spellings because the server is not
/// guaranteed to normalise them.
pub const CONTAINER_FAMILIES: &[(&str, &[&str])] = &[
    ("mov", &["mp4", "m4v", "mov"]),
    ("matroska", &["mkv", "webm"]),
    ("mpegts", &["ts", "mpegts", "m2ts"]),
    ("avi", &["avi"]),
    ("flv", &["flv"]),
    ("ogg", &["ogg", "ogv"]),
    ("mp3", &["mp3"]),
    ("flac", &["flac"]),
];

/// Video codec names the libmpv adapter declares. FFmpeg-based, so the matrix matches the
/// transcoder's vocabulary in `docs/PLAYBACK.md`.
pub const VIDEO_CODECS: &[&str] = &[
    "h264",
    "hevc",
    "vp9",
    "vp8",
    "av1",
    "mpeg2video",
    "vc1",
    "mpeg4",
    "theora",
];

/// Audio codec names the libmpv adapter declares.
pub const AUDIO_CODECS: &[&str] = &[
    "aac",
    "mp3",
    "ac3",
    "eac3",
    "truehd",
    "dts",
    "flac",
    "opus",
    "vorbis",
    "alac",
    "pcm_s16le",
    "pcm_s24le",
];

/// Subtitle codec names the libmpv adapter declares (libass covers the text formats).
pub const SUBTITLE_CODECS: &[&str] = &[
    "subrip", "ass", "ssa", "webvtt", "mov_text", "dvdsub", "pgssub", "text",
];

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Every container name the families above can produce, in declaration order.
pub fn declared_containers() -> Vec<String> {
    CONTAINER_FAMILIES
        .iter()
        .flat_map(|(_, names)| names.iter().map(|name| (*name).to_owned()))
        .collect()
}

/// The demuxer that has to exist for `container`, or `None` when this crate has no mapping for it.
pub fn demuxer_for_container(container: &str) -> Option<&'static str> {
    CONTAINER_FAMILIES
        .iter()
        .find(|(_, names)| {
            names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(container))
        })
        .map(|(demuxer, _)| *demuxer)
}

/// Narrows the declared container list to the families whose demuxer the engine reported.
///
/// Pure and total. An **empty** `demuxers` slice returns the declared list unchanged: an empty
/// answer means the probe failed to read anything, not that the engine supports nothing, and
/// silently turning every file into a transcode would be a worse failure than trusting the
/// declaration.
pub fn narrow_containers(demuxers: &[String]) -> Vec<String> {
    if demuxers.is_empty() {
        return declared_containers();
    }
    CONTAINER_FAMILIES
        .iter()
        .filter(|(demuxer, _)| {
            demuxers
                .iter()
                .any(|entry| entry.eq_ignore_ascii_case(demuxer))
        })
        .flat_map(|(_, names)| names.iter().map(|name| (*name).to_owned()))
        .collect()
}

/// What the libmpv adapter declares it can do. Pure; runs no engine.
///
/// `seek` is `true` because the adapter implements `PlaybackCommand::SeekTo` with mpv's `seek`
/// command. `picture_in_picture` and `audio_passthrough` are `false`: neither is implemented.
/// `hdr` is `false` for the same reason. `hardware_decode` is `true` on desktop because the
/// adapter forwards `--hwdec`, but see the module note: engagement is unmeasured.
pub fn declared_capabilities() -> EngineCapabilities {
    EngineCapabilities {
        containers: declared_containers(),
        video_codecs: owned(VIDEO_CODECS),
        audio_codecs: owned(AUDIO_CODECS),
        subtitle_codecs: owned(SUBTITLE_CODECS),
        hardware_decode: cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux"
        )),
        hdr: false,
        audio_passthrough: false,
        seek: true,
        picture_in_picture: false,
    }
}

/// What [`crate::NullEngine`] reports: nothing at all.
///
/// An empty set is the honest answer for an engine that cannot decode, and it is what makes
/// `playback_core::select_plan` refuse to direct-play anything on such a platform.
pub fn null_capabilities() -> EngineCapabilities {
    EngineCapabilities::default()
}

/// The capabilities of the engine this build can actually construct.
///
/// With the `libmpv` feature **off** this is the null engine's empty set. With the feature on it
/// is the declared libmpv set: the runtime narrowing happens in `MpvEngine::new`, which has the
/// handle needed to ask.
pub fn probe_capabilities() -> CapabilityReport {
    #[cfg(feature = "libmpv")]
    {
        CapabilityReport {
            engine: EngineKind::LibMpv,
            capabilities: declared_capabilities(),
            containers: ContainerProbe::NotRun,
            engine_version: None,
        }
    }
    #[cfg(not(feature = "libmpv"))]
    {
        CapabilityReport {
            engine: EngineKind::Null,
            capabilities: null_capabilities(),
            containers: ContainerProbe::NotRun,
            engine_version: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn declared_containers_cover_every_family_spelling() {
        let containers = declared_containers();
        for expected in ["mp4", "mkv", "webm", "ts", "m2ts", "avi", "flv", "ogg"] {
            assert!(
                containers.iter().any(|name| name == expected),
                "expected {expected} in the declared container list"
            );
        }
        let unique: std::collections::HashSet<&String> = containers.iter().collect();
        assert_eq!(unique.len(), containers.len(), "no duplicate spellings");
    }

    #[test]
    fn demuxer_mapping_is_case_insensitive_and_unknown_containers_are_none() {
        assert_eq!(demuxer_for_container("MKV"), Some("matroska"));
        assert_eq!(demuxer_for_container("mp4"), Some("mov"));
        assert_eq!(demuxer_for_container("m2ts"), Some("mpegts"));
        assert_eq!(demuxer_for_container("m2v"), None);
    }

    #[test]
    fn narrowing_drops_the_whole_family_it_cannot_confirm() {
        // An engine with Matroska and MP4 only: the MPEG-TS spellings must all disappear.
        let narrowed = narrow_containers(&listed(&["mov", "matroska", "avi"]));
        assert!(narrowed.iter().any(|name| name == "mkv"));
        assert!(narrowed.iter().any(|name| name == "mp4"));
        for gone in ["ts", "mpegts", "m2ts", "flv", "ogg"] {
            assert!(
                !narrowed.iter().any(|name| name == gone),
                "{gone} should have been dropped"
            );
        }
    }

    #[test]
    fn narrowing_only_ever_removes() {
        let declared = declared_containers();
        let narrowed = narrow_containers(&listed(&["matroska"]));
        assert!(narrowed.len() <= declared.len());
        for name in &narrowed {
            assert!(declared.contains(name), "{name} was invented by narrowing");
        }
    }

    #[test]
    fn an_empty_demuxer_answer_leaves_the_declaration_untouched() {
        // A failed probe must not silently turn every file into a transcode.
        assert_eq!(narrow_containers(&[]), declared_containers());
    }

    #[test]
    fn declared_capabilities_are_internally_consistent() {
        let caps = declared_capabilities();
        assert!(caps.supports_container("mkv"));
        assert!(caps.supports_video_codec("hevc"));
        assert!(caps.supports_audio_codec("eac3"));
        assert!(caps.supports_subtitle_codec("ass"));
        assert!(caps.seek);
        // Declared off on purpose: not implemented.
        assert!(!caps.picture_in_picture);
        assert!(!caps.audio_passthrough);
        assert!(!caps.hdr);
        for name in &caps.containers {
            assert_eq!(*name, name.to_lowercase(), "container names are lower-case");
        }
    }

    #[test]
    fn null_engine_supports_nothing() {
        let caps = null_capabilities();
        assert!(caps.containers.is_empty());
        assert!(caps.video_codecs.is_empty());
        assert!(!caps.seek);
        assert!(!caps.supports_container("mp4"));
        assert!(!caps.supports_video_codec("h264"));
    }

    #[test]
    fn probe_without_the_feature_reports_the_null_engine() {
        let report = probe_capabilities();
        #[cfg(not(feature = "libmpv"))]
        {
            assert_eq!(report.engine, EngineKind::Null);
            assert_eq!(report.capabilities, null_capabilities());
        }
        #[cfg(feature = "libmpv")]
        {
            assert_eq!(report.engine, EngineKind::LibMpv);
            assert_eq!(report.capabilities, declared_capabilities());
        }
        assert_eq!(report.containers, ContainerProbe::NotRun);
        assert!(report.engine_version.is_none());
    }
}
