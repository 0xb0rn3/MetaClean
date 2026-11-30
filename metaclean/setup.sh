#!/data/data/com.termux/files/usr/bin/bash
set -u

APP_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$APP_DIR" || exit 1

C_OK=$'\033[32m'; C_WARN=$'\033[33m'; C_ERR=$'\033[31m'; C_OFF=$'\033[0m'
ok()   { printf '%s[ok]%s   %s\n' "$C_OK" "$C_OFF" "$*"; }
warn() { printf '%s[warn]%s %s\n' "$C_WARN" "$C_OFF" "$*"; }
fail() { printf '%s[fail]%s %s\n' "$C_ERR" "$C_OFF" "$*"; }
step() { printf '\n==> %s\n' "$*"; }

if ! command -v pkg >/dev/null 2>&1 || [ -z "${PREFIX:-}" ]; then
  fail "This script must be run inside Termux."
  exit 1
fi

pip_install() {
  python -m pip install "$@" >/dev/null 2>&1 && return 0
  python -m pip install --break-system-packages "$@" >/dev/null 2>&1
}

step "Refreshing package lists"
pkg update -y >/dev/null 2>&1 || warn "pkg update reported problems; continuing"
DEBIAN_FRONTEND=noninteractive apt-get -y -o Dpkg::Options::=--force-confold upgrade >/dev/null 2>&1 \
  || warn "pkg upgrade reported problems; continuing"

step "Installing required packages"
CORE_FAILED=0
for package in python python-pip ffmpeg exiftool golang qpdf termux-tools; do
  if pkg install -y "$package" >/dev/null 2>&1; then
    ok "$package"
  else
    fail "$package could not be installed"
    CORE_FAILED=1
  fi
done
if [ "$CORE_FAILED" -ne 0 ]; then
  fail "Required packages are missing. Check your connection or run: termux-change-repo"
  exit 1
fi

# Termux package name is 'golang'; the compiler executable it installs is 'go'.
for tool in python ffmpeg ffprobe exiftool go qpdf; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    fail "Required executable '$tool' is missing. Check the package installation and PATH."
    exit 1
  fi
done

# Android API bridge is useful but is not required to scan or clean files.
if pkg install -y termux-api >/dev/null 2>&1; then
  ok "termux-api"
else
  warn "termux-api could not be installed; notifications and wake-lock controls will be unavailable."
fi
for tool in termux-setup-storage termux-media-scan termux-notification termux-wake-lock termux-wake-unlock; do
  if command -v "$tool" >/dev/null 2>&1; then
    ok "$tool"
  else
    warn "$tool is unavailable; related Android integration will be disabled."
  fi
done


step "Linking shared storage"
if [ ! -d "$HOME/storage/shared" ]; then
  echo "Android will ask for storage permission. Tap Allow."
  termux-setup-storage
  for _ in $(seq 1 45); do
    [ -d "$HOME/storage/shared" ] && break
    sleep 1
  done
fi
if [ -d "$HOME/storage/shared" ] && ls "$HOME/storage/shared" >/dev/null 2>&1; then
  ok "$HOME/storage/shared is readable"
else
  warn "Storage is not linked yet. Run termux-setup-storage, allow access, then start MetaClean."
fi

step "Installing Python packages"
# Current Termux splits pip out of the base python package.
if ! python -m pip --version >/dev/null 2>&1; then
  pkg install -y python-pip || { fail "Could not install python-pip."; exit 1; }
fi
PIP_LOG="$HOME/.cache/metaclean/pip-install.log"
mkdir -p "$(dirname "$PIP_LOG")"
if python -m pip install --no-cache-dir -r requirements.txt >"$PIP_LOG" 2>&1; then
  ok "flask, werkzeug, waitress"
elif python -m pip install --break-system-packages --no-cache-dir -r requirements.txt >>"$PIP_LOG" 2>&1; then
  ok "flask, werkzeug, waitress"
else
  fail "Python dependencies could not be installed. Last pip output:"
  tail -n 35 "$PIP_LOG" >&2
  fail "Full log: $PIP_LOG"
  exit 1
