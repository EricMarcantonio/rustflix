# Ferrofin compatibility lab

A throwaway Jellyfin-compatible server on loopback, for running the live tests
(`crates/app-core/tests/live_server.rs`) and for measuring what a real Ferrofin release actually
does. It closes risk R2 in `docs/production/RISK_REGISTER.md`; the measured results live in
`docs/production/PLATFORM_SUPPORT.md` and the decision is ADR-0010.

Everything the lab writes lives in `.lab/` at the repository root, which is gitignored. Deleting
`.lab/` is a complete reset: no state exists anywhere else.

## Quick start

```sh
scripts/lab/start.sh            # download + verify + extract v1.5.3, start on 127.0.0.1:8096
scripts/lab/seed.sh             # ffmpeg fixtures + "Movies" library + wait for the scan

set -a; . .lab/credentials.env; . .lab/seed.env; set +a
CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=$PWD/../target \
  cargo test -p rustflix-app-core --test live_server -- --ignored --nocapture

scripts/lab/stop.sh             # stop the lab server (pidfile only)
scripts/lab/reset.sh            # stop + delete .lab/ (add --keep-media to keep the fixtures)
```

First run downloads about 40 MB and takes roughly 30 s on this host; `start.sh` + `seed.sh` from a
cold `.lab/` complete in about 45 s in total.

## What the scripts do

| Script | Behaviour | Idempotent because |
|---|---|---|
| `start.sh` | Downloads `ferrofin-v1.5.3-aarch64-apple-darwin.tar.gz` with `gh release download`, verifies the published `.sha256` with `shasum -a 256 -c`, extracts to `.lab/server/`, deletes the tarball, writes `.lab/PROVENANCE.txt`, starts `ferrofin-server` on `127.0.0.1:8096` with a fresh data dir, waits for `/System/Info/Public`, creates the unprivileged lab user, writes `.lab/credentials.env` (mode 0600) | The extracted binary, the data dir and the credentials file are reused; a running server is reported instead of restarted |
| `stop.sh` | Kills only the pid in `.lab/ferrofin.pid`, and only if its command line still contains `ferrofin-server` | A missing or stale pidfile is cleaned up and reported |
| `make-media.sh` | Generates the fixtures with ffmpeg: 60 s H.264/AAC MP4 + external `.eng.srt` + `poster.jpg`, 60 s HEVC/AAC MKV, and `LAB_FILLER_MOVIES` (default 70) one-second fillers | A recipe manifest in `.lab/media/.manifest` plus a file count |
| `seed.sh` | Creates the `Movies` library over `.lab/media/movies`, triggers a scan, waits until the movie count is stable, writes `.lab/seed.env` with the item ids | An existing library with the same path is reused |
| `reset.sh` | `stop.sh` then `rm -rf .lab/` | — |

Nothing outside `.lab/` is touched: no global config, no shared cache, no system service.

## Configuration

Environment variables, all optional:

| Variable | Default | Meaning |
|---|---|---|
| `LAB_PORT` | `8096` | HTTP port (the data dir and credentials are shared across ports) |
| `LAB_HOST` | `127.0.0.1` | bind address; do not expose the lab |
| `LAB_DIR` | `<repo>/.lab` | lab root |
| `LAB_VERSION` | `v1.5.3` | pinned release tag; bumping it is a reviewed change |
| `FERROFIN_REPO` | `mangoleaf/ferrofin` | release source |
| `LAB_USER` | `rustflix-lab` | unprivileged user the live tests log in as |
| `LAB_ADMIN_USER` | `admin` | seeded administrator |
| `LAB_FILLER_MOVIES` | `70` | filler count; more than 60 is what makes paging testable |
| `LAB_SCAN_TIMEOUT` | `180` | seconds to wait for the scan |

## What the live tests expect

`crates/app-core/tests/live_server.rs` reads `RUSTFLIX_LIVE_SERVER`, `RUSTFLIX_LIVE_USER` and
`RUSTFLIX_LIVE_PASSWORD` (all in `credentials.env`), and optionally `RUSTFLIX_LIVE_MOVIES`,
`LAB_ALPHA_MOVIE_ID` and `LAB_ALPHA_POSTER_TAG` (all in `seed.env`). They are `#[ignore]`d, so
`-- --ignored` is required; an unset environment makes them log and return rather than fail, so a
mislabelled CI job cannot pretend the server was tested.

## Notes and gotchas

- **One login per client identity.** Ferrofin revokes the previous token when the same user
  authenticates again from the same `DeviceId`. The scripts log in once per invocation; do not add
  a second `lab_login` call for the same `DeviceId`.
- **`gh` matches the full asset name.** `--pattern 'aarch64-apple-darwin*'` matches nothing;
  `--pattern 'ferrofin-v1.5.3-aarch64-apple-darwin.tar.gz*'` works.
- **The server also opens UDP 7359** for LAN discovery on `0.0.0.0`, independently of `--bind`.
  Two labs on different ports cannot both own that port; run one at a time.
- **The reported version is `12.4.0`**, the Jellyfin compatibility level, not the Ferrofin release.
  The release is recorded in `.lab/PROVENANCE.txt`.
- **No server source is vendored, linked or built.** Only the published, checksum-verified binary
  is downloaded, and only over HTTP is it used.
- **Docker alternative** (Linux parity, not run by these scripts):

  ```sh
  docker run -d --name ferrofin-lab -p 127.0.0.1:8096:8096 \
    -v "$PWD/.lab/docker-data:/data" -v "$PWD/.lab/media/movies:/media:ro" \
    ghcr.io/mangoleaf/ferrofin:v1.5.3
  ```

  The same `seed.sh` works against it once `RUSTFLIX_LIVE_*`/`LAB_ADMIN_PASSWORD` are set by hand;
  `start.sh`/`stop.sh` are macOS/Linux-binary specific.
