#!/bin/sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
target="$root/target/bundle"
app="$root/release/Roger.app"
cd "$root"

# why: keeps the builder's home folder out of panic messages. It needs a target folder of its own,
# because changed flags would otherwise rebuild every ordinary release build.
RUSTFLAGS="--remap-path-prefix=$HOME=~" \
    cargo build --release --target-dir "$target" -p roger-app -p roger-backend "$@"

version=$(cargo pkgid -p roger-app | sed 's/.*[#@]//')

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/tokens"
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"
cp "$target/release/roger-app" "$target/release/roger-backend" "$app/Contents/MacOS/"
cp packaging/icon.icns "$app/Contents/Resources/"
cp tokens/default.toml "$app/Contents/Resources/tokens/"

codesign --force --sign - "$app/Contents/MacOS/roger-backend"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "$app"
