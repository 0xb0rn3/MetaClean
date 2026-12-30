# MetaClean

**Local-first media metadata inspection, identity controls and verified cleaning.**

MetaClean uses a shared Rust codebase with a common Slint interface and platform adapters. Self-bootstrapping build scripts install the dependencies needed to compile Android, Windows and Linux editions; users do not need to manually assemble the compiler or SDK toolchains. Android signing keys remain local to the builder. The older Python/Go browser server remains available for the Termux workflow while its features are migrated.

## Native editions

To build from source, run the self-bootstrapping script for your platform. The scripts automatically install the required system packages, compiler toolchains and SDKs, then build and verify the binaries. See [Build from source](docs/BUILDING.md) for the complete guide.

| Edition | Public download | Interface and processing |
|---|---|---|
| **Android** | Universal debug-signed APK for arm64-v8a, armeabi-v7a and x86_64 | Slint UI, Android MediaStore bridge and shared Rust metadata engine |
| **Windows x86-64** | Standalone `.exe` and ZIP installer bundle | Native Rust desktop app, local file index, duplicate scan and private LAN host |
| **Linux x86-64** | Portable `.tar.xz`, Debian `.deb` and RPM `.rpm` | Native Rust desktop app, local file index, duplicate scan and private LAN host |
| **Linux ARM64** | Portable `.tar.xz`, Debian `.deb` and RPM `.rpm` | Same application and shared Rust engine, compiled for AArch64 |

The Android app and desktop apps share the Rust metadata parsers, container writers, SHA-256 hashing, duplicate grouping, identity-profile model and Slint UI source. Platform adapters handle Android's permission-scoped MediaStore access or ordinary desktop folders. The UI is not a WebView and the desktop app does not bundle Flask, Python or Go.

**Minimum Android performance baseline:** MediaTek Helio G99 / Galaxy A16 4G class, CPU-only. The model runs in Rust and does not require an NPU or GPU. The measurable targets and physical-device release gate are documented in [Performance baseline](docs/PERFORMANCE_BASELINE.md).

