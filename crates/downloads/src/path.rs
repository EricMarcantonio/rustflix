//! Client-generated file names and paths for downloads.
//!
//! No server-provided string is ever joined verbatim into a path: the directory always comes
//! from the caller, the file name always starts with the job UUID and the title part is
//! sanitised by [`sanitize_file_name`]. That makes traversal (`..`, absolute paths), control
//! characters and Windows reserved device names unusable as an escape hatch.

use std::path::{Path, PathBuf};

use rustflix_domain::JobId;

/// Hard ceiling for a generated file name, in characters (not bytes).
pub const MAX_FILE_NAME_CHARS: usize = 120;

/// Used when sanitisation strips everything the caller supplied.
pub const FALLBACK_STEM: &str = "download";

/// Extension used when the container is unknown or unusable.
pub const DEFAULT_EXTENSION: &str = "bin";

/// Longest accepted container/extension token.
pub const MAX_EXTENSION_CHARS: usize = 8;

/// Suffix of an in-progress transfer.
pub const PART_SUFFIX: &str = ".part";

/// Characters that are illegal in a Windows file name and are therefore never emitted.
const FORBIDDEN: [char; 9] = ['<', '>', ':', '"', '|', '?', '*', '/', '\\'];

/// Windows reserved device names (compared case-insensitively against the stem).
const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Sanitises one untrusted string into a safe single path component.
///
/// Behaviour, in order:
///
/// 1. only the last path component survives (`../x`, `/etc/passwd` and `a\b` cannot escape),
/// 2. control characters and `< > : " | ? * / \` become `_`,
/// 3. runs of whitespace collapse to a single space,
/// 4. leading and trailing dots, dashes and whitespace are removed (`..` therefore never
///    survives),
/// 5. an empty result falls back to [`FALLBACK_STEM`],
/// 6. Windows reserved device names get a `_` prefix,
/// 7. the result is cut to [`MAX_FILE_NAME_CHARS`] characters on a char boundary and trimmed
///    again, so a trailing dot can never reappear.
///
/// Unicode letters, digits and symbols are preserved as-is.
pub fn sanitize_file_name(raw: &str) -> String {
    let last_component = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut cleaned = String::with_capacity(last_component.len());
    let mut previous_was_space = false;
    for ch in last_component.chars() {
        if ch.is_control() || FORBIDDEN.contains(&ch) {
            cleaned.push('_');
            previous_was_space = false;
            continue;
        }
        if ch == '\u{7f}' {
            cleaned.push('_');
            previous_was_space = false;
            continue;
        }
        if ch.is_whitespace() {
            if !previous_was_space {
                cleaned.push(' ');
            }
            previous_was_space = true;
            continue;
        }
        previous_was_space = false;
        cleaned.push(ch);
    }

    let trimmed = trim_boundaries(&cleaned);
    if trimmed.is_empty() {
        return FALLBACK_STEM.to_owned();
    }

    let guarded = if is_reserved(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    };

    let limited = truncate_chars(&guarded, MAX_FILE_NAME_CHARS);
    let limited = trim_boundaries(&limited).to_owned();
    if limited.is_empty() {
        FALLBACK_STEM.to_owned()
    } else {
        limited
    }
}

/// Trims leading/trailing dots, dashes and whitespace (the characters that make a Windows or
/// POSIX file name ambiguous).
fn trim_boundaries(raw: &str) -> &str {
    raw.trim_matches(|ch: char| ch == '.' || ch == '-' || ch.is_whitespace())
}

/// Whether `name` (its stem, i.e. the part before the first dot) is a reserved device name.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    RESERVED_NAMES.iter().any(|reserved| *reserved == upper)
}

/// Cuts `raw` to at most `max` characters on a char boundary.
pub fn truncate_chars(raw: &str, max: usize) -> String {
    if raw.chars().count() <= max {
        return raw.to_owned();
    }
    raw.chars().take(max).collect()
}

/// Normalises a container string into a safe extension token.
///
/// Lowercased, restricted to ASCII alphanumerics, cut to [`MAX_EXTENSION_CHARS`] characters and
/// falling back to [`DEFAULT_EXTENSION`] when nothing usable is left.
pub fn extension_for(container: Option<&str>) -> String {
    let Some(container) = container else {
        return DEFAULT_EXTENSION.to_owned();
    };
    let filtered: String = container
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    let limited = truncate_chars(&filtered, MAX_EXTENSION_CHARS);
    if limited.is_empty() {
        DEFAULT_EXTENSION.to_owned()
    } else {
        limited
    }
}

