#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/build-pi.sh [--install]

Builds roger-backend on a Raspberry Pi 5 into target/pi: optimised for its CPU,
without the release profile's slow whole-program step, and incremental so later
builds reuse the last one.

--install  Replaces ~/.local/bin/roger-backend, restarts the roger-hub service and
           checks its version. The old program is kept as roger-backend.previous
           and is put back if the new one does not start.
USAGE
}

install=false
case "${1:-}" in
  "") ;;
  --install) install=true ;;
  -h|--help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
cd "$root"

if [ "$(uname -sm)" != "Linux aarch64" ]; then
  echo "build-pi.sh runs on the Pi itself (this is $(uname -sm))" >&2
  exit 1
fi

# why: the profile lives here because a Cargo.toml edit changes the version stamp, and the hub must match the Macs.
RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-cpu=cortex-a76 --remap-path-prefix=$HOME=~" \
  cargo build --locked --profile pi --target-dir "$target_dir" \
  --config 'profile.pi.inherits="release"' \
  --config 'profile.pi.opt-level=2' \
  --config 'profile.pi.lto=false' \
  --config 'profile.pi.codegen-units=16' \
  --config 'profile.pi.incremental=true' \
  -p roger-backend --bin roger-backend --no-default-features --features hub

built="$target_dir/pi/roger-backend"
version="$("$built" --version)"
echo "built: $built"
echo "version: $version"
$install || exit 0

bin="$HOME/.local/bin/roger-backend"

swap_in() {
  cp "$1" "$bin.new"
  mv "$bin.new" "$bin"
  systemctl --user restart roger-hub
}

hub_runs() {
  local pid
  for _ in $(seq 30); do
    sleep 1
    pid="$(systemctl --user show -p MainPID --value roger-hub)"
    if [ "$pid" != 0 ] && ss -ltnp | grep -q "pid=$pid,"; then
      [ "$("/proc/$pid/exe" --version)" = "$1" ]
      return
    fi
  done
  return 1
}

cp -p "$bin" "$bin.previous"
swap_in "$built"
if ! hub_runs "$version"; then
  echo "the new hub did not start; putting the old one back" >&2
  swap_in "$bin.previous"
  exit 1
fi
echo "hub is running $version"
