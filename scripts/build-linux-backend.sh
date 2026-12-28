#!/bin/sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
out_dir=""
mac_binary=""
profile="release"
target_dir="${CARGO_TARGET_DIR:-$root/target}"

usage() {
    echo "usage: $0 --out-dir <dir> --mac-binary <path> [--profile <dev|release>] [--target-dir <dir>]" >&2
    exit 2
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --out-dir)
            [ "$#" -ge 2 ] || usage
            out_dir="$2"
            shift 2
            ;;
        --out-dir=*)
            out_dir="${1#--out-dir=}"
            shift
            ;;
        --mac-binary)
            [ "$#" -ge 2 ] || usage
            mac_binary="$2"
            shift 2
            ;;
        --mac-binary=*)
            mac_binary="${1#--mac-binary=}"
            shift
            ;;
        --profile)
            [ "$#" -ge 2 ] || usage
            profile="$2"
            shift 2
            ;;
        --profile=*)
            profile="${1#--profile=}"
            shift
            ;;
        --target-dir)
            [ "$#" -ge 2 ] || usage
            target_dir="$2"
            shift 2
            ;;
        --target-dir=*)
            target_dir="${1#--target-dir=}"
            shift
            ;;
        *)
            usage
            ;;
    esac
done

[ -n "$out_dir" ] || usage
[ -n "$mac_binary" ] || usage

case "$profile" in
    dev|release) ;;
    *)
        echo "unsupported --profile '$profile' (expected 'dev' or 'release')" >&2
        exit 2
        ;;
esac

if [ ! -f "$mac_binary" ]; then
    echo "macOS backend binary not found: $mac_binary" >&2
    exit 1
fi

missing=""
if ! command -v zig >/dev/null 2>&1; then
    missing="${missing} zig"
fi
if ! command -v cargo-zigbuild >/dev/null 2>&1; then
    missing="${missing} cargo-zigbuild"
fi
if ! command -v rustup >/dev/null 2>&1 || ! rustup target list --installed | grep -qx 'x86_64-unknown-linux-gnu'; then
    missing="${missing} rustup-target:x86_64-unknown-linux-gnu"
fi

if [ -n "$missing" ]; then
    echo "Missing Linux cross-build prerequisites:${missing}" >&2
    echo "Install them with:" >&2
    echo "  brew install zig && cargo install cargo-zigbuild && rustup target add x86_64-unknown-linux-gnu" >&2
    exit 1
fi

if [ -z "${ROGER_GIT_COMMIT:-}" ]; then
    inputs=$(grep -v '^[[:space:]]*$' "$root/crates/roger-backend/build-inputs.txt" | tr '\n' ' ')
    ROGER_GIT_COMMIT=$(git -C "$root" log -1 --format=%H -- $inputs 2>/dev/null | cut -c1-12)
    ROGER_GIT_COMMIT=${ROGER_GIT_COMMIT:-unknown}
fi
export ROGER_GIT_COMMIT

cd "$root"

# why: pin glibc 2.28 floor so the binary runs across Arch, Debian, and Ubuntu hosts.
zig_target="x86_64-unknown-linux-gnu.2.28"
if [ "$profile" = "release" ]; then
    RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$HOME=~" \
        cargo zigbuild --release --target "$zig_target" \
        --target-dir "$target_dir" -p roger-backend --bin roger-backend
    built_bin="$target_dir/x86_64-unknown-linux-gnu/release/roger-backend"
else
    cargo zigbuild --target "$zig_target" \
        --target-dir "$target_dir" -p roger-backend --bin roger-backend
    built_bin="$target_dir/x86_64-unknown-linux-gnu/debug/roger-backend"
fi

if [ ! -f "$built_bin" ]; then
    echo "expected Linux backend binary not found: $built_bin" >&2
    exit 1
fi

sha256_of() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

size_of() {
    wc -c < "$1" | tr -d '[:space:]'
}

mac_sha256=$(sha256_of "$mac_binary")
linux_sha256=$(sha256_of "$built_bin")
linux_size=$(size_of "$built_bin")

target_out_dir="$out_dir/x86_64-unknown-linux-gnu"
mkdir -p "$target_out_dir"

tmp_bin="$target_out_dir/.roger-backend.tmp.$$"
tmp_manifest="$out_dir/.builds.json.tmp.$$"
trap 'rm -f "$tmp_bin" "$tmp_manifest"' EXIT

cp "$built_bin" "$tmp_bin"
chmod 755 "$tmp_bin"
mv -f "$tmp_bin" "$target_out_dir/roger-backend"

cat > "$tmp_manifest" <<EOF
{
  "built_with": "$mac_sha256",
  "commit": "$ROGER_GIT_COMMIT",
  "targets": {
    "x86_64-unknown-linux-gnu": {
      "sha256": "$linux_sha256",
      "size": $linux_size
    }
  }
}
EOF
mv -f "$tmp_manifest" "$out_dir/builds.json"
