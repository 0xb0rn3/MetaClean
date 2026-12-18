# MetaClean

**Local-first media metadata inspection, identity controls and verified cleaning.**

MetaClean uses a shared Rust codebase with a common Slint interface and platform adapters. Public prebuilt desktop packages are Linux-only. Android users build the APK locally from source with the included interactive build scripts; Android signing keys and APKs are never collected or published. The older Python/Go browser server remains available for the Termux workflow while its features are migrated.

## Native editions

| Edition | Package | Interface and processing |
|---|---|---|
| **Android** | Native APK build verified; signed release pending | Slint UI, Android MediaStore bridge and shared Rust metadata engine |
| **Linux x86-64** | `.tar.xz` portable archive, `.deb` and `.rpm` packages | Native Rust desktop app, local file index, parallel duplicate scan and private LAN host |
| **Linux ARM64** | `.tar.xz` portable archive, `.deb` and `.rpm` packages | Same application and shared Rust engine, compiled for AArch64 |
| **Windows x86-64** | `.zip` containing `MetaClean.exe` | Native Rust desktop app with a per-user PowerShell installer |

The Android app and Linux desktop app share the Rust metadata parsers, container writers, SHA-256 hashing, duplicate grouping, identity-profile model and Slint UI source. Platform adapters handle Android's permission-scoped MediaStore access or ordinary desktop folders. The UI is not a WebView and the desktop app does not bundle Flask, Python or Go. Windows desktop builds remain CI checks and are not distributed.

**Current preview release:** [MetaClean v0.1.0-preview.1](https://github.com/0xb0rn3/MetaClean/releases/tag/v0.1.0-preview.1) (pre-release).

Published desktop packages:
- [Linux x86-64 archive](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.0-preview.1/MetaClean-linux-x86_64.tar.xz) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.0-preview.1/MetaClean-linux-x86_64.tar.xz.sha256)
- [Linux ARM64 archive](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.0-preview.1/MetaClean-linux-aarch64.tar.xz) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.0-preview.1/MetaClean-linux-aarch64.tar.xz.sha256)
- [Windows x86-64 ZIP containing MetaClean.exe](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.0-preview.1/MetaClean-windows-x86_64.zip) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.0-preview.1/MetaClean-windows-x86_64.zip.sha256)

**Next native preview packaging:** the build workflow now produces .deb and .rpm packages for Linux x86-64 and ARM64 alongside portable archives. These new installer formats will be added to release downloads after the package matrix passes CI; they are not attached to preview.1.

**Android:** public releases do not contain APKs. Android users compile from source with `scripts/build-android.sh` (Linux, macOS or WSL2) or `scripts/build-android.ps1` (Windows). The scripts build the shared Rust libraries, prepare the Android SDK/NDK components, assemble an APK and verify its signature. A debug build uses the locally managed Gradle debug key automatically; an optional personal release build prompts for a local keystore and passwords. No GitHub signing secrets are needed, and no APK or signing credentials are uploaded. Keep the same local keystore to install future personal-release updates over an existing install.

These are preview binaries, not a claim of universal Linux distro compatibility. GNU/Linux packages target mainstream glibc distributions and require compatible X11 or Wayland runtime libraries. Do not treat temporary Actions artifacts or source archives as installable releases.

## Native desktop app

The desktop edition is built from `android-rust/` using the `desktop` Cargo feature. It indexes a folder locally, inspects supported images and videos, hashes files in parallel, groups exact duplicates, creates verified cleaned copies, and can replace an original only after confirmation and a recovery backup.

### Linux

Extract the architecture-matching `.tar.xz` archive. In the extracted folder run:

```sh
sh install-linux.sh
```

The per-user installer places the executable in `~/.local/bin`, installs a desktop launcher and icon, and does not require administrator access. Use `sh uninstall-linux.sh` to remove the application files without touching media or profiles.

The GUI requires an X11 or Wayland desktop session and the corresponding runtime libraries, including XKB common. The GNU/Linux packages target mainstream glibc distributions; they are not static musl binaries and very old distributions may not provide the required system libraries.

### Windows 10/11

Extract `MetaClean-windows-x86_64.zip`. In PowerShell, run:

```powershell
powershell -ExecutionPolicy Bypass -File .\install-windows.ps1
```

