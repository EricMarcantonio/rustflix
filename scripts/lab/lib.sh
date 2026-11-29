#!/usr/bin/env bash
# Shared configuration and helpers for the Ferrofin compatibility lab.
#
# Sourced by start.sh / stop.sh / seed.sh / reset.sh. Every path the lab writes lives under
# `.lab/` at the repository root, which is gitignored: deleting that directory is a full reset.
#
# Nothing here talks to a server except over HTTP. The Ferrofin release tarball is downloaded,
# sha256-verified and extracted; no server source is vendored, linked or built.
#
# shellcheck shell=bash
# shellcheck disable=SC2034  # consumed by the scripts that source this file

set -euo pipefail

LAB_SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$LAB_SCRIPT_DIR/../.." && pwd)"

# --- pinned release ---------------------------------------------------------------------------
# Bumping this pin is a reviewed change (ADR-0010): the lab must break deliberately, not silently.
LAB_VERSION="${LAB_VERSION:-v1.5.3}"
FERROFIN_REPO="${FERROFIN_REPO:-mangoleaf/ferrofin}"

# --- lab layout -------------------------------------------------------------------------------
LAB_DIR="${LAB_DIR:-$REPO_ROOT/.lab}"
LAB_SERVER_DIR="$LAB_DIR/server"
LAB_DATA_DIR="$LAB_DIR/data"
LAB_MEDIA_DIR="$LAB_DIR/media"
LAB_DOWNLOAD_DIR="$LAB_DIR/download"
LAB_CREDENTIALS="$LAB_DIR/credentials.env"
LAB_SEED_FILE="$LAB_DIR/seed.env"
LAB_PIDFILE="$LAB_DIR/ferrofin.pid"
LAB_LOG="$LAB_DIR/server.log"
LAB_PROVENANCE="$LAB_DIR/PROVENANCE.txt"

# --- listener ---------------------------------------------------------------------------------
LAB_HOST="${LAB_HOST:-127.0.0.1}"
LAB_PORT="${LAB_PORT:-8096}"
LAB_BASE_URL="${LAB_BASE_URL:-http://$LAB_HOST:$LAB_PORT}"

# --- generated credentials (never committed; written 0600 under .lab/) ------------------------
LAB_ADMIN_USER="${LAB_ADMIN_USER:-admin}"
LAB_USER="${LAB_USER:-rustflix-lab}"

# --- seed shape ---------------------------------------------------------------------------------
# 2 named movies + N filler movies. Paging needs more than one page of PAGE_SIZE (60) items.
LAB_FILLER_MOVIES="${LAB_FILLER_MOVIES:-70}"

log() { printf '[lab] %s\n' "$*" >&2; }
die() { printf '[lab] error: %s\n' "$*" >&2; exit 1; }

require_cmd() {
    command -v "$1" >/dev/null 2>&1 || die "required command not found: $1"
}

# Platform triple of the pinned release asset for this host.
lab_triple() {
    local os arch
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os" in
        Darwin)
            case "$arch" in
                arm64 | aarch64) printf 'aarch64-apple-darwin' ;;
                x86_64) printf 'x86_64-apple-darwin' ;;
                *) die "unsupported macOS architecture: $arch" ;;
            esac
            ;;
        Linux)
            case "$arch" in
                aarch64 | arm64) printf 'aarch64-unknown-linux-gnu' ;;
                x86_64) printf 'x86_64-unknown-linux-gnu' ;;
                *) die "unsupported Linux architecture: $arch" ;;
            esac
            ;;
        *) die "unsupported platform: $os (use the Docker path documented in PLATFORM_SUPPORT.md)" ;;
    esac
}

lab_asset() { printf 'ferrofin-%s-%s.tar.gz' "$LAB_VERSION" "$(lab_triple)"; }

lab_server_binary() {
    printf '%s/ferrofin-%s-%s/ferrofin-server' "$LAB_SERVER_DIR" "$LAB_VERSION" "$(lab_triple)"
}

sha256_check() {
    # $1 = file to check, $2 = published checksum file (same directory as $1)
    local file="$1" sums="$2"
    if command -v shasum >/dev/null 2>&1; then
        (cd "$(dirname "$file")" && shasum -a 256 -c "$(basename "$sums")")
    elif command -v sha256sum >/dev/null 2>&1; then
        (cd "$(dirname "$file")" && sha256sum -c "$(basename "$sums")")
    else
        die "no sha256 tool found (need shasum or sha256sum)"
    fi
}

