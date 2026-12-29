# MetaClean standalone Android rebuild

## Goal

Replace the Termux/desktop deployment model with a standalone Android APK. The installed app must not require Termux, a browser, Python, Go, ExifTool, MAT2, FFmpeg or a shell. The Android UI, inventory logic, metadata inspection/cleaning, hashing, local receipt index and LAN HTTP service are Rust. Android platform APIs are reached through the NativeActivity/JNI boundary where required.

## What is being carried forward

| Existing MetaClean behavior | Native Android replacement |
|---|---|
| Recursive inventory | MediaStore image/video inventory, permission-aware and refreshable |
| Go streaming SHA-256 | Rust streaming SHA-256 |
| Go 256-bit perceptual image matching | Rust image decoding and fingerprint engine, opt-in and review-only |
| ExifTool/MAT2 metadata inspection | Format-aware Rust container parsers and tag registry |
| FFmpeg visual thumbnails/fingerprints | Android MediaStore thumbnail API or bounded Rust decoders; no bundled FFmpeg |
| JPEG FBMD parser | Dedicated JPEG APP13/Photoshop/IPTC parser with regression fixtures |
| Flask/WebView dashboard | Slint native Rust UI |
| Flask LAN host | Small Rust HTTP service, started only by explicit user action |
| Temp directory upload processing | App-private, quota-limited temporary job store |
| Verified atomic replacement | App-private recovery copy plus verified write-back to the same MediaStore URI |
| Separate cleaned copy and delete option | User-selected output destination; optional deletion only after verification and Android consent |
| Tool-based residual checks | Re-parse staged output with format validators, reject unknown/unsupported cases |

The old engine is not linked into or packaged with the APK. Existing scripts and web dashboard are migration references only while the Rust implementation is being brought up. They are removed from the final release branch after format coverage and Android workflows pass.

## Android architecture
## Minimum device performance baseline

The minimum supported Android performance class is MediaTek Helio G99 (Galaxy A16 4G class). The core app and offline AI must remain usable on CPU-only hardware; no NPU, GPU or Google Play services dependency is permitted. Faster devices may use an optional accelerator only after accuracy and latency are compared with the Rust CPU result. See [PERFORMANCE_BASELINE.md](PERFORMANCE_BASELINE.md) for latency targets and the physical-device release gate.


- **UI:** Slint 1.19 native Android backend. Main activity is android.app.NativeActivity; there is no WebView.
- **Core:** Rust modules for gallery models, metadata registry, container parsers, content hashing, perceptual image matching, clean plans, verification, receipts and audit history.
- **Android bridge:** JNI-only Rust module for MediaStore queries, content URI streams, permissions, notifications, file descriptors and user-confirmation intents. If a lifecycle callback cannot be delivered reliably by the NativeActivity bridge, any adapter must remain tiny and must contain no product logic.
- **Index:** app-private, versioned local index. A media item is recognized by MediaStore identity plus content hash and size; generation counters are used where available. Store the MediaStore version with each sync cursor.
- **LAN:** optional Rust HTTP listener bound only to the current Wi-Fi/LAN address, authenticated by a short-lived random token. It does not expose the gallery or host file system.

## Gallery and change detection

- Query only image and video MediaStore collections allowed by current permission state.
- Android 14+ selected-media permission is treated as a dynamic, partial grant. Refresh on resume and permission changes; never assume a stale URI remains accessible.
- API 30+ sync uses GENERATION_ADDED and GENERATION_MODIFIED, paired with MediaStore.getVersion(). A MediaStore version change invalidates the cursor and triggers a full reconciliation.
- Older versions use ContentObserver/date-modified reconciliation and periodic foreground refresh, never a background full-storage crawl.
- Unknown extensions are inventoried as unsupported, not fed into a destructive cleaner.
- No all-files permission. Use scoped MediaStore access and user-selected document destinations.

## Metadata and AI-generation evidence

Detection is container-first, not filename-first. Inspect standard EXIF, IPTC, XMP, PNG text, WebP metadata, QuickTime/MP4 user data and C2PA/JUMBF structures. AI evidence includes known generator/software identifiers and prompt/workflow/model/seed/sampler fields from tools such as Stable Diffusion interfaces, ComfyUI, Midjourney exports, DALL-E workflows and Adobe generation workflows. These are signatures, not proof of how an image was created.