This installs the executable under the current user's `%LOCALAPPDATA%\Programs\MetaClean` folder and creates a Start Menu shortcut. Administrator rights are not required. You can also launch `MetaClean.exe` directly from the extracted folder. Run `uninstall-windows.ps1` to remove the app and shortcut.

## Metadata identity and privacy profiles

The native identity editor lets users choose how each supported identity field is handled:

- **Preserve** a value that the parser can read from the source.
- **Remove** it from the export.
- **Replace** it with a value the user enters.
- **Pseudonymize** it with a stable, per-installation salt and per-file hash.

Profiles cover camera make/model, software, creator/author, copyright, description, capture time, owner name, camera body serial, lens make/model/serial and image-unique ID. Every field has its own Preserve, Remove, Replace or Pseudonymize policy. Built-in options include remove identity, generic camera and pseudonymous camera profiles. Custom profiles can be saved locally and reused.

Custom Make/Model values are ordinary user-supplied file metadata, not cryptographic proof of a genuine capture device. MetaClean labels their source in the profile workflow; they do not validate the camera that actually took the image. Choose only the fields you want to change—the source file is not modified when creating a copy.

Custom identity writing currently targets JPEG, PNG and WebP still images. MP4/MOV metadata editing and HEIF/HEIC/AVIF writing remain restricted until their container writers have separate structural test coverage.

## Platform-aware social metadata inspection

The shared Rust inspector recognizes embedded app metadata signatures for Facebook/Meta (including FBMD), Instagram, WhatsApp, TikTok, X/Twitter, Threads, Snapchat, Telegram, Signal, Reddit, Pinterest, LinkedIn, YouTube, Discord, Twitch, Bluesky and Mastodon. It checks known Android app package identifiers wherever they occur in parsed metadata payloads, and checks recognizable app names only in identity fields such as Software, CreatorTool, Encoder and Application. A normal caption or comment that merely mentions a platform is not classified as an app signature.

The inspection report labels these separately as **Social platform metadata** and names each marker found. This is evidence of an app-related value embedded in the inspected file, not proof that the service uploaded the file, identifies its author, or has a server-side record.

For supported metadata containers, the normal cleaner removes the metadata blocks that can contain these fields:
- **JPEG:** EXIF/XMP, Photoshop/IPTC APP13 and JPEG comments.
- **PNG:** text, compressed text, international text, EXIF and time chunks.
- **WebP:** EXIF, XMP and IPTC chunks.
- **Supported MP4/MOV:** QuickTime user metadata and recognized item-list metadata.

**HEIF/HEIC/AVIF are inspect-only in this build.** Audio, office documents, unknown containers and unparsed/private metadata blocks are not covered by the native Android cleaner. The report and verification are limited to structures the current parser understands; an absent marker is not proof that no other metadata exists.

This feature is a metadata privacy tool, not a way to defeat content recognition. It does not alter image pixels, fingerprints, visual similarity, watermarks, moderation signals, account associations, upload history, cloud copies or server-side records. Social platforms may add their own metadata or retain information independently after upload.

## Processing model and current limits

- **Indexing:** traverses the selected folder without following symbolic links. Unsupported file types are not passed to the cleaner.
- **Exact duplicates:** SHA-256 is streamed in bounded buffers and parallelized across available CPU threads. A hash match and size match are used; filenames are not proof.
- **Cleaning:** supported containers are staged, re-opened and inspected before a separate copy is published. Replace mode rechecks the source and retains a `.metaclean.bak` recovery file before replacement.
- **LAN transfer:** optional and off by default. Starting the host binds a private-network listener on an ephemeral port and generates a temporary bearer link. Uploads are size-limited, same-origin checked, processed by the Rust container engine and returned as a ZIP. Stop the host to revoke the link.
- **Profiles:** reusable identity profiles and a local pseudonymization salt stay in the user's application configuration folder. Each field can independently be preserved, removed, replaced or pseudonymized. Custom fields currently include Make, Model, Software, Artist/Creator, Copyright, Description, capture time, owner name, camera body serial, lens make/model/serial and image-unique ID.

