# Build MetaClean from source

MetaClean's platform build scripts are self-bootstrapping. They detect the host OS, install the required compiler toolchains and native dependencies, build the application, verify the outputs and generate SHA-256 checksums. A user does not need to manually install Rust, JDK, Android SDK/NDK, Gradle, Visual Studio Build Tools or Linux GUI development packages.

## 1. Get the source

Git is the only prerequisite for cloning:

```sh
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean
```

After that, use the script for the target you want:

| Target | Command |
|---|---|
| Android APK on Linux, macOS or WSL2 | `bash scripts/build-android.sh` |
| Android APK on Windows | `powershell -ExecutionPolicy Bypass -File .\\scripts\\build-android.ps1` |
| Windows desktop EXE and ZIP | `powershell -ExecutionPolicy Bypass -File .\\scripts\\build-windows.ps1` |
| Linux desktop portable, DEB and RPM | `bash scripts/build-linux.sh` |

## 2. Android APK

### Linux, macOS or WSL2

```sh
bash scripts/build-android.sh
```

The builder handles:

- Linux host dependencies through apt, dnf/yum, pacman, zypper or apk, including JDK 17 and native development headers.
- Rustup and the stable Rust toolchain.
- Google's Android SDK command-line tools. The downloaded archive is checked against Google's published SHA-256 value before installation.
- Android platform 36, Build Tools 36.0.0 and NDK 30.0.16248370.
- Gradle 8.13, verified against its published SHA-256 sidecar.
- Android Rust targets and cargo-ndk 4.1.2.
- Rust native libraries for arm64-v8a, armeabi-v7a and x86_64.
- APK signature verification and a SHA-256 checksum.

On macOS, the script bootstraps Homebrew if needed and installs JDK 17. Apple's Command Line Tools are required for the host compiler. When they are absent, macOS presents its own one-time installation dialog; complete it and rerun the same command.

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File .\\scripts\\build-android.ps1
```

The PowerShell script installs Temurin JDK 17 and Rustup when missing, downloads and verifies Google's Android SDK command-line tools, downloads and verifies Gradle, installs the pinned Android platform/Build Tools/NDK and cargo-ndk, compiles the same three ABIs, assembles the APK, verifies it and writes a checksum.

### APK signing modes

Both scripts offer two modes:

- **Debug APK:** recommended for local testing. Gradle uses the debug key stored on that computer.
- **Personal release APK:** creates a new local keystore or reuses one you select. The script requests the alias and passwords locally; password input is hidden. The credentials are only passed to the local Gradle process.

Keep a personal keystore and its passwords safe if you want to install future personal-release builds over the existing app. Never upload your keystore or passwords.

The debug APK is written to `android/app/build/outputs/apk/debug/app-debug.apk`. A personal release APK is written to `android/app/build/outputs/apk/release/app-release.apk`. Each computer has its own debug key. The public CI APK also uses temporary CI signing, so a subsequent CI build may require uninstalling the previous CI APK first. Uninstalling removes the app's local data.

### Android permissions and confirmations

The build may request permission to install system packages (sudo/doas on Linux, Windows UAC for machine-level JDK installation). `sdkmanager --licenses` displays Android SDK licence agreements for you to accept. These approvals are intentionally visible; the scripts do not silently accept legal terms or elevate themselves without confirmation.

## 3. Windows desktop (x86-64)

On 64-bit Windows 10/11, run this in PowerShell from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File .\\scripts\\build-windows.ps1
```

The script installs Rustup and Visual Studio 2022 Build Tools with the C++ workload and Windows SDK if they are not already present. Windows displays a UAC approval prompt for the machine-level compiler installation. It then runs Rust formatting checks and tests, builds the native Rust/Slint application, packages the EXE and ZIP installer bundle, and creates SHA-256 checksums.

Outputs:

- `dist/MetaClean-windows-x86_64.exe`
- `dist/MetaClean-windows-x86_64.exe.sha256`
- `dist/MetaClean-windows-x86_64.zip`
- `dist/MetaClean-windows-x86_64.zip.sha256`

The ZIP includes `MetaClean.exe`, installation/uninstallation PowerShell scripts, `INSTALL-WINDOWS.md`, the project license and notice. The included installer installs for the current user without administrator rights.

