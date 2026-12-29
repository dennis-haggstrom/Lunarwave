#!/usr/bin/env bash
# A real TV test run: the Linux app in TV mode (--dart-define=PALANTIRI_FORCE_TV=true)
# at Google TV's size (960x540) against a fresh server with a few test films,
# driven only by remote keys (arrows, OK, Back) through xdotool.
#
# Fails when the app crashes, the remote can't open a film, or playback
# never reaches the server. Screenshots of every step land in $OUT.
#
# Usage: ci/tv-smoke.sh <server binary> <app bundle dir> <out dir>
set -euo pipefail
SERVER_BIN=$(realpath "$1"); APP_DIR=$(realpath "$2"); OUT=$(mkdir -p "$3" && realpath "$3")
WORK=$(mktemp -d); PORT=${PORT:-8431}; BASE=http://127.0.0.1:$PORT
export DISPLAY=${DISPLAY_NUM:-:91}
cleanup() { kill ${APP_PID:-} ${SRV_PID:-} ${XVFB_PID:-} 2>/dev/null || true; }
trap cleanup EXIT

step() { echo "== $*"; }
shot() { import -window root "$OUT/$1.png" 2>/dev/null || true; }
key() { for k in "$@"; do xdotool key --clearmodifiers "$k"; sleep 0.7; done; }
alive() { kill -0 "$APP_PID" 2>/dev/null || { echo "The app crashed"; tail -50 "$OUT/app.log"; exit 1; }; }

step "Test films"
mkdir -p "$WORK/movies" "$WORK/shows" "$WORK/data"
for t in "Amber Road (2019)" "Blue Harbour (2021)" "Copper Sky (2022)" "Dark Meadow (2018)"; do
  mkdir -p "$WORK/movies/$t"
  ffmpeg -loglevel error -f lavfi -i "testsrc2=size=640x360:rate=24:duration=90" -f lavfi -i "sine=frequency=440:duration=90" \
    -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac -shortest "$WORK/movies/$t/${t%% (*}.mkv"
done

# A long row too (60 more films, links to one file): racing along a row that
# is longer than the screen is what froze the Streamer.
mkdir -p "$WORK/movies/More"
for i in $(seq -w 1 60); do ln -s "$WORK/movies/Amber Road (2019)/Amber Road.mkv" "$WORK/movies/More/Extra Film $i (2020).mkv"; done

step "Server"
PALANTIRI_LISTEN=127.0.0.1:$PORT PALANTIRI_DATA="$WORK/data" PALANTIRI_MOVIES="$WORK/movies" PALANTIRI_SHOWS="$WORK/shows" \
  PALANTIRI_HWACCEL=none RUST_LOG=info,tower_http=debug "$SERVER_BIN" >"$OUT/server.log" 2>&1 &
SRV_PID=$!
for i in $(seq 60); do curl -sf "$BASE/api/health" >/dev/null && break; sleep 1; done
# The first scan may still hold the database for a moment: try a few times.
TOKEN=""
for i in $(seq 30); do
  curl -s -X POST "$BASE/api/setup" -H 'Content-Type: application/json' \
    -d '{"name":"Admin","password":"tv-smoke-test","device":"ci"}' >"$OUT/setup.json" || true
  TOKEN=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("token",""))' "$OUT/setup.json" 2>/dev/null || true)
  [ -n "$TOKEN" ] && break
  sleep 1
done
[ -n "$TOKEN" ] || { echo "Could not create the Admin account:"; cat "$OUT/setup.json"; exit 1; }
for i in $(seq 60); do
  n=$(curl -sf -H "Authorization: Bearer $TOKEN" "$BASE/api/movies" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))' || echo 0)
  [ "$n" -ge 64 ] && break; sleep 1
done
echo "films in the library: $n"; [ "$n" -ge 64 ]

step "App, signed in, at TV size"
# GitHub's machines have PipeWire's library but no sound service. mpv then stops
# its PipeWire thread as it starts, now and then waits for it for good, and the
# app stands still with it. Without PipeWire's plugins mpv passes it by.
export SPA_PLUGIN_DIR=/nonexistent
export XDG_DATA_HOME="$WORK/xdg"; mkdir -p "$XDG_DATA_HOME/app.palantiri.palantiri"
cat >"$XDG_DATA_HOME/app.palantiri.palantiri/shared_preferences.json" <<JSON
{"flutter.server":"$BASE","flutter.token":"$TOKEN","flutter.seen_change":9999,"flutter.ask_who":false,"flutter.seasonal":false}
JSON
Xvfb "$DISPLAY" -screen 0 960x540x24 >/dev/null 2>&1 & XVFB_PID=$!
sleep 2
"$APP_DIR/palantiri" >"$OUT/app.log" 2>&1 & APP_PID=$!
sleep 20; alive; shot 01-home
# Give the window the keyboard focus.
xdotool search --sync --onlyvisible --class palantiri windowactivate --sync 2>/dev/null || xdotool mousemove 480 270 click 1
sleep 1

# The window opens larger than the screen: a TV shows all of it.
xdotool search --onlyvisible --class palantiri windowmove %@ 0 0 windowsize %@ 960 540 || true
sleep 2

step "Films tab and back"
key Down Right Return; sleep 3; alive; shot 01b-films
key Down Down Right Down; sleep 1; alive; shot 01c-films-moved
key Up Up Up Up Left Left Left Left Left Left Left Left Return; sleep 3; alive; shot 01d-home

step "Move around Home with the arrows"
shot 02-tabs-focused
key Down; shot 03-first-poster
key Right Right; alive; shot 04-third-poster
key Left; alive

step "Race along the row and back (fast presses must not pile up)"
xdotool key --delay 25 $(printf 'Right %.0s' $(seq 40)); sleep 1; alive
xdotool key --delay 25 $(printf 'Left %.0s' $(seq 40)); sleep 1; alive; shot 04b-after-race
xdotool key --delay 25 $(printf 'Down Up %.0s' $(seq 15)); sleep 2; alive
# Fast presses may be dropped, so find the first row again slowly.
key Up Up Down Left Left

step "OK opens the film"
before=$(grep -c 'GET /api/movies/[0-9]*/more\|uri=/api/movies/[0-9]*/more' "$OUT/server.log" || true)
key Return; sleep 3; alive; shot 05-film
after=$(grep -c 'GET /api/movies/[0-9]*/more\|uri=/api/movies/[0-9]*/more' "$OUT/server.log" || true)
if [ "$after" -le "$before" ]; then echo "OK did not open a film page"; exit 1; fi

step "OK on Play plays it"
key Return; sleep 15; alive; shot 06-playing
key Escape; sleep 3; alive; shot 07-back-on-film
played=$(curl -sf -H "Authorization: Bearer $TOKEN" "$BASE/api/movies" | python3 -c 'import json,sys; print(max(f.get("position_secs") or 0 for f in json.load(sys.stdin)))')
echo "furthest position: $played s"
python3 -c "import sys; sys.exit(0 if float('$played') >= 3 else 1)" || { echo "Playback never reached the server"; exit 1; }

step "Screensaver-free idle and still alive"
sleep 5; alive
echo "TV test passed"