/// Name of the in-progress file for `job_id` (matches the reconciler's orphan rule).
pub fn part_file_name(job_id: JobId) -> String {
    format!("{job_id}{PART_SUFFIX}")
}

/// Path of the in-progress file for `job_id` inside `dir`.
pub fn part_path(dir: impl AsRef<Path>, job_id: JobId) -> PathBuf {
    dir.as_ref().join(part_file_name(job_id))
}

/// Whether `name` looks like a transfer file owned by this manager: `<uuid>.part`.
pub fn is_part_file_name(name: &str) -> bool {
    job_id_from_part_name(name).is_some()
}

/// The job that owns the `.part` file `name`, when the name is `<uuid>.part`.
pub fn job_id_from_part_name(name: &str) -> Option<JobId> {
    let stem = name.strip_suffix(PART_SUFFIX)?;
    uuid::Uuid::parse_str(stem).ok().map(JobId::from)
}

/// Whether `name` is a completed file owned by `job_id` (`<uuid>-<title>.<ext>`).
///
/// Only names produced by [`destination_for`] match, so a directory scan cannot pick up files
/// that belong to something else.
pub fn is_job_file_name(name: &str, job_id: JobId) -> bool {
    name.strip_prefix(&format!("{job_id}-"))
        .is_some_and(|rest| !rest.is_empty())
}

