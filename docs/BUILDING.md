# Manual source builds

This guide builds MetaClean from the public source tree without relying on the downloadable binaries or GitHub Actions. The native desktop executable is built from `android-rust/`; Android uses the same Rust library plus the Android Gradle wrapper project.

## One-command builds (recommended)

After cloning the repository, run the matching build script from its root. The scripts detect the host, install missing toolchains and native packages, compile the application, verify the output, and create checksums. You do not need to install Rust, JDK, Android Studio, Visual Studio Build Tools, Gradle, NDK or native Linux GUI headers by hand first.

| Target | Run |
|---|---|
| Android APK on Linux / macOS / WSL2 | `bash scripts/build-android.sh` |
| Android APK on Windows | `powershell -ExecutionPolicy Bypass -File .\\scripts\\build-android.ps1` |
| Windows desktop EXE + ZIP | `powershell -ExecutionPolicy Bypass -File .\\scripts\\build-windows.ps1` |
| Linux desktop portable + DEB + RPM | `bash scripts/build-linux.sh` |

What each helper handles:

- **Android on Linux:** installs host development packages and JDK 17 using apt, dnf/yum, pacman, zypper or apk; installs Rustup; downloads and SHA-256 verifies Google's Android command-line tools; installs the pinned Android platform, Build Tools and NDK; downloads and verifies Gradle; installs Rust Android targets and cargo-ndk; builds and verifies the APK.
- **Android on macOS:** checks Apple's Command Line Tools, bootstraps Homebrew if needed, installs JDK 17 and host utilities, then installs the verified Android SDK/NDK and Rust build components.
- **Android on Windows:** installs Temurin JDK 17 and Rustup if absent, downloads and verifies the Android command-line tools and Gradle, then installs the pinned SDK/NDK and Rust components.
- **Windows desktop:** installs Rustup and Visual Studio 2022 Build Tools with the C++ workload and Windows SDK, then builds the native EXE and ZIP bundle.
- **Linux desktop:** installs development libraries and DEB/RPM packaging tools through the detected package manager, installs Rustup, runs formatting/tests, builds the native app and creates portable, DEB and RPM packages with SHA-256 checksums.

The only unavoidable setup confirmations are system-level permission prompts (sudo/doas or Windows UAC), the Android SDK licence agreement, and Apple's one-time Command Line Tools installation dialog on a Mac that does not already have them. These prompts are shown by the relevant operating system or SDK, rather than hidden or silently accepted.

Android signing remains local. The default debug APK uses the machine's local Gradle debug key. The optional personal-release mode prompts privately for a keystore and passwords; credentials are only passed to the local Gradle process. Keep the same personal keystore for future in-place updates.

Build outputs are saved under `android/app/build/outputs/` for Android and `dist/` for native desktop packages.

## 1. Get the source

Install Git, then:

```sh
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean
```

The scripts above install the stable Rust toolchain automatically. The crate declares Rust 1.90 or newer. The remaining sections show the individual lower-level commands for developers who intentionally want to manage toolchain setup themselves.

```sh
rustup toolchain install stable
rustup default stable
rustup component add rustfmt
rustc --version
cargo --version
```

Run the shared Rust formatting and tests before building:

```sh
cd android-rust
cargo fmt --all -- --check
cargo test --features desktop
```

Return to the repository root with `cd ..` before running the platform commands below.

## 2. Android APK (Linux, Windows, macOS or WSL2)

### Prerequisites

- JDK 17 or newer (the full JDK, including `keytool`).
- Android Studio with **Android SDK Command-line Tools (latest)** installed.
- Rustup/Cargo and Git.
- `curl` and `unzip` on Linux/macOS/WSL2, or the Windows PowerShell equivalents.
- Android SDK platform 36, Build Tools 36.0.0 and NDK 30.0.16248370. The commands below install these pinned components.

Set `ANDROID_HOME` and `ANDROID_SDK_ROOT` to your Android SDK directory. On Linux, a common path is `$HOME/Android/Sdk`; on Windows it is usually `$env:LOCALAPPDATA\Android\Sdk`.

### Recommended interactive build

The repository includes an automated local builder that installs the pinned SDK/NDK packages, Rust Android targets, cargo-ndk and Gradle 8.13, then builds and verifies the APK.

Linux, macOS or WSL2:

```sh
bash scripts/build-android.sh
```

Windows PowerShell:

