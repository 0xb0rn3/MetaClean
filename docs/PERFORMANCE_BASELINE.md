# MetaClean minimum performance baseline

## Required hardware floor

**MediaTek Helio G99 (Galaxy A16 4G class) is the minimum supported performance baseline.** The Android edition must complete essential scanning, metadata inspection, verified cleaning and exact-duplicate detection on this CPU class without requiring a GPU, NPU, NNAPI, Google Play services or a hosted AI endpoint.

Faster Android devices from 2023 onward may use a compatible accelerator only when it is available, measurably faster and produces the same conservative decisions. The CPU-only path remains required.

## Rust-owned AI and media work

The Android app's media and camera/platform APIs are a thin boundary. Rust owns image decoding, image resizing, metadata inspection, hashes, feature extraction, model execution, similarity scoring, confidence thresholds and cleanup decisions. MetaClean's MobileNetV3-Small ONNX feature model is run through the Rust tract engine. It is loaded and optimised once per process and reused for both visual duplicate review and the photo preflight in cleaning.

Video frame access is limited to Android's platform decoder bridge where required; decoded frames, fingerprints, matching and decisions remain in the Rust engine. Video similarity is review-only. Similarity never authorises deletion. Only verified byte-identical SHA-256 duplicates may enter the reversible duplicate-trash flow.

## G99 acceptance targets

These are targets for a physical Helio G99 device. They must be measured before claiming the baseline has passed:

| Measurement | Target |
|---|---:|
| Warm MobileNet inference, 224 × 224 | median ≤ 80 ms/image |
| Warm MobileNet inference, 224 × 224 | p95 ≤ 150 ms/image |
| Exact duplicate hash scan | bounded streaming memory; no whole-file buffering |
| Visual scan | background execution, progress reporting, cancellation and bounded working set |
| Gallery refresh | no neural inference on the UI thread |
| Model lifecycle | one model load/optimisation per process; reused across scans |
| CPU-only operation | all core functions work with GPU/NPU unavailable |

Record cold model load separately from warm inference. Test 100-, 500- and 1,000-image galleries, repeated scans with cached media, mixed image formats, video frame review and a cleaning run. Capture device model, Android version, Rust/model revision, p50/p95 inference, total scan time, skipped/unsupported count, peak RSS, battery change and thermal state.

## Precision and resource policy

- Do not raise throughput by weakening the similarity threshold. The visual AI threshold is deliberately conservative; uncertainty means "review", never "delete".
- Exact-copy decisions remain SHA-256 based. Perceptual and neural similarity remain review-only.
- Reuse the same embedded model for visual duplicate review and clean preflight. Do not create a second model runtime for cleaning.
- Load one model instance and avoid redundant model initialisation. Bound decoded image dimensions, input bytes, candidate counts and outstanding work.
- Stream file hashing and cleaning. Never read an entire original media file into memory just to hash it.
- Keep AI inference and decoding off the UI thread. Process candidates in bounded work units and expose progress/cancellation for large libraries.
- If the G99 misses the target, profile resize/decode and model execution separately, add a bounded feature cache keyed by verified file content, and consider a smaller/quantised model only after the same false-positive and false-negative test set passes. Do not silently relax thresholds.

## Release gate

CI can prove Rust tests, Android ABI compilation, model checksum verification and APK packaging. It cannot prove G99 inference latency, large-gallery time, memory use or thermal stability. A change to the model, threshold, decoder or Rust inference runtime must pass the physical G99 test suite before claiming the baseline is verified.