fi
if ! python -c 'import flask, werkzeug, waitress' >/dev/null 2>&1; then
  fail "Python packages were installed but Flask/Werkzeug/Waitress imports failed."
  python -c 'import flask, werkzeug, waitress' 2>&1 || true
  exit 1
fi

step "MAT2 policy"
echo "MAT2 is intentionally not installed on Termux."
echo "MetaClean uses ExifTool, FFmpeg, qpdf and the built-in Office scrubber instead."

mkdir -p "$HOME/.cache/metaclean"
chmod +x "$APP_DIR/run.sh" "$APP_DIR/setup.sh" "$APP_DIR/update.sh" "$APP_DIR/app.py" 2>/dev/null || true

step "Summary"
printf '  exiftool            %s\n' "$(exiftool -ver 2>/dev/null || echo missing)"
printf '  ffmpeg              %s\n' "$(ffmpeg -version 2>/dev/null | head -n 1 | cut -d' ' -f3 || echo missing)"
printf '  qpdf                %s\n' "$(qpdf --version 2>/dev/null | head -n 1 || echo missing)"
printf '  mat2                disabled on Termux'
printf '  Termux:API package and companion app required for notifications and wake locks\n'
echo
echo "The separate Termux:API Android companion app is required for notifications and wake locks; install it from the same source as Termux (F-Droid or GitHub)."
echo "Host mode requests the Android wake lock only while LAN hosting is enabled; it is released when hosting is stopped."
echo "Start MetaClean with: ./run.sh"

step "Installing a permanent global launcher"
INSTALL_DIR="$HOME/.local/share/metaclean"
mkdir -p "$HOME/.local/share" "$PREFIX/bin"
SOURCE_REAL="$(cd "$APP_DIR" && pwd -P)"
TARGET_REAL="$(mkdir -p "$INSTALL_DIR" && cd "$INSTALL_DIR" && pwd -P)"
if [ "$SOURCE_REAL" != "$TARGET_REAL" ]; then
  # Mirror the current upstream source, removing files deleted upstream.
  find "$INSTALL_DIR" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
  cp -a "$APP_DIR/." "$INSTALL_DIR/"
fi

step "Building the native Go accelerator"
mkdir -p "$INSTALL_DIR/bin"
if ! command -v go >/dev/null 2>&1; then
  fail "The required Go compiler is missing. Install it with: pkg install golang"
  exit 1
fi
if (cd "$INSTALL_DIR" && CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o "$INSTALL_DIR/bin/metaclean-fast" "$INSTALL_DIR/native/fastscan.go"); then
  chmod +x "$INSTALL_DIR/bin/metaclean-fast"
  "$INSTALL_DIR/bin/metaclean-fast" --version >/dev/null 2>&1 || { fail "The native Go engine failed its startup check."; exit 1; }
  ok "Required native Go engine built and verified"
else
  fail "Native Go engine build failed. MetaClean will not start without it."
  exit 1
fi
chmod +x "$INSTALL_DIR/app.py" "$INSTALL_DIR/run.sh" "$INSTALL_DIR/setup.sh" "$INSTALL_DIR/update.sh"
ln -sf "$INSTALL_DIR/run.sh" "$PREFIX/bin/metaclean"
# Keep the updater outside the replaceable app tree. If a future upstream
# archive removes update.sh, the already-installed updater remains functional.
if [ -s "$INSTALL_DIR/update.sh" ]; then
  rm -f "$PREFIX/bin/metaclean-update"
  cp "$INSTALL_DIR/update.sh" "$PREFIX/bin/metaclean-update"
  chmod +x "$PREFIX/bin/metaclean-update"
elif [ ! -x "$PREFIX/bin/metaclean-update" ]; then
  fail "No installed updater is available and the downloaded source has no update.sh."
  exit 1
fi
ln -sf "$PREFIX/bin/metaclean-update" "$PREFIX/bin/metaclean-setup"
case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) warn "$PREFIX/bin is not currently in PATH; add export PATH=\"$PREFIX/bin:\$PATH\" to ~/.bashrc" ;; esac
ok "Installed globally: metaclean"
ok "Installed upstream updater: metaclean-update (metaclean-setup is an alias)"
