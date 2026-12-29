#!/bin/sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
backend="$root/crates/roger-backend"

bun build "$backend/sandbox-client/mockClient.ts" \
    --format=iife --minify --target=browser \
    --outfile="$root/crates/roger-coordination/src/sandbox/client.js"
bun test "$backend/sandbox-client"
