#!/usr/bin/env bash
# Opens the app's pages at every kind of screen (phones, tablets, windows,
# monitors, TVs), in English and Swedish, with normal and large text, against
# a made-up library. Fails and names the page when something doesn't fit:
# app/integration_test/every_screen_test.dart does the looking.
#
# Usage: ci/every-screen.sh <server binary> [out dir]
#   AS=phone    as a phone or tablet, a computer (computer) or a TV (tv)
#   ONLY=side   only the screens with these words in their name (comma between)
#   PAGES=film   only the pages with these words in their name, after the tabs
#   PICTURES=1  saves a picture of every page in the out dir
set -euo pipefail
cd "$(dirname "$0")/.."
SERVER=$(realpath "$1"); OUT=$(mkdir -p "${2:-every-screen}" && realpath "${2:-every-screen}")
WORK=$(mktemp -d); PORT=${PORT:-8451}; LIB=$((PORT + 1)); BASE=http://127.0.0.1:$PORT; AS=${AS:-computer}
cleanup() { kill ${SRV_PID:-} ${LIB_PID:-} ${WATCH_PID:-} 2>/dev/null || true; rm -rf "$WORK"; }
trap cleanup EXIT
[ -z "${PICTURES:-}" ] || export PICTURES="$OUT/pictures"

python3 ci/pretend-library.py "$WORK/library" "$LIB" >"$OUT/library.log" 2>&1 & LIB_PID=$!
for _ in $(seq 60); do grep -q ready "$OUT/library.log" && break; sleep 1; done
mkdir -p "$WORK/data"
LUNARWAVE_LISTEN=127.0.0.1:$PORT LUNARWAVE_DATA="$WORK/data" LUNARWAVE_HWACCEL=none \
  LUNARWAVE_MOVIES="$WORK/library/movies" LUNARWAVE_SHOWS="$WORK/library/shows" \
  TMDB_API_KEY=pretend TMDB_API_URL="http://127.0.0.1:$LIB/3" TMDB_IMAGE_URL="http://127.0.0.1:$LIB/t/p" \
  "$SERVER" >"$OUT/server.log" 2>&1 & SRV_PID=$!
for _ in $(seq 60); do curl -sf "$BASE/api/health" >/dev/null && break; sleep 1; done
TOKEN=""
for _ in $(seq 30); do
  TOKEN=$(curl -s -X POST "$BASE/api/setup" -H 'Content-Type: application/json' -d '{"name":"Admin","password":"every-screen-test","device":"ci"}' \
    | python3 -c 'import json,sys; print(json.load(sys.stdin).get("token",""))' 2>/dev/null || true)
  [ -n "$TOKEN" ] && break; sleep 1