/// Final destination for a completed download.
///
/// The result is always exactly `<dir>/<job uuid>-<sanitised title>.<ext>`, with the whole file
/// name kept at or below [`MAX_FILE_NAME_CHARS`] characters. The UUID prefix guarantees
/// uniqueness, so a truncated title can never collide with another job.
pub fn destination_for(
    dir: impl AsRef<Path>,
    job_id: JobId,
    title: &str,
    container: Option<&str>,
) -> PathBuf {
    let extension = extension_for(container);
    let prefix_chars = job_id.to_string().chars().count() + 1; // uuid + '-'
    let extension_chars = extension.chars().count() + 1; // '.' + ext
    let budget = MAX_FILE_NAME_CHARS
        .saturating_sub(prefix_chars)
        .saturating_sub(extension_chars)
        .max(8);

    let stem = {
        let sanitised = sanitize_file_name(title);
        let truncated = truncate_chars(&sanitised, budget);
        let trimmed = trim_boundaries(&truncated).to_owned();
        if trimmed.is_empty() {
            FALLBACK_STEM.to_owned()
        } else {
            trimmed
        }
    };

    let file_name = format!("{job_id}-{stem}.{extension}");
    dir.as_ref().join(file_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> JobId {
        JobId::new()
    }

    #[test]
    fn sanitize_table() {
        let cases: [(&str, &str); 24] = [
            ("Movie", "Movie"),
            ("../etc/passwd", "passwd"),
            ("../../", FALLBACK_STEM),
            ("..", FALLBACK_STEM),
            (".", FALLBACK_STEM),
            ("..hidden", "hidden"),
            ("--dash", "dash"),
            ("/absolute/path/file.mkv", "file.mkv"),
            ("C:\\Windows\\System32\\evil.exe", "evil.exe"),
            ("back\\slash", "slash"),
            ("CON", "_CON"),
            ("con", "_con"),
            ("PRN", "_PRN"),
            ("AUX", "_AUX"),
            ("NUL", "_NUL"),
            ("COM1", "_COM1"),
            ("lpt9", "_lpt9"),
            ("CON.mkv", "_CON.mkv"),
            ("trailing...", "trailing"),
            ("   spaced   name   ", "spaced name"),
            ("tab\there", "tab_here"),
            ("a\u{0}b", "a_b"),
            ("Amélie 日本語", "Amélie 日本語"),
            ("", FALLBACK_STEM),
        ];
        for (raw, expected) in cases {
            assert_eq!(sanitize_file_name(raw), expected, "raw = {raw:?}");
        }
    }

    #[test]
    fn sanitize_never_escapes_and_never_returns_dot_dot() {
        for raw in [
            "../..",
            "/",
            "//",
            "\\\\",
            "a/../../../../b",
            "\u{202e}evil",
            "....",
            "...---...",
        ] {
            let name = sanitize_file_name(raw);
            assert!(!name.contains('/'), "{name:?} contains a separator");
            assert!(!name.contains('\\'), "{name:?} contains a separator");
            assert!(!name.eq(".."), "{name:?} is a parent reference");
            assert!(!name.eq("."), "{name:?} is a current-directory reference");
            assert!(!name.is_empty(), "empty result for {raw:?}");
            assert_eq!(name.trim(), name, "untrimmed result for {raw:?}");
        }
    }

    #[test]
    fn sanitize_limits_to_120_characters() {
        let long = "a".repeat(300);
        let name = sanitize_file_name(&long);
        assert_eq!(name.chars().count(), MAX_FILE_NAME_CHARS);
    }

    #[test]
    fn sanitize_keeps_unicode_but_truncates_on_char_boundaries() {
        let long = "é".repeat(300);
        let name = sanitize_file_name(&long);
        assert_eq!(name.chars().count(), MAX_FILE_NAME_CHARS);
        assert!(name.chars().all(|ch| ch == 'é'));
    }

    #[test]
    fn destination_is_inside_dir_and_uuid_prefixed() {
        let job_id = job();
        for (title, container) in [
            ("Movie", Some("mkv")),
            ("../escaped", None),
            ("CON", Some("MP4")),
            ("300 chars", Some("../../etc")),
        ] {
            let path = destination_for("/downloads", job_id, title, container);
            assert_eq!(path.parent(), Some(Path::new("/downloads")));
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(&format!("{job_id}-")), "{name}");
            assert!(name.chars().count() <= MAX_FILE_NAME_CHARS, "{name}");
        }
    }

    /// Last path component as text (`Path::ends_with` compares whole components, so it cannot be
    /// used for a suffix check).
    fn file_name_of(path: &Path) -> String {
        path.file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn destination_uses_container_as_extension() {
        let job_id = job();
        let mkv = destination_for("/d", job_id, "Movie", Some("mkv"));
        assert!(file_name_of(&mkv).ends_with("-Movie.mkv"), "{mkv:?}");
        let unknown = destination_for("/d", job_id, "Movie", None);
        assert!(
            file_name_of(&unknown).ends_with("-Movie.bin"),
            "{unknown:?}"
        );
        let hostile = destination_for("/d", job_id, "Movie", Some("../../x"));
        assert!(file_name_of(&hostile).ends_with("-Movie.x"), "{hostile:?}");
    }

    #[test]
    fn destination_truncates_long_titles_but_keeps_uuid_and_extension() {
        let job_id = job();
        let path = destination_for("/d", job_id, &"t".repeat(300), Some("mkv"));
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(name.chars().count() <= MAX_FILE_NAME_CHARS, "{name}");
        assert!(name.starts_with(&format!("{job_id}-")));
        assert!(name.ends_with(".mkv"));
    }

    #[test]
    fn part_names_are_recognised() {
        let job_id = job();
        assert!(is_part_file_name(&part_file_name(job_id)));
        assert!(!is_part_file_name("movie.part"));
        assert!(!is_part_file_name(&format!("{job_id}.partial")));
        assert!(!is_part_file_name(&format!("{job_id}-Movie.mkv")));
        assert_eq!(
            part_path("/d", job_id),
            Path::new("/d").join(format!("{job_id}.part"))
        );
        assert_eq!(job_id_from_part_name(&part_file_name(job_id)), Some(job_id));
        assert_eq!(job_id_from_part_name("movie.part"), None);
        assert_eq!(job_id_from_part_name("not-a-uuid.part"), None);
    }

    #[test]
    fn completed_file_names_are_matched_by_job_prefix() {
        let job_id = job();
        let name = destination_for("/d", job_id, "Movie", Some("mkv"))
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        assert!(is_job_file_name(&name, job_id));
        assert!(!is_job_file_name(&name, job()));
        assert!(!is_job_file_name(&format!("{job_id}-"), job_id));
        assert!(!is_job_file_name(&part_file_name(job_id), job_id));
    }

    #[test]
    fn extension_tokens_are_restricted() {
        assert_eq!(extension_for(Some("MKV")), "mkv");
        assert_eq!(extension_for(Some("  mp4 ")), "mp4");
        assert_eq!(extension_for(Some("../etc")), "etc");
        assert_eq!(extension_for(Some("")), DEFAULT_EXTENSION);
        assert_eq!(extension_for(None), DEFAULT_EXTENSION);
        assert_eq!(extension_for(Some("abcdefghijkl")), "abcdefgh");
    }
}
