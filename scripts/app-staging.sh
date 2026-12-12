# Source from the build or install script before writing a bundle.
stage_app() {
    destination=$1
    mkdir -p "$(dirname "$destination")"
    stage=$(mktemp -d "$(dirname "$destination")/.diffuse.XXXXXX")
    app="$stage/Diffuse.app"
    trap 'if [ -d "$stage/previous.app" ] && [ ! -e "$destination" ]; then mv "$stage/previous.app" "$destination"; fi; rm -rf "$stage"' EXIT
}

publish_app() {
    codesign --verify --strict --deep "$app"
    if [ -e "$destination" ]; then
        identifier=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$destination/Contents/Info.plist")
        [ "$identifier" = local.wallet.diff-viewer ] || { echo "Another application occupies $destination" >&2; return 1; }
        mv "$destination" "$stage/previous.app"
    fi
    mv "$app" "$destination"
}
