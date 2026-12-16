#!/bin/sh
set -eu
core=$(cd "$(dirname "$0")/.." && pwd)
bundle=${1:?signed app required}
destination=${2:?installer path required}
codesign --verify --strict --deep "$bundle"
mkdir -p "$(dirname "$destination")"
stage=$(mktemp -d "$(dirname "$destination")/.package.XXXXXX")
trap 'rm -rf "$stage"' EXIT

payload="$stage/payload"
app="$payload/Applications/Ziff.app"
mkdir -p "$payload/Applications" "$payload/usr/local/bin"
ditto "$bundle" "$app"
install -m 755 "$core/scripts/ziff" "$payload/usr/local/bin/ziff"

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

# Verify the installer payload before replacing the last known installer.
pkgutil --expand-full "$stage/Ziff.pkg" "$stage/expanded"
installed="$stage/expanded/payload.pkg/Payload"
codesign --verify --strict --deep "$installed/Applications/Ziff.app"
diff -qr "$bundle" "$installed/Applications/Ziff.app"
cmp "$core/scripts/ziff" "$installed/usr/local/bin/ziff"
mv -f "$stage/Ziff.pkg" "$destination"
printf '%s\n' "$destination"
