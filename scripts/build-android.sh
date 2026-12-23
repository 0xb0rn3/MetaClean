#!/usr/bin/env bash
# Self-bootstrapping Android build for Linux, macOS and WSL2.
# Installs host tools, JDK, Android command-line tools/NDK, Rust targets,
# cargo-ndk and Gradle. Private signing keys stay on the local computer.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ANDROID_DIR="$ROOT/android"
RUST_DIR="$ROOT/android-rust"
NDK_VERSION="30.0.16248370"
BUILD_TOOLS_VERSION="36.0.0"
GRADLE_VERSION="8.13"
CARGO_NDK_VERSION="4.1.2"
CMDLINE_TOOLS_REV="15859902"
die(){ printf '\n[MetaClean] ERROR: %s\n' "$*" >&2; exit 1; }
info(){ printf '\n[MetaClean] %s\n' "$*"; }
have(){ command -v "$1" >/dev/null 2>&1; }

MODE="${1:-prompt}"
case "$MODE" in
  prompt) printf 'Android build mode:\n  1) Debug APK (local debug key; recommended)\n  2) Personal release APK (your own keystore)\n'; read -r -p 'Choose [1/2, default 1]: ' choice; [[ "$choice" == "2" ]] && MODE="personal-release" || MODE="debug" ;;
  --debug) MODE="debug" ;;
  --personal-release) MODE="personal-release" ;;
  debug|personal-release) ;;
  *) die "Usage: bash scripts/build-android.sh [--debug|--personal-release]" ;;
esac

install_linux_packages(){
  local pm=""
  for candidate in apt-get dnf yum pacman zypper apk; do if have "$candidate"; then pm="$candidate"; break; fi; done
  [[ -n "$pm" ]] || die "Unsupported Linux package manager. Supported: apt, dnf/yum, pacman, zypper and apk."
  local -a base=()
  case "$pm" in
    apt-get) base=(curl ca-certificates unzip zip tar gzip build-essential pkg-config cmake openjdk-17-jdk \
      libfontconfig1-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcb-randr0-dev \
      libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcursor-dev libxi-dev \
      libxrandr-dev libxext-dev libxfixes-dev libxinerama-dev libxrender-dev libxkbcommon-dev \
      libxkbcommon-x11-dev libwayland-dev) ;;
    dnf|yum) base=(curl ca-certificates unzip zip tar gzip gcc gcc-c++ make pkgconf-pkg-config cmake java-17-openjdk-devel \
      fontconfig-devel libX11-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel \
      libXcursor-devel libXi-devel libXrandr-devel libXext-devel libXfixes-devel libXinerama-devel libXrender-devel wayland-devel) ;;
    pacman) base=(curl ca-certificates unzip zip tar gzip base-devel pkgconf cmake jdk17-openjdk \
      fontconfig libx11 libxcb libxkbcommon libxkbcommon-x11 libxcursor libxi libxrandr libxext libxfixes libxinerama libxrender wayland) ;;
    zypper) base=(curl ca-certificates unzip zip tar gzip gcc gcc-c++ make pkg-config cmake java-17-openjdk-devel \
      fontconfig-devel libX11-devel libxcb-devel libxkbcommon-devel libwayland-devel libXcursor-devel \
      libXi-devel libXrandr-devel libXinerama-devel libXext-devel libXfixes-devel libXrender-devel) ;;
    apk) base=(curl ca-certificates unzip zip tar gzip build-base pkgconf cmake openjdk17-jdk \
      fontconfig-dev libx11-dev libxcb-dev libxkbcommon-dev wayland-dev) ;;
  esac
  if [[ "$EUID" -eq 0 ]]; then SUDO=()
  elif have sudo; then SUDO=(sudo)
  elif have doas; then SUDO=(doas)
  else die "Installing missing system packages needs root privileges. Rerun as root or install sudo/doas."; fi
  info "Installing required host packages using $pm."
  case "$pm" in
    apt-get) "${SUDO[@]}" apt-get update; "${SUDO[@]}" apt-get install -y --no-install-recommends "${base[@]}" ;;
    dnf) "${SUDO[@]}" dnf install -y "${base[@]}" ;;
    yum) "${SUDO[@]}" yum install -y "${base[@]}" ;;
    pacman) "${SUDO[@]}" pacman -Sy --needed --noconfirm "${base[@]}" ;;
    zypper) "${SUDO[@]}" zypper --non-interactive install "${base[@]}" ;;
    apk) "${SUDO[@]}" apk add --no-cache "${base[@]}" ;;
  esac
}

