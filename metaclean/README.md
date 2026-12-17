# MetaClean · Local server edition

This directory contains the **browser-based local server**, not the standalone Android app. The Android APK is a separate native Rust application and does not use Termux, Flask, Go or this dashboard.

The local server runs on Termux, Linux and Windows. It provides a local file inventory, metadata inspection, verified cleaning jobs, duplicate analysis and an optional private-LAN upload portal.

## Termux installation

Run inside Termux:

```bash
pkg update -y
pkg install git -y
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean/metaclean
bash setup.sh
```

Grant shared-storage permission when Android prompts you. Setup installs the Python runtime, Go, ExifTool, FFmpeg/ffprobe, qpdf and required Termux packages, then compiles and checks the native scanner.

Start the service:

```bash
metaclean
```

Open [http://127.0.0.1:5000](http://127.0.0.1:5000).

Commands:

```bash
metaclean          # start service
metaclean open     # start and open dashboard
metaclean status   # show service status
metaclean stop     # stop service
metaclean restart  # restart service
metaclean logs     # follow service log
metaclean-update   # update this server edition
```

## Linux and Windows

Use the platform installers documented in the [repository README](../README.md):

- Linux: `bash install-linux.sh` or the direct installer command.
- Windows 10/11: run the PowerShell installer with Windows Package Manager available.

The default Linux file root is `~/MetaClean/Files`; the default Windows file root is `%USERPROFILE%\\MetaClean\\Files`.

## Processing components

The local server keeps its responsibilities separated:

- **Python / Flask:** dashboard, local API, job coordination, previews and cleaning workflow.
- **Go native scanner:** bounded streaming SHA-256 hashing, exact duplicate grouping and optional photo-similarity fingerprint grouping. This is required for server-side duplicate analysis; it has no Python fallback.
- **Media tools:** ExifTool, FFmpeg/ffprobe and qpdf provide format-specific inspection and cleaning steps. MAT2 may be used on supported Linux systems; it is deliberately not selected on Termux.

The Android APK does not call this Go executable. It uses the Rust engine under `../android-rust/`.

## Dashboard workflow

1. Scan the configured media root.
2. Select files to inspect their embedded metadata.
3. Choose supported files and clean them individually or in a batch.
4. Review each job's result and any remaining metadata notes.

The server's default output mode is **verified replacement**. It stages a candidate, verifies it and checks that the source has not changed. A `.metaclean.bak` recovery copy is retained before the staged result replaces the original. Choose **separate copy** to preserve the original path; deleting a source after a verified copy is a separate, explicit option.

Unsupported file types may appear in the inventory as view-only. They are not passed to a generic destructive cleaner.

## Duplicate analysis

Exact mode uses streaming SHA-256 hashes. Optional deep visual mode uses FFmpeg to decode still images into perceptual fingerprints. Visual groups are candidates, not proof of interchangeable photos; inspect every preview and path before removing files. File hashes and fingerprints are checked again before deletion.

The Go scanner uses bounded workers and streaming buffers. It avoids loading entire media files into memory for hashing. Concurrency can be tuned with:

| Variable | Purpose |
|---|---|
| `MCLEAN_WORKERS` | Overall worker ceiling |
| `MCLEAN_HASH_WORKERS` | Exact-hash concurrency |
| `MCLEAN_CLEAN_WORKERS` | Concurrent cleaning jobs |
| `MCLEAN_VISUAL_LIMIT` | Deep visual scan cap; default 5000 |

Higher concurrency can increase memory use, battery drain and heat, especially on phones.

## Private-LAN upload portal

Host mode is optional and **off by default**. Enable it from the dashboard only when needed, then share the generated link with a device on the same trusted private network. The remote page accepts supported files and returns cleaned copies in a ZIP.

Remote uploads are kept in a temporary host folder during processing and transfer; they are not added to the host's personal file inventory and the original files on the sending device are not modified. The temporary workspace is removed when the response closes. Stop Host mode to revoke the sharing link.

The normal dashboard and API remain local-only. Do not port-forward the server, bind it to a public reverse proxy or expose the upload portal to the internet. Termux Host mode may request a wake lock through Termux:API; this uses battery and cannot override every Android power-management restriction.

## Metadata coverage and safety

Cleaning is format-specific and depends on the installed tools. JPEG FBMD handling targets validated records in APP13 / Photoshop / IPTC structures; it is not a universal remover of social-platform data. C2PA and other provenance records should be treated as meaningful file information, not as proof of malicious content.

A successful verification scan only confirms the fields available to the selected tools. MetaClean is not a secure-erasure utility: ordinary deletion cannot guarantee removal from flash storage, snapshots, caches or backups. Keep independent copies of important files before destructive operations.

## Updating

Run:

```bash
metaclean-update
```

The updater downloads and validates a complete source archive before refreshing the installed server and rebuilding the Go scanner. It does not delete user media or `.metaclean.bak` recovery files. `metaclean-setup` remains a compatibility alias.

## License

The local server is distributed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for original-project attribution.
