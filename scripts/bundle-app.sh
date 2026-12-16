#!/bin/sh
# Compose a prebuilt executable and optional resource installer into one signed app.
set -eu
binary=${1:?executable required}
destination=${2:?app path required}
resources=${3:-}
core=$(cd "$(dirname "$0")/.." && pwd)
. "$core/scripts/app-staging.sh"
stage_app "$destination"
mkdir -p "$app/Contents/MacOS"
install -m 755 "$binary" "$app/Contents/MacOS/Ziff"
install -m 644 "$core/Info.plist" "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Resources/Font Licenses"
rsync -a --delete --include='*-LICENSE.txt' --exclude='*' "$core"/assets/fonts/ "$app/Contents/Resources/Font Licenses/"
install -m 644 "$core"/assets/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
install -m 644 "$core"/assets/tabler/LICENSE "$app/Contents/Resources/Tabler Icons License.txt"
install -m 644 "$core"/assets/editors/LICENSE "$app/Contents/Resources/Editor Icons License.txt"
install -m 644 "$core"/assets/bearded/LICENSE.txt "$app/Contents/Resources/Bearded Icons License.txt"
if [ -n "$resources" ]; then
    sh "$resources" "$app"
fi
codesign --force --sign - "$app"
plutil -lint "$app/Contents/Info.plist"
publish_app
printf '%s\n' "$destination"
