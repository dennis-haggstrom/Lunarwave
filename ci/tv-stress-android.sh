#!/usr/bin/env bash
# Hard use of the app on Android in TV mode, in an emulator that is already
# running: 280 films, buttons held down and pressed fast, held fast forward,
# films and channels opened and closed over and over. Fails when the app
# closes, stops answering, or keeps more and more memory.
#
# PART=menus, film, pause or memory does only that part. The memory part plays
# a film of 20 Mbit/s, so that the player's buffer gets as full as at home.
# With "converted" in PART the server converts the film (what "auto" picks here,
# as the emulator has no AV1); otherwise it plays as it is, as on a real TV.
# memory.txt has the app's memory every 2 seconds (MB).
# Usage: ci/tv-stress-android.sh <server binary> <x86_64 apk> <out dir>
set -euo pipefail
SERVER_BIN=$(realpath "$1"); APK=$(realpath "$2"); OUT=$(mkdir -p "$3" && realpath "$3")
HERE=$(dirname "$(realpath "$0")"); PART=${PART:-menus film pause memory}
# "pause-home": hardly any pauses, mostly the Home button.
case $PART in *home*) ROUNDS=2 ;; esac
# Where there is most room.
if [ -d /mnt ] && [ "$(df --output=avail /mnt | tail -1)" -gt "$(df --output=avail /tmp | tail -1)" ]; then sudo install -d -o "$(id -u)" /mnt/stress; export TMPDIR=/mnt/stress; fi
WORK=$(mktemp -d); PORT=8441; LIB=8442; BASE=http://127.0.0.1:$PORT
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
cleanup() { pictures || true; adb logcat -d >"$OUT/logcat.txt" 2>/dev/null || true; kill ${SRV_PID:-} ${TV_PID:-} ${MEM_PID:-} 2>/dev/null || true; }
trap cleanup EXIT
step() { echo "== $*"; echo "$*" >"$WORK/now"; }
shot() { adb exec-out screencap -p >"$OUT/$1.png"; }
key() { local k; for k in "$@"; do adb shell input keyevent "$k"; sleep 1; done; }
up=19; down=20; left=21; right=22; ok=23; back=4

step "Library: 280 films, one of them long, 8 shows, 60 channels"
mkdir -p "$WORK/data"
sed 's/^SHOWS = """/FILMS += [f"{a} {b}" for a in "Amber Blue Copper Dark Silver Golden Broken Quiet Lost Wild Hollow Winter".split() for b in "River Tower Garden Letter Station Mirror Horse Window Forest Engine Harbor Crown Mountain Street Valley Signal Voyage Anchor Meadowlark Compass Bridge".split()]\n&/' \
  "$HERE/pretend-library.py" >"$WORK/library.py"
