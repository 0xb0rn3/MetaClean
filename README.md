# MetaClean

**MetaClean** is a cross-platform metadata inspection and sanitization toolkit for Android/Termux, Linux distributions and Windows. It includes a local dashboard and an optional private-LAN upload host.

It inventories accessible files, reports metadata in supported formats, and cleans supported files. The default output policy is **verified atomic replacement**: MetaClean stages the cleaned output, verifies it, saves a recovery copy ending in `.metaclean.bak`, and then atomically replaces the original at the same path. If verification fails or the source changes during processing, the original is not replaced. A separate `.cleaned` copy remains available as a non-destructive alternative. One targeted exception applies to JPEG FBMD cleanup in separate-copy mode: FBMD record bytes are cleared from the source after the cleaned copy is written; the photograph and unrelated IPTC resources are preserved.

## Android app (standalone APK)

MetaClean also has a **standalone native Android app**. This is separate from the Termux edition below: Android users who want the native app should install the APK from GitHub Releases, not run the Termux setup commands.

- **[Download the latest MetaClean Android APK](https://github.com/0xb0rn3/MetaClean/releases/latest/download/MetaClean-Android.apk)**
- [View all MetaClean releases and checksums](https://github.com/0xb0rn3/MetaClean/releases)

### Install on Android

1. Open the Releases link above on the Android device.
2. Download **MetaClean-Android.apk** from the latest published release.
3. Open the downloaded APK. If Android prompts you, allow your browser or file manager to install unknown apps, then return to the installer.
4. Review the Android install prompt and install MetaClean.
5. For future updates, download the APK from a newer official GitHub release and install it over the existing app. Keep the app installed when updating so Android can preserve its app data.

Only install APKs attached to releases in this official repository. Do not treat source archives or temporary GitHub Actions artifacts as installable releases. If the Releases page has no Android APK attached yet, the native Android build has not been published; use the Termux instructions below only if you specifically want the Termux edition.

## Installation options (Termux)

Choose any one of the following methods. All three install the same application.

### Option 1 — Git clone (source checkout)

Install Git, clone the repository, then run the setup script:

```bash
pkg update -y
pkg install git -y
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean/metaclean
bash setup.sh
```

### Option 2 — Direct curl (no Git required)

This downloads the current `main` branch archive directly from GitHub, extracts only the runnable `metaclean/` project into `~/MetaClean`, and runs setup:

```bash
pkg update -y
pkg install curl tar -y
mkdir -p "$HOME/MetaClean"
cd "$HOME/MetaClean"
curl -fL https://github.com/0xb0rn3/MetaClean/archive/refs/heads/main.tar.gz -o metaclean.tar.gz
tar -xzf metaclean.tar.gz --strip-components=2 MetaClean-main/metaclean
rm metaclean.tar.gz
bash setup.sh
```

### Option 3 — GitHub ZIP download

1. Open [MetaClean on GitHub](https://github.com/0xb0rn3/MetaClean).
2. Select **Code → Download ZIP**, then extract the archive in Termux.
3. Enter the extracted `MetaClean-main/metaclean/` directory.
4. Run:

   ```bash
   bash setup.sh
   ```

### Finish setup

During installation, Android may ask for shared-storage permission. Tap **Allow**. The setup script automatically installs and verifies the required Termux packages (Python, Go, ExifTool, FFmpeg/ffprobe, qpdf, `termux-tools`, and `termux-api`) plus Python web-app dependencies. It compiles and startup-checks the required native Go engine before installing the global `metaclean` launcher. The Go engine is mandatory: native scanning, hashing, and visual matching do not fall back to Python.

Start the dashboard from any directory:

```bash
metaclean
```

Open **http://127.0.0.1:5000** in the device browser. The launcher attempts to open it automatically.

Useful commands:

```bash
metaclean          # start the service
metaclean open     # start and open the dashboard
metaclean status   # show service state
metaclean stop     # stop the service
metaclean restart  # restart the service
metaclean logs     # follow the service log
metaclean-update   # fetch latest upstream archive and update in place
metaclean-setup    # compatibility alias for metaclean-update
```

## Linux installation

Supported package-manager families: APT, DNF, Pacman, Zypper, APK and XBPS. The installer provisions curl/tar bootstrap utilities, Python with pip/venv, Go, ExifTool, FFmpeg/ffprobe, qpdf, a virtual environment, the required native Go engine, and the global `metaclean` command. It verifies required executables before declaring success. MAT2 is optional on Linux; Go is not.

Run from a cloned repository:

```bash
bash install-linux.sh
```

Or install directly without cloning:

```bash
curl -fsSL https://raw.githubusercontent.com/0xb0rn3/MetaClean/main/install-linux.sh | bash
```

Start with `metaclean`. The default file root is `~/MetaClean/Files`.

## Automatic Termux/Linux installer

A single Unix bootstrapper detects Termux or a standard Linux distribution and starts the matching setup:

```bash
curl -fsSL https://raw.githubusercontent.com/0xb0rn3/MetaClean/main/install.sh | bash
```

Use the Windows PowerShell command in the Windows section above on Windows. The installed Windows command `metaclean-update` refreshes from the latest complete upstream ZIP archive.

## Windows installation

Windows 10/11 with [Windows Package Manager (winget)](https://learn.microsoft.com/windows/package-manager/winget/) is required. Open PowerShell and run:

```powershell
irm https://raw.githubusercontent.com/0xb0rn3/MetaClean/main/install.ps1 | iex
```

The bootstrapper installs Python 3.12, Go, FFmpeg/ffprobe, ExifTool and qpdf, verifies required executables and Python imports, compiles and verifies the required native Go engine, creates a virtual environment, installs the Flask dashboard requirements, and adds `metaclean` to the user's PATH. Windows Package Manager (winget/App Installer) must already be available. Termux setup also installs the `termux-api` package automatically; Android still requires the separate Termux:API companion app from the same distribution source as Termux. Open a new PowerShell window and run:

```powershell
metaclean
```

The default file root is `%USERPROFILE%\MetaClean\Files`.

### Updating

Use the installed updater on Termux and Linux:

```bash
metaclean-update
```

On Windows, open PowerShell and run:

```powershell
metaclean-update
```

The updater downloads the **complete latest `main` branch archive** from GitHub (codeload), extracts it into a temporary directory, validates that the expected application and installer files exist, and runs the newest platform installer.

**Existing installations created before `metaclean-update` was introduced need a one-time updater bootstrap.** On Termux, run this once from any directory:

```bash
pkg install curl tar -y
TMP="$(mktemp -d)"
curl -fL --retry 3 https://codeload.github.com/0xb0rn3/MetaClean/tar.gz/refs/heads/main -o "$TMP/source.tar.gz"
mkdir -p "$TMP/source"
tar -xzf "$TMP/source.tar.gz" -C "$TMP/source" --strip-components=1
bash "$TMP/source/metaclean/setup.sh"
rm -rf "$TMP"
```

On Linux or Windows, rerun the current full-archive installer once using the installation commands above. Subsequent updates use the persistent `metaclean-update` command. It does not fetch individual `raw.githubusercontent.com` files, so deleting or renaming an individual raw-file URL does not break an existing installation's update command. The updater is installed locally and remains available even if its original source file is later removed upstream. The current installation is not overwritten if the downloaded archive is incomplete. A working network connection and the platform's package/bootstrap tools are still required.

This updates application source and rebuilds the required Go engine. It does not delete the user's media, settings stored outside the application directory, or recovery backups. Git users can still use `git pull` for source-checkout development; use `metaclean-update` to refresh the installed application.

## Features

- Recursive inventory of accessible regular files under `~/storage/shared`, including unsupported extensions.
- Metadata inspection using ExifTool and MAT2 when available. Termux deliberately skips MAT2 and uses ExifTool, FFmpeg and built-in document fallbacks.
- **Meta FBMD detection and removal for JPEGs**: parses JPEG APP13 → Photoshop IRB → IPTC (resource `0x0404`) and validates FBMD records in IPTC Special Instructions. It clears the FBMD record bytes in the cleaned copy and, after the copy is produced, the source JPEG too. It does not re-encode image pixels or blank unrelated IPTC resources.
- Image and video thumbnails, file filtering, progress tracking, and batch jobs.
- **Native duplicate engine** uses bounded Go worker pools for streaming SHA-256 matching and optional perceptual image matching. Exact mode finds byte-identical files regardless of names or folders. Deep visual mode uses FFmpeg-decoded 256-bit fingerprints to find likely resized, recompressed or re-encoded images. Visual matches are candidates, not proof of equivalence; they require manual selection and are re-fingerprinted before removal. No Python hashing or visual-scan fallback is used.
- **RUN ALL** scans storage and applies the selected output mode to each supported original. The default is verified atomic replacement at the original path with a retained `.metaclean.bak` recovery copy.
- **Separate copy mode** writes adjacent `.cleaned` files and retains originals by default. Its optional delete-source switch is off by default and only removes a source after verification succeeds.
- Optional **Host for devices on your local network** turns the computer or Termux device into a processing server. Another device opens a generated link, uploads supported files, and downloads a ZIP cleaned by the host's CPU and installed tools.
- Termux uses the same all-interface server listener, token-protected upload portal and temporary-file processing path as Linux and Windows. While Termux Host mode is enabled, MetaClean requests an Android wake lock through Termux:API and releases it when hosting is stopped.
- Remote uploads and outputs use a temporary host directory and are removed when the download response closes. Remote source files are never written into the host's normal inventory and the source on the uploading device is not changed.
- Optional monitoring detects new or changed supported files and sanitizes them into copies while the MetaClean service is running.
- Verified atomic replacement is the default: staged output is flushed and checked, a recovery backup is retained, then the cleaned file takes the original path. Separate-copy mode remains available.
- Explicitly confirmed deletion; Termux:API notifications when the matching package and Android app are installed.
- Local dashboard protected by a per-process API token. LAN uploads are disabled until the host explicitly enables them and shares the generated access link.

## Fast processing and native engine

MetaClean requires a compiled, dependency-free Go engine for file hashing, exact duplicate grouping, perceptual image fingerprints, visual candidate clustering, and duplicate-group ranking. The installer provisions Go and builds the native executable; startup checks fail visibly if that engine is missing. The scanner uses a same-size prefilter, bounded goroutines, fixed-size streaming buffers, and a bounded top-K image inventory. It does not retain full image pixels or load whole media files into RAM for hashing. The Flask dashboard/API still uses Python, but Python is not a fallback for native scanning, hashing, or visual matching.

Metadata cleaning also uses bounded concurrency across independent files. This is not an unbounded thread-per-file design: tools such as FFmpeg and ExifTool can consume substantial memory themselves. Defaults are conservative and can be tuned before startup:

| Variable | Default | Purpose |
|---|---:|---|
| `MCLEAN_WORKERS` | CPU-aware, 2–4 | Overall worker ceiling |
| `MCLEAN_HASH_WORKERS` | Worker ceiling | Exact-hash worker count |
| `MCLEAN_CLEAN_WORKERS` | Up to 4 | Concurrent file-cleaning workers |
| `MCLEAN_VISUAL_LIMIT` | 5000 | Maximum photos analysed in a deep visual pass |

All worker values are clamped internally. Visual decoding uses at most two concurrent FFmpeg workers to limit memory pressure. Increasing concurrency may improve SSD throughput but also increases battery use, memory pressure and heat on phones. The dashboard reports whether the required Go engine is active; if it is unavailable, it reports an installation error rather than switching to Python.

## Intelligent duplicate detection

**Fast exact scan** compares SHA-256 content hashes after a same-size prefilter. Names and directories do not need to match. It excludes known cache/temp clutter and does not count hard links as separate physical copies. Groups are ordered by reclaimable space; the suggested keeper favours larger files and then newer timestamps. File size is a heuristic, not proof of better resolution.

Enable **Deep scan: include visually similar photos** for perceptual image matching. FFmpeg scales each still image to a tiny grayscale grid and MetaClean computes a 256-bit difference hash. Candidates are grouped only when they match one representative image within the similarity threshold; transitive chains are not merged. The scan stores a content hash and visual fingerprint for each result and rechecks both before deleting a visual candidate.

Visual matching is opt-in because decoding every image takes materially longer than exact hashing. It analyses up to `MCLEAN_VISUAL_LIMIT` photos per run (default 5000); the report states how many were not analysed when the cap is reached. It targets still images, not visually similar video clips. A visual match means perceptual similarity, not proof that two photos are interchangeable. Inspect the previews and paths before confirming removal.

## Verified replacement and recovery

The default output mode stages the cleaned file beside its destination, checks that it is usable, verifies flagged metadata, confirms the source did not change while cleaning, creates a `.metaclean.bak` copy, and atomically swaps the staged file into the original path. A failed or incomplete verification prevents replacement. The recovery backup is retained; remove it only after checking the replacement and keeping another backup.

Separate-copy mode remains available. Its optional delete-source switch only removes the source after the cleaned output passes verification. This switch is off by default. Neither replacement nor ordinary deletion guarantees secure erasure of flash storage, filesystem snapshots, cloud copies or backups.
## Smarter file discovery

The main **Media & docs** view prioritises recognised user content instead of filling the dashboard with miscellaneous app and system files. Detection covers common photos and camera RAW formats, video containers, audio formats, and office/document formats, including formats that are view-only.

- **Other files** remains available as a separate tab for unrecognised file types.
- Obvious clutter is excluded from inventory: cache/thumbnail/temp folders, `.nomedia`, OS housekeeping files, and incomplete download/temp/lock/log files.
- Detection is broader than cleaning support. Files labelled **view only** can be browsed but cannot be selected for batch cleaning unless a safe cleaner is registered.
- RUN ALL and automatic monitoring still operate only on the existing safe-cleaner registry. Detecting a file does not make it eligible for cleaning.

## Supported formats

| Kind | Extensions |
|---|---|
| Images | JPG, JPEG, PNG, WebP, HEIC |
| Video | MP4, MKV, MOV |
| Audio | MP3, FLAC |
| Documents | PDF, DOCX, XLSX, PPTX |

Actual cleaning coverage depends on installed tools and each format's support. Unsupported file types remain visible in the inventory and are not sent to a generic destructive fallback.

## Storage and privacy notes

- Android's protected `Android/data` and `Android/obb` directories are excluded; ordinary Termux shared-storage permission does not grant access to them.
- The server's network listener is guarded: the normal dashboard and API remain loopback-only; the separate upload portal accepts private-LAN clients only while Host mode is enabled and only with its generated bearer link.
- Host mode is intended for a trusted Wi-Fi/LAN. Do not port-forward TCP 5000 or expose the host to the public internet. Stop hosting to revoke the current link.
- On Termux, install the separate Termux:API Android app from the same source as the Termux app; the `termux-api` package alone does not install that Android companion. Host mode displays whether the wake-lock request succeeded. The lock uses additional battery power, and Android vendor battery controls or Wi-Fi changes can still interrupt service. Keep the phone on the same Wi-Fi network as clients and stop hosting when finished.
- A remote upload is temporarily written to the host's system temp directory for processing and download. Normal completion removes the temporary workspace when the response closes; an abrupt power loss or process kill can interrupt that cleanup.
- Default cleaning uses verified atomic replacement and retains a `.metaclean.bak` recovery copy. Separate-copy mode remains available; its optional delete-source switch is independent and off by default.
- Exact matching requires byte-identical content. Deep visual matching uses a 256-bit fingerprint as a still-image heuristic and may return false positives; inspect previews and paths carefully. Visual analysis is capped at 5,000 images per scan by default. Duplicate scanning includes accessible regular files even when MetaClean cannot clean the format. Keep one copy per group; deletion is ordinary filesystem deletion.
- Meta FBMD scrubbing is currently specific to valid records in JPEG Photoshop/IPTC APP13 blocks. It does not claim to remove every Facebook-related identifier from every format or remove server-side/social-platform records.
- Metadata removal is format-specific. A clean verification scan is not proof that every possible embedded provenance structure has been removed.
- MetaClean is **not** a secure-erasure tool. Flash storage wear levelling, snapshots, caches, and cloud backups prevent reliable forensic erasure through ordinary file deletion.
- Keep independent backups of important files. Use replace and delete actions carefully.

## Project layout

The runnable project is in `metaclean/`. The self-contained source bundle is also provided as `MetaClean-Termux.tar.xz`.

## License and original-author attribution

MetaClean is licensed under the **Apache License 2.0**. See [LICENSE](LICENSE).

The accompanying [NOTICE](NOTICE) identifies the original project author and repository owner as **@0xb0rn3** and links to the original repository: https://github.com/0xb0rn3/MetaClean.

Apache License 2.0 Section 4(c) and (d) require downstream distributors of source or derivative works to retain applicable original attribution notices and, because this project includes a NOTICE file, to carry a readable copy of its applicable attribution in the NOTICE file, source, accompanying documentation, or the derivative application's normal notices display. The MetaClean dashboard and remote upload portal also show the original-author credit.

You may modify and redistribute the project under the Apache 2.0 terms. Mark modified files clearly and do not imply that the original author endorses a fork. See the full license for the exact conditions.
