#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. ./scripts/app-staging.sh
stage_app "$HOME/Applications/Ziff.app"
ditto dist/Ziff.app "$app"
publish_app
mkdir -p "$HOME/.local/bin"
install -m 755 scripts/ziff "$HOME/.local/bin/ziff"
