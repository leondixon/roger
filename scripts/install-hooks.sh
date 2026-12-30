#!/bin/sh
set -eu

cd "$(dirname "$0")/.."

current=$(git config --get core.hooksPath || true)
case "$current" in
  .githooks) exit 0 ;;
  "") ;;
  *)
    echo "core.hooksPath is already set to $current, so Roger's hooks were not installed." >&2
    echo "To use them, run: git config --unset core.hooksPath && $0" >&2
    exit 1
    ;;
esac
git config core.hooksPath .githooks
echo "Installed Roger's git hooks: pushes to main now run the affected tests first."
