#!/usr/bin/env bash
# Generated playback fixtures for RustFlix (issue #6).
#
# Everything here is synthesised by ffmpeg from lavfi sources (`testsrc2`, `sine`) and from
# subtitle text written in this script. There is **no third-party or copyrighted input**, so the
# output carries no licence obligation beyond the project's own MIT licence: treat the generated
# files as RustFlix test data, freely copyable with the repository.
#
# What it produces, and why each fixture exists:
#
#   h264_aac.mp4      Direct-play baseline. H.264 High / yuv420p + AAC-LC in MP4.
#   hevc_aac.mkv      Container and codec both change: HEVC in Matroska.
#   vp9_opus.webm     Royalty-free web pair: VP9 + Opus in WebM.
#   two_audio.mp4     Track switching: two AAC tracks with language tags, no restart needed.
#   subs.srt          External SubRip sidecar (plain text).
#   subs.ass          External ASS/SSA sidecar with styling — libass-only features.
#   awkward.mpegts    MPEG-TS. A deliberately awkward container: a limited engine that only
#                     understands MP4/Matroska cannot direct-play it, so it exercises the
#                     direct-stream/transcode path in `crates/playback-core/src/selection.rs`.
#
# Output goes to `.media/` (gitignored) because these are binaries. The manifest written to
# `scripts/media/SHA256SUMS` is committed so a checkout can tell whether a local regeneration
# matches the recorded run.
#
# The manifest is informational, not a security boundary: encoded bytes can legitimately differ
# between ffmpeg builds and architectures. It records exactly what *this* host produced.
#
# Usage:
#   ./make-media.sh [--out DIR] [--verify] [--help]
#
#   --out DIR   write fixtures to DIR (default: <repo>/.media)
#   --verify    do not encode; check the files present against scripts/media/SHA256SUMS
#
# Requires: ffmpeg with libx264, libx265, libvpx, libopus (Homebrew's ffmpeg has all four).

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
MANIFEST="${SCRIPT_DIR}/SHA256SUMS"

# Duration of every audio/video fixture, in seconds. Short on purpose: playback smoke tests and
# seek measurements do not need long files, and the suite has to stay small enough to regenerate
# in seconds.
readonly DURATION=6
readonly SIZE="320x180"
readonly RATE=15

FIXTURES=(
  h264_aac.mp4
  hevc_aac.mkv
  vp9_opus.webm
  two_audio.mp4
  subs.srt
  subs.ass
  awkward.mpegts
)

die() { printf 'make-media: %s\n' "$*" >&2; exit 1; }
say() { printf 'make-media: %s\n' "$*" >&2; }

usage() {
  sed -n '2,40p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$@"
  else
    # macOS ships shasum, not sha256sum.
    shasum -a 256 "$@"
  fi
}

OUT_DIR="${REPO_ROOT}/.media"
MODE=generate

while [ $# -gt 0 ]; do
  case "$1" in
    --out)    [ $# -ge 2 ] || die "--out needs a directory"; OUT_DIR="$2"; shift 2 ;;
    --out=*)  OUT_DIR="${1#--out=}"; shift ;;
    --verify) MODE=verify; shift ;;
    --help|-h) usage; exit 0 ;;
    *) die "unknown argument: $1 (try --help)" ;;
  esac
done

command -v ffmpeg >/dev/null 2>&1 || die "ffmpeg not found on PATH"

# --- verify mode ---------------------------------------------------------------------------

if [ "${MODE}" = verify ]; then
  [ -f "${MANIFEST}" ] || die "no manifest at ${MANIFEST}"
  [ -d "${OUT_DIR}" ] || die "no fixture directory at ${OUT_DIR}"
  (
    cd "${OUT_DIR}"
    # Only the fixture names listed in the manifest are checked, so stray files are ignored.
    sha256_of -c "${MANIFEST}" --ignore-missing 2>/dev/null || sha256_of -c "${MANIFEST}"
  )
  say "all recorded fixtures match ${MANIFEST}"
  exit 0
fi

# --- generate mode -------------------------------------------------------------------------

mkdir -p "${OUT_DIR}"
rm -f "${OUT_DIR}/subs.srt" "${OUT_DIR}/subs.ass"

# Wrapper: quiet, overwrite, and a stable container identity so a regeneration is as
# reproducible as ffmpeg allows. The last argument is always the output file; the bitexact and
# metadata flags are output options, so they are injected immediately before it. (Putting them
# before the inputs makes ffmpeg read them as input options and refuse the graph.)
ff() {
  local out="${!#}"
  local args=("${@:1:$#-1}")
  ffmpeg -hide_banner -nostdin -loglevel error -y \
    "${args[@]}" \
    -fflags +bitexact -flags +bitexact -map_metadata -1 \
    "${out}"
}

