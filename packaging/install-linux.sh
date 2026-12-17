#!/usr/bin/env sh
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_HOME/applications"
ICON_DIR="$DATA_HOME/icons/hicolor/scalable/apps"
mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 0755 "$HERE/metaclean" "$BIN_DIR/metaclean"
install -m 0644 "$HERE/packaging/metaclean.desktop" "$APP_DIR/metaclean.desktop"
install -m 0644 "$HERE/packaging/metaclean.svg" "$ICON_DIR/metaclean.svg"
printf 'MetaClean installed to %s\n' "$BIN_DIR/metaclean"
printf 'Launch it from your applications menu or run: %s/metaclean\n' "$BIN_DIR"
