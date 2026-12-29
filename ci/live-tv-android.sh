#!/usr/bin/env bash
# Live TV on Android in TV mode, in an emulator that is already running:
# a fresh server, a pretend provider (ci/pretend-tv.py), and the remote's
# keys. Every channel must still be moving half a minute after it was opened.
#
# Usage: ci/live-tv-android.sh <server binary> <x86_64 apk> <out dir>
set -euo pipefail
SERVER_BIN=$(realpath "$1"); APK=$(realpath "$2"); OUT=$(mkdir -p "$3" && realpath "$3")
HERE=$(dirname "$(realpath "$0")"); WORK=$(mktemp -d); PORT=8431; BASE=http://127.0.0.1:$PORT
APP=app.palantiri.palantiri; DATA=/data/data/$APP
# The pictures, small, in the log too.
pictures() {
  python3 - "$OUT" <<'P'
import base64, io, pathlib, sys
from PIL import Image
for f in sorted(pathlib.Path(sys.argv[1]).glob("*.png")):
    try:
        im = Image.open(f).convert("RGB")
    except Exception:
        continue
    im.thumbnail((480, 270))
    b = io.BytesIO()
    im.save(b, "JPEG", quality=55)
    print(f"PICTURE {f.stem} {base64.b64encode(b.getvalue()).decode()}")
P
}
cleanup() { pictures || true; adb logcat -d >"$OUT/logcat.txt" 2>/dev/null || true; kill ${SRV_PID:-} ${TV_PID:-} 2>/dev/null || true; }
trap cleanup EXIT
step() { echo "== $*"; }
shot() { adb exec-out screencap -p >"$OUT/$1.png"; }
key() { local k; for k in "$@"; do adb shell input keyevent "$k"; sleep 1; done; }
up=19; down=20; left=21; right=22; ok=23; back=4