**Current downloadable release:** [MetaClean v0.1.1-preview.7](https://github.com/0xb0rn3/MetaClean/releases/tag/v0.1.1-preview.7), published on 29 December 2026. Its tagged Rust tests, Android source verification, Windows/Linux builds, release publishing and SHA-256 asset publication completed successfully. The [MetaClean download page](https://metaclean.oxborn3.com/download.html) points to this release.

Published binaries and SHA-256 files (all 18 release assets):
- **Android:** [Universal debug-signed APK](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-android-universal-debug.apk) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-android-universal-debug.apk.sha256)
- **Windows x86-64:** [Standalone EXE](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-windows-x86_64.exe) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-windows-x86_64.exe.sha256) · [ZIP installer bundle](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-windows-x86_64.zip) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-windows-x86_64.zip.sha256)
- **Linux x86-64:** [Portable archive](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-x86_64.tar.xz) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-x86_64.tar.xz.sha256) · [Debian package](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-x86_64.deb) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-x86_64.deb.sha256) · [RPM package](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-x86_64.rpm) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-x86_64.rpm.sha256)
- **Linux ARM64:** [Portable archive](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-aarch64.tar.xz) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-aarch64.tar.xz.sha256) · [Debian package](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-aarch64.deb) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-aarch64.deb.sha256) · [RPM package](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-aarch64.rpm) · [SHA-256](https://github.com/0xb0rn3/MetaClean/releases/download/v0.1.1-preview.7/MetaClean-linux-aarch64.rpm.sha256)

Every downloadable APK, executable and package has a SHA-256 checksum. Android's published APK is signed with a temporary CI debug key, not a personal release key. A new CI build has a different signing identity: uninstall the previous CI APK before installing the next one. Android uninstalling removes MetaClean's app-local data, so export anything you need first. The Android scripts automatically install JDK, Rust, SDK Command-line Tools, pinned SDK/NDK packages, Gradle and cargo-ndk. A personal-release build can use a stable user-owned signing key.

These are preview binaries, not a claim of universal Linux distro compatibility. GNU/Linux packages target mainstream glibc distributions and require compatible X11 or Wayland runtime libraries. Windows packages target Windows x86-64.

## Visual duplicate detection

MetaClean uses three complementary signals when you choose **Review visually similar photos**:

- **Exact copies:** matching size and SHA-256. These alone qualify for Select all, automatic KEEP selection and bulk system Trash.
- **Same picture, changed file:** dHash and pHash compare visual fingerprints to find many resized, recompressed and lightly adjusted copies.
- **AI visual similarity:** a MobileNetV3-Small ONNX model creates a 1,024-value feature vector for each image. The Rust inference engine runs locally on Android, Windows and Linux.

The AI model is fetched at build time from a pinned upstream revision, SHA-256 verified, and embedded in the native application. Once MetaClean is installed, visual AI scans work offline. No photo, fingerprint or embedding is sent to a model API or cloud service. The 3.06 MB model is licensed Apache-2.0; its pinned source, checksum and licence are recorded in [NOTICE](NOTICE) and [model details](android-rust/models/README.md).

Visual matches are review-only. Similar scenes, burst shots, different angles, crops and unrelated photos can look alike, so MetaClean never sends visual candidates to Trash automatically. Exact-copy cleanup remains a separate SHA-256 workflow. The visual decoder currently covers BMP, GIF (first frame), JPEG, PNG, TIFF and WebP; HEIC/HEIF, AVIF and RAW require additional decoder support and are skipped by this scan. Each scan is currently capped at 5,000 images.


## Similar-video review

The Activity screen includes a separate **Review similar videos** action. It refreshes the accessible video gallery, decodes five frames at 10%, 30%, 50%, 70% and 90% of each video's duration, and compares normalized grayscale dHash/pHash fingerprints. Runs are capped at 1,000 videos to bound decoder work and device heat; unsupported or unreadable items are reported as skipped.

- **Android:** frames are decoded directly from read-only MediaStore content URIs with Android's `MediaMetadataRetriever`. No video copies are written.
- **Windows/Linux:** the native app invokes a local FFmpeg + FFprobe installation. Put both executables on `PATH`, or set `METACLEAN_FFMPEG` and `METACLEAN_FFPROBE` to their paths. FFmpeg performs one local decode pass and emits five 32×32 grayscale samples.
- **Privacy and safety:** frame decoding, hashes and comparisons remain on the device/computer. Video similarity is review-only and can never trigger Trash. The separate exact SHA-256 workflow is still the only duplicate flow that can select extras for reversible system Trash.

Android decoder support depends on the codecs provided by the device. Desktop decoding uses the formats/codecs enabled in the installed FFmpeg build. Unsupported inputs are skipped with an explanation rather than treated as matches.

## Native desktop app

The desktop edition is built from `android-rust/` using the `desktop` Cargo feature. It indexes a folder locally, inspects supported images and videos, hashes files in parallel, groups exact duplicates, creates verified cleaned copies, and can replace an original only after confirmation and a recovery backup.

### Duplicate review and cleanup

Duplicate groups are based on matching file size and SHA-256 content hashes; filenames or visual resemblance alone are not treated as proof. **Select all duplicate groups** selects every detected group while retaining one KEEP copy per group. You can choose a different KEEP copy inside an individual group.

Only verified extra copies are sent to the operating system's reversible Trash: Windows uses the Recycle Bin and Linux uses the available desktop Trash provider. MetaClean rechecks the keeper and each extra copy before moving it. If a file changed, cannot be verified, or the system Trash service is unavailable, it is left untouched; MetaClean does not fall back to permanent deletion.

The Clean workflow also checks for exact duplicates before and after cleaning and avoids creating a redundant cleaned copy when the output is byte-for-byte identical to its source. On Android, duplicate removal uses the system MediaStore Trash approval prompt. When Clean detects duplicates, approve the system prompt and run Clean again to continue. Android limits each Trash approval to 2,000 items, so larger sets must be handled in smaller batches. **The Android Trash approval and refresh flow still needs physical-device verification.**

### Build Linux desktop packages from source

On Linux x86-64 or ARM64, run this from the repository root:

```sh
bash scripts/build-linux.sh
```

The script detects the package manager, installs native build and packaging dependencies, installs Rustup when needed, runs formatting/tests, builds the native executable and creates portable, DEB and RPM packages with SHA-256 files under `dist/`. Use an account with sudo/doas access, or run it as root when the system has no privilege helper.

### Linux

Extract the architecture-matching `.tar.xz` archive. In the extracted folder run:

```sh
sh install-linux.sh
```

The per-user installer places the executable in `~/.local/bin`, installs a desktop launcher and icon, and does not require administrator access. Use `sh uninstall-linux.sh` to remove the application files without touching media or profiles.

The GUI requires an X11 or Wayland desktop session and the corresponding runtime libraries, including XKB common. The GNU/Linux packages target mainstream glibc distributions; they are not static musl binaries and very old distributions may not provide the required system libraries.

### Build Windows desktop from source

On 64-bit Windows 10/11, run:

```powershell
powershell -ExecutionPolicy Bypass -File .\\scripts\\build-windows.ps1
```

The script installs Rustup and Visual Studio 2022 Build Tools with the C++ workload and Windows SDK if they are missing. Windows shows the UAC prompt for the compiler installation. The EXE, ZIP installer and checksums are written under `dist/`.

### Windows desktop

Download the standalone `MetaClean.exe` or the ZIP installer bundle from the [current release](https://github.com/0xb0rn3/MetaClean/releases/tag/v0.1.1-preview.7). The ZIP includes per-user installation and uninstall scripts. Run `install-windows.ps1` from the extracted folder to install under `%LOCALAPPDATA%\Programs\MetaClean`; administrator rights are not required.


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

The Android app uses the same shared Rust engine and Slint source but a platform-specific MediaStore bridge. Android controls which photos and videos are available to the app; selected/partial media access is respected. The APK does not require Termux, Python, Go, Flask or a browser server. A universal debug-signed APK is now attached to the [current release](https://github.com/0xb0rn3/MetaClean/releases/tag/v0.1.1-preview.7). Each CI release uses a temporary debug signing key, so uninstall the previous CI APK before installing a newer one; uninstalling removes app-local data. Use the personal-release build scripts below to sign builds with a stable keystore you control.

### Automated local build

Clone the source repository on a Linux, macOS, WSL2 or Windows build computer:

```sh
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean
```

Install Git, Rustup/Cargo, JDK 17 or newer, and Android Studio's **Android SDK Command-line Tools (latest)**. The build helper installs the pinned Android platform/build-tools/NDK components, Rust Android targets, `cargo-ndk`, and Gradle 8.13. It compiles the native Rust libraries for arm64-v8a, armeabi-v7a and x86_64, builds the APK, verifies the package signature and writes a SHA-256 checksum.

The Android scripts also bootstrap the host JDK, Rust, Android SDK command-line tools, pinned SDK/NDK, Gradle and cargo-ndk; Android Studio does not need to be installed separately. On a Mac without Apple's Command Line Tools, macOS requires its one-time OS installation dialog.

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
