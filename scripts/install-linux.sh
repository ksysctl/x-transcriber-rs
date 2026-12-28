#!/usr/bin/env bash
# Adds the built app to the current user's launcher (no sudo). Undo with --remove.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bin="$HOME/.local/bin/x-transcriber"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
desktop="$data/applications/x-transcriber.desktop"
icon="$data/icons/hicolor/scalable/apps/x-transcriber.svg"
if [[ "${1:-}" == --remove ]]; then
  rm -f "$bin" "$desktop" "$icon"; echo "Removed. Models and settings were kept."; exit 0
fi
install -Dm755 "$ROOT/dist/x-transcriber" "$bin"
install -Dm644 "$ROOT/packaging/x-transcriber.svg" "$icon"
mkdir -p "$(dirname "$desktop")"
sed "s|@BIN@|$bin|" "$ROOT/packaging/x-transcriber.desktop.in" > "$desktop"
echo "Installed. Look for \"X Transcriber\" in your launcher."
