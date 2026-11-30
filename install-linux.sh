#!/usr/bin/env bash
set -euo pipefail

REPO_ARCHIVE="https://github.com/0xb0rn3/MetaClean/archive/refs/heads/main.tar.gz"
INSTALL_DIR="$HOME/.local/share/metaclean"
TEMP_SOURCE=""

say(){ printf '\n[MetaClean] %s\n' "$*"; }
fail(){ printf '[MetaClean] ERROR: %s\n' "$*" >&2; exit 1; }

# Supports a cloned checkout and: curl .../install-linux.sh | bash
SCRIPT_DIR=""
if [[ "${BASH_SOURCE[0]:-}" == /* ]]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" 2>/dev/null && pwd -P || true)"
fi
if [[ -n "$SCRIPT_DIR" && -f "$SCRIPT_DIR/metaclean/app.py" ]]; then
  SOURCE_DIR="$SCRIPT_DIR/metaclean"
elif [[ -f "$PWD/metaclean/app.py" ]]; then
  SOURCE_DIR="$PWD/metaclean"
else
  command -v curl >/dev/null 2>&1 || fail "curl is required to download MetaClean."
  TEMP_SOURCE="$(mktemp -d)"
  say "Downloading MetaClean source"
  curl -fsSL "$REPO_ARCHIVE" | tar -xz -C "$TEMP_SOURCE"
  SOURCE_DIR="$TEMP_SOURCE/MetaClean-main/metaclean"
fi
[[ -f "$SOURCE_DIR/app.py" ]] || fail "Could not locate metaclean/app.py."

if [[ $EUID -eq 0 ]]; then
  SUDO=()
elif command -v sudo >/dev/null 2>&1; then
  SUDO=(sudo)
else
  fail "Install system packages as root or install sudo."
fi

say "Detecting Linux distribution and installing native tools"
if command -v apt-get >/dev/null 2>&1; then
  "${SUDO[@]}" apt-get update
  "${SUDO[@]}" apt-get install -y curl tar python3 python3-venv python3-pip golang-go ffmpeg libimage-exiftool-perl qpdf
  if apt-cache show mat2 >/dev/null 2>&1; then "${SUDO[@]}" apt-get install -y mat2 || true; fi
elif command -v dnf >/dev/null 2>&1; then
  "${SUDO[@]}" dnf install -y curl tar python3 python3-pip golang ffmpeg perl-Image-ExifTool qpdf
  "${SUDO[@]}" dnf install -y mat2 >/dev/null 2>&1 || true
elif command -v pacman >/dev/null 2>&1; then
  "${SUDO[@]}" pacman -Sy --needed --noconfirm curl tar python python-pip go ffmpeg perl-image-exiftool qpdf
  "${SUDO[@]}" pacman -S --needed --noconfirm mat2 >/dev/null 2>&1 || true
elif command -v zypper >/dev/null 2>&1; then
  "${SUDO[@]}" zypper --non-interactive install curl tar python3 python3-pip go ffmpeg perl-Image-ExifTool qpdf
  "${SUDO[@]}" zypper --non-interactive install mat2 >/dev/null 2>&1 || true
elif command -v apk >/dev/null 2>&1; then
  "${SUDO[@]}" apk add curl tar python3 py3-pip py3-virtualenv go ffmpeg exiftool qpdf
  "${SUDO[@]}" apk add mat2 >/dev/null 2>&1 || true
elif command -v xbps-install >/dev/null 2>&1; then
  "${SUDO[@]}" xbps-install -Syu curl tar python3 python3-pip go ffmpeg perl-Image-ExifTool qpdf
  "${SUDO[@]}" xbps-install -y mat2 >/dev/null 2>&1 || true
else
  fail "Unsupported package manager. Install curl, tar, Python 3 with pip/venv, Go, ExifTool, FFmpeg/ffprobe and qpdf, then rerun this installer."
fi

say "Verifying required runtime tools"
for tool in curl tar python3 go exiftool ffmpeg ffprobe qpdf; do
  command -v "$tool" >/dev/null 2>&1 || fail "Required executable '$tool' is missing after package installation."
done

say "Installing MetaClean into $INSTALL_DIR"
mkdir -p "$INSTALL_DIR" "$HOME/.local/bin" "$HOME/MetaClean/Files"
# Mirror upstream source so files removed upstream are not left stale in the install.
find "$INSTALL_DIR" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
cp -a "$SOURCE_DIR/." "$INSTALL_DIR/"
say "Building the required native Go engine"
command -v go >/dev/null 2>&1 || fail "Go is required. Install the Go compiler package for this distribution, then rerun the installer."
mkdir -p "$INSTALL_DIR/bin"
(cd "$INSTALL_DIR" && CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o "$INSTALL_DIR/bin/metaclean-fast" "$INSTALL_DIR/native/fastscan.go") \
  || fail "Native Go engine build failed; MetaClean will not install without it."
chmod +x "$INSTALL_DIR/bin/metaclean-fast"
"$INSTALL_DIR/bin/metaclean-fast" --version >/dev/null 2>&1 || fail "Native Go engine failed its startup check."
say "Required native Go engine built and verified"

python3 -m venv "$INSTALL_DIR/.venv"
"$INSTALL_DIR/.venv/bin/python" -m pip install --upgrade pip
"$INSTALL_DIR/.venv/bin/python" -m pip install -r "$INSTALL_DIR/requirements.txt"

cat > "$HOME/.local/bin/metaclean" <<'LAUNCHER'
#!/usr/bin/env bash
APP_HOME="$HOME/.local/share/metaclean"
exec "$APP_HOME/.venv/bin/python" "$APP_HOME/app.py" "$@"
LAUNCHER
chmod +x "$HOME/.local/bin/metaclean"

# This updater downloads the complete latest branch archive rather than relying
# on individual raw-file URLs that may be renamed or removed upstream.
cat > "$HOME/.local/bin/metaclean-update" <<'UPDATER'
#!/usr/bin/env bash
set -Eeuo pipefail
ARCHIVE="https://codeload.github.com/0xb0rn3/MetaClean/tar.gz/refs/heads/main"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
command -v curl >/dev/null 2>&1 || { echo "curl is required." >&2; exit 1; }
command -v tar >/dev/null 2>&1 || { echo "tar is required." >&2; exit 1; }
curl -fL --retry 3 --retry-delay 2 -H 'Cache-Control: no-cache' "$ARCHIVE" -o "$TMP/source.tar.gz"
mkdir -p "$TMP/source"
tar -xzf "$TMP/source.tar.gz" -C "$TMP/source" --strip-components=1
[[ -s "$TMP/source/install-linux.sh" && -s "$TMP/source/metaclean/app.py" ]] || {
  echo "Latest upstream archive is incomplete; current installation was not changed." >&2
  exit 1
}
bash "$TMP/source/install-linux.sh"
UPDATER
chmod +x "$HOME/.local/bin/metaclean-update"
ln -sf "$HOME/.local/bin/metaclean-update" "$HOME/.local/bin/metaclean-setup"

for profile in "$HOME/.bashrc" "$HOME/.zshrc"; do
  if [[ -f "$profile" ]] && ! grep -Fq 'export PATH="$HOME/.local/bin:$PATH"' "$profile"; then
    printf '\n# MetaClean command\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "$profile"
  fi
done
export PATH="$HOME/.local/bin:$PATH"

say "Installation complete"
printf '  Python:    %s\n' "$(python3 --version 2>&1)"
printf '  ExifTool:  %s\n' "$(exiftool -ver 2>/dev/null || echo 'not detected')"
printf '  FFmpeg:    %s\n' "$(ffmpeg -version 2>/dev/null | head -n 1 || echo 'not detected')"
printf '  qpdf:      %s\n' "$(qpdf --version 2>/dev/null | head -n 1 || echo 'not detected')"
printf '  MAT2:      %s\n' "$(mat2 --version 2>/dev/null | head -n 1 || echo 'not installed; optional on Linux')"
echo
echo "Run: metaclean"
echo "Update from latest upstream: metaclean-update"
echo "Then open: http://127.0.0.1:5000"
echo "Default file root: $HOME/MetaClean/Files"
echo "To host uploads for trusted devices, open Cleaning options > Host for devices on your local network."
[[ -n "$TEMP_SOURCE" ]] && rm -rf "$TEMP_SOURCE"
