#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/check-web.sh [--no-build] [--hub]

Builds the PWA (scripts/build-web.sh unless --no-build), serves target/web at /m/ on a
random free port, and drives it in headless Playwright WebKit with an iPhone 14 Pro profile:
no console errors, canvas drawn, tap/pan/momentum/long-press/wheel change the test
frame. Then a stub view server checks the live client: frames, input, keyboard focus,
surfaces, links, copying, reconnecting and the notices. Screenshots go to
target/web-check/. ROGER_E2E_ENGINE=chromium uses Chromium. The browsers come from
`node node_modules/playwright/cli.js install webkit chromium` in crates/roger-web/tests-e2e.

--hub also starts a scratch roger-backend (target/debug/roger-backend, a temporary
data dir and a random port) serving target/web at /m/, and checks the real app:
pairing with a code, the device cookie, the single view socket, the tab bar, a
reload, the routes a phone is refused, and revoking it.
USAGE
}

no_build=0
hub=0
for arg in "$@"; do
  case "$arg" in
    -h|--help) usage; exit 0 ;;
    --no-build) no_build=1 ;;
    --hub) hub=1 ;;
    *) usage >&2; exit 2 ;;
  esac
done

root="$(cd "$(dirname "$0")/.." && pwd)"
if [ "$no_build" = 0 ]; then
  "$root/scripts/build-web.sh"
fi
if [ "$hub" = 1 ]; then
  (cd "$root" && PATH="$HOME/.cargo/bin:$PATH" cargo build -p roger-backend --bins)
fi

cd "$root/crates/roger-web/tests-e2e"
bun install --silent
node check.mjs
node view.mjs
node dom.mjs
if [ "$hub" = 1 ]; then
  node hub.mjs
fi
