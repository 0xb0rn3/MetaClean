# Rust duplicate engine

MetaClean's staged duplicate implementation is in `android-rust/src/dedup/`.

## Pipeline

1. **Exact pass:** file length and full-file BLAKE3 are used to group byte-identical files. Exact pairs score 1.0 and carry the reason `exact BLAKE3`.
2. **Blocking:** non-exact comparisons are limited by size logarithm bucket, container, a 5-second duration bucket, and first/last 64 KiB BLAKE3 edge signatures.
3. **Frame evidence:** a decoder-facing API accepts rotation-normalized grayscale keyframes at 10%, 30%, 50%, 70%, and 90%. Each frame receives dHash and DCT pHash. The score uses the median pair-frame Hamming distance and records every sample distance.
4. **Audio evidence:** an audio decoder can supply a 64-bit audio fingerprint. The pair evidence records its Hamming distance.
5. **Review score:** `0.45 video + 0.25 audio + 0.15 duration + 0.10 container/metadata + 0.05 filename`. The default review threshold is 0.88. The filename is only a low-weight hint.
6. **Clustering and persistence:** union-find forms clusters. The optional `dedup-sqlite` feature stores fingerprints, pair scores, reasons and evidence in a local SQLite database.

All groups are review suggestions. The dedup module never deletes, trashes or replaces a file. Exact duplicate trash operations continue to use the pre-existing SHA-256 verification and OS Trash workflow.

## Decoder and dependency decision

This implementation is **in-tree**; it does not link `oximedia-dedup`. OxiMedia's `VideoDedupPipeline` accepts caller-provided decoded keyframe pixel buffers and computes hashes/clusters, so it would not by itself add a media-container decoder or connect a decoder to MetaClean's Android MediaStore file descriptors. Pulling in its larger framework dependency graph would also increase the native Android/desktop build burden without closing that integration gap.

The in-tree API provides the exact evidence contract and five-sample hashing operation. However, this PR does **not** claim that MetaClean currently extracts video frames or audio fingerprints from arbitrary source files. The current native scanning path still needs a container decoder integration that supplies these API inputs. Consequently, no real-world near-duplicate precision/recall figure is claimed here; the included tests cover controlled fingerprint inputs only.

## Explain output

The desktop binary accepts a JSON array of precomputed `MediaFingerprint` records:

```sh
metaclean --explain fingerprints.json
```

The output prints the pair score and reason, exact BLAKE3/edge-hash comparisons, any frame-by-frame dHash/pHash distances, and audio fingerprint distance when supplied. It does not decode the input files itself.
