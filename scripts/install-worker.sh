#!/bin/sh
set -eu

REPO="${ROGER_REPO:-leondixon/roger}"
VERSION="${ROGER_VERSION:-latest}"
INSTALL_DIR="${ROGER_INSTALL_DIR:-$HOME/.local/bin}"
ASSET="roger-backend-darwin-arm64.tar.gz"
SHA_ASSET="${ASSET}.sha256"

OS="$(uname -s)"
ARCH="$(uname -m)"

if [ "$OS" != "Darwin" ] || [ "$ARCH" != "arm64" ]; then
  echo "error: install-worker.sh currently supports macOS Apple Silicon (Darwin arm64) only (detected: $OS $ARCH)." >&2
  exit 1
fi

if ! command -v curl >/dev/null 2>&1; then
  echo "error: curl is required but not installed." >&2
  exit 1
fi

if ! command -v tar >/dev/null 2>&1; then
  echo "error: tar is required but not installed." >&2
  exit 1
fi

if [ "$VERSION" = "latest" ]; then
  BASE_URL="https://github.com/${REPO}/releases/latest/download"
else
  BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
fi

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

ARCHIVE_PATH="${TMP_DIR}/${ASSET}"
SHA_PATH="${TMP_DIR}/${SHA_ASSET}"

echo "Downloading ${ASSET} from ${BASE_URL}..."
curl -fsSL "${BASE_URL}/${ASSET}" -o "$ARCHIVE_PATH"

if curl -fsSL "${BASE_URL}/${SHA_ASSET}" -o "$SHA_PATH" 2>/dev/null; then
  if command -v shasum >/dev/null 2>&1; then
    EXPECTED="$(awk '{print $1}' "$SHA_PATH")"
    ACTUAL="$(shasum -a 256 "$ARCHIVE_PATH" | awk '{print $1}')"
    if [ -n "$EXPECTED" ] && [ "$EXPECTED" != "$ACTUAL" ]; then
      echo "error: checksum verification failed for ${ASSET}." >&2
      echo "  expected: ${EXPECTED}" >&2
      echo "  actual:   ${ACTUAL}" >&2
      exit 1
    fi
    echo "Verified SHA-256 checksum."
  else
    echo "warning: shasum not found; skipping checksum verification." >&2
  fi
fi

mkdir -p "$INSTALL_DIR"
tar -xzf "$ARCHIVE_PATH" -C "$TMP_DIR"

BIN_PATH="$(find "$TMP_DIR" -type f -name 'roger-backend' | head -n 1 || true)"
if [ -z "$BIN_PATH" ]; then
  echo "error: archive did not contain a roger-backend binary." >&2
  exit 1
fi

cp "$BIN_PATH" "${INSTALL_DIR}/roger-backend"
chmod +x "${INSTALL_DIR}/roger-backend"

echo "Installed roger-backend to ${INSTALL_DIR}/roger-backend"

case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "Add ${INSTALL_DIR} to your PATH to run roger-backend directly:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

echo ""
echo "Next step: initialize this Mac as a Roger worker:"
echo "  roger-backend worker init --name \"Mac Mini\""
