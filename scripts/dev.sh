#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
cargo build -p roger-backend --bin roger-backend -p roger-app --bin roger-app
ROGER_DEV=1 exec "${CARGO_TARGET_DIR:-target}/debug/roger-app" "$@"
