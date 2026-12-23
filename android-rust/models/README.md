# Bundled visual similarity model

MetaClean embeds this ONNX feature extractor in Android, Windows and Linux native builds.

- Model: MobileNetV3-Small picture features, FP16 ONNX weights; 1,024-value float32 image embedding.
- Input: whole image resized to 224×224 RGB, ImageNet-normalized.
- Upstream: https://huggingface.co/t9749/mobilenetv3-small-features-onnx
- Pinned revision: `044b5f56cbeaad1be711b9b49d8dc6e62ca6a1d6`
- File: `mnv3s_feat_fp16.onnx` (3.06 MB)
- SHA-256: `6808afe3c911792569f84cd40e958ab2d2e4f2c87cbd0bbefd0315a410c2ea8e`
- Licence: Apache-2.0. See the upstream model card and NOTICE.

The binary model file is intentionally not committed to Git. Build scripts download it from the pinned revision, verify the SHA-256, and then Cargo embeds the checked file using `include_bytes!`. The installed application can run visual scans without internet access. It does not transmit source photos or embeddings to an online service.

Visual similarity is a review signal, not proof of duplicate identity. Automatic Trash remains exclusive to exact SHA-256 matches.
