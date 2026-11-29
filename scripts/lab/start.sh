#!/usr/bin/env bash
# Starts the pinned Ferrofin compatibility lab on 127.0.0.1:8096 (port configurable).
#
# Idempotent: a second run reuses the extracted binary, the data directory and the generated
# credentials, and reports the running server instead of starting a second one.
#
# Usage:
#   scripts/lab/start.sh                 # download/verify/extract if needed, then start
#   LAB_PORT=8097 scripts/lab/start.sh   # different port (data dir and credentials are shared)
#
# Environment: LAB_PORT, LAB_HOST, LAB_DIR, LAB_VERSION, LAB_USER, LAB_ADMIN_USER,
#              FERROFIN_REPO. See scripts/lab/README.md.

set -euo pipefail

# shellcheck source-path=SCRIPTDIR
# shellcheck source=lib.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

require_cmd curl
require_cmd python3
require_cmd tar

mkdir -p "$LAB_DIR" "$LAB_DATA_DIR" "$LAB_MEDIA_DIR"

# --- already running? -------------------------------------------------------------------------
if pid="$(lab_running_pid)" && lab_health >/dev/null; then
    info="$(lab_health)"
    log "already running (pid $pid) at $LAB_BASE_URL"
    printf 'server:   %s\n' "$LAB_BASE_URL"
    printf 'version:  %s\n' "$(printf '%s' "$info" | json_get Version)"
    if lab_load_credentials; then
        printf 'user:     %s\n' "${RUSTFLIX_LIVE_USER:-?}"
        printf 'password: read %s\n' "$LAB_CREDENTIALS"
    else
        log "no $LAB_CREDENTIALS yet; run scripts/lab/seed.sh after this script"
    fi
    exit 0
fi

# A listener that is not ours must not be adopted: the lab only ever owns its own pidfile.
if lab_health >/dev/null; then
    die "$LAB_BASE_URL answers but no lab pidfile ($LAB_PIDFILE) owns it; stop that server or set LAB_PORT"
fi

# --- credentials ------------------------------------------------------------------------------
# Generated once per lab data directory and then reused, so a re-run does not invalidate the
# user the live tests log in as.
if lab_load_credentials; then
    log "reusing credentials from $LAB_CREDENTIALS"
else
    lab_write_credentials "$(lab_random_secret)" "$(lab_random_secret)"
    lab_load_credentials || die "wrote $LAB_CREDENTIALS but could not read it back"
    log "generated credentials -> $LAB_CREDENTIALS"
fi
admin_password="$LAB_ADMIN_PASSWORD"
user_password="$RUSTFLIX_LIVE_PASSWORD"

# --- server binary ----------------------------------------------------------------------------
lab_ensure_server

# --- start ------------------------------------------------------------------------------------
: >"$LAB_LOG"
log "starting $(lab_server_binary) on $LAB_BASE_URL (data dir $LAB_DATA_DIR)"
FERROFIN_ADMIN_PASSWORD="$admin_password" \
    nohup "$(lab_server_binary)" \
    --data-dir "$LAB_DATA_DIR" \
    --bind "$LAB_HOST" \
    --port "$LAB_PORT" \
    >>"$LAB_LOG" 2>&1 &
echo "$!" >"$LAB_PIDFILE"

if ! lab_wait_for_http 60; then
    log "server did not answer within 60s; last log lines:"
    tail -20 "$LAB_LOG" >&2 || true
    die "start failed"
fi

info="$(lab_health)"
server_version="$(printf '%s' "$info" | json_get Version)"
server_name="$(printf '%s' "$info" | json_get ServerName)"
log "server up: $server_name (reported version $server_version)"

# --- lab user ---------------------------------------------------------------------------------
# The live suite logs in as an unprivileged user, which is what the desktop app gets. Creating
# it here (not in seed.sh) keeps `start.sh` the only script that touches accounts.
users="$(lab_api GET /Users)"

if printf '%s' "$users" | python3 -c '
import json, sys
want = sys.argv[1]
names = [u.get("Name") for u in json.load(sys.stdin)]
sys.exit(0 if want in names else 1)
' "$LAB_USER" >/dev/null; then
    log "user '$LAB_USER' already exists"
else
    created="$(lab_api POST /Users/New "$(printf '{"Name":"%s"}' "$LAB_USER")")"
    user_id="$(printf '%s' "$created" | json_get Id)"
    [ -n "$user_id" ] || die "could not create user '$LAB_USER'"
    status="$(lab_api_status POST "/Users/$user_id/Password" \
        "$(printf '{"CurrentPw":"","NewPw":"%s"}' "$user_password")")"
    [ "$status" = "204" ] || die "could not set the password for '$LAB_USER' (HTTP $status)"
    log "created user '$LAB_USER'"
fi

# Re-write the credentials file with the values actually in force (port may have changed).
lab_write_credentials "$admin_password" "$user_password"

# --- report -----------------------------------------------------------------------------------
cat <<EOF

Ferrofin lab is up.
  url:        $LAB_BASE_URL
  version:    $LAB_VERSION (server reports $server_version)
  data dir:   $LAB_DATA_DIR
  log:        $LAB_LOG
  pid:        $(cat "$LAB_PIDFILE")
  credentials: $LAB_CREDENTIALS (mode 0600)

  user:       $LAB_USER / <generated password in credentials.env>
  admin:      $LAB_ADMIN_USER / <generated password in credentials.env>

Next:
  scripts/lab/seed.sh                  # create the media fixtures + library, wait for the scan
  set -a; . $LAB_CREDENTIALS; set +a   # export RUSTFLIX_LIVE_* for the live suite
  CARGO_BUILD_JOBS=2 cargo test -p rustflix-app-core --test live_server -- --ignored
  scripts/lab/stop.sh                  # stop this server (pidfile only)
  rm -rf $LAB_DIR                       # full reset: binary, data, media, credentials

EOF