python3 "$WORK/library.py" "$WORK/library" "$LIB" >"$OUT/library.log" 2>&1 & TV_PID=$!
for _ in $(seq 90); do grep -q ready "$OUT/library.log" && break; sleep 1; done
# "A Small Boat" is the first film: three hours in 1080p, with chapters.
FILM=$(ls "$WORK"/library/movies/A\ Small\ Boat*/*.mkv)
RATE=4M MINUTES=180 NOISE= SOUND=aac QUALITY=original
case $PART in *converted*) QUALITY=auto ;; esac
case $PART in *memory*)
  RATE=20M NOISE=",noise=alls=30:allf=t"
  MINUTES=$(( ($(df --output=avail "$WORK" | tail -1) / 1024 - 8000) / 155 )); [ $MINUTES -lt 170 ] || MINUTES=170 ;;
esac
df -h "$WORK"; echo "A film of $MINUTES minutes"
ffmpeg -loglevel error -f lavfi -i "testsrc2=size=1920x1080:rate=24:duration=60$NOISE" -f lavfi -i "sine=frequency=300:sample_rate=48000:duration=60" \
  -c:v libx264 -preset veryfast -b:v $RATE -maxrate $RATE -bufsize $RATE -g 48 -pix_fmt yuv420p -c:a $SOUND -ac 2 "$WORK/minute.mkv"
{ echo ";FFMETADATA1"; for i in $(seq 0 $((MINUTES / 10 - 1))); do printf '[CHAPTER]\nTIMEBASE=1/1\nSTART=%d\nEND=%d\ntitle=Part %d\n' $((i*600)) $((i*600+600)) $((i+1)); done; } >"$WORK/chapters.txt"
rm "$FILM"
ffmpeg -loglevel error -stream_loop $((MINUTES - 1)) -i "$WORK/minute.mkv" -i "$WORK/chapters.txt" -map 0 -map_metadata 1 -map_chapters 1 -c copy "$FILM"
ls -la "$FILM"

step "Server"
LUNARWAVE_LISTEN=0.0.0.0:$PORT LUNARWAVE_DATA="$WORK/data" LUNARWAVE_HWACCEL=none RUST_LOG=info,tower_http=debug \
  LUNARWAVE_MOVIES="$WORK/library/movies" LUNARWAVE_SHOWS="$WORK/library/shows" \
  TMDB_API_KEY=pretend TMDB_API_URL="http://127.0.0.1:$LIB/3" TMDB_IMAGE_URL="http://127.0.0.1:$LIB/t/p" \
  "$SERVER_BIN" >"$OUT/server.log" 2>&1 & SRV_PID=$!
for _ in $(seq 60); do curl -sf "$BASE/api/health" >/dev/null && break; sleep 1; done
TOKEN=$(curl -sf --retry 20 --retry-all-errors --retry-delay 1 -X POST "$BASE/api/setup" -H 'Content-Type: application/json' \
  -d '{"name":"Admin","password":"tv-stress-test","device":"ci"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
auth=(-H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json')
curl -sf -X PUT "$BASE/api/livetv/settings" "${auth[@]}" -d "{\"mode\":\"m3u\",\"m3u_url\":\"http://127.0.0.1:$LIB/list.m3u\",\"xmltv_url\":\"http://127.0.0.1:$LIB/guide.xml\"}" >/dev/null
curl -sf -X POST "$BASE/api/livetv/refresh" "${auth[@]}" >/dev/null || true
films() { curl -sf "${auth[@]}" "$BASE/api/movies"; }
for _ in $(seq 120); do [ "$(films | python3 -c 'import json,sys; print(sum(1 for f in json.load(sys.stdin) if f["poster_url"]))')" -ge 270 ] && break; sleep 1; done
ID=$(films | python3 -c 'import json,sys; print(next(f["id"] for f in json.load(sys.stdin) if f["title"]=="A Small Boat"))')
for _ in $(seq 150); do curl -s "${auth[@]}" "$BASE/api/thumbs/movie/$ID" | grep -qE '"ready": ?true' && break; sleep 2; done
curl -s "${auth[@]}" "$BASE/api/thumbs/movie/$ID"; echo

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
  setprop dalvik.vm.heapsize 512m; setprop dalvik.vm.heapgrowthlimit 192m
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
<string name="flutter.quality">$QUALITY</string>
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


cat >"$WORK/remote.sh" <<'R'
# The remote as a real keyboard device, so that Android itself repeats a held
# button. remote.sh tap <code> <times> <pause s> | hold <code> <seconds>
for e in /dev/input/event*; do getevent -pl $e | grep -qw KEY_RIGHT && { D=$e; break; }; done
down() { sendevent $D 1 $1 1; sendevent $D 0 0 0; }
up() { sendevent $D 1 $1 0; sendevent $D 0 0 0; }
case $1 in
  tap) i=0; while [ $i -lt $3 ]; do down $2; up $2; sleep $4; i=$((i+1)); done ;;
  hold) down $2; sleep $3; up $2 ;;
  which) echo "the remote: $D"; [ -n "$D" ] ;;
esac
R
adb push "$WORK/remote.sh" /data/local/tmp/remote.sh
adb shell sh /data/local/tmp/remote.sh which
R() { adb shell sh /data/local/tmp/remote.sh "$@"; }
U=103 D=108 L=105 RT=106
PID=$(adb shell pidof $APP | tr -d '\r'); bad=0
mem() {
  # Otherwise the buttons went to Android's own Home, and nothing was tested.
  [ "$1" = "film left" ] || [ "$1" = end ] || adb shell dumpsys window | grep mCurrentFocus | grep -q $APP || { echo "NOT IN FRONT: $1"; bad=1; adb shell am start -W -n $APP/.MainActivity >/dev/null; sleep 5; }
  local now; now=$(adb shell pidof $APP | tr -d '\r')
  if [ "$now" != "$PID" ]; then echo "THE APP CLOSED during: $1"; adb logcat -d | grep -E "FATAL|ANR in|lowmemorykiller|Fatal signal|Process app.palantiri" | tail -20; PID=$now; bad=1; [ -n "$now" ] || { adb shell am start -W -n $APP/.MainActivity >/dev/null; sleep 15; PID=$(adb shell pidof $APP | tr -d '\r'); }; fi
  local m; m=$(adb shell dumpsys meminfo $APP | awk '/TOTAL PSS:/{p=$3} /Graphics:/{g=$2} /Native Heap:/{n=$3} /Java Heap:/{j=$3} END{printf "pss %d MB, native %d, java %d, graphics %d",p/1024,n/1024,j/1024,g/1024}')
  echo "MEM $1: $m, free $(adb shell cat /proc/meminfo | awk '/MemAvailable/{printf "%d",$2/1024}') MB"
}
# Does it still answer? The picture must change when an arrow is pressed.
answers() {
  shot "$1-x"; R tap $2 1 0; sleep 2; shot "$1-y"
  python3 - "$OUT/$1-x.png" "$OUT/$1-y.png" "$1" <<'P' || bad=1
import sys
from PIL import Image, ImageChops
a, b = (Image.open(f).convert("L") for f in sys.argv[1:3])
if ImageChops.difference(a, b).point(lambda v: 255 if v > 40 else 0).getbbox() is None:
    print("NO ANSWER to the remote after:", sys.argv[3]); sys.exit(1)
P
}
mem start
# The app's memory every 2 seconds. What the pictures take on the graphics
# chip lies outside Android in an emulator, so the emulator's own is there too.
QEMU=$(pgrep -f qemu-system | head -1)
( while :; do
    m=$(adb shell dumpsys meminfo $APP 2>/dev/null | awk '/TOTAL PSS:/{p=$3} /Graphics:/{g=$2} /Native Heap:/{n=$3} /Java Heap:/{j=$3} END{printf "pss %d java %d native %d graphics %d",p/1024,j/1024,n/1024,g/1024}')
    echo "$(date +%T) $m emulator $(awk '/VmRSS/{print int($2/1024)}' /proc/$QEMU/status) | $(cat "$WORK/now" 2>/dev/null)"
    sleep 1.5
  done >>"$OUT/memory.txt" 2>/dev/null ) & MEM_PID=$!
now() { echo "$*" >"$WORK/now"; }

moving() {
  shot "$1-a"; sleep 2; shot "$1-b"
  python3 - "$OUT/$1-a.png" "$OUT/$1-b.png" "$1" <<'P' || bad=1
import sys
from PIL import Image, ImageChops, ImageStat
a, b = (Image.open(f).convert("L").crop((480, 200, 1440, 800)) for f in sys.argv[1:3])
moved = ImageStat.Stat(ImageChops.difference(a, b)).mean[0]
print(f"{sys.argv[3]}: moved {moved:.2f}")
if moved < 0.3: print("STANDS STILL:", sys.argv[3]); sys.exit(1)
P
}
case $PART in *menus*)
step "Home: race through the rows"
R tap $D 3 0.3; R hold $RT 6; R hold $L 6; R tap $D 20 0; R tap $U 20 0; sleep 3; mem home; answers home $D

step "Films: up and down, three times"
key $up $up $up $up; R tap $L 9 0.1; key $right $ok; sleep 5; shot films
R tap $D 3 0.5
for i in 1 2 3; do R hold $D 12; shot "films-down-$i"; R hold $U 12; shot "films-up-$i"; R tap $D 25 0; R tap $U 12 0; sleep 2; mem "films $i"; done
answers films $D
shot films-end

step "Every tab"
key $back $back; sleep 1; adb shell am start -W -n $APP/.MainActivity >/dev/null; sleep 4; shot tabs
for t in shows live discover; do
  key $up $up $up $up; R tap $L 9 0.1
  case $t in shows) n=2 ;; live) n=3 ;; *) n=4 ;; esac
  for _ in $(seq $n); do key $right; done; key $ok; sleep 5; shot "tab-$t"
  R tap $D 2 0.4; R hold $D 5; R hold $RT 5; R hold $U 6; sleep 2; shot "tab-$t-after"; mem "$t"
done
;; esac
case $PART in *film*)
step "The long film: held fast forward, quick presses, pause, back out"
adb shell am start -W -a android.intent.action.VIEW -d "lunarwave://play/movie/$ID/1" -n $APP/.MainActivity >/dev/null || true
sleep 12; shot film-1; mem "film open"
for i in 1 2 3 4; do
  R hold $RT 15; sleep 4; shot "film-forward-$i"; mem "forward $i"
  R hold $L 8; sleep 4; R tap $RT 25 0; sleep 5; shot "film-taps-$i"
  key $ok; sleep 3; shot "film-pause-$i"; key $ok; sleep 2
  mem "round $i"
done
moving film-still-plays

step "Open and leave the film ten times, in the middle of a jump"
for i in $(seq 10); do
  R tap $RT 4 0; key $back; sleep 2; [ $i = 1 ] && shot left-film
  adb shell am start -W -a android.intent.action.VIEW -d "lunarwave://play/movie/$ID/1" -n $APP/.MainActivity >/dev/null || true; sleep 5
  [ $((i % 5)) = 0 ] && mem "opened $i times"
done
moving film-opened-again
key $back $back; sleep 3; shot after-film; mem "film left"

;; esac
case $PART in *pause*)
ROUNDS=${ROUNDS:-1 2 5 1 3 12 1 2 20 1 4 8}
step "Pause and play 36 times, some right after a held jump"
adb shell am start -W -a android.intent.action.VIEW -d "lunarwave://play/movie/$ID/1" -n $APP/.MainActivity >/dev/null || true
# (The first button after touch use only ends Android's touch mode.)
sleep 8; R tap $U 1 0; sleep 8; shot pause-start; n=0
for w in $ROUNDS; do for j in none tap hold; do
  n=$((n+1))
  case $j in tap) R tap $RT 2 0.1 ;; hold) R hold $RT 3 ;; esac
  R tap 28 1 0; sleep $w
  # Is it really paused? Otherwise play and pause have changed places.
  if [ $w -ge 3 ]; then shot "paused-$n-a"; sleep 1; shot "paused-$n-b"; python3 - "$OUT/paused-$n-a.png" "$OUT/paused-$n-b.png" <<'P' || { echo "NOT PAUSED: $n"; bad=1; }
import sys
from PIL import Image, ImageChops, ImageStat
a, b = (Image.open(f).convert("L").crop((480, 200, 1440, 800)) for f in sys.argv[1:3])
sys.exit(ImageStat.Stat(ImageChops.difference(a, b)).mean[0] >= 0.3)
P
  fi
  R tap 28 1 0; sleep 3
  moving "play-$n-$j-$w"
  [ $((n % 9)) = 0 ] && mem "paused $n times"
done; done
step "The Home button while the film plays, and back again"
playing() { adb shell dumpsys audio | grep AudioPlaybackConfiguration | grep -q state:started; }
front() { adb shell dumpsys window | grep mCurrentFocus | grep -q $APP; }
for i in 1 2 3; do
  playing || { echo "FILM $i: no sound before Home"; bad=1; }
  adb shell am start -a android.intent.action.MAIN -c android.intent.category.HOME >/dev/null; sleep 2
  front && { echo "FILM $i: Home didn't open"; bad=1; }
  playing && echo "FILM $i: sound after 2 s" || echo "FILM $i: silent after 2 s"
  sleep 10; shot "home-button-$i"; playing && { echo "FILM $i: SOUND STILL ON after 12 s"; bad=1; } || echo "FILM $i: silent after 12 s"
  adb shell am start -W -n $APP/.MainActivity >/dev/null; sleep 5; shot "back-in-app-$i"
  playing && { echo "FILM $i: PLAYS BY ITSELF when back"; bad=1; } || echo "FILM $i: paused when back"
  R tap 28 1 0; sleep 4; playing && echo "FILM $i: OK plays it" || { echo "FILM $i: OK DOESN'T PLAY IT"; bad=1; }
  moving "film-back-$i"; mem "home button $i"
done
;; esac
case $PART in *press*)
step "OK soon after a jump: does the film pause, and does it play again?"
adb shell am start -W -a android.intent.action.VIEW -d "lunarwave://play/movie/$ID/1" -n $APP/.MainActivity >/dev/null || true
sleep 8; R tap $U 1 0; sleep 3; R tap $U 1 0; sleep 6; shot press-start
# Everything in one go on the device: the exact moments matter. The sound's
# state is what the player does: started or paused.
cat >"$WORK/press.sh" <<'R'
for e in /dev/input/event*; do getevent -pl $e | grep -qw KEY_RIGHT && { D=$e; break; }; done
press() { sendevent $D 1 $1 1; sendevent $D 0 0 0; sendevent $D 1 $1 0; sendevent $D 0 0 0; }
state() { dumpsys audio | grep AudioPlaybackConfiguration | grep -oE "state:(started|paused)" | sort -u | tr '\n' ' '; }
echo -n "jumps $1, OK after $2 s, OK again after $3 s: before $(state)"
i=0; while [ $i -lt $1 ]; do press 106; sleep 0.1; i=$((i+1)); done
sleep $2; press 28; sleep $3; echo -n "| after the first OK $(state)"
press 28; sleep 2; echo "| after the second OK $(state)"
R
adb push "$WORK/press.sh" /data/local/tmp/press.sh >/dev/null
n=0
for j in 1 2 1 2; do for a in 0 0.05 0.3; do for b in 1 3; do
  n=$((n+1)); o=$(adb shell sh /data/local/tmp/press.sh $j $a $b | tr -d '\r'); echo "PRESS $n $o"
  shot "press-$n"
  # Plays again before the next one.
  case $o in *"second OK state:started"*) ;; *) echo "WRONG WAY ROUND: $n"; bad=1; adb shell input keyevent 126; sleep 2 ;; esac
  sleep 5
done; done; done
# A chapter picked on the pause screen plays, also in a converted film.
state() { adb shell dumpsys audio | grep AudioPlaybackConfiguration | grep -oE "state:(started|paused)" | sort -u | tr '\n' ' '; }
for i in 1 2 3; do
  R tap 28 1 0; sleep 3; a=$(state); R tap $D 1 0; sleep 1; R tap $RT 2 0.4; sleep 1; shot "chapter-$i-picked"
  R tap 28 1 0; sleep 8; b=$(state); echo "CHAPTER $i: paused $a, picked $b"; moving "chapter-$i-plays"
  case $b in *started*) ;; *) echo "THE CHAPTER DOESN'T PLAY: $i"; bad=1; adb shell input keyevent 126; sleep 3 ;; esac
done
;; esac
case $PART in *memory*)
play() { adb shell am start -W -a android.intent.action.VIEW -d "lunarwave://play/movie/$ID/1" -n $APP/.MainActivity >/dev/null || true; }
now "Home"; key $up; sleep 10
now "film plays"; play; sleep 60; shot memory-film
for i in 1 2 3; do
  now "held forward $i"; R hold $RT 20; now "after held forward $i"; sleep 20; shot "memory-forward-$i"
  now "held back $i"; R hold $L 15; now "after held back $i"; sleep 20
  now "30 presses $i"; R tap $RT 30 0.2; now "after presses $i"; sleep 15
  now "pause and play $i"; for w in 2 5 10; do R tap 28 1 0; sleep $w; R tap 28 1 0; sleep 4; done
  mem "memory round $i"
done
now "paused two minutes"; R tap 28 1 0; sleep 120; shot memory-paused; R tap 28 1 0; now "plays again"; sleep 15; moving memory-plays
now "film left"; key $back; sleep 40; shot memory-left; mem "left the film"
for i in 1 2 3; do now "opened again $i"; play; sleep 15; now "left again $i"; key $back; sleep 15; done; mem "left it again"
;; esac
sleep 5; mem end
kill $MEM_PID 2>/dev/null || true
echo "Memory in MB, the most and the last of each stretch:"
python3 - "$OUT/memory.txt" <<'P'
import re, sys
from itertools import groupby
rows = []
for l in open(sys.argv[1]):
    m = re.match(r"\S+ pss (\d+) java (\d+) native (\d+) graphics (\d+) emulator (\d+) \| (.*)", l)
    if m and int(m[1]): rows.append(m.groups())
for name, g in groupby(rows, key=lambda r: r[5]):
    g = list(g)
    print("STRETCH %-32s %3d looks, " % (name[:32], len(g)) + ", ".join(f"{n} {max(int(r[i]) for r in g)}/{g[-1][i]}" for i, n in enumerate(["pss", "java", "native", "graphics", "emulator"])))
P

adb logcat -d >"$OUT/logcat.txt"
grep -E "FATAL EXCEPTION|ANR in|Fatal signal|Input dispatching timed out|OutOfMemory" -A3 "$OUT/logcat.txt" | head -40 && bad=1
grep -c "Skipped .* frames" "$OUT/logcat.txt" || true
asked() { grep "started processing" "$OUT/server.log" | grep -c "movies/$ID/$1" || true; }
echo "THE FILM was asked for as it is $(asked stream) times, converted $(asked convert) times"
echo "What the app told the server:"; curl -sf "${auth[@]}" "$BASE/api/admin/activity?kind=app" >"$OUT/told.json" || true
head -c 3000 "$OUT/told.json"; echo
echo "Pictures that stood still, by the app itself: $(grep -o "stood still" "$OUT/told.json" | wc -l)"
exit $bad
