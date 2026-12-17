#!/usr/bin/env sh
set -eu
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -f "$BIN_DIR/metaclean"
rm -f "$DATA_HOME/applications/metaclean.desktop"
rm -f "$DATA_HOME/icons/hicolor/scalable/apps/metaclean.svg"
printf 'MetaClean application files removed. User media and profiles were left untouched.\n'
