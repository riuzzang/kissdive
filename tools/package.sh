#!/bin/sh
# Builds the release and packs it into dist/KissDive.app and
# dist/KissDive-<version>-macos-<arch>.zip (the app, the READMEs and the licence).
# Run from anywhere:  sh tools/package.sh
#
# The app is signed so that macOS keeps the permissions the user gives it (microphone,
# Accessibility, screen recording). Without a certificate it gets an ad-hoc signature, which
# macOS ties to this exact build: after every rebuild the permissions have to be given again.
# To keep them across builds, sign with a certificate from your keychain:
#   KISSDIVE_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" sh tools/package.sh
# A self-signed code signing certificate named "KissDive Development" is used when the keychain
# has one and no other was named; that is enough for your own Mac, not for giving the app away.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

cargo build --release

version=$(cargo metadata --format-version 1 --no-deps | sed -E 's/.*"name":"kissdive","version":"([^"]+)".*/\1/')
target_dir=$(cargo metadata --format-version 1 --no-deps | sed -E 's/.*"target_directory":"([^"]+)".*/\1/')
arch=$(uname -m)
name="KissDive-$version-macos-$arch"

# Put together in a fresh temporary folder, so that a copy someone is running out of dist/ is never in the way.
work=$(mktemp -d "${TMPDIR:-/tmp}/kissdive-package.XXXXXX")
trap 'rm -rf "$work"' EXIT
app="$work/$name/KissDive.app"
mkdir -p "$app/Contents/MacOS"

cp "$target_dir/release/kissdive" "$app/Contents/MacOS/KissDive"
mkdir -p "$app/Contents/Resources"
cp assets/icon.icns "$app/Contents/Resources/KissDive.icns"
sed "s/__VERSION__/$version/g" tools/Info.plist > "$app/Contents/Info.plist"
cp README.md README.ko.md LICENSE "$work/$name/"

identity=${KISSDIVE_SIGN_IDENTITY:-}
if [ -z "$identity" ] && security find-identity -p codesigning | grep -q '"KissDive Development"'; then
    identity="KissDive Development"
fi
echo "signing with: ${identity:-an ad-hoc signature}"
codesign --force --sign "${identity:--}" --identifier io.github.riuzzang.kissdive "$app"
codesign --verify --strict "$app"

mkdir -p dist
rm -rf dist/KissDive.app "dist/$name.zip"
# ditto keeps the signature and the file attributes intact, which zip does not.
ditto "$app" dist/KissDive.app
ditto -c -k --keepParent "$work/$name" "dist/$name.zip"
echo "dist/KissDive.app"
echo "dist/$name.zip  ($(du -h "dist/$name.zip" | cut -f1 | tr -d ' '))"
