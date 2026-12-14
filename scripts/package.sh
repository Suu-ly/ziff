#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

sh scripts/bundle.sh
stage=$(mktemp -d "$PWD/dist/.package.XXXXXX")
trap 'rm -rf "$stage"' EXIT

payload="$stage/payload"
app="$payload/Applications/Ziff.app"
mkdir -p "$payload/Applications" "$payload/usr/local/bin"
ditto dist/Ziff.app "$app"
install -m 755 scripts/ziff "$payload/usr/local/bin/ziff"

info="$app/Contents/Info.plist"
identifier=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$info")
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$info")

components="$stage/components.plist"
pkgbuild --analyze --root "$payload" "$components"
# Keep the packaged install in /Applications when a developer copy exists elsewhere.
plutil -replace 0.BundleIsRelocatable -bool false "$components"
plutil -replace 0.BundleHasStrictIdentifier -bool true "$components"
pkgbuild --root "$payload" --component-plist "$components" --install-location / \
    --identifier "$identifier.installer" --version "$version" "$stage/payload.pkg"

architecture=$(lipo -archs "$app/Contents/MacOS/Ziff")
requirements="$stage/requirements.plist"
plutil -create xml1 "$requirements"
plutil -insert arch -json "[\"$architecture\"]" "$requirements"
productbuild --product "$requirements" --package "$stage/payload.pkg" "$stage/Ziff.pkg"

mv -f "$stage/Ziff.pkg" dist/Ziff.pkg
printf '%s\n' "$PWD/dist/Ziff.pkg"
