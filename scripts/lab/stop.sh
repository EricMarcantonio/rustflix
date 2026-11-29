#!/usr/bin/env bash
# Stops only the lab server recorded in .lab/ferrofin.pid.
#
# Safety: the pid is signalled only if its command line still looks like a ferrofin-server, so a
# recycled pid can never take down an unrelated process.

set -euo pipefail

# shellcheck source-path=SCRIPTDIR
# shellcheck source=lib.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

if [ ! -f "$LAB_PIDFILE" ]; then
    log "no pidfile at $LAB_PIDFILE; nothing to stop"
    exit 0
fi

pid="$(cat "$LAB_PIDFILE" 2>/dev/null || true)"
if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
    log "pid ${pid:-<empty>} is not running; removing stale pidfile"
    rm -f "$LAB_PIDFILE"
    exit 0
fi

command_line="$(ps -p "$pid" -o command= 2>/dev/null || true)"
case "$command_line" in
    *ferrofin-server*) ;;
    *)
        log "pid $pid is not a ferrofin-server ('$command_line'); refusing to kill it"
        rm -f "$LAB_PIDFILE"
        exit 1
        ;;
esac

log "stopping ferrofin-server (pid $pid)"
kill "$pid" 2>/dev/null || true
for _ in $(seq 1 40); do
    if ! kill -0 "$pid" 2>/dev/null; then
        rm -f "$LAB_PIDFILE"
        log "stopped"
        exit 0
    fi
    sleep 0.25
done

log "still running after 10s; sending SIGKILL"
kill -9 "$pid" 2>/dev/null || true
rm -f "$LAB_PIDFILE"
log "stopped (forced)"
