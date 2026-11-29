#!/usr/bin/env bash
# Full lab reset: stop the server, then delete .lab/ (binary, data, media, credentials, logs).
#
# `.lab/` is gitignored and holds nothing that is not regenerable, so this is the supported way
# to get back to a first-run server. Pass --keep-media to skip regenerating the fixtures.

set -euo pipefail

# shellcheck source-path=SCRIPTDIR
# shellcheck source=lib.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

keep_media=0
for arg in "$@"; do
    case "$arg" in
        --keep-media) keep_media=1 ;;
        *) die "unknown argument: $arg (usage: reset.sh [--keep-media])" ;;
    esac
done

"$LAB_SCRIPT_DIR/stop.sh" || true

if [ "$keep_media" = "1" ] && [ -d "$LAB_MEDIA_DIR" ]; then
    stash="$(mktemp -d)"
    log "keeping media fixtures"
    mv "$LAB_MEDIA_DIR" "$stash/media"
    rm -rf "$LAB_DIR"
    mkdir -p "$LAB_DIR"
    mv "$stash/media" "$LAB_MEDIA_DIR"
    rmdir "$stash" 2>/dev/null || true
else
    rm -rf "$LAB_DIR"
fi

log "reset complete: $LAB_DIR removed"
log "run scripts/lab/start.sh && scripts/lab/seed.sh to rebuild"
