#!/usr/bin/env bash
# On a clean Ubuntu (a container, as root): installs the package with apt,
# opens the app, and tries the updater with right and wrong files.
#
#   ci/try-deb.sh <Lunarwave-ubuntu.deb>
set -euo pipefail
deb=$1
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
cp "$deb" /tmp/lunarwave.deb
apt-get install -y -qq /tmp/lunarwave.deb > /tmp/apt.log 2>&1 || { tail -40 /tmp/apt.log; exit 1; }
apt-get install -y -qq xvfb xauth dbus desktop-file-utils libxml2-utils > /dev/null 2>&1
desktop-file-validate /usr/share/applications/app.palantiri.palantiri.desktop
xmllint --noout --nonet /usr/share/polkit-1/actions/se.lunarwave.update.policy
# (libdartjni comes along with a plugin for Android and is never opened here.)
if ldd /opt/lunarwave/palantiri $(ls /opt/lunarwave/lib/*.so | grep -v libdartjni) | grep "not found"; then exit 1; fi

# As an ordinary person, with a Swedish computer's way of writing numbers.
apt-get install -y -qq locales > /dev/null 2>&1; locale-gen sv_SE.UTF-8 > /dev/null
id try > /dev/null 2>&1 || useradd -m try
cat > /tmp/open.sh <<'O'
export LANG=sv_SE.UTF-8 LC_ALL=sv_SE.UTF-8 LIBGL_ALWAYS_SOFTWARE=1 SPA_PLUGIN_DIR=/nonexistent
lunarwave > /tmp/app.log 2>&1 & app=$!
sleep 20
kill -0 $app || { echo "The app closed by itself"; cat /tmp/app.log; exit 1; }
kill $app
O
su try -c 'cd && xvfb-run -a dbus-run-session bash /tmp/open.sh'
echo "opens: yes"

# The updater, with a key only for this.
box=$(mktemp -d)
openssl genrsa -out "$box/key" 2048 2> /dev/null
cp /opt/lunarwave/release-key.pub.pem "$box/ours"
openssl rsa -in "$box/key" -pubout -out /opt/lunarwave/release-key.pub.pem 2> /dev/null
pack() { # version, file
  rm -rf "$box/p" && dpkg-deb -R /tmp/lunarwave.deb "$box/p"
  sed -i "s/^Version: .*/Version: $1/" "$box/p/DEBIAN/control"
  dpkg-deb -Znone --root-owner-group --build "$box/p" "$2" > /dev/null
}
sign() { printf 'palantiri linux %s %s\n' "$2" "$(sha256sum "$1" | cut -d' ' -f1)" | openssl dgst -sha256 -sign "$box/key" | base64 -w0; }
is() { dpkg-query -W -f '${Version}' lunarwave; }
refused() { if /opt/lunarwave/install-update "$@" 2> "$box/why"; then echo "installed what it should refuse: $*"; exit 1; fi; echo "refused: $(cat "$box/why")"; }
before=$(is)
pack 1.0.999999 "$box/new.deb"; pack 0.9.1 "$box/old.deb"
sig=$(sign "$box/new.deb" 999999)
refused "$box/new.deb" 999998 "$sig"
refused "$box/old.deb" 999999 "$sig"
refused "$box/new.deb" 999999 "bm8="
refused "$box/old.deb" 1 "$(sign "$box/old.deb" 1)"
[ "$(is)" = "$before" ]
/opt/lunarwave/install-update "$box/new.deb" 999999 "$sig" > "$box/log" 2>&1 || { cat "$box/log"; exit 1; }
[ "$(is)" = 1.0.999999 ]
# The new package brought the real key back, so the throwaway one is out.
cmp "$box/ours" /opt/lunarwave/release-key.pub.pem
echo "updates: yes"
apt-get remove -y -qq lunarwave > /dev/null 2>&1
[ ! -e /opt/lunarwave ] && [ ! -e /usr/bin/lunarwave ]
echo "removes itself: yes"
