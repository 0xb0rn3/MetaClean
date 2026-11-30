#!/data/data/com.termux/files/usr/bin/bash
set -Eeuo pipefail

REPO_ARCHIVE="https://codeload.github.com/0xb0rn3/MetaClean/tar.gz/refs/heads/main"
TMP_DIR="$(mktemp -d)"
cleanup() { rm -rf "$TMP_DIR"; }
trap cleanup EXIT

if ! command -v pkg >/dev/null 2>&1 || [ -z "${PREFIX:-}" ]; then
  echo "[MetaClean] This updater is for Termux." >&2
  exit 1
fi

for tool in curl tar; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    pkg install -y "$tool"
  fi
done

echo "[MetaClean] Fetching the latest complete main-branch source archive..."
curl -fL --retry 3 --retry-delay 2 -H 'Cache-Control: no-cache' "$REPO_ARCHIVE" -o "$TMP_DIR/source.tar.gz"
mkdir -p "$TMP_DIR/source"
tar -xzf "$TMP_DIR/source.tar.gz" -C "$TMP_DIR/source" --strip-components=1

LATEST_SETUP="$TMP_DIR/source/metaclean/setup.sh"
if [ ! -s "$LATEST_SETUP" ] || [ ! -s "$TMP_DIR/source/metaclean/app.py" ]; then
  echo "[MetaClean] Latest archive is incomplete; existing installation was not changed." >&2
  exit 1
fi

echo "[MetaClean] Stopping the running service before updating..."
metaclean stop >/dev/null 2>&1 || true
echo "[MetaClean] Running setup from the downloaded upstream source..."
bash "$LATEST_SETUP"
