#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODEL_DIR="$ROOT/android-rust/models"
MODEL="$MODEL_DIR/mnv3s_feat_fp16.onnx"
TMP="$MODEL.download.$$"
MODEL_URL="https://huggingface.co/t9749/mobilenetv3-small-features-onnx/resolve/044b5f56cbeaad1be711b9b49d8dc6e62ca6a1d6/mnv3s_feat_fp16.onnx"
EXPECTED="6808afe3c911792569f84cd40e958ab2d2e4f2c87cbd0bbefd0315a410c2ea8e"
die() { printf '[MetaClean] ERROR: %s\n' "$*" >&2; exit 1; }
mkdir -p "$MODEL_DIR"
if [[ -s "$MODEL" ]]; then
  if command -v sha256sum >/dev/null 2>&1; then ACTUAL="$(sha256sum "$MODEL" | awk '{print $1}')"
  else ACTUAL="$(shasum -a 256 "$MODEL" | awk '{print $1}')"; fi
  [[ "$ACTUAL" == "$EXPECTED" ]] && exit 0
  rm -f "$MODEL"
fi
trap 'rm -f "$TMP"' EXIT
command -v curl >/dev/null 2>&1 || die "curl is required to fetch the offline vision model."
printf '[MetaClean] Downloading pinned MobileNetV3-Small visual model (3.06 MB).\n'
curl --proto '=https' --tlsv1.2 --fail --location --retry 3 "$MODEL_URL" -o "$TMP"
if command -v sha256sum >/dev/null 2>&1; then ACTUAL="$(sha256sum "$TMP" | awk '{print $1}')"
else ACTUAL="$(shasum -a 256 "$TMP" | awk '{print $1}')"; fi
[[ "$ACTUAL" == "$EXPECTED" ]] || die "Vision model SHA-256 mismatch; refusing to compile it into MetaClean."
mv -f "$TMP" "$MODEL"
printf '[MetaClean] Offline vision model verified.\n'
