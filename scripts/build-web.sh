#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/build-web.sh [--debug] [--out DIR] [--target-dir DIR]

Builds the Roger phone PWA into target/web (served by the backend at /m/).
--debug disables JS minification and adds an inline-free external source map.
--out sets the output directory (default: target/web).
--target-dir is accepted for compatibility with bundle scripts.

Pipeline: bun bundles crates/roger-web/app/main.ts into app.js (no inline
bootstrap, compatible with the hub CSP script-src 'self'), copies static shell
assets from crates/roger-web/www/, generates the cache manifest and build id
in sw.js, and writes .gz (and .br when brotli is on PATH) copies.

Needs: bun
USAGE
}

debug=0
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/target/web"
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --debug) debug=1 ;;
    --out) out="$2"; shift ;;
    --target-dir) shift ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

cd "$root"

rm -rf "$out"
mkdir -p "$out"

cp -R crates/roger-web/www/. "$out/"
rm -f "$out/sw.js"

build_args=(
  crates/roger-web/app/main.ts
  --format=esm
  --target=browser
  --outfile="$out/app.js"
)
if [ "$debug" = 0 ]; then
  build_args+=(--minify)
else
  build_args+=(--sourcemap=external)
fi

bun build "${build_args[@]}"

shell_files=()
while IFS= read -r rel; do
  shell_files+=("$rel")
done < <(cd "$out" && find . -type f ! -name 'sw.js' ! -name 'build-id.txt' ! -name '*.map' ! -name '*.gz' ! -name '*.br' | sed 's|^\./||' | LC_ALL=C sort)

hash_inputs=()
for rel in "${shell_files[@]}"; do
  hash_inputs+=("$out/$rel")
done

hash="$(shasum -a 256 "${hash_inputs[@]}" | shasum -a 256 | cut -c1-12)"
sha="$(git rev-parse --short HEAD 2>/dev/null || echo nogit)"
build_id="$sha-$hash"

shell_json='["./"'
for rel in "${shell_files[@]}"; do
  shell_json+=",\"$rel\""
done
shell_json+=']'

python3 - "$root/crates/roger-web/www/sw.js" "$out/sw.js" "$build_id" "$shell_json" <<'PY'
import sys
src, dst, build_id, shell_json = sys.argv[1:5]
text = open(src, "r", encoding="utf-8").read()
text = text.replace("__BUILD_ID__", build_id).replace("__SHELL_FILES__", shell_json)
open(dst, "w", encoding="utf-8").write(text)
PY

echo "$build_id" > "$out/build-id.txt"

for file in "$out/app.js" "$out/style.css"; do
  gzip -9 -k -f "$file"
  if command -v brotli >/dev/null 2>&1; then
    brotli -q 11 -k -f "$file"
  fi
done

size="$(wc -c < "$out/app.js" | tr -d ' ')"
gz="$(wc -c < "$out/app.js.gz" | tr -d ' ')"
echo "build id: $build_id"
echo "app.js: $size bytes ($((size / 1024)) KiB), gzip $((gz / 1024)) KiB"
echo "output: $out"
