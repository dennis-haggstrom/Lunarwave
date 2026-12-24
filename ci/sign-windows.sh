#!/usr/bin/env bash
# Signs the Windows app with the key the Android apps are signed with, so an
# app that updates itself can tell it is ours (app/lib/src/signed.dart).
#
#   ci/sign-windows.sh Palantiri-windows.zip <build number>
#
# Writes Palantiri-windows.zip.sig next to it. The key comes from the same
# four secrets as the Android build.
set -euo pipefail
zip=$1 build=$2
root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
umask 077
printf '%s' "$KEYSTORE_BASE_64" | base64 -d > "$tmp/keys"
export P12_PASSWORD=$(openssl rand -hex 16)
keytool -importkeystore -noprompt -srckeystore "$tmp/keys" -srcstorepass:env STORE_PASSWORD -srcalias "$KEY_ALIAS" -srckeypass:env KEY_PASSWORD \
  -destkeystore "$tmp/key.p12" -deststoretype PKCS12 -deststorepass:env P12_PASSWORD -destkeypass:env P12_PASSWORD 2> "$tmp/log" || { grep -v "^Picked up" "$tmp/log"; exit 1; }
openssl pkcs12 -in "$tmp/key.p12" -passin env:P12_PASSWORD -nodes -nocerts -out "$tmp/key.pem"
sum=$(sha256sum "$zip" | cut -d' ' -f1)
printf 'palantiri windows %s %s\n' "$build" "$sum" > "$tmp/text"
openssl dgst -sha256 -sign "$tmp/key.pem" -out "$tmp/sig" "$tmp/text"
# The apps out there only know this one key: better no release than one they
# would all refuse.
openssl dgst -sha256 -verify "${PUBLIC_KEY:-$root/app/release-key.pub.pem}" -signature "$tmp/sig" "$tmp/text"
base64 -w0 "$tmp/sig" > "$zip.sig"
echo "signed $(basename "$zip"), build $build, sha256 $sum"
