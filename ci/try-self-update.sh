#!/bin/bash
# On an emulator: version 9001 has 9002 waiting. It must not install while the
# app is on the screen, and must install by itself after someone leaves it.
set -u
P=app.palantiri.palantiri
version() { adb shell dumpsys package $P | tr -d '\r' | grep -m1 -o 'versionCode=[0-9]*'; }
adb root; sleep 5; adb wait-for-device
adb install -r old.apk
OLD=$(version); echo "before: $OLD"
adb shell appops set $P REQUEST_INSTALL_PACKAGES allow
D=/data/data/$P
adb push new.apk /data/local/tmp/new.apk
cat > w.xml <<X
<?xml version='1.0' encoding='utf-8' standalone='yes' ?>
<map><string name="path">$D/cache/updates/new.apk</string></map>
X
adb push w.xml /data/local/tmp/w.xml
adb shell "mkdir -p $D/cache/updates $D/shared_prefs; cp /data/local/tmp/new.apk $D/cache/updates/new.apk; cp /data/local/tmp/w.xml $D/shared_prefs/lunarwave_update.xml; O=\$(stat -c %u:%g $D); chown -R \$O $D/cache $D/shared_prefs; restorecon -R $D"
adb logcat -c
adb shell am start -W -n $P/.MainActivity
sleep 20
echo "== left, back again after a minute"
adb shell input keyevent HOME; sleep 60
adb shell am start -W -n $P/.MainActivity
sleep 200
echo "on the screen: $(version)"; [ "$(version)" = "$OLD" ] || { echo "installed while in use"; exit 1; }
adb shell pidof $P || { echo "not running"; exit 1; }
echo "== left for good"
adb shell input keyevent HOME
for i in $(seq 30); do sleep 10; [ "$(version)" != "$OLD" ] && break; done
adb logcat -d -s LunarwaveUpdate WM-WorkerWrapper PackageInstallerSession AndroidRuntime | tail -40
echo "after: $(version) ($((i * 10)) s)"
[ "$(version)" != "$OLD" ] || { adb shell dumpsys jobscheduler $P | head -60; exit 1; }
adb shell am start -W -n $P/.MainActivity; sleep 15
adb shell pidof $P || { echo "does not start after the update"; exit 1; }
adb shell ls $D/cache/updates
