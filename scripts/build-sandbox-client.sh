#!/bin/sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
backend="$root/crates/roger-backend"

bun build "$backend/sandbox-client/mockClient.ts" \
    --format=iife --minify --target=browser \
    --outfile="$backend/src/coordination/sandbox/client.js"
bun test "$backend/sandbox-client"
