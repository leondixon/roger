#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
cargo build -p roger-backend --bin roger-backend
ROGER_DEV=1 exec cargo run -p roger-app -- "$@"
