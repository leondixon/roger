#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/check-web.sh [--no-build] [--hub]

Builds the PWA (scripts/build-web.sh unless --no-build), serves target/web at /m/ on a
random free port, and drives the TypeScript/HTML app in headless Playwright WebKit with
an iPhone 14 Pro profile: threads list, thread view, composer, markdown, Plan/Decision
and Permission cards, manifest, service worker, and CSP. Screenshots go to
target/web-check/. ROGER_E2E_ENGINE=chromium uses Chromium.

--hub also starts a scratch roger-backend (target/debug/roger-backend, a temporary
data dir and a random port) serving target/web at /m/, and checks the real hub:
pairing with a code, the device cookie, threads and decisions, refused admin routes,
and revoking the phone.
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
node dom.mjs
if [ "$hub" = 1 ]; then
  node hub.mjs
fi