if [[ "$(uname -s)" == "Linux" ]]; then
  install_linux_packages
elif [[ "$(uname -s)" == "Darwin" ]]; then
  if ! xcode-select -p >/dev/null 2>&1; then
    info "Apple Command Line Tools are required for the macOS host compiler."
    xcode-select --install || true
    die "Complete the Apple Command Line Tools installation dialog, then rerun this command."
  fi
  if ! have brew; then
    info "Bootstrapping Homebrew."
    NONINTERACTIVE=1 /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
    if [[ -x /opt/homebrew/bin/brew ]]; then eval "$(/opt/homebrew/bin/brew shellenv)"
    elif [[ -x /usr/local/bin/brew ]]; then eval "$(/usr/local/bin/brew shellenv)"; fi
  fi
  info "Installing macOS host dependencies."
  brew install curl unzip openjdk@17
  export JAVA_HOME="$(brew --prefix openjdk@17)/libexec/openjdk.jdk/Contents/Home"
  export PATH="$JAVA_HOME/bin:$PATH"
else
  die "Run this script on Linux, macOS or WSL2."
fi

if ! have rustup; then
  info "Installing Rustup stable toolchain for the current user."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
fi
export PATH="$HOME/.cargo/bin:$PATH"
have rustup && have cargo || die "Rustup/Cargo installation did not complete."
have java && have keytool || die "JDK bootstrap did not complete."
JAVA_VERSION="$(java -version 2>&1 | awk -F '"' '/version/ { split($2, v, /[.]/); if (v[1] == "1") print v[2]; else print v[1]; exit }')"
[[ "$JAVA_VERSION" =~ ^[0-9]+$ ]] && (( JAVA_VERSION >= 17 )) || die "JDK 17 or newer is required; found '$JAVA_VERSION'."

if [[ "$(uname -s)" == "Darwin" ]]; then SDK_DEFAULT="$HOME/Library/Android/sdk"; else SDK_DEFAULT="$HOME/Android/Sdk"; fi
SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$SDK_DEFAULT}}"
SDKMANAGER=""
for candidate in "$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager" "$SDK_ROOT/cmdline-tools/$CMDLINE_TOOLS_REV/bin/sdkmanager"; do
  [[ -x "$candidate" ]] && SDKMANAGER="$candidate" && break
done
if [[ -z "$SDKMANAGER" ]] && have sdkmanager; then SDKMANAGER="$(command -v sdkmanager)"; fi
if [[ -z "$SDKMANAGER" ]]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) TOOLS_FILE="commandlinetools-linux-$CMDLINE_TOOLS_REV"_latest.zip; TOOLS_SHA="4e4c464f145a7512b57d088ac6c278c03c9eea610886b35a5e0804e74eedf583" ;;
    Darwin-x86_64) TOOLS_FILE="commandlinetools-mac_x86_64-$CMDLINE_TOOLS_REV"_latest.zip; TOOLS_SHA="c5a6378ab5cf7e0d5701921405115befff13e9ff7417fb588389338f8bd050f3" ;;
    Darwin-arm64) TOOLS_FILE="commandlinetools-mac_arm64-$CMDLINE_TOOLS_REV"_latest.zip; TOOLS_SHA="835b62a26162b229b441d1f6d4680383815a270809eb33522c0d480fa5002c4e" ;;
    Linux-aarch64|Linux-arm64) die "Google does not publish native Linux ARM64 SDK command-line tools. Install SDK tools on an x86-64 host or provide an existing sdkmanager via ANDROID_HOME." ;;
    *) die "Could not select Android SDK tools for this host." ;;
  esac
  info "Downloading official Android SDK command-line tools to $SDK_ROOT."
  mkdir -p "$SDK_ROOT/cmdline-tools"
  TMP="$(mktemp -d)"
  trap 'rm -rf "$TMP"' EXIT
  curl --fail --location --retry 3 "https://dl.google.com/android/repository/$TOOLS_FILE" -o "$TMP/tools.zip"
  if have sha256sum; then echo "$TOOLS_SHA  $TMP/tools.zip" | sha256sum --check --status || die "Android SDK command-line tools checksum mismatch."
  else echo "$TOOLS_SHA  $TMP/tools.zip" | shasum -a 256 -c -s || die "Android SDK command-line tools checksum mismatch."; fi
  unzip -q "$TMP/tools.zip" -d "$TMP"
  [[ -d "$TMP/cmdline-tools" ]] || die "Android SDK tools archive has an unexpected layout."
  rm -rf "$SDK_ROOT/cmdline-tools/latest"
  mkdir -p "$SDK_ROOT/cmdline-tools/latest"
  cp -R "$TMP/cmdline-tools/." "$SDK_ROOT/cmdline-tools/latest/"
  SDKMANAGER="$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager"
  rm -rf "$TMP"
  trap - EXIT
