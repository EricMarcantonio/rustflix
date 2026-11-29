#!/usr/bin/env bash
# Seeds the lab: media fixtures, a "Movies" library, and a completed library scan.
#
# Idempotent: an existing library with the same path is reused, and a scan already at the
# expected item count is not waited on again. Prints the item ids the live tests assert on.
#
# Usage:  scripts/lab/start.sh && scripts/lab/seed.sh

set -euo pipefail

# shellcheck source-path=SCRIPTDIR
# shellcheck source=lib.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

require_cmd curl
require_cmd python3

lab_load_credentials || die "no $LAB_CREDENTIALS; run scripts/lab/start.sh first"

if ! lab_health >/dev/null; then
    die "$LAB_BASE_URL is not answering; run scripts/lab/start.sh first"
fi

LIBRARY_NAME="${LAB_LIBRARY_NAME:-Movies}"
COLLECTION_TYPE="${LAB_COLLECTION_TYPE:-movies}"
MEDIA_ROOT="$LAB_MEDIA_DIR/movies"
EXPECTED_MOVIES=$((2 + LAB_FILLER_MOVIES))
SCAN_TIMEOUT="${LAB_SCAN_TIMEOUT:-180}"

"$LAB_SCRIPT_DIR/make-media.sh"

# --- library ----------------------------------------------------------------------------------
existing="$(lab_api GET /Library/VirtualFolders)"
if printf '%s' "$existing" | python3 -c '
import json, sys
want_name, want_path = sys.argv[1], sys.argv[2]
for folder in json.load(sys.stdin):
    if folder.get("Name") == want_name:
        paths = [p.get("Path") for p in folder.get("LibraryOptions", {}).get("PathInfos", [])]
        sys.exit(0 if want_path in paths else 1)
sys.exit(1)
' "$LIBRARY_NAME" "$MEDIA_ROOT"; then
    log "library '$LIBRARY_NAME' already points at $MEDIA_ROOT"
else
    body="$(python3 -c '
import json, sys
name, path, collection_type = sys.argv[1:4]
print(json.dumps({
    "Name": name,
    "CollectionType": collection_type,
    "Paths": [path],
    "RefreshLibrary": False,
    "LibraryOptions": {
        "Enabled": True,
        "EnableRealtimeMonitor": True,
        "PathInfos": [{"Path": path}],
        "AutomaticallyAddToCollection": False,
        "EnablePhotos": False,
        "SaveLocalMetadata": False,
        "EnableInternetProviders": False,
        "EnableChapterImageExtraction": False,
        "EnableTrickplayImageExtraction": False,
    },
}))
' "$LIBRARY_NAME" "$MEDIA_ROOT" "$COLLECTION_TYPE")"
    status="$(lab_api_status POST "/Library/VirtualFolders?name=$LIBRARY_NAME&collectionType=$COLLECTION_TYPE" "$body")"
    [ "$status" = "204" ] || [ "$status" = "200" ] || die "library creation failed (HTTP $status)"
    log "created library '$LIBRARY_NAME' -> $MEDIA_ROOT"
fi

# --- scan -------------------------------------------------------------------------------------
# One login only. Ferrofin revokes the previous token when the same user authenticates again
# from the same DeviceId, so a second `lab_login` would invalidate the first token.
session="$(lab_login "$RUSTFLIX_LIVE_USER" "$RUSTFLIX_LIVE_PASSWORD")"
token="$(printf '%s' "$session" | json_get AccessToken)"
user_id="$(printf '%s' "$session" | json_get User.Id)"
[ -n "$user_id" ] || die "could not resolve the id of '$RUSTFLIX_LIVE_USER'"

movies_json() {
    curl -sS -m 30 "$LAB_BASE_URL/Items?userId=$user_id&includeItemTypes=Movie&recursive=true&sortBy=SortName&sortOrder=Ascending&limit=500" \
        -H "Authorization: MediaBrowser Client=\"rustflix-lab\", Device=\"rustflix-lab-cli\", DeviceId=\"rustflix-lab-cli\", Version=\"1.0\", Token=\"$token\""
}

lab_api_status POST /Library/Refresh >/dev/null || true

waited=0
stable=0
total=0
while [ "$waited" -lt "$SCAN_TIMEOUT" ]; do
    total="$(movies_json | json_get TotalRecordCount)"
    total="${total:-0}"
    if [ "$total" -ge "$EXPECTED_MOVIES" ]; then
        stable=$((stable + 1))
        [ "$stable" -ge 2 ] && break
    else
        stable=0
    fi
    sleep 2
    waited=$((waited + 2))
done

[ "$total" -ge "$EXPECTED_MOVIES" ] ||
    die "library scan reached $total movies in ${SCAN_TIMEOUT}s (expected $EXPECTED_MOVIES); see $LAB_LOG"

movies_json >"$LAB_DIR/seed.items.json"

alpha_id="$(python3 -c '
import json, sys
items = json.load(open(sys.argv[1]))["Items"]
match = [i["Id"] for i in items if i["Name"].startswith("Alpha Lab Movie")]
print(match[0] if match else "")
' "$LAB_DIR/seed.items.json")"
bravo_id="$(python3 -c '
import json, sys
items = json.load(open(sys.argv[1]))["Items"]
match = [i["Id"] for i in items if i["Name"].startswith("Bravo Lab Movie")]
print(match[0] if match else "")
' "$LAB_DIR/seed.items.json")"

[ -n "$alpha_id" ] || die "the seeded library has no 'Alpha Lab Movie' item; check $LAB_LOG"
[ -n "$bravo_id" ] || die "the seeded library has no 'Bravo Lab Movie' item; check $LAB_LOG"

alpha_detail="$(curl -sS -m 30 "$LAB_BASE_URL/Items/$alpha_id?userId=$user_id" \
    -H "Authorization: MediaBrowser Client=\"rustflix-lab\", Device=\"rustflix-lab-cli\", DeviceId=\"rustflix-lab-cli\", Version=\"1.0\", Token=\"$token\"")"
poster_tag="$(printf '%s' "$alpha_detail" | json_get ImageTags.Primary)"
stream_kinds="$(printf '%s' "$alpha_detail" | python3 -c '
import json, sys
item = json.load(sys.stdin)
streams = item.get("MediaStreams") or []
print(",".join(sorted({s.get("Type", "?") for s in streams})))
')"

umask 077
{
    printf '# Generated by scripts/lab/seed.sh - item ids for the live suite, never commit.\n'
    printf 'LAB_SEEDED_MOVIES=%s\n' "$total"
    printf 'LAB_ALPHA_MOVIE_ID=%s\n' "$alpha_id"
    printf 'LAB_BRAVO_MOVIE_ID=%s\n' "$bravo_id"
    printf 'LAB_ALPHA_POSTER_TAG=%s\n' "$poster_tag"
} >"$LAB_SEED_FILE"
chmod 600 "$LAB_SEED_FILE"

cat <<EOF

Lab library seeded.
  library:        $LIBRARY_NAME (collectionType=$COLLECTION_TYPE) -> $MEDIA_ROOT
  movies scanned: $total (expected $EXPECTED_MOVIES)
  Alpha Lab Movie $alpha_id   poster tag: ${poster_tag:-<none>}   streams: ${stream_kinds:-<none>}
  Bravo Lab Movie $bravo_id

  item ids:       $LAB_SEED_FILE
  full list:      $LAB_DIR/seed.items.json

Next:
  set -a; . $LAB_CREDENTIALS; . $LAB_SEED_FILE; set +a
  CARGO_BUILD_JOBS=2 cargo test -p rustflix-app-core --test live_server -- --ignored --nocapture

EOF