## 4. Linux desktop (x86-64 or ARM64)

Build on the machine's native CPU architecture:

```sh
bash scripts/build-linux.sh
```

The script detects the available package manager (apt, dnf/yum, pacman, zypper or apk), installs the Rust compiler prerequisites, Fontconfig/X11/XCB/XKB/Wayland development headers and the DEB/RPM packaging tools. It installs Rustup if missing, runs formatting checks and Rust tests, compiles the native app and creates three packages.

On systems with sudo/doas, the script uses it to install dependencies. If neither privilege helper exists, run the script as root. No dependency package names need to be looked up manually.

Outputs are written to `dist/`:

- `MetaClean-linux-x86_64.tar.xz`, `.deb` and `.rpm` on x86-64.
- `MetaClean-linux-aarch64.tar.xz`, `.deb` and `.rpm` on ARM64.
- A `.sha256` file alongside each package.

The portable archive contains the executable, per-user installer/uninstaller, desktop launcher and icon. The DEB and RPM packages install the native executable and desktop integration files. These packages target mainstream glibc desktop distributions and require compatible X11 or Wayland runtime libraries; they are not static musl binaries.


## Video frame review runtime

The native Activity screen can sample five frames (10%, 30%, 50%, 70%, 90%) from each video and compare dHash/pHash evidence. This is a separate, read-only review path; exact SHA-256 duplicates remain the only candidates eligible for system Trash.

- **Android:** uses `MediaMetadataRetriever` against the existing MediaStore content URI. No extra decoder package is required, and the source video is not copied. Decoding is limited to codecs supported by the Android device.
- **Windows/Linux desktop:** requires `ffmpeg` and `ffprobe` on `PATH`. Override executable paths with `METACLEAN_FFMPEG` and `METACLEAN_FFPROBE`. The decoder uses one local FFmpeg pass to produce five small grayscale frames.
- The review scans up to 1,000 videos per run. Unsupported, damaged or permission-denied inputs are skipped and counted. No video, frame, hash or embedding is uploaded.

The Linux DEB/RPM packages declare FFmpeg as a runtime dependency. Portable Linux archives and the Windows EXE/ZIP require a local FFmpeg installation.

## 5. Manual compiler commands (advanced)

The platform scripts above are the recommended route. Use this section only when you deliberately want to manage the dependencies yourself.

The Rust crate declares Rust 1.90 or newer. On any platform with Rust installed:

```sh
rustup toolchain install stable
rustup default stable
rustup component add rustfmt
cd android-rust
cargo fmt --all -- --check
cargo test --features desktop
cd ..
```

### Android manual compile

This advanced path assumes you already installed JDK 17+, Android SDK command-line tools, platform 36, Build Tools 36.0.0, NDK 30.0.16248370, Gradle 8.13 and cargo-ndk 4.1.2:

```sh
export ANDROID_HOME="$HOME/Android/Sdk"
export ANDROID_SDK_ROOT="$ANDROID_HOME"
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/30.0.16248370"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"

rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
cd android-rust
cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -t x86_64 -o ../android/app/src/main/jniLibs build --release --features lan
cd ..
gradle --no-daemon -p android :app:assembleDebug
```

Output: `android/app/build/outputs/apk/debug/app-debug.apk`.

### Windows manual compile

This path assumes the MSVC C++ toolchain and Windows SDK are already installed and available in a Developer PowerShell:

```powershell
rustup target add x86_64-pc-windows-msvc
cd android-rust
cargo build --release --features desktop --bin metaclean
```

Output: `android-rust\\target\\release\\metaclean.exe`.

### Linux manual compile

This path assumes the native GUI development headers and Rust toolchain are already installed:

```sh
cd android-rust
cargo build --release --features desktop --bin metaclean
```

Output: `android-rust/target/release/metaclean`.

## 6. Build targets and support boundaries

- Android: arm64-v8a, armeabi-v7a and x86_64 native libraries inside the APK.
- Windows desktop: x86-64 MSVC.
- Linux desktop: x86-64 and ARM64 GNU/Linux.
- macOS: supported as a host for the Android build script; a native macOS desktop application package is not configured yet.

All outputs are local to the build computer until the user chooses to distribute them. Signing secrets and personal keystores are never uploaded by these scripts.
