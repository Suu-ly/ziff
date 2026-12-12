#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. ./scripts/app-staging.sh
stage_app "$HOME/Applications/Diffuse.app"
ditto dist/Diffuse.app "$app"
publish_app
mkdir -p "$HOME/.local/bin"
install -m 755 scripts/diffuse "$HOME/.local/bin/diffuse"
