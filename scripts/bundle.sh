#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release
. ./scripts/app-staging.sh
stage_app "$PWD/dist/Diffuse.app"
mkdir -p "$app/Contents/MacOS"
install -m 755 target/release/diffuse "$app/Contents/MacOS/Diffuse"
install -m 644 Info.plist "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Resources/Font Licenses"
rsync -a --delete --include='*-LICENSE.txt' --exclude='*' assets/fonts/ "$app/Contents/Resources/Font Licenses/"
cargo run --locked --release --example app_icon -- "$app/Contents/Resources/AppIcon.icns"
install -m 644 assets/tabler/LICENSE "$app/Contents/Resources/Tabler Icons License.txt"
install -m 644 assets/editors/LICENSE "$app/Contents/Resources/Editor Icons License.txt"
install -m 644 assets/bearded/LICENSE.txt "$app/Contents/Resources/Bearded Icons License.txt"
codesign --force --sign - "$app"
plutil -lint "$app/Contents/Info.plist"
publish_app
printf '%s\n' "$destination"