```powershell
.\scripts\build-android.ps1
```

Choose **Debug APK** for a local test build. Gradle signs it with the local debug key. Choose **Personal release APK** to generate or reuse your own keystore; the script asks for the path, alias and passwords locally, with hidden password input. Do not send keystores or passwords to anyone. Keep a personal keystore safe if you expect to install later personal-release updates over the existing app.

### Manual Android build commands

Open a terminal at the repository root. First install the SDK components (accept the licences when prompted):

```sh
sdkmanager --install "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;30.0.16248370"
```

Set the SDK/NDK paths and compile the Rust libraries for all three ABIs:

```sh
# Replace this path with your actual Android SDK directory.
export ANDROID_HOME="$HOME/Android/Sdk"
export ANDROID_SDK_ROOT="$ANDROID_HOME"
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/30.0.16248370"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"

rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked

cd android-rust
cargo ndk --platform 26 \
  -t arm64-v8a -t armeabi-v7a -t x86_64 \
  -o ../android/app/src/main/jniLibs \
  build --release --features lan
cd ..
```

Use Gradle 8.13 with JDK 17 or newer. When Gradle 8.13 is installed and available in `PATH`, build the debug APK:

```sh
gradle --no-daemon -p android :app:assembleDebug
```

The result is `android/app/build/outputs/apk/debug/app-debug.apk`. Gradle signs the debug APK using the local debug keystore.

For a personal release APK, create or select a keystore that you control, set the four environment variables below in the same terminal session, then run the release task. Example key generation (choose a strong password and store the keystore securely):

```sh
mkdir -p "$HOME/.local/share/metaclean/keys"
keytool -genkeypair -v \
  -keystore "$HOME/.local/share/metaclean/keys/metaclean-personal.jks" \
  -storetype JKS -keyalg RSA -keysize 4096 -validity 10000 \
  -alias metaclean-personal

export METACLEAN_KEYSTORE_PATH="$HOME/.local/share/metaclean/keys/metaclean-personal.jks"
export METACLEAN_KEY_ALIAS="metaclean-personal"
read -r -s -p "Keystore password: " METACLEAN_KEYSTORE_PASSWORD; echo
read -r -s -p "Key password: " METACLEAN_KEY_PASSWORD; echo
export METACLEAN_KEYSTORE_PASSWORD METACLEAN_KEY_PASSWORD

gradle --no-daemon -p android :app:assembleRelease

unset METACLEAN_KEYSTORE_PASSWORD METACLEAN_KEY_PASSWORD
```

The signed personal APK is `android/app/build/outputs/apk/release/app-release.apk`. Verify it with `$ANDROID_HOME/build-tools/36.0.0/apksigner verify --verbose <apk-path>` and create a checksum with `sha256sum <apk-path> > <apk-path>.sha256`. Do not publish unsigned APKs or expose your private keystore.

**Important reinstall note:** the public CI APK is signed with a temporary build key, so a later CI build may not update over the previous one. Uninstall the prior CI APK before installing the next one; Android removes the app's local data during uninstall. A personal release keystore provides a stable signing identity across your own builds.

## 3. Windows desktop (x86-64)

### Automatic dependency setup

The recommended builder installs Rustup and Visual Studio 2022 Build Tools with the C++ workload and Windows SDK when they are missing. Windows will show a UAC elevation prompt for machine-level compiler installation. You do not need to open Developer PowerShell yourself.

Run from a normal PowerShell at the repository root:

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
rustup default stable-x86_64-pc-windows-msvc
rustup target add x86_64-pc-windows-msvc

cd android-rust
cargo fmt --all -- --check
cargo test --features desktop
cargo build --release --features desktop --bin metaclean
cd ..
```

The native executable is `android-rust\target\release\metaclean.exe`.

### Create a Windows ZIP installer manually

From the repository root in PowerShell:

```powershell
$ErrorActionPreference = "Stop"
$bundle = "dist/MetaClean-windows-x86_64"
New-Item -ItemType Directory -Force -Path $bundle | Out-Null
Copy-Item "android-rust/target/release/metaclean.exe" "$bundle/MetaClean.exe"
Copy-Item "packaging/INSTALL-WINDOWS.md" $bundle
Copy-Item "packaging/install-windows.ps1" $bundle
Copy-Item "packaging/uninstall-windows.ps1" $bundle
Copy-Item "LICENSE" $bundle
Copy-Item "NOTICE" $bundle

