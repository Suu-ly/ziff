#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
sh scripts/bundle.sh
sh scripts/package-app.sh "$PWD/dist/Ziff.app" "$PWD/dist/Ziff.pkg"
