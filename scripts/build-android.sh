#!/usr/bin/env bash
# Build MetaClean for Android from source on Linux, macOS, or WSL2.
# Debug builds use Gradle's local debug key. Personal release builds use a
# keystore stored on the builder's own machine; no signing secrets are uploaded.

set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ANDROID_DIR="$ROOT/android"
RUST_DIR="$ROOT/android-rust"
NDK_VERSION="30.0.16248370"
BUILD_TOOLS_VERSION="36.0.0"
GRADLE_VERSION="8.13"
CARGO_NDK_VERSION="4.1.2"

die() { printf 'Error: %s\n' "$*" >&2; exit 1; }
info() { printf '\n[MetaClean] %s\n' "$*"; }

MODE="${1:-}"
case "$MODE" in
  --debug) MODE="debug" ;;
  --personal-release) MODE="personal-release" ;;
  "") 
    printf 'Android build mode:\n'
    printf '  1) Debug APK (recommended; automatically signed with your local Android debug key)\n'
    printf '  2) Personal release APK (uses a local keystore; never uploaded)\n'
    read -r -p 'Choose [1/2, default 1]: ' choice
    case "$choice" in 2) MODE="personal-release" ;; ""|1) MODE="debug" ;; *) die "Choose 1 or 2." ;; esac
    ;;
  *) die "Usage: bash scripts/build-android.sh [--debug|--personal-release]" ;;
esac

command -v rustup >/dev/null 2>&1 || die "Rustup is required. Install Rust from https://rustup.rs and rerun this script."
command -v cargo >/dev/null 2>&1 || die "Cargo is not available in PATH."
command -v java >/dev/null 2>&1 || die "JDK 17 or newer is required."
command -v keytool >/dev/null 2>&1 || die "keytool is missing; install a full JDK (17 or newer)."
command -v curl >/dev/null 2>&1 || die "curl is required to install the pinned Gradle distribution."
command -v unzip >/dev/null 2>&1 || die "unzip is required."

JAVA_VERSION="$(java -version 2>&1 | awk -F '"' '/version/ { split($2, parts, "."); print parts[1]; exit }')"
[[ -n "$JAVA_VERSION" ]] || die "Could not determine the Java version."
(( JAVA_VERSION >= 17 )) || die "JDK 17 or newer is required; found Java $JAVA_VERSION."

# Locate the Android SDK and its command-line package manager.
SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
SDKMANAGER="$(command -v sdkmanager 2>/dev/null || true)"
if [[ -z "$SDK_ROOT" ]]; then
  for candidate in "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
    if [[ -x "$candidate/cmdline-tools/latest/bin/sdkmanager" ]]; then
      SDK_ROOT="$candidate"
      break
    fi
  done
fi
if [[ -z "$SDKMANAGER" && -n "$SDK_ROOT" && -x "$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager" ]]; then
  SDKMANAGER="$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager"
fi
if [[ -z "$SDK_ROOT" || -z "$SDKMANAGER" ]]; then
  printf 'Android SDK command-line tools were not found. Install "Android SDK Command-line Tools (latest)" in Android Studio first.\n'
  read -r -p 'Enter your Android SDK root directory: ' SDK_ROOT
  [[ -n "$SDK_ROOT" ]] || die "Android SDK path is required."
  SDKMANAGER="$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager"
fi
[[ -x "$SDKMANAGER" ]] || die "sdkmanager not found at $SDKMANAGER. Install Android SDK Command-line Tools (latest)."
SDK_ROOT="$(cd "$SDK_ROOT" && pwd)"
export ANDROID_HOME="$SDK_ROOT" ANDROID_SDK_ROOT="$SDK_ROOT"

info "Accepting Android SDK licences and installing the project SDK/NDK components."
"$SDKMANAGER" --sdk_root="$SDK_ROOT" --licenses
"$SDKMANAGER" --sdk_root="$SDK_ROOT" --install \
  "platform-tools" \
  "platforms;android-36" \
  "build-tools;$BUILD_TOOLS_VERSION" \
  "ndk;$NDK_VERSION"

export ANDROID_NDK_HOME="$SDK_ROOT/ndk/$NDK_VERSION"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
[[ -d "$ANDROID_NDK_HOME" ]] || die "Android NDK $NDK_VERSION was not installed."

# Keep the Gradle version consistent with the repository's CI build.
CACHE_ROOT="${XDG_CACHE_HOME:-$HOME/.cache}/metaclean"
GRADLE_DIR="$CACHE_ROOT/gradle-$GRADLE_VERSION"
GRADLE_BIN="$GRADLE_DIR/gradle-$GRADLE_VERSION/bin/gradle"
if [[ ! -x "$GRADLE_BIN" ]]; then
  info "Downloading Gradle $GRADLE_VERSION into $CACHE_ROOT."
  mkdir -p "$CACHE_ROOT"
  TMP_ZIP="$(mktemp "$CACHE_ROOT/gradle.XXXXXX.zip")"
  trap 'rm -f "${TMP_ZIP:-}"' EXIT
  curl --fail --location --retry 3 "https://services.gradle.org/distributions/gradle-$GRADLE_VERSION-bin.zip" -o "$TMP_ZIP"
  unzip -q "$TMP_ZIP" -d "$GRADLE_DIR"
  rm -f "$TMP_ZIP"
  trap - EXIT
fi
[[ -x "$GRADLE_BIN" ]] || die "Gradle installation failed."

