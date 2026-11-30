# MetaClean for Termux

MetaClean is a Flask dashboard and optional private-LAN processing server for Android/Termux. It inventories shared Android storage, inspects metadata, and cleans supported files. The default output policy is verified atomic replacement at the original path, with a retained `.metaclean.bak` recovery file. The separate `.cleaned` copy mode remains available. When Host mode is enabled, the Termux device can receive uploads from other phones and computers and process them locally.

## Installation options

Run these commands inside **Termux**. Choose one method.

### Option 1 — Git clone (recommended)

```bash
pkg update -y
pkg install git -y
git clone https://github.com/0xb0rn3/MetaClean.git
cd MetaClean/metaclean
bash setup.sh
```

### Option 2 — Direct curl (no Git required)

Downloads the current main-branch archive, extracts the runnable application files to `~/MetaClean`, and installs:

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

### Option 3 — GitHub ZIP

1. Download the ZIP from [github.com/0xb0rn3/MetaClean](https://github.com/0xb0rn3/MetaClean) using **Code → Download ZIP**.
2. Extract it in Termux.
3. Enter the extracted `MetaClean-main/metaclean/` directory.
4. Run `bash setup.sh`.

## Complete setup

Grant shared-storage permission when Android prompts you. Setup automatically installs and verifies Python, Go, ExifTool, FFmpeg/ffprobe, qpdf, `termux-tools`, `termux-api`, and the Flask/Waitress Python dependencies, then compiles and verifies the required native Go engine before creating the global `metaclean` command. The Flask dashboard/API still uses Python, but hashing and duplicate analysis require Go and never fall back to Python.

Start from any directory:

```bash
metaclean
```

Then open [http://127.0.0.1:5000](http://127.0.0.1:5000).

Commands: `metaclean`, `metaclean open`, `metaclean status`, `metaclean stop`, `metaclean restart`, and `metaclean logs`. Run `metaclean-update` to fetch and install the latest upstream version; `metaclean-setup` remains an alias.

## Termux MAT2 policy

MAT2 is deliberately skipped on Termux. MetaClean does not probe or select it there, even if a copy happens to exist in the environment. This avoids Termux compatibility problems. Linux desktops and servers may use MAT2 when available; Windows uses the native ExifTool, FFmpeg and qpdf tools.

## Host mode for iPhone and other LAN devices

Open the dashboard's **Cleaning options → Host for devices on your local network**, then select **Start hosting**. Copy one of the generated links and open it on a device connected to the same private Wi-Fi/LAN. The remote upload page accepts up to 25 files per batch (maximum 1 GB request) and returns a ZIP of cleaned copies processed by the Termux device.

Termux is a real LAN host in this mode, not just a client: MetaClean listens on the network interface, discovers the phone's active private IPv4 addresses, and runs the same authenticated upload-and-clean pipeline used by Linux and Windows. While hosting is enabled it requests `termux-wake-lock`; stopping Host mode releases the lock. This improves reliability while the screen is off, but uses more battery and cannot override every Android manufacturer power-management restriction. The installer installs the `termux-api` package. Android also requires the separate Termux:API companion app from the same installation source as Termux; Android does not allow the Termux package manager to install that companion APK silently. The dashboard shows a warning if the wake-lock request fails.

The upload portal is separate from the personal-storage dashboard. Remote clients cannot browse the host's shared storage. Uploaded sources and cleaned outputs are kept in a temporary host directory only during processing and download, then removed when the response closes. Original files on the uploading phone/computer are not modified. Stop hosting to revoke the current link. Do not port-forward the host or expose it to the public internet.

## Native acceleration and low-memory processing

Termux setup installs Go and compiles `native/fastscan.go` into the required `bin/metaclean-fast` executable. Installation fails if the Go compiler or native build is unavailable. The scanner uses a same-size prefilter, bounded goroutines, and streaming buffers; it never loads whole files into RAM for hashing. Exact hashing, visual fingerprints, and duplicate grouping have no Python fallback.

Independent files are cleaned concurrently with a bounded worker pool. Tool processes are not spawned without a cap because ExifTool and FFmpeg can consume significant memory. Defaults can be tuned using `MCLEAN_WORKERS`, `MCLEAN_HASH_WORKERS`, and `MCLEAN_CLEAN_WORKERS`; each is clamped internally. Use lower values on phones with limited RAM. The dashboard reports the required Go engine status and surfaces an installation error if it is missing.

## Verified replacement and separate-copy mode

The default mode stages output, verifies it, confirms the source file has not changed, creates a recovery backup ending in `.metaclean.bak`, and atomically replaces the original at the same path. If the staged output still has flagged metadata or cannot be independently verified, the original is not replaced. Keep the recovery backup until the result is checked.

Choose **Save a separate .cleaned copy** to preserve the source path. The optional **Delete source after verified separate copy** switch is disabled by default and removes the source only after verification succeeds. This is ordinary deletion, not secure erasure.

## Intelligent duplicate detection

The required Go scanner performs bounded parallel SHA-256 hashing for exact duplicates and 256-bit FFmpeg-based image fingerprinting for optional visual candidates. It groups files regardless of names or folders, excludes known cache/temp clutter, and does not count hard links as extra physical copies. Its visual inventory retains a bounded top-K set of image records instead of keeping every image in memory; raw image pixels are never retained. Python is not a scan/hash fallback. The suggested keeper favours larger and newer candidates; file size is only a quality heuristic.

Enable **Deep scan: include visually similar photos** to use FFmpeg-based 256-bit image difference hashes. This can find many resized, recompressed or re-encoded still photos that do not have identical bytes. Visual groups are anchored to one representative rather than merged through transitive matches. The scan is capped by `MCLEAN_VISUAL_LIMIT` (default 5000 photos); it is slower than exact scanning and may produce false positives. It does not compare video clips. Inspect the paths and previews before confirming removal. Both file SHA-256 and the visual fingerprint are rechecked immediately before removal.

## Smart sorting and worker settings

The recommended dashboard order prioritises supported originals with no cleaned twin, then originals that already have a `.cleaned` twin, then cleaned artifacts, and finally view-only items. Within each group it uses descending file size, recency, and a stable name/path tie-breaker. Other sorts group by media type, date, size and filename. Duplicate groups are ordered by reclaimable space; keeper suggestions favour larger and newer copies.

| Variable | Default | Use |
|---|---:|---|
| `MCLEAN_WORKERS` | CPU-aware, 2–4 | Worker ceiling |
| `MCLEAN_HASH_WORKERS` | Worker ceiling | Exact hash concurrency |
| `MCLEAN_CLEAN_WORKERS` | Up to 4 | Parallel clean jobs |
| `MCLEAN_VISUAL_LIMIT` | 5000 | Deep visual scan cap |

Higher concurrency can increase throughput on SSDs, but can also increase memory, battery and thermal load on a phone.
## Meta FBMD identification and removal

JPEG inspection now checks the APP13 Photoshop Image Resource Blocks for IPTC resource `0x0404`, then validates `FBMD` records in IPTC Special Instructions. Valid records are displayed under **Meta / social identifiers** in the metadata viewer. During cleanup, MetaClean clears only the FBMD record bytes in the cleaned JPEG and then, after the cleaned copy has been created successfully, clears those same record bytes in the original source JPEG. This is a targeted in-place byte update: image data, JPEG file length, and unrelated IPTC resources remain unchanged. The operation is independent of the separate option that deletes the entire original file.

Coverage is limited to structurally valid FBMD records in JPEG APP13/Photoshop/IPTC blocks. It is not a universal Facebook metadata remover and does not affect information retained by Meta or other services.

## Delete original after successful cleanup

The cleaning options include **Delete original after successful cleanup**. It is off by default and applies only to separate-copy mode for manually selected cleaning and **RUN ALL**. MetaClean writes and verifies a separate copy before deleting a source. It is unavailable in replace mode because replacement already updates the original path. This is normal file deletion, not secure erasure.
## Updating

Run the installed updater:

```bash
metaclean-update
```

The updater downloads the complete current `main` branch archive from GitHub's codeload endpoint, extracts it into a temporary directory, validates the application files, and runs the newest `metaclean/setup.sh`. It does not depend on individual raw-file URLs. Therefore, an old installation can still update if a raw file was deleted or renamed, and its installed updater remains available even if the updater source file is later removed from the repository. If the archive is incomplete or the download fails, the current installed application is left in place. The update rebuilds the native Go scanner and refreshes application dependencies; it does not remove user media or `.metaclean.bak` recovery files.

`metaclean-setup` remains as a compatibility alias for `metaclean-update`. Git users may still use `git pull` for source development, but the installed updater is the recommended way to refresh the running installation.

## Smarter file discovery

The dashboard's **Media & docs** view prioritises recognised user content rather than filling the main view with miscellaneous app and system files. Detection covers common photos and camera RAW formats, video containers, audio formats, and office/document formats, including formats that are view-only.

- **Other files** remains available as a separate tab for unrecognised file types.
- Obvious clutter is excluded from inventory: cache/thumbnail/temp folders, `.nomedia`, OS housekeeping files, and incomplete download/temp/lock/log files.
- Detection is broader than cleaning support. Files labelled **view only** can be browsed but cannot be selected for batch cleaning unless a safe cleaner is registered.
- RUN ALL and automatic monitoring still operate only on the existing safe-cleaner registry. Detecting a file does not make it eligible for cleaning.

## Duplicate scanning

Open **Find and remove duplicate files** and run a fast exact scan, or enable the slower visual-photo pass. Exact groups use SHA-256 with file size as a prefilter. Visual groups use FFmpeg difference hashes and are labelled as similarity candidates. Scanning does not modify files. Inspect each path/preview, choose one keeper, then confirm removal. Exact and visual candidates are rechecked before deletion; at least the selected keeper is retained. This uses ordinary filesystem deletion, not secure erasure.

## Workflow

- **Scan** inventories all accessible regular files under `~/storage/shared`, including unknown extensions. Android's protected `Android/data` and `Android/obb` trees are excluded because ordinary Termux storage permission does not grant access to them.
- **RUN ALL** inventories storage and atomically replaces supported originals by default after the staged output passes verification. A `.metaclean.bak` recovery copy is retained. Separate-copy mode remains available. Unsupported files remain visible and are never sent through an arbitrary cleaner.
- **Automatic monitoring** watches supported file signatures while MetaClean's server process is running. It cleans new or changed supported files into adjacent `.cleaned` copies. The preference persists and resumes the next time the service starts.
- Individual inspection and cleaning remain available from file cards. Replace mode is the default: the staged output is flushed and verified, source extended attributes are not copied back, and the cleaned file atomically takes the original path. A `.metaclean.bak` recovery copy is retained.

## License and attribution

This project is licensed under the **Apache License 2.0**; see [LICENSE](LICENSE). The accompanying [NOTICE](NOTICE) identifies the original project author and repository owner as **@0xb0rn3** and links to https://github.com/0xb0rn3/MetaClean.

Under Apache 2.0 Section 4(c) and (d), distributors of source or derivative works must retain applicable attribution notices and carry a readable copy of the applicable NOTICE attribution in the derivative's NOTICE file, source, accompanying documentation, or normal third-party notices display. The MetaClean dashboard and remote upload portal display the original-author credit.

Modified files must be marked as changed, and forks must not imply endorsement by the original author. Consult the full LICENSE file for the exact terms.

Exact duplicate scanning checks byte-for-byte identity. Optional deep visual matching uses FFmpeg and Go perceptual fingerprints to find likely resized or recompressed images; this is a heuristic, not proof that two photos are interchangeable. It can return false positives and therefore requires manual review. Visual analysis is capped at 5,000 images per scan by default. The scanner can include formats MetaClean cannot clean because it only reads their bytes.

## Safety and limitations

MetaClean is not a secure-erasure utility. Flash storage wear levelling, filesystem snapshots, cloud backups, and Android media caches make guaranteed forensic erasure impossible through ordinary file deletion. The default workflow replaces original paths only after staged verification and retains `.metaclean.bak` recovery copies. Separate-copy mode preserves originals except for the documented targeted FBMD byte scrub on original JPEGs after a cleaned copy has been created; optional delete-source is a separate confirmation. Metadata tools have format-specific coverage; FBMD handling targets valid JPEG APP13/IPTC records and does not remove server-side records or every possible Facebook-related identifier. A clean verification scan is evidence only for the tags those tools can inspect, not proof that every hidden provenance or C2PA structure is absent. Keep backups of important files.

The normal dashboard and API remain local-only. The network listener is guarded so only the separate upload portal can be reached by private-LAN clients after Host mode is explicitly enabled and a sharing link is supplied. Termux notifications and Host-mode wake locks require both the `termux-api` package and the matching Android Termux:API app.
