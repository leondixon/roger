#!/bin/sh
set -eu

cd "$(dirname "$0")/.."

scripts/install-hooks.sh || true

profile="${ROGER_DEV_PROFILE:-dev-fast}"
if [ "$#" -ge 1 ]; then
  case "$1" in
    --profile)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "usage: $0 [--profile <name>] [roger-app args...]" >&2
        exit 2
      fi
      profile="$2"
      shift 2
      ;;
    --profile=*)
      profile="${1#--profile=}"
      if [ -z "$profile" ]; then
        echo "usage: $0 [--profile <name>] [roger-app args...]" >&2
        exit 2
      fi
      shift
      ;;
  esac
fi

case "$profile" in
  dev)
    cargo build -p roger-backend --bin roger-backend -p roger-app --bin roger-app
    out_dir="debug"
    ;;
  release)
    cargo build --release -p roger-backend --bin roger-backend -p roger-app --bin roger-app
    out_dir="release"
    ;;
  *)
    cargo build --profile "$profile" -p roger-backend --bin roger-backend -p roger-app --bin roger-app
    out_dir="$profile"
    ;;
esac

ROGER_DEV=1 exec "${CARGO_TARGET_DIR:-target}/${out_dir}/roger-app" "$@"
