#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
cargo build -p roger-backend --bin roger-backend
# why: the first edit of a view would otherwise wait for a full build of the views library.
cargo build -p roger-views
ROGER_DEV=1 exec cargo run -p roger-app -- "$@"