Copy-Item "$bundle/MetaClean.exe" "MetaClean-windows-x86_64.exe"
(Get-FileHash "MetaClean-windows-x86_64.exe" -Algorithm SHA256).Hash.ToLower() + "  MetaClean-windows-x86_64.exe" |
  Set-Content -Encoding ascii "MetaClean-windows-x86_64.exe.sha256"

Compress-Archive -Path "$bundle/*" -DestinationPath "MetaClean-windows-x86_64.zip" -Force
(Get-FileHash "MetaClean-windows-x86_64.zip" -Algorithm SHA256).Hash.ToLower() + "  MetaClean-windows-x86_64.zip" |
  Set-Content -Encoding ascii "MetaClean-windows-x86_64.zip.sha256"
```

Run `install-windows.ps1` from the extracted ZIP for a per-user installation. It creates a Start Menu shortcut and installs to `%LOCALAPPDATA%\Programs\MetaClean`; administrator rights are not required. The standalone EXE can also be run directly.

## 4. Linux desktop (x86-64 or ARM64)

### Automatic dependency setup

The recommended builder detects apt, dnf/yum, pacman, zypper or apk and installs the native GUI headers, compiler, Rust prerequisites and DEB/RPM packagers for you. It uses sudo or doas when required. You do not need to copy package names from the list below.

```sh
sudo apt-get update
sudo apt-get install --no-install-recommends -y \
  build-essential pkg-config cmake \
  libfontconfig1-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev \
  libxcb-randr0-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxcursor-dev libxi-dev libxrandr-dev libxext-dev libxfixes-dev \
  libxinerama-dev libxrender-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev
```

Fedora/RHEL users need the corresponding GCC, pkg-config, Fontconfig, X11/XCB, XKB and Wayland development packages.

### Manual Linux compile commands

Use these only when you are deliberately managing dependencies yourself. For automatic setup use `bash scripts/build-linux.sh`.

```sh
rustup toolchain install stable
rustup default stable
cd android-rust
cargo fmt --all -- --check
cargo test --features desktop
cargo build --release --features desktop --bin metaclean
cd ..
```

The executable is `android-rust/target/release/metaclean`. It requires a graphical X11 or Wayland desktop and compatible system runtime libraries; it is not a static musl binary.

### Cross-build Linux ARM64

For an ARM64 build, use a native AArch64 Linux machine/runner or configure a complete AArch64 GNU cross-compilation toolchain and the corresponding Slint GUI dependencies. The release workflow uses a native ARM64 Linux runner. On an ARM64 host, the same commands above build the `aarch64` executable.

### Create a portable Linux archive

On the matching architecture host, from the repository root:

```sh
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64) PACKAGE_ARCH="x86_64" ;;
  aarch64|arm64) PACKAGE_ARCH="aarch64" ;;
  *) echo "Unsupported architecture: $ARCH"; exit 1 ;;
esac

BIN="android-rust/target/release/metaclean"
NAME="MetaClean-linux-$PACKAGE_ARCH"
mkdir -p "dist/$NAME/packaging"
install -m 755 "$BIN" "dist/$NAME/metaclean"
cp packaging/INSTALL-LINUX.md packaging/install-linux.sh packaging/uninstall-linux.sh "dist/$NAME/"
cp packaging/metaclean.desktop packaging/metaclean.svg "dist/$NAME/packaging/"
cp LICENSE NOTICE "dist/$NAME/"
tar -C dist -cJf "$NAME.tar.xz" "$NAME"
sha256sum "$NAME.tar.xz" > "$NAME.tar.xz.sha256"
```

The archive can be installed for the current user by extracting it and running `sh install-linux.sh`. The official release workflow additionally assembles and verifies DEB and RPM packages for both supported architectures. Verify every downloaded package against its accompanying SHA-256 file before installing it.

## 5. Build targets and support boundaries

- Android: arm64-v8a, armeabi-v7a and x86_64 APK libraries; the APK itself installs on compatible Android devices.
- Windows desktop: x86-64 MSVC.
- Linux desktop: x86-64 and ARM64 GNU/Linux.
- macOS is supported as a host for running the Android build script; a native macOS desktop application package is not currently configured.

The prebuilt release packages are convenience builds. Anyone can compile the source using the commands above. Keep the compiler toolchain, Android SDK/NDK and signing configuration consistent when reproducing release builds.
