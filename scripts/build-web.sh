#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/build-web.sh [--debug] [--out DIR] [--target-dir DIR]

Builds the Roger PWA into target/web (served by the backend at /m/).
--target-dir sets cargo's target folder (default: $CARGO_TARGET_DIR, else target).

Pipeline: cargo build -p roger-web --target wasm32-unknown-unknown --profile web (the
profile in the root Cargo.toml, optimised for speed; --debug uses dev),
then wasm-bindgen --target web (version must match Cargo.lock), then wasm-opt -O3
when it is on PATH, then .gz (and .br when brotli is on PATH) copies that the
backend serves to browsers that accept them. The crates/roger-web/www shell is copied next to the glue and
the build id (git short sha + content hash of the wasm) is written into sw.js so a
new build makes installed clients reload once.

Trunk is not used: it injects an inline bootstrap script, which the hub's CSP
(script-src 'self' 'wasm-unsafe-eval') blocks.

Needs: rustup target wasm32-unknown-unknown, wasm-bindgen-cli
(cargo install wasm-bindgen-cli --version <version in Cargo.lock>).
USAGE
}

profile=web
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/target/web"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --debug) profile=dev ;;
    --out) out="$2"; shift ;;
    --target-dir) target_dir="$2"; shift ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

export PATH="$HOME/.cargo/bin:$PATH"
cd "$root"

# why: set here, not in Cargo.toml, which is part of the backend's version stamp.
speed=()
[ "$profile" = web ] && speed=(--config 'profile.web.opt-level=3')
cargo build -p roger-web --target wasm32-unknown-unknown --profile "$profile" --target-dir "$target_dir" ${speed[@]+"${speed[@]}"}

dir="$profile"; [ "$profile" = dev ] && dir=debug
wasm_in="$target_dir/wasm32-unknown-unknown/$dir/roger_web.wasm"
want="$(awk '/^name = "wasm-bindgen"$/ {getline; print $3; exit}' Cargo.lock | tr -d '"')"
have="$(wasm-bindgen --version | awk '{print $2}')"
if [ "$want" != "$have" ]; then
  echo "wasm-bindgen $have does not match Cargo.lock $want: cargo install wasm-bindgen-cli --version $want" >&2
  exit 1
fi

rm -rf "$out"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$out" --out-name roger_web "$wasm_in"

if [ "$profile" = web ] && command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -O3 --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals --enable-reference-types -o "$out/roger_web_bg.wasm.opt" "$out/roger_web_bg.wasm"
  mv "$out/roger_web_bg.wasm.opt" "$out/roger_web_bg.wasm"
fi

cp -R crates/roger-web/www/. "$out/"

hash="$(shasum -a 256 "$out/roger_web_bg.wasm" "$out/roger_web.js" "$out"/index.html "$out"/boot.js "$out"/style.css | shasum -a 256 | cut -c1-12)"
sha="$(git rev-parse --short HEAD 2>/dev/null || echo nogit)"
build_id="$sha-$hash"
sed "s/__BUILD_ID__/$build_id/" crates/roger-web/www/sw.js > "$out/sw.js"
echo "$build_id" > "$out/build-id.txt"

for file in "$out/roger_web_bg.wasm" "$out/roger_web.js"; do
  gzip -9 -k -f "$file"
  if command -v brotli >/dev/null 2>&1; then
    brotli -q 11 -k -f "$file"
  fi
done

size="$(wc -c < "$out/roger_web_bg.wasm" | tr -d ' ')"
gz="$(wc -c < "$out/roger_web_bg.wasm.gz" | tr -d ' ')"
echo "build id: $build_id"
echo "wasm: $size bytes ($((size / 1024)) KiB), gzip $((gz / 1024)) KiB"
echo "output: $out"
