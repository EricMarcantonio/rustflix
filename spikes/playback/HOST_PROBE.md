# Host probe — T4 playback spike (raw evidence)

Recorded: 2026-11-28 (UTC), host `macOS 27.2.1` (26B131), `arm64`, worktree
`.agent-worktrees/playback-spike` on branch `agent/playback-spike`.

Rule applied: **nothing was installed and no system state was modified.** Every command below was
read-only (`brew list`, `which`, `ls`, `pkg-config`, `curl`) or a project-local `cargo build`
inside `spikes/playback/**`, which is not a workspace member.

## 1. Media stacks present on this host

```
$ brew list --versions mpv
exit=1                     # not installed, no output

$ which mpv
mpv not found

$ mpv --version
/bin/bash: mpv: command not found

$ ls -d /opt/homebrew/include/mpv /usr/local/include/mpv
ls: /opt/homebrew/include/mpv: No such file or directory
ls: /usr/local/include/mpv: No such file or directory

$ ls -l /opt/homebrew/lib/libmpv* /usr/local/lib/libmpv*
ls: /opt/homebrew/lib/libmpv*: No such file or directory
ls: /usr/local/lib/libmpv*: No such file or directory

$ brew list --versions gstreamer
exit=1                     # not installed, no output

$ which gst-inspect-1.0
gst-inspect-1.0 not found

$ gst-inspect-1.0 --version
/bin/bash: gst-inspect-1.0: command not found

$ ls -d /opt/homebrew/include/gstreamer-1.0 /usr/local/include/gstreamer-1.0
ls: /opt/homebrew/include/gstreamer-1.0: No such file or directory
ls: /usr/local/include/gstreamer-1.0: No such file or directory

$ ls /opt/homebrew/lib/libgstreamer*
ls: /opt/homebrew/lib/libgstreamer*: No such file or directory

$ which pkg-config
pkg-config MISSING

$ pkg-config --modversion mpv
/bin/bash: pkg-config: command not found        (exit 127)
```

Conclusion: **no libmpv, no GStreamer runtime, no GStreamer dev headers, and no `pkg-config`.**
Nothing on this host can decode or present video through either candidate framework.

Present and usable as a fallback decoder only (not a playback framework):

```
$ brew list --versions ffmpeg
ffmpeg 9.0.2_1

$ ffmpeg -version | head -2
ffmpeg version 9.0.2 Copyright (c) 2000-2026 the FFmpeg developers
built with Apple clang version 21.0.0 (clang-2100.3.34.2)

$ ls /opt/homebrew/include/libavcodec | head -3
ac3_parser.h
adts_parser.h
avcodec.h

$ ls /opt/homebrew/lib/libavcodec* | head -3
/opt/homebrew/lib/libavcodec.63.1.102.dylib
/opt/homebrew/lib/libavcodec.63.dylib
/opt/homebrew/lib/libavcodec.a
```

## 2. Toolchain

```
$ sw_vers
ProductName:            macOS
ProductVersion:         27.2.1
BuildVersion:           26B131

$ uname -m
arm64

$ xcode-select -p
/Library/Developer/CommandLineTools

$ xcrun --show-sdk-version
27.2

$ rustc -vV
rustc 1.99.1 (58cf8f9c3 2026-10-13)
host: aarch64-apple-darwin
LLVM version: 23.1.1

$ cargo --version
cargo 1.99.1 (5f94df478 2026-08-27)
```

## 3. Ability to reach crates.io (needed for any dependency work)

```
$ curl -sS -m 10 -o /dev/null -w "%{http_code}\n" https://index.crates.io/config.json
200
```

## 4. Playback prerequisites absent from this host

```
$ find . -maxdepth 4 \( -name '*.mp4' -o -name '*.mkv' -o -name '*.m3u8' -o -name '*.webm' \)
(no results)

$ echo "${RUSTFLIX_LIVE_SERVER:-<unset>}"
<unset>

$ echo "DISPLAY=${DISPLAY:-<unset>}"
DISPLAY=<unset>
```

So there is **no media file, no Ferrofin/Jellyfin server, and no GUI session variable** available to
this agent. Nothing in this spike could play a frame.

## 5. Probe build A — `libmpv2` (crates.io 7.0.1)

`spikes/playback/mpv-probe` (`[workspace]` empty table, so it is *not* a RustFlix workspace member):

```
$ cd spikes/playback/mpv-probe && CARGO_BUILD_JOBS=2 cargo build
    Updating crates.io index
     Locking 2 packages to highest compatible versions
 Downloading crates ...
  Downloaded libmpv2 v7.0.1
  Downloaded libmpv2-sys v4.0.1
   Compiling libmpv2-sys v4.0.1
   Compiling libmpv2 v7.0.1
   Compiling mpv-probe v0.0.0 (...)
error: linking with `cc` failed: exit status: 1
  ...
  = note: ld: library 'mpv' not found
          clang: error: linker command failed with exit code 1 (use -v to see invocation)

error: could not compile `mpv-probe` (bin "mpv-probe") due to 1 previous error
EXIT=101
```

Measured facts:

- The Rust side of libmpv is **cheap**: the whole dependency graph is 3 packages
  (`libmpv2`, `libmpv2-sys`, the probe), 4.4 MB of `target/`, compiled in seconds on this host.
- `libmpv2-sys` 4.0.1 needs no `bindgen`/`clang` at build time (pre-generated bindings) and emits
  `cargo:rustc-link-lib=mpv` — see `build.rs` in the crate.
- The blocker is exactly one line: **`ld: library 'mpv' not found`.** Installing libmpv (or building
  it) is required before any engine code can even link, let alone play.

## 6. Probe build B — `gstreamer` 0.25 / `gstreamer-video` 0.25

`spikes/playback/gst-probe`:

```
$ cd spikes/playback/gst-probe && CARGO_BUILD_JOBS=2 cargo build
  ...
  cargo:warning=Could not run `PKG_CONFIG_ALLOW_SYSTEM_CFLAGS=1 pkg-config --libs --cflags glib-2.0 'glib-2.0 >= 2.56'`
  The pkg-config command could not be found.

  Most likely, you need to install a pkg-config package for your OS.
  Try `brew install pkgconf` if you have Homebrew.
  ...
warning: build failed, waiting for other jobs to finish...
EXIT=101
```

Measured facts:

- Dependency graph is **62 packages** (vs 3 for libmpv) before any plugin work, pulling the whole
  `glib`/`gobject`/`gio` `-sys` stack (`glib 0.22.11`, `gobject-sys 0.22.9`, `gstreamer-sys 0.25.4`,
  `gstreamer-video-sys 0.25.4`), 30 MB of `target/`, and it fails at the first `-sys` crate.
- Failure is `pkg-config` + `glib-2.0 >= 2.56`, i.e. the build requires a *system* GStreamer/GLib
  development installation, not just a Rust crate.
