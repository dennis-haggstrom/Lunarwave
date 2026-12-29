#!/usr/bin/env bash
# Packs the Linux app as a .deb for Ubuntu (and others built on it).
#
#   ci/make-deb.sh <app bundle dir> <build number> <out dir>
#
# Needs dpkg-dev, patchelf, ImageMagick and the libraries the app was built with. It
# runs on the Ubuntu it was built on and newer ones.
set -euo pipefail
bundle=$(realpath "$1") build=$2 out=$(mkdir -p "$3" && realpath "$3")
root=$(cd "$(dirname "$0")/.." && pwd)
from=$root/app/linux/deb
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
umask 022
p=$tmp/debian/lunarwave
mkdir -p "$p/DEBIAN" "$p/opt" "$p/usr/bin" "$p/usr/share/applications" "$p/usr/share/polkit-1/actions" "$p/usr/share/doc/lunarwave"
cp -r "$bundle" "$p/opt/lunarwave"
install -m 755 "$from/install-update" "$p/opt/lunarwave/install-update"
install -m 644 "$root/app/release-key.pub.pem" "$p/opt/lunarwave/release-key.pub.pem"
ln -s /opt/lunarwave/palantiri "$p/usr/bin/lunarwave"
install -m 644 "$from/app.palantiri.palantiri.desktop" "$p/usr/share/applications/"
install -m 644 "$from/se.lunarwave.update.policy" "$p/usr/share/polkit-1/actions/"
for s in 32 48 64 128 256 512; do
  d=$p/usr/share/icons/hicolor/${s}x$s/apps
  mkdir -p "$d"
  convert "$root/app/assets/icon/lunarwave-1024.png" -resize "${s}x$s" -strip "$d/lunarwave.png"
done
[ ! -f "$root/LICENSE" ] || install -m 644 "$root/LICENSE" "$p/usr/share/doc/lunarwave/copyright"
find "$p" -type d -exec chmod 755 {} +
find "$p/opt/lunarwave" -type f -exec chmod u=rwX,go=rX {} +

# The plugins still look for libraries in the folders of the machine that built
# them. Only their own folder counts.
for f in "$p"/opt/lunarwave/lib/*.so; do
  [ -z "$(patchelf --print-rpath "$f")" ] || patchelf --set-rpath '$ORIGIN' "$f"
done

# The Ubuntu packages behind the libraries it uses, looked up by dpkg.
printf 'Source: lunarwave\n\nPackage: lunarwave\nArchitecture: amd64\n' > "$tmp/debian/control"
needs=$(cd "$tmp" && dpkg-shlibdeps -O --ignore-missing-info -l"$p/opt/lunarwave/lib" \
  -e"$p/opt/lunarwave/palantiri" $(find "$p/opt/lunarwave/lib" -name '*.so*' -printf '-e%p ') 2> "$tmp/log" | sed -n 's/^shlibs:Depends=//p') || { cat "$tmp/log"; exit 1; }
case $needs in *libmpv2*) ;; *) echo "libmpv is missing from what it needs: $needs"; cat "$tmp/log"; exit 1;; esac
# (OpenGL is opened by name while the app starts, so dpkg can't see it.)
cat > "$p/DEBIAN/control" <<C
Package: lunarwave
Version: 1.0.$build
Architecture: amd64
Maintainer: Lunarwave <noreply@lunarwave.se>
Installed-Size: $(du -sk "$p" | cut -f1)
Depends: $needs, libegl1, libgles2, libgl1, openssl, pkexec | policykit-1
Recommends: avahi-daemon
Section: video
Priority: optional
Homepage: https://github.com/dennis-haggstrom/Lunarwave
Description: Films, shows and live TV from your own server
 The Lunarwave app. It needs a Lunarwave server to sign in to, and gets its
 new versions from there.
C
dpkg-deb --root-owner-group -Zxz --build "$p" "$out/Lunarwave-ubuntu.deb"