fi
[[ -x "$SDKMANAGER" ]] || die "Android SDK sdkmanager is missing."
export ANDROID_HOME="$SDK_ROOT" ANDROID_SDK_ROOT="$SDK_ROOT"
export PATH="$SDK_ROOT/platform-tools:$SDK_ROOT/cmdline-tools/latest/bin:$PATH"

info "Accept the Android SDK licence prompts, then install the pinned platform and NDK."
"$SDKMANAGER" --sdk_root="$SDK_ROOT" --licenses
"$SDKMANAGER" --sdk_root="$SDK_ROOT" --install "platform-tools" "platforms;android-36" "build-tools;$BUILD_TOOLS_VERSION" "ndk;$NDK_VERSION"
export ANDROID_NDK_HOME="$SDK_ROOT/ndk/$NDK_VERSION" ANDROID_NDK_ROOT="$SDK_ROOT/ndk/$NDK_VERSION"
[[ -d "$ANDROID_NDK_HOME" ]] || die "Android NDK $NDK_VERSION was not installed."

CACHE_ROOT="${XDG_CACHE_HOME:-$HOME/.cache}/metaclean"
GRADLE_DIR="$CACHE_ROOT/gradle-$GRADLE_VERSION"
GRADLE_BIN="$GRADLE_DIR/gradle-$GRADLE_VERSION/bin/gradle"
if [[ ! -x "$GRADLE_BIN" ]]; then
  info "Downloading pinned Gradle $GRADLE_VERSION."
  mkdir -p "$CACHE_ROOT"
  TMP_ZIP="$CACHE_ROOT/gradle-$GRADLE_VERSION-bin.zip"
  curl --fail --location --retry 3 "https://services.gradle.org/distributions/gradle-$GRADLE_VERSION-bin.zip" -o "$TMP_ZIP"
  curl --fail --location --retry 3 "https://services.gradle.org/distributions/gradle-$GRADLE_VERSION-bin.zip.sha256" -o "$TMP_ZIP.sha256"
  EXPECTED="$(awk '{print $1}' "$TMP_ZIP.sha256")"
  if have sha256sum; then ACTUAL="$(sha256sum "$TMP_ZIP" | awk '{print $1}')"; else ACTUAL="$(shasum -a 256 "$TMP_ZIP" | awk '{print $1}')"; fi
  [[ "$EXPECTED" == "$ACTUAL" ]] || die "Gradle archive checksum verification failed."
  mkdir -p "$GRADLE_DIR"
  unzip -q "$TMP_ZIP" -d "$GRADLE_DIR"
  rm -f "$TMP_ZIP" "$TMP_ZIP.sha256"
fi
[[ -x "$GRADLE_BIN" ]] || die "Gradle $GRADLE_VERSION installation failed."

info "Installing Rust Android targets and cargo-ndk."
rustup toolchain install stable --profile minimal
rustup default stable
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
if ! cargo ndk --help >/dev/null 2>&1; then cargo install cargo-ndk --version "$CARGO_NDK_VERSION" --locked; fi
bash "$ROOT/scripts/fetch-vision-model.sh"

info "Building Rust libraries for arm64-v8a, armeabi-v7a and x86_64."
(
  cd "$RUST_DIR"
  cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -t x86_64 -o "$ANDROID_DIR/app/src/main/jniLibs" build --release --features lan,visual-ai
)
for abi in arm64-v8a armeabi-v7a x86_64; do
  [[ -s "$ANDROID_DIR/app/src/main/jniLibs/$abi/libmetaclean_android.so" ]] || die "Missing native library for $abi."
