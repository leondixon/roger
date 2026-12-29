#!/bin/sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
target="$root/target/bundle"
app="$root/release/Roger.app"
cd "$root"

# why: the updater only offers a file whose name says it is for this Mac's processor.
if [ "$(uname -m)" != arm64 ]; then
    echo "Roger is only packaged for Apple silicon; run this on such a Mac." >&2
    exit 1
fi

# why: built first so a missing wasm tool stops the script before the long release build.
RUSTFLAGS="--remap-path-prefix=$HOME=~" \
    "$root/scripts/build-web.sh" --target-dir "$target" --out "$target/web"

# why: keeps the builder's home folder out of panic messages. It needs a target folder of its own,
# because changed flags would otherwise rebuild every ordinary release build.
RUSTFLAGS="--remap-path-prefix=$HOME=~" \
    cargo build --release --target-dir "$target" -p roger-app -p roger-backend "$@"

version=$(cargo pkgid -p roger-app | sed 's/.*[#@]//')

rm -rf "$root/release"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/tokens"
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"
cp "$target/release/roger-app" "$target/release/roger-backend" "$app/Contents/MacOS/"
cp packaging/icon.icns packaging/app-update.yml "$app/Contents/Resources/"
cp tokens/default.toml "$app/Contents/Resources/tokens/"
cp -R "$target/web" "$app/Contents/Resources/web"

for binary in "$app/Contents/MacOS/"*; do
    if strings -a "$binary" | grep -F "$HOME/" >&2; then
        echo "$binary contains your home folder path (above); it must not be shipped." >&2
        exit 1
    fi
done

if grep -rlF "$HOME/" "$app/Contents/Resources/web" >&2; then
    echo "The web client contains your home folder path (above); it must not be shipped." >&2
    exit 1
fi

codesign --force --sign - "$app/Contents/MacOS/roger-backend"

if [ "${SKIP_LINUX_BACKEND:-0}" != 1 ]; then
    "$root/scripts/build-linux-backend.sh" \
        --out-dir "$app/Contents/Resources/backends" \
        --mac-binary "$app/Contents/MacOS/roger-backend" \
        --profile release \
        --target-dir "$target"
fi

codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

name="Roger-$version-arm64"
zip="$root/release/$name-mac.zip"
dmg="$root/release/$name.dmg"

ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"

staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
ditto "$app" "$staging/Roger.app"
ln -s /Applications "$staging/Applications"
hdiutil create -quiet -fs HFS+ -format UDZO \
    -volname "Roger $version-arm64" -srcfolder "$staging" "$dmg"

sha512() {
    openssl dgst -sha512 -binary "$1" | openssl base64 -A
}

cat > "$root/release/latest-mac.yml" <<EOF
version: $version
files:
  - url: $(basename "$zip")
    sha512: $(sha512 "$zip")
    size: $(stat -f %z "$zip")
  - url: $(basename "$dmg")
    sha512: $(sha512 "$dmg")
    size: $(stat -f %z "$dmg")
path: $(basename "$zip")
sha512: $(sha512 "$zip")
releaseDate: '$(date -u +%Y-%m-%dT%H:%M:%S.000Z)'
EOF

ls "$root/release"