Hashing is streamed and can process large libraries without loading every file into memory. Supported MP4/MOV metadata rewrites now walk the ISO BMFF box tree and copy media payloads in fixed 64 KiB chunks; these video rewrites are not constrained by the staged-buffer ceiling. JPEG, PNG, WebP and custom still-image identity rewrites still use bounded staged buffers with a default 512 MiB per-file limit, configurable up to 2 GiB with `METACLEAN_MAX_REWRITE_BYTES`. Unknown video brands and unsupported containers remain inspection-only.

The desktop LAN host currently accepts up to 25 JPEG, PNG, WebP, MP4 or MOV files per batch, with a 1 GiB aggregate upload limit. Per-file rewrite limits still apply.

## Android app

The Android app uses the same shared Rust engine and Slint source but a platform-specific MediaStore bridge. Android controls which photos and videos are available to the app; selected/partial media access is respected. The APK does not require Termux, Python, Go, Flask or a browser server. **Android APKs are not distributed publicly; build your own copy from the source repository.**

### Automated local build

Install Git, Rustup/Cargo, JDK 17 or newer, and Android Studio's **Android SDK Command-line Tools (latest)**. The build helper installs the pinned Android platform/build-tools/NDK components, Rust Android targets, `cargo-ndk`, and Gradle 8.13. It compiles the native Rust libraries for arm64-v8a, armeabi-v7a and x86_64, builds the APK, verifies the package signature and writes a SHA-256 checksum.

On Linux, macOS or WSL2:

```sh
bash scripts/build-android.sh
```

On Windows PowerShell:

```powershell
.\scripts\build-android.ps1
```

The script offers two modes. **Debug APK** is the default and uses Gradle's local debug keystore automatically; it does not ask for signing credentials. **Personal release APK** can generate a new keystore on the local computer or use an existing one. For this mode, the script asks for the keystore path, alias and passwords; password input is hidden and passed to Gradle only through the local process environment. Nothing is sent to GitHub or MetaClean.

The debug APK is written to `android/app/build/outputs/apk/debug/app-debug.apk`. A personal release APK is written to `android/app/build/outputs/apk/release/app-release.apk`. Do not delete or lose a personal release keystore if you want to install later updates over the same app; Android will reject an update signed with a different key. A debug build's key is managed locally by Gradle. Uninstalling the old app allows a clean install with a different signing key but may remove app-local data.

## Legacy local-server edition (Termux)

The existing Flask/Go server is retained for current Termux users while features are migrated to the shared Rust core. It is not the native Windows/Linux desktop application and does not share the desktop executable's runtime.

### Install on Termux

Run inside Termux:

```bash
pkg update -y
pkg install git -y
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean/metaclean
bash setup.sh
```

Grant shared-storage access when Android prompts you. The installer provisions Python, Go, ExifTool, FFmpeg/ffprobe, qpdf and the required Termux packages. Start the local dashboard with:

```bash
metaclean
```

Open [http://127.0.0.1:5000](http://127.0.0.1:5000).

Useful service commands:

```bash
metaclean          # start local service
metaclean open     # start and open dashboard
metaclean status   # show service status
metaclean stop     # stop service
metaclean restart  # restart service
metaclean logs     # follow service log
metaclean-update   # update legacy server edition
```

The server's Go scanner remains internal to that older edition until exact and perceptual duplicate analysis is fully migrated to Rust.

## Privacy and safety

The normal desktop index and processing are local. LAN hosting is explicitly user-started and off by default; it is intended only for trusted private networks. Do not port-forward it or expose it through a public reverse proxy. The remote device's original files are not changed.

A successful verification scan only confirms the fields that the selected container parser can inspect. Metadata removal is format-specific and is not secure erasure; it cannot remove information from external backups, cloud copies, caches or previously shared files. Keep independent backups of important media.

## Project layout

- `android-rust/` — shared Rust library, desktop binary, Slint UI, container parsers, identity profiles and LAN host.
- `android/` — Android packaging, manifest and native activity wrapper.
- `metaclean/` — legacy Termux browser server and Go duplicate scanner.
- `packaging/` — Linux and Windows per-user installation files.
- `site/` — public project and download pages.
- `.github/workflows/` — Android, desktop and release validation/build workflows.

## License and attribution

MetaClean is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution to the original project author, **@0xb0rn3**. Modified files must be marked as changed, and forks must not imply endorsement by the original author.