sha256_of() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

# Downloads, verifies and extracts the pinned server binary. Idempotent: the extracted binary is
# reused. The tarball is deleted after extraction to keep `.lab/` small.
lab_ensure_server() {
    local bin asset dir
    bin="$(lab_server_binary)"
    if [ -x "$bin" ]; then
        return 0
    fi

    asset="$(lab_asset)"
    mkdir -p "$LAB_DOWNLOAD_DIR" "$LAB_SERVER_DIR"

    log "downloading $asset from $FERROFIN_REPO@$LAB_VERSION"
    # `gh` matches asset globs against the full name; the short form ('aarch64-*') matches
    # nothing, so the exact filenames are passed.
    if command -v gh >/dev/null 2>&1; then
        gh release download "$LAB_VERSION" --repo "$FERROFIN_REPO" \
            --pattern "$asset" --pattern "$asset.sha256" --dir "$LAB_DOWNLOAD_DIR" \
            --clobber >/dev/null
    else
        log "gh not available; falling back to the public release URL"
        curl -sSfL -o "$LAB_DOWNLOAD_DIR/$asset" \
            "https://github.com/$FERROFIN_REPO/releases/download/$LAB_VERSION/$asset"
        curl -sSfL -o "$LAB_DOWNLOAD_DIR/$asset.sha256" \
            "https://github.com/$FERROFIN_REPO/releases/download/$LAB_VERSION/$asset.sha256"
    fi

    [ -f "$LAB_DOWNLOAD_DIR/$asset" ] || die "download did not produce $asset"
    [ -f "$LAB_DOWNLOAD_DIR/$asset.sha256" ] || die "download did not produce $asset.sha256"

    local digest
    digest="$(sha256_of "$LAB_DOWNLOAD_DIR/$asset")"
    sha256_check "$LAB_DOWNLOAD_DIR/$asset" "$LAB_DOWNLOAD_DIR/$asset.sha256" >/dev/null ||
        die "sha256 mismatch for $asset (published: $(awk '{print $1}' "$LAB_DOWNLOAD_DIR/$asset.sha256"), actual: $digest)"
    log "sha256 verified: $digest"

    mkdir -p "$LAB_SERVER_DIR"
    tar xzf "$LAB_DOWNLOAD_DIR/$asset" -C "$LAB_SERVER_DIR"
    [ -x "$(lab_server_binary)" ] || die "extracted archive does not contain ferrofin-server"

    {
        printf 'repo=%s\n' "$FERROFIN_REPO"
        printf 'release=%s\n' "$LAB_VERSION"
        printf 'asset=%s\n' "$asset"
        printf 'sha256=%s\n' "$digest"
        printf 'triple=%s\n' "$(lab_triple)"
        printf 'downloaded_at=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    } >"$LAB_PROVENANCE"

    local dir="$LAB_DOWNLOAD_DIR"
    rm -f "$dir/$asset" "$dir/$asset.sha256"
    rmdir "$dir" 2>/dev/null || true
    log "extracted $(lab_server_binary)"
}

lab_health() { curl -fsS -m 2 "$LAB_BASE_URL/System/Info/Public" 2>/dev/null; }

lab_running_pid() {
    [ -f "$LAB_PIDFILE" ] || return 1
    local pid
    pid="$(cat "$LAB_PIDFILE" 2>/dev/null || true)"
    [ -n "$pid" ] || return 1
    kill -0 "$pid" 2>/dev/null || return 1
    printf '%s' "$pid"
}

lab_wait_for_http() {
    local deadline="${1:-60}" waited=0
    while [ "$waited" -lt "$deadline" ]; do
        if lab_health >/dev/null; then
            return 0
        fi
        sleep 1
        waited=$((waited + 1))
    done
    return 1
}

# Reads a dotted path out of JSON on stdin, e.g. `json_get ServerId` or `json_get User.Id`.
json_get() {
    python3 -c '
import json, sys
path = sys.argv[1].split(".")
data = json.load(sys.stdin)
for key in path:
    if isinstance(data, list):
        data = data[int(key)]
    elif isinstance(data, dict):
        data = data.get(key)
    else:
        data = None
    if data is None:
        print("")
        sys.exit(0)
print(data if isinstance(data, str) else json.dumps(data))
' "$1"
}

# Authenticates over HTTP and prints the access token. $1 = user, $2 = password.
lab_login() {
    local user="$1" password="$2"
    curl -fsS -m 10 -X POST "$LAB_BASE_URL/Users/AuthenticateByName" \
        -H 'Authorization: MediaBrowser Client="rustflix-lab", Device="rustflix-lab-cli", DeviceId="rustflix-lab-cli", Version="1.0"' \
        -H 'Content-Type: application/json' \
        -d "$(printf '{"Username":"%s","Pw":"%s"}' "$user" "$password")"
}

lab_admin_token() {
    lab_login "$LAB_ADMIN_USER" "$LAB_ADMIN_PASSWORD" | json_get AccessToken
}

# Authenticated request against the lab. $1 = method, $2 = path, $3 = optional JSON body.
lab_api() {
    local method="$1" path="$2" body="${3:-}" token
    token="$(lab_admin_token)"
    if [ -n "$body" ]; then
        curl -sS -m 30 -X "$method" "$LAB_BASE_URL$path" \
            -H "Authorization: MediaBrowser Client=\"rustflix-lab\", Device=\"rustflix-lab-cli\", DeviceId=\"rustflix-lab-cli\", Version=\"1.0\", Token=\"$token\"" \
            -H 'Content-Type: application/json' -d "$body"
    else
        curl -sS -m 30 -X "$method" "$LAB_BASE_URL$path" \
            -H "Authorization: MediaBrowser Client=\"rustflix-lab\", Device=\"rustflix-lab-cli\", DeviceId=\"rustflix-lab-cli\", Version=\"1.0\", Token=\"$token\""
    fi
}

lab_api_status() {
    local method="$1" path="$2" body="${3:-}" token
    token="$(lab_admin_token)"
    if [ -n "$body" ]; then
        curl -sS -o /dev/null -m 30 -X "$method" "$LAB_BASE_URL$path" \
            -H "Authorization: MediaBrowser Client=\"rustflix-lab\", Device=\"rustflix-lab-cli\", DeviceId=\"rustflix-lab-cli\", Version=\"1.0\", Token=\"$token\"" \
            -H 'Content-Type: application/json' -d "$body" -w '%{http_code}'
    else
        curl -sS -o /dev/null -m 30 -X "$method" "$LAB_BASE_URL$path" \
            -H "Authorization: MediaBrowser Client=\"rustflix-lab\", Device=\"rustflix-lab-cli\", DeviceId=\"rustflix-lab-cli\", Version=\"1.0\", Token=\"$token\"" \
            -w '%{http_code}'
    fi
}

# Loads .lab/credentials.env so start/seed share the same generated secrets.
lab_load_credentials() {
    [ -f "$LAB_CREDENTIALS" ] || return 1
    # shellcheck disable=SC1090
    . "$LAB_CREDENTIALS"
}

lab_write_credentials() {
    local admin_password="$1" user_password="$2"
    umask 077
    {
        printf '# Generated by scripts/lab/start.sh - local lab credentials, never commit.\n'
        printf '# Source it before running the live suite:  set -a; . .lab/credentials.env; set +a\n'
        printf 'RUSTFLIX_LIVE_SERVER=%s\n' "$LAB_BASE_URL"
        printf 'RUSTFLIX_LIVE_USER=%s\n' "$LAB_USER"
        printf 'RUSTFLIX_LIVE_PASSWORD=%s\n' "$user_password"
        printf 'LAB_ADMIN_USER=%s\n' "$LAB_ADMIN_USER"
        printf 'LAB_ADMIN_PASSWORD=%s\n' "$admin_password"
        printf 'LAB_PORT=%s\n' "$LAB_PORT"
        printf 'LAB_SERVER_VERSION=%s\n' "$LAB_VERSION"
    } >"$LAB_CREDENTIALS"
    chmod 600 "$LAB_CREDENTIALS"
}

lab_random_secret() {
    python3 -c 'import secrets; print(secrets.token_urlsafe(18))'
}
