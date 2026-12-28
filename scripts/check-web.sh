#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/check-web.sh [--no-build]

Builds the PWA (scripts/build-web.sh unless --no-build), serves target/web at /m/ on a
random free port, and drives it in headless Playwright WebKit with an iPhone 15 profile:
no console errors, canvas drawn, tap/pan/momentum/long-press/wheel change the test
frame. Screenshots go to target/web-check/. ROGER_E2E_ENGINE=chromium uses Chromium.
USAGE
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  --no-build) ;;
  "") "$(dirname "$0")/build-web.sh" ;;
  *) usage >&2; exit 2 ;;
esac

cd "$(dirname "$0")/../crates/roger-web/tests-e2e"
bun install --silent
exec node check.mjs