done
if [[ "$MODE" == "debug" ]]; then
  info "Building a locally signed debug APK."
  "$GRADLE_BIN" --no-daemon -p "$ANDROID_DIR" :app:assembleDebug
  APK="$ANDROID_DIR/app/build/outputs/apk/debug/app-debug.apk"
else
  printf '\nPersonal signing stays on this computer. Never upload your keystore or passwords.\n'
  read -r -p 'Generate a new personal keystore [G] or use an existing one [E]? (G/e): ' KEY_CHOICE
  KEY_CHOICE="${KEY_CHOICE:-G}"
  if [[ "$KEY_CHOICE" =~ ^[Gg]$ ]]; then
    DEFAULT_KEY="$HOME/.local/share/metaclean/keys/metaclean-personal.jks"
    read -r -p "Keystore path [$DEFAULT_KEY]: " KEYSTORE_PATH
    KEYSTORE_PATH="${KEYSTORE_PATH:-$DEFAULT_KEY}"
    mkdir -p "$(dirname "$KEYSTORE_PATH")"
    [[ ! -e "$KEYSTORE_PATH" ]] || die "Keystore exists; choose E to reuse it."
    read -r -p 'Key alias [metaclean-personal]: ' KEY_ALIAS
    KEY_ALIAS="${KEY_ALIAS:-metaclean-personal}"
    info "keytool will ask for and confirm the keystore and key passwords."
    keytool -genkeypair -v -keystore "$KEYSTORE_PATH" -storetype JKS -keyalg RSA -keysize 4096 -validity 10000 -alias "$KEY_ALIAS" -dname "CN=MetaClean Personal Build, O=Local User"
  elif [[ "$KEY_CHOICE" =~ ^[Ee]$ ]]; then
    read -r -p 'Existing keystore path: ' KEYSTORE_PATH
    read -r -p 'Key alias: ' KEY_ALIAS
    [[ -f "$KEYSTORE_PATH" ]] || die "Keystore file not found."
  else die "Choose G or E."; fi
  [[ -f "$KEYSTORE_PATH" ]] || die "Keystore was not created."
  read -r -s -p 'Keystore password (hidden): ' METACLEAN_KEYSTORE_PASSWORD; printf '\n'
  read -r -s -p 'Key password (hidden): ' METACLEAN_KEY_PASSWORD; printf '\n'
  [[ -n "$METACLEAN_KEYSTORE_PASSWORD" && -n "$METACLEAN_KEY_PASSWORD" ]] || die "Passwords cannot be empty."
  export METACLEAN_KEYSTORE_PATH="$(cd "$(dirname "$KEYSTORE_PATH")" && pwd)/$(basename "$KEYSTORE_PATH")"
  export METACLEAN_KEY_ALIAS="$KEY_ALIAS" METACLEAN_KEYSTORE_PASSWORD METACLEAN_KEY_PASSWORD
  info "Building your personal release APK."
  "$GRADLE_BIN" --no-daemon -p "$ANDROID_DIR" :app:assembleRelease
  unset METACLEAN_KEYSTORE_PASSWORD METACLEAN_KEY_PASSWORD
  APK="$ANDROID_DIR/app/build/outputs/apk/release/app-release.apk"
  [[ -s "$APK" ]] || APK="$ANDROID_DIR/app/build/outputs/apk/release/app-release-unsigned.apk"
fi
[[ -s "$APK" ]] || die "Gradle did not create the expected APK: $APK"
APKSIGNER="$SDK_ROOT/build-tools/$BUILD_TOOLS_VERSION/apksigner"
[[ -x "$APKSIGNER" ]] || die "Android apksigner is missing."
"$APKSIGNER" verify --verbose "$APK"
if have sha256sum; then sha256sum "$APK" | tee "$APK.sha256"; else shasum -a 256 "$APK" | tee "$APK.sha256"; fi
info "Build complete. APK: $APK"
if [[ "$MODE" == "personal-release" ]]; then printf 'Keep your private keystore to install updates over this build.\n'; else printf 'A later CI-signed APK may require uninstalling this debug build first.\n'; fi