step "Test channels"
mkdir -p "$WORK/tv" "$WORK/movies" "$WORK/shows" "$WORK/data"
pic() { echo -f lavfi -i "testsrc2=size=$1:rate=$2:duration=60" -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=60"; }
# As broadcast: interlaced, key pictures that aren't IDR, the old MPEG sound.
ffmpeg -loglevel error $(pic 1280x720 50) -vf "tinterlace=interleave_top,setfield=tff" -c:v libx264 -preset veryfast -b:v 3M \
  -flags +ilme+ildct -x264-params "tff=1:open-gop=1:keyint=50:min-keyint=25:bframes=3" -pix_fmt yuv420p \
  -c:a mp2 -b:a 192k -ac 2 -f mpegts "$WORK/tv/1 broadcast.ts"
ffmpeg -loglevel error $(pic 1280x720 50) -c:v libx264 -preset veryfast -b:v 3M -g 100 -pix_fmt yuv420p \
  -c:a aac -ac 2 -f mpegts "$WORK/tv/2 aac.ts"
ffmpeg -loglevel error $(pic 1280x720 25) -c:v libx264 -preset veryfast -b:v 3M -g 50 -pix_fmt yuv420p \
  -c:a ac3 -ac 2 -f mpegts "$WORK/tv/3 dolby.ts"
python3 "$HERE/pretend-tv.py" 8432 "$WORK/tv" >"$OUT/provider.log" 2>&1 & TV_PID=$!

step "Server"
PALANTIRI_LISTEN=0.0.0.0:$PORT PALANTIRI_DATA="$WORK/data" PALANTIRI_MOVIES="$WORK/movies" PALANTIRI_SHOWS="$WORK/shows" \
  PALANTIRI_HWACCEL=none RUST_LOG=info,tower_http=debug "$SERVER_BIN" >"$OUT/server.log" 2>&1 & SRV_PID=$!
for i in $(seq 60); do curl -sf "$BASE/api/health" >/dev/null && break; sleep 1; done
TOKEN=$(curl -sf --retry 10 --retry-all-errors --retry-delay 1 -X POST "$BASE/api/setup" -H 'Content-Type: application/json' \
  -d '{"name":"Admin","password":"live-tv-test","device":"ci"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
auth=(-H "Authorization: Bearer $TOKEN")
curl -sf "${auth[@]}" -X PUT "$BASE/api/livetv/settings" -H 'Content-Type: application/json' \
  -d '{"mode":"m3u","m3u_url":"http://127.0.0.1:8432/list.m3u"}' >/dev/null
n=0
for i in $(seq 30); do
  n=$(curl -sf "${auth[@]}" "$BASE/api/livetv/channels" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["channels"]))')
  [ "$n" -eq 3 ] && break; sleep 1
done
echo "channels: $n"; [ "$n" -eq 3 ]

step "Make the emulator a TV"
adb root; sleep 3; adb wait-for-device
adb shell setenforce 0
adb shell 'rm -rf /data/local/tmp/perm; mkdir /data/local/tmp/perm; cp -a /vendor/etc/permissions/. /data/local/tmp/perm/
  echo "<permissions><feature name=\"android.software.leanback\"/></permissions>" > /data/local/tmp/perm/tv.xml
  chmod -R a+rX /data/local/tmp/perm
  B="mount -o bind /data/local/tmp/perm /vendor/etc/permissions"
  $B || nsenter --mount=/proc/1/ns/mnt $B || nsenter -m/proc/1/ns/mnt $B
  grep -q /vendor/etc/permissions /proc/1/mounts || nsenter --mount=/proc/1/ns/mnt $B
  grep /vendor/etc/permissions /proc/1/mounts
  setprop sys.boot_completed 0; stop; start'
for i in $(seq 120); do [ "$(adb shell getprop sys.boot_completed | tr -d '\r')" = 1 ] && break; sleep 2; done
sleep 10
adb shell pm list features | grep leanback
adb shell wm size 1920x1080; adb shell wm density 320
adb shell settings put system user_rotation 0
adb shell settings put system accelerometer_rotation 0

step "App, signed in"
adb install -r "$APK"
cat >"$WORK/prefs.xml" <<XML
<?xml version='1.0' encoding='utf-8' standalone='yes' ?>
<map>
<string name="flutter.server">http://10.0.2.2:$PORT</string>
<string name="flutter.token">$TOKEN</string>
<long name="flutter.seen_change" value="9999" />
<boolean name="flutter.ask_who" value="false" />
<boolean name="flutter.seasonal" value="false" />
</map>
XML
adb push "$WORK/prefs.xml" /data/local/tmp/prefs.xml
adb shell "mkdir -p $DATA/shared_prefs && cp /data/local/tmp/prefs.xml $DATA/shared_prefs/FlutterSharedPreferences.xml && chown -R \$(stat -c %u:%g $DATA) $DATA/shared_prefs"
adb logcat -c
adb shell am start -W -n $APP/.MainActivity
sleep 30; shot 01-home

step "To the Live TV tab, and the first channel"
key $down $up $up $up $right $right $right; shot 02-tabs
key $ok; sleep 5; shot 03-live-tv

asks() { grep -c "GET /[0-9]" "$OUT/provider.log" || true; }
for k in $(seq 8); do
  [ "$(asks)" -gt 0 ] && break
  shot 04-try-$k; key $ok; sleep 4
  [ "$(asks)" -gt 0 ] || key $down
done
[ "$(asks)" -gt 0 ] || { echo "No channel was opened"; exit 1; }

moving() { # name: the picture differs between two moments, and isn't one colour
  shot "$1-a"; sleep 2; shot "$1-b"
  python3 - "$OUT/$1-a.png" "$OUT/$1-b.png" <<'P'
import sys
from PIL import Image, ImageChops, ImageStat
a, b = (Image.open(f).convert("L").crop((480, 200, 1440, 800)) for f in sys.argv[1:])
spread = ImageStat.Stat(a).stddev[0]
moved = ImageStat.Stat(ImageChops.difference(a, b)).mean[0]
print(f"spread {spread:.1f}, moved {moved:.2f}")
sys.exit(0 if spread > 20 and moved > 0.5 else 1)
P
}
bad=0
for c in first second third; do
  step "The $c channel"
  sleep 8; moving "$c-early" || bad=1
  sleep 20; moving "$c-late" || bad=1
  key $down
done
playing() { adb shell dumpsys audio | grep AudioPlaybackConfiguration | grep -q state:started; }
front() { adb shell dumpsys window | grep mCurrentFocus | grep -q $APP; }
# Android's Home: the sound stops; back in the app the channel plays again.
sleep 8
for i in 1 2 3; do
  step "Home while the channel plays, $i"
  playing || { echo "CHANNEL $i: no sound before Home"; bad=1; }
  adb shell am start -a android.intent.action.MAIN -c android.intent.category.HOME >/dev/null; sleep 2
  front && { echo "CHANNEL $i: Home didn't open"; bad=1; }
  playing && echo "CHANNEL $i: sound after 2 s" || echo "CHANNEL $i: silent after 2 s"
  sleep 10; playing && { echo "CHANNEL $i: SOUND STILL ON after 12 s"; bad=1; } || echo "CHANNEL $i: silent after 12 s"
  adb shell am start -W -n $APP/.MainActivity >/dev/null; sleep 10
  playing && echo "CHANNEL $i: plays again" || { echo "CHANNEL $i: NO SOUND when back"; bad=1; }
  moving "channel-back-$i" || { echo "CHANNEL $i: NO PICTURE when back"; bad=1; }
done
key $back; sleep 3; shot 09-back
adb shell pidof $APP
adb logcat -d >"$OUT/logcat.txt"
if grep -q "FATAL EXCEPTION" "$OUT/logcat.txt"; then grep -A30 "FATAL EXCEPTION" "$OUT/logcat.txt" | head -60; exit 1; fi
cat "$OUT/provider.log"
grep "/stream" "$OUT/server.log" | tail -20 || true
curl -sf "${auth[@]}" "$BASE/api/admin/activity?kind=app" || true
exit $bad