done
[ -n "$TOKEN" ] || { echo "Could not create the Admin account"; tail "$OUT/server.log"; exit 1; }
auth=(-H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json')
curl -sf -X PUT "$BASE/api/livetv/settings" "${auth[@]}" -d "{\"mode\":\"m3u\",\"m3u_url\":\"http://127.0.0.1:$LIB/list.m3u\",\"xmltv_url\":\"http://127.0.0.1:$LIB/guide.xml\"}" >/dev/null
curl -sf -X POST "$BASE/api/livetv/refresh" "${auth[@]}" >/dev/null || true
for _ in $(seq 60); do
  [ "$(curl -sf "${auth[@]}" "$BASE/api/movies" | python3 -c 'import json,sys; print(sum(1 for f in json.load(sys.stdin) if f["poster_url"]))')" = 30 ] && break; sleep 1
done
for _ in $(seq 60); do curl -sf "${auth[@]}" "$BASE/api/collections" | grep -q Northern && break; sleep 1; done
# Converted films in every stage: half copied in, ready, failed.
python3 - "$WORK/data/palantiri.db" <<'PY'
import os, sqlite3, sys
db = sqlite3.connect(sys.argv[1], timeout=30)
long_note = "no English subtitles, no Swedish subtitles, one of the sound tracks may be a commentary"
states = ["copying", "ready", "failed", "importing"]
for n, (item, path, title) in enumerate(db.execute("SELECT id, path, title FROM movies ORDER BY title LIKE 'The Extra%' DESC, title LIMIT 30").fetchall()):
    state, size, m = states[n % 4], os.path.getsize(path), os.stat(path)
    db.execute("INSERT INTO new_versions (job_id, job_at, path, output, kind, item_id, title, state, size, converted_at, ready_at, stamp, note) "
               "VALUES (?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?, ?, 'movie', ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?, ?)",
               (n, f"/downloads/{n}.mkv", f"/downloads/{n}.mkv", item, title, state, size * 2,
                "2020-01-01T00:00:00Z" if state == "copying" else "2100-01-01T00:00:00Z", f"{size}:{int(m.st_mtime)}",
                {"ready": long_note, "failed": "the disk is full. Make room and run it again"}.get(state, "")))
# Every third film in Dolby Vision, every second with Atmos, for the filter.
db.execute("INSERT OR REPLACE INTO file_formats (kind, item_id, source, vision, atmos) SELECT 'movie', id, size_bytes || ' ' || path, id % 3 = 0, id % 2 = 0 FROM movies")
db.execute("INSERT OR REPLACE INTO file_formats (kind, item_id, source, vision, atmos) SELECT 'show', s.id, 'x', 1, 1 FROM shows s")
db.commit()
PY

# GitHub's machines have PipeWire's library but no sound service. mpv then stops
# its PipeWire thread as it starts, now and then waits for it for good, and the
# app stands still with it. Without PipeWire's plugins mpv passes it by.
export SPA_PLUGIN_DIR=/nonexistent
# The app signed in, as it is on somebody's device.
export XDG_DATA_HOME="$WORK/xdg"; mkdir -p "$XDG_DATA_HOME/app.palantiri.palantiri"
cat >"$XDG_DATA_HOME/app.palantiri.palantiri/shared_preferences.json" <<JSON
{"flutter.server":"$BASE","flutter.token":"$TOKEN","flutter.seen_change":9999,"flutter.ask_who":false,"flutter.seasonal":false,"flutter.moving_home":false}
JSON
cd app
case $AS in
  tv) AS_ONE=(--dart-define=PALANTIRI_FORCE_TV=true) ;;
  phone) AS_ONE=(--dart-define=PALANTIRI_FORCE_PHONE=true) ;;
  *) AS_ONE=() ;;
esac
# Nothing new for over a minute while looking: it stands still. Writes down
# where (with gdb installed), and ends it.
(
  while sleep 10; do
    grep -q "LOOKING AT" "$OUT/app.log" 2>/dev/null || continue
    [ $(($(date +%s) - $(stat -c %Y "$OUT/app.log"))) -gt 90 ] || continue
    app=$(pgrep -f "$PWD/build/linux.*/palantiri" | head -1)
    { date; top -b -n1 | head -20; [ -z "$app" ] || ! command -v gdb >/dev/null || sudo -n timeout 60 gdb -p "$app" -batch -ex "thread 1" -ex "bt 45" -ex "thread apply all bt 25"; } >"$OUT/stands-still.log" 2>&1 || true
    [ -z "$app" ] || kill -9 "$app"
    break
  done
) & WATCH_PID=$!
timeout -k 20 20m xvfb-run -a -s "-screen 0 1600x1000x24" flutter test integration_test/every_screen_test.dart -r expanded -d linux "${AS_ONE[@]}" 2>&1 | tee "$OUT/app.log" | grep --line-buffered -vE "libEGL|MESA|VideoOutput|^\{handle|Texture ID" || {
  echo; grep "DOES NOT FIT" "$OUT/app.log" || { grep "LOOKING AT" "$OUT/app.log" | tail -1; echo "It stopped or stood still there."; }; exit 1
}
