#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --bin ziff
sh scripts/bundle-app.sh "${CARGO_TARGET_DIR:-target}/release/ziff" "$PWD/dist/Ziff.app"
