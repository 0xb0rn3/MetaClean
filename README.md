# MetaClean

**A local-first media metadata inspector and cleaner.** MetaClean has two separate editions: a native Android app and a cross-platform local-server edition. They share the same restrained graphite-and-sage design language, but they do not share the same runtime.

## Editions

| Edition | Interface | Processing |
|---|---|---|
| **Android app** | Standalone native Android UI | Rust engine, runs on the device |
| **Local server** | Local Flask dashboard in a browser | Python service plus a native Go scanner for duplicate analysis and installed media tools for cleaning |

The Android APK does not require Termux, Python, Go, a browser dashboard or a network server. The local-server edition is maintained separately for Termux, Linux and Windows workflows.

## Android app

The native Android app is built with Rust and Slint. It accesses media through Android's permission-controlled media APIs and performs inspection and cleaning locally.

- [Download the latest Android APK](https://github.com/0xb0rn3/MetaClean/releases/latest/download/MetaClean-Android.apk)
- [Browse all releases and SHA-256 checksums](https://github.com/0xb0rn3/MetaClean/releases)

Install the APK attached to the latest official GitHub Release. Android may ask you to allow your browser or file manager to install apps from that source. Future updates should be installed over the existing app so its local data remains available.

**Release status:** the download URL is reserved for the signed release asset. When no APK is attached to the Releases page, there is no published Android installer yet. Do not install unsigned build artifacts or treat GitHub source archives as APK releases.

## Local server edition

The local server is intended for users who want a browser-based file inventory and cleaning workflow on Termux, Linux or Windows. It is separate from the native Android app.

### Termux

Run these commands inside Termux:

```bash
pkg update -y
pkg install git -y
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean/metaclean
bash setup.sh
```

Grant shared-storage access when Android prompts you. The installer provisions Python, Go, ExifTool, FFmpeg/ffprobe, qpdf and the required Termux packages. Go builds the server edition's native file-index and duplicate-analysis engine; it is not a runtime dependency of the Android APK.

Start the dashboard:

```bash
metaclean
```

Open [http://127.0.0.1:5000](http://127.0.0.1:5000).

Useful commands:

```bash
metaclean          # start the local service
metaclean open     # start and open the dashboard
metaclean status   # show service status
metaclean stop     # stop the service
metaclean restart  # restart the service
metaclean logs     # follow the service log
metaclean-update   # update the installed server edition
```

### Linux

From a cloned repository:

```bash
bash install-linux.sh
```

Or run the installer directly:

```bash
curl -fsSL https://raw.githubusercontent.com/0xb0rn3/MetaClean/main/install-linux.sh | bash
```

The installer provisions the local service, native scanner and supported media tools. Start it with `metaclean`; the default file root is `~/MetaClean/Files`.

### Windows 10/11

With Windows Package Manager available, open PowerShell and run:

```powershell
irm https://raw.githubusercontent.com/0xb0rn3/MetaClean/main/install.ps1 | iex
```

Open a new PowerShell window and start the service with:

```powershell
metaclean
```

The default file root is `%USERPROFILE%\\MetaClean\\Files`.

### Updating the server edition

Use the installed updater:

```bash
metaclean-update
```

The updater downloads and validates a complete upstream source archive before replacing application files and rebuilding the native scanner. It does not delete user media or `.metaclean.bak` recovery copies. Windows users can run the same `metaclean-update` command in PowerShell.

## What the local server does

The local dashboard inventories accessible files, previews supported media, shows embedded metadata and starts verified cleaning jobs. It can also compare files for duplicates.

- **Inspection:** metadata fields are shown with their categories and source information. AI-generation clues are reported only when embedded metadata identifies them; appearance alone is not proof that a file is AI-generated.
- **Cleaning:** the server stages a candidate, verifies it and checks that the source did not change. Replace mode keeps a `.metaclean.bak` recovery copy before atomically replacing the original. Separate-copy mode writes a `.cleaned` file and preserves the source by default.
- **Duplicate analysis:** the native Go scanner performs bounded streaming SHA-256 matching. Optional visual-photo matching uses FFmpeg fingerprints and is a similarity heuristic, not proof that two images are interchangeable. Review the paths and previews before deletion.
- **LAN transfer:** Host mode is off by default. When deliberately enabled, a temporary, token-protected upload page processes files on the host and returns a ZIP. Uploaded media is not added to the host's normal inventory and is not changed on the sending device.
- **Monitoring:** optional monitoring can process newly detected supported files while the local service is running.

The Go scanner belongs to the local-server edition because its duplicate-analysis workflow calls it. The Android APK uses its own Rust engine; the Go executable is not bundled into or called by the native app.

## Safety and privacy

The normal dashboard and API are local-only. LAN uploads are available only after Host mode is explicitly enabled and a generated private-network link is shared. Do not port-forward the server or expose it to the public internet.

Remote uploads are temporarily stored for processing and ZIP delivery, then removed when the response closes. An abrupt process termination or power loss can interrupt cleanup of temporary data.

Metadata cleaning is format-specific. A successful verification scan only confirms the fields the selected tools can inspect; it does not prove that every possible embedded record or provenance structure is absent. MetaClean is not a secure-erasure tool. Keep independent backups of important files.

## Project layout

- `android/` and `android-rust/` — native Android app and Rust engine.
- `metaclean/` — local Flask dashboard, server processing and native Go scanner.
- `site/` — public release and project website.
- `.github/workflows/` — build and validation workflows.

## License and attribution

MetaClean is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution to the original project author, **@0xb0rn3**. Modified files must be marked as changed, and forks must not imply endorsement by the original author.