C2PA Content Credentials are a provenance manifest and signature structure. Report them separately from ordinary descriptive metadata. Removing the C2PA manifest invalidates/removes the embedded provenance claim; the UI must state that consequence and require a separate choice. The app does not claim to remove pixel-level or steganographic watermarks, invisible marks embedded in image pixels, or cloud-side records.

## First safe-clean format set

- **JPEG:** strip EXIF/XMP/IPTC and selected metadata APP segments; preserve image scan data, JFIF/ICC colour profile and codec data. Preserve FBMD-specific detection detail in the report.
- **PNG:** strip EXIF, text and time chunks, including AI-generation prompts and the C2PA caBX chunk when the user opted into provenance removal; preserve image/animation chunks and ICC profile.
- **WebP:** strip EXIF/XMP and recognized C2PA/JUMBF chunks; preserve VP8/VP8L/alpha/ICC and correct VP8X flags.
- **ISO-BMFF (MP4/MOV/HEIF/AVIF):** strip recognized C2PA UUID boxes and known metadata-only user-data entries while preserving track/item structure. HEIF/AVIF writes remain disabled until item-location/property references and representative fixtures pass.
- Other still/video formats are inspection-only until an explicit parser/writer and corruption fixtures exist.

A format is not marked clean just because a generic metadata keyword was absent. The output must parse, the codec payload must remain intact, and the residual metadata pass must agree with the clean plan.

## Safe replace transaction

1. Re-check that the source URI is accessible and its identity, size, generation and SHA-256 match the inspection snapshot.
2. Stream the source into a bounded private staging file; never load full media into memory.
3. Build the clean output into a second staging file. No in-place edit.
4. Validate container structure, image/video payload presence, source-vs-output invariants, and a second metadata scan.
5. Save and fsync a recovery copy before any write request.
6. Ask Android for write approval when required. Write the verified output back to the original MediaStore item where supported, preserving the display name and item URI. Verify again after write.
7. Add a local MetaClean receipt keyed to final content hash + media identity. The receipt drives the visible “Cleaned by MetaClean” state; no new metadata is injected into the file.
8. If any step fails, restore from the recovery copy where possible, retain the backup and present a clear recovery action.

Separate-copy mode never deletes the original automatically. Deleting source media is a distinct, explicit operation after the clean copy has been reopened and verified; Android's system confirmation is used where applicable. This is normal deletion, not secure erasure.

## LAN clean portal

- Host mode is off on install and off after process restart.
- Start hosting only after the user sees the Wi-Fi network, local address, access expiry and data-flow explanation.
- Bind to the active private LAN address, not every interface and not a public relay.
- Random token with short expiry, one-time pairing/QR, constant-time token comparison, same-origin browser upload enforcement, CSRF protection, request body cap, file count cap, per-IP rate limit and bounded concurrent jobs.
- Uploaded files go into a private temporary directory, are processed by the same Rust cleaner, and are removed after download or expiry.
- The remote device's original file is never changed. The remote page downloads a cleaned copy.
- No LAN browsing endpoint, arbitrary path access, port forwarding or internet tunnel.

## Delivery gates

1. Rust host tests cover malformed input, truncation, huge sizes, duplicate chunk tags, C2PA markers, AI generator signatures, exact-hash invariants and transaction rollback.
2. Android cross-build covers arm64-v8a first, then armeabi-v7a and x86_64.
3. APK verification checks application id, activity, ABI libraries, min/target SDK, signature, non-debuggable release and size.
4. Install/upgrade test on a real Android phone checks MediaStore permission, partial photo access, new media, write approval, name preservation, source restoration and uninstall/update data behavior.
5. LAN test from a second physical device checks pairing, upload cap, clean download, expiry and no source mutation.
6. Public Pages site and portfolio entry are published only after a tested APK artifact, manifest and checksum exist.

## Open evidence / limitations

- C2PA Rust SDK supports manifest parsing/validation on several platforms, but Android is not listed among its tested platforms. Integrate it only after Android cross-compilation and runtime fixtures pass; the initial safe path uses format-aware C2PA container detection/removal and labels signature validation unavailable.
- A pure-Rust UI and media engine do not remove Android's platform approval requirements. User-visible MediaStore write/delete requests remain mandatory.