info "Installing Rust Android targets and cargo-ndk $CARGO_NDK_VERSION."
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
if ! cargo ndk --help >/dev/null 2>&1; then
  cargo install cargo-ndk --version "$CARGO_NDK_VERSION" --locked
fi

info "Compiling MetaClean's Rust engine for arm64-v8a, armeabi-v7a and x86_64."
(
  cd "$RUST_DIR"
  cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -t x86_64 \
    -o "$ANDROID_DIR/app/src/main/jniLibs" build --release --features lan
)
for abi in arm64-v8a armeabi-v7a x86_64; do
  [[ -s "$ANDROID_DIR/app/src/main/jniLibs/$abi/libmetaclean_android.so" ]] || die "Missing Rust library for $abi."
done

if [[ "$MODE" == "debug" ]]; then
  info "Building a locally signed debug APK. Gradle creates/uses your private debug keystore automatically."
  "$GRADLE_BIN" --no-daemon -p "$ANDROID_DIR" :app:assembleDebug
  APK="$ANDROID_DIR/app/build/outputs/apk/debug/app-debug.apk"
else
  command -v keytool >/dev/null 2>&1 || die "keytool is required for a personal release keystore."
  printf '\nPersonal signing stays on this computer. Do not upload the keystore or passwords to GitHub.\n'
  read -r -p 'Generate a new personal keystore [G] or use an existing one [E]? (G/e): ' KEY_CHOICE
  KEY_CHOICE="${KEY_CHOICE:-G}"
  if [[ "$KEY_CHOICE" =~ ^[Gg]$ ]]; then
    DEFAULT_KEY="$HOME/.local/share/metaclean/keys/metaclean-personal.jks"
    read -r -p "Keystore path [$DEFAULT_KEY]: " KEYSTORE_PATH
    KEYSTORE_PATH="${KEYSTORE_PATH:-$DEFAULT_KEY}"
    mkdir -p "$(dirname "$KEYSTORE_PATH")"
    [[ ! -e "$KEYSTORE_PATH" ]] || die "Keystore already exists; choose E to reuse it or enter another path."
    read -r -p 'Key alias [metaclean-personal]: ' KEY_ALIAS
    KEY_ALIAS="${KEY_ALIAS:-metaclean-personal}"
    info "keytool will now ask you to enter and confirm the keystore password and key password."
    keytool -genkeypair -v -keystore "$KEYSTORE_PATH" -storetype JKS \
      -keyalg RSA -keysize 4096 -validity 10000 -alias "$KEY_ALIAS" \
      -dname "CN=MetaClean Personal Build, O=Local User"
  elif [[ "$KEY_CHOICE" =~ ^[Ee]$ ]]; then
    read -r -p 'Existing keystore path: ' KEYSTORE_PATH
    read -r -p 'Key alias: ' KEY_ALIAS
    [[ -f "$KEYSTORE_PATH" ]] || die "Keystore file not found."
  else
    die "Choose G or E."
  fi

  [[ -f "$KEYSTORE_PATH" ]] || die "Keystore was not created or found."
  read -r -s -p 'Keystore password (hidden): ' METACLEAN_KEYSTORE_PASSWORD; printf '\n'
  read -r -s -p 'Key password (hidden): ' METACLEAN_KEY_PASSWORD; printf '\n'
  [[ -n "$METACLEAN_KEYSTORE_PASSWORD" && -n "$METACLEAN_KEY_PASSWORD" ]] || die "Passwords cannot be empty."
  export METACLEAN_KEYSTORE_PATH="$(cd "$(dirname "$KEYSTORE_PATH")" && pwd)/$(basename "$KEYSTORE_PATH")"
  export METACLEAN_KEY_ALIAS="$KEY_ALIAS"
  export METACLEAN_KEYSTORE_PASSWORD METACLEAN_KEY_PASSWORD

  info "Building a personal release APK signed with your local keystore."
  "$GRADLE_BIN" --no-daemon -p "$ANDROID_DIR" :app:assembleRelease
  unset METACLEAN_KEYSTORE_PASSWORD METACLEAN_KEY_PASSWORD
  APK="$ANDROID_DIR/app/build/outputs/apk/release/app-release.apk"
  [[ -s "$APK" ]] || APK="$ANDROID_DIR/app/build/outputs/apk/release/app-release-unsigned.apk"
fi

[[ -s "$APK" ]] || die "Gradle did not create the expected APK: $APK"
APKSIGNER="$SDK_ROOT/build-tools/$BUILD_TOOLS_VERSION/apksigner"
[[ -x "$APKSIGNER" ]] || die "apksigner not found. Confirm build-tools $BUILD_TOOLS_VERSION is installed."
"$APKSIGNER" verify --verbose "$APK"
if command -v sha256sum >/dev/null 2>&1; then
  sha256sum "$APK" | tee "$APK.sha256"
else
  shasum -a 256 "$APK" | tee "$APK.sha256"
fi

info "Build complete."
printf 'APK: %s\n' "$APK"
printf 'Checksum: %s.sha256\n' "$APK"
if [[ "$MODE" == "debug" ]]; then
  printf 'Signing: local Gradle debug key (automatically generated if needed).\n'
else
  printf 'Signing: your personal keystore at %s\n' "$METACLEAN_KEYSTORE_PATH"
  printf 'Keep that keystore and its passwords safe to install updates over this build.\n'
fi