videogen() { printf 'testsrc2=size=%s:rate=%s:duration=%s' "${SIZE}" "${RATE}" "${DURATION}"; }
tonegen() { printf 'sine=frequency=%s:sample_rate=48000:duration=%s' "$1" "${DURATION}"; }

say "ffmpeg: $(ffmpeg -hide_banner -version | head -n1)"

# 1. H.264/AAC MP4 — the direct-play baseline.
ff -f lavfi -i "$(videogen)" -f lavfi -i "$(tonegen 440)" \
  -c:v libx264 -preset veryfast -profile:v high -pix_fmt yuv420p -crf 30 \
  -c:a aac -b:a 96k -ac 2 \
  -movflags +faststart -shortest \
  "${OUT_DIR}/h264_aac.mp4"

# 2. HEVC/AAC Matroska — different container and video codec.
ff -f lavfi -i "$(videogen)" -f lavfi -i "$(tonegen 440)" \
  -c:v libx265 -preset veryfast -pix_fmt yuv420p -crf 32 \
  -x265-params log-level=none \
  -c:a aac -b:a 96k -ac 2 \
  "${OUT_DIR}/hevc_aac.mkv"

# 3. VP9/Opus WebM — royalty-free pair, different muxer again.
ff -f lavfi -i "$(videogen)" -f lavfi -i "$(tonegen 440)" \
  -c:v libvpx-vp9 -b:v 200k -crf 40 -row-mt 1 -pix_fmt yuv420p \
  -c:a libopus -b:a 64k -ac 2 \
  "${OUT_DIR}/vp9_opus.webm"

# 4. Two audio tracks in MP4 — track switching without a restart.
#    Two distinguishable tones and language tags so a manual test can hear which track is live.
ff -f lavfi -i "$(videogen)" -f lavfi -i "$(tonegen 440)" -f lavfi -i "$(tonegen 660)" \
  -map 0:v -map 1:a -map 2:a \
  -c:v libx264 -preset veryfast -profile:v high -pix_fmt yuv420p -crf 30 \
  -c:a aac -b:a 96k -ac 2 \
  -metadata:s:a:0 language=eng -metadata:s:a:0 title="English 440 Hz" \
  -metadata:s:a:1 language=deu -metadata:s:a:1 title="Deutsch 660 Hz" \
  -disposition:a:0 default -disposition:a:1 0 \
  -movflags +faststart -shortest \
  "${OUT_DIR}/two_audio.mp4"

# 5. MPEG-TS — the awkward one. H.264 inside a transport stream: legal media, but a limited
#    engine (MP4/Matroska only) must refuse to direct-play it.
ff -f lavfi -i "$(videogen)" -f lavfi -i "$(tonegen 440)" \
  -c:v libx264 -preset veryfast -profile:v high -pix_fmt yuv420p -crf 30 \
  -c:a aac -b:a 96k -ac 2 \
  -f mpegts -shortest \
  "${OUT_DIR}/awkward.mpegts"

# 6. Subtitles. Text is written here, so it is ours; timings cover the 6 s fixtures.
cat > "${OUT_DIR}/subs.srt" <<'SRT'
1
00:00:00,500 --> 00:00:02,500
RustFlix generated fixture: SubRip sidecar.

2
00:00:02,500 --> 00:00:05,500
If you can read this, external subtitles loaded.
SRT

cat > "${OUT_DIR}/subs.ass" <<'ASS'
[Script Info]
Title: RustFlix generated fixture
ScriptType: v4.00+
WrapStyle: 0
PlayResX: 320
PlayResY: 180

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.50,0:00:02.50,Default,,0,0,0,,{\b1}RustFlix{\b0} generated fixture: ASS sidecar.
Dialogue: 0,0:00:02.50,0:00:05.50,Default,,0,0,0,,Styling here is {\i1}libass{\i0}-rendered: positioning, weights, italics.
ASS

# Fail loudly if any expected fixture is missing or empty rather than writing a short manifest.
for name in "${FIXTURES[@]}"; do
  path="${OUT_DIR}/${name}"
  [ -s "${path}" ] || die "expected ${name} to be produced, but it is missing or empty"
done

say "fixtures written to ${OUT_DIR}"
ls -l "${OUT_DIR}" >&2

# Manifest: sorted, reproducible, relative names only so it can be verified from inside OUT_DIR.
(
  cd "${OUT_DIR}"
  sha256_of "${FIXTURES[@]}"
) > "${MANIFEST}"

say "manifest written to ${MANIFEST}"
say "verify any time with: $0 --verify"
