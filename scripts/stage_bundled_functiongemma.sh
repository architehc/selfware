#!/usr/bin/env bash
# Stage `onnx-community/functiongemma-270m-it-ONNX-GQA` (or a fine-tuned ONNX-GQA
# export) as a pre-bundled on-device FunctionGemma router asset for both iOS and
# Android binaries.
#
# By default, performs pure-Rust streaming embedding surgery (`q4_0` -> ~165 MiB,
# or `q8_0` -> ~249 MiB, stripping 32 MiB dead cos/sin caches) so FunctionGemma
# ships directly inside the iOS `.app` (`Resources/Models/`) and Android APK/AAB
# (`assets/models/` or Play Asset Delivery `install-time` pack) under the 200 MiB
# cellular/base-APK threshold with zero git bloat.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
CACHE_DIR="${SELFWARE_MODEL_CACHE:-${HOME}/.cache/selfware-work/onnx-inspect}"
EMBD_QUANT="q8_0"
CUSTOM_ONNX=""
STAGE_IOS=1
STAGE_ANDROID=1
RAW_ONNX=0

# Pinned SHA-256 digests for `onnx-community/functiongemma-270m-it-ONNX-GQA` (`main`)
HF_BASE="https://huggingface.co/onnx-community/functiongemma-270m-it-ONNX-GQA/resolve/main"
SHA_ONNX="11e37611e11c85dc5533db00bd0d2b61a829e35e6163cca6f1a9c2c20cd24e60"
SHA_DATA="d5615c004b32d7a36d26de497885ecbb2d664b448f623978e95b1d4f915c3959"
SHA_TOK="c7b7371a2129db2fc1d80fafb2382e9b0e533bf4f3f538189a893f258bfee719"
SHA_CFG="c32ea5ae76729f2058e57110f3b626e7e797341487ee778dbaf64be2b3084d6a"

usage() {
  cat <<'EOF'
Usage: scripts/stage_bundled_functiongemma.sh [options]

Options:
  --onnx PATH         Use a local/fine-tuned ONNX-GQA model_q4f16.onnx instead of downloading
  --embd-quant MODE   Embedding surgery mode: q8_0 (default, 238.05 MiB, zero accuracy loss), q4_0 (158.05 MiB, <200 MB standalone), keep (388.05 MiB)
  --raw-onnx          Stage raw model_q4f16.onnx + .onnx_data + tokenizer.json + config.json (~426 MiB)
  --ios-only          Stage only into mobile/ios/SelfwareSubstrateApp/Resources/Models/
  --android-only      Stage only into mobile/android/SelfwareSubstrate/app/src/main/assets/models/
  --cache-dir DIR     Download cache directory outside git
  -h, --help          Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --onnx) CUSTOM_ONNX="$2"; shift 2 ;;
    --embd-quant) EMBD_QUANT="$2"; shift 2 ;;
    --raw-onnx) RAW_ONNX=1; shift ;;
    --ios-only) STAGE_IOS=1; STAGE_ANDROID=0; shift ;;
    --android-only) STAGE_IOS=0; STAGE_ANDROID=1; shift ;;
    --cache-dir) CACHE_DIR="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage; exit 2 ;;
  esac
done

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

verify_or_fetch() {
  local rel_url="$1"
  local dest="$2"
  local expected_sha="$3"
  if [[ -f "${dest}" ]]; then
    local got
    got="$(sha256_file "${dest}")"
    if [[ "${got}" == "${expected_sha}" ]]; then
      echo "  [OK] Verified cached $(basename "${dest}") (${got:0:12}...)"
      return 0
    fi
    echo "  [WARN] Digest mismatch on cached $(basename "${dest}"); re-downloading..."
    rm -f "${dest}"
  fi
  echo "  [DL] ${HF_BASE}/${rel_url} -> ${dest}"
  curl -fL --retry 3 -o "${dest}.part" "${HF_BASE}/${rel_url}"
  mv "${dest}.part" "${dest}"
  local got
  got="$(sha256_file "${dest}")"
  if [[ "${got}" != "${expected_sha}" ]]; then
    echo "  [ERROR] SHA-256 mismatch for $(basename "${dest}"): expected ${expected_sha}, got ${got}" >&2
    rm -f "${dest}"
    exit 1
  fi
  echo "  [OK] Downloaded & verified $(basename "${dest}") (${got:0:12}...)"
}

if [[ -n "${CUSTOM_ONNX}" ]]; then
  ONNX_PATH="$(cd "$(dirname "${CUSTOM_ONNX}")" && pwd)/$(basename "${CUSTOM_ONNX}")"
  [[ -f "${ONNX_PATH}" ]] || { echo "ONNX file not found: ${ONNX_PATH}" >&2; exit 1; }
  echo "[1/3] Using custom ONNX-GQA checkpoint: ${ONNX_PATH}"
else
  mkdir -p "${CACHE_DIR}"
  echo "[1/3] Fetching & verifying pinned onnx-community/functiongemma-270m-it-ONNX-GQA..."
  verify_or_fetch "onnx/model_q4f16.onnx" "${CACHE_DIR}/model_q4f16.onnx" "${SHA_ONNX}"
  verify_or_fetch "onnx/model_q4f16.onnx_data" "${CACHE_DIR}/model_q4f16.onnx_data" "${SHA_DATA}"
  verify_or_fetch "tokenizer.json" "${CACHE_DIR}/tokenizer.json" "${SHA_TOK}"
  verify_or_fetch "config.json" "${CACHE_DIR}/config.json" "${SHA_CFG}"
  ONNX_PATH="${CACHE_DIR}/model_q4f16.onnx"
fi

IOS_MODELS_DIR="${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp/Resources/Models"
ANDROID_MODELS_DIR="${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/assets/models"

if [[ "${RAW_ONNX}" -eq 1 ]]; then
  echo "[2/3] Staging raw ONNX-GQA quartet (loaded natively by Selfware pure-Rust onnx_loader)..."
  ONNX_DIR="$(dirname "${ONNX_PATH}")"
  FILES=(
    "${ONNX_PATH}"
    "${ONNX_DIR}/model_q4f16.onnx_data"
    "${ONNX_DIR}/tokenizer.json"
    "${ONNX_DIR}/config.json"
  )
  for f in "${FILES[@]}"; do
    [[ -f "$f" ]] || { echo "Missing sidecar file: $f" >&2; exit 1; }
  done
  if [[ "${STAGE_IOS}" -eq 1 ]]; then
    mkdir -p "${IOS_MODELS_DIR}"
    cp -f "${FILES[@]}" "${IOS_MODELS_DIR}/"
    echo "  [iOS] Staged raw ONNX-GQA into ${IOS_MODELS_DIR}"
  fi
  if [[ "${STAGE_ANDROID}" -eq 1 ]]; then
    mkdir -p "${ANDROID_MODELS_DIR}"
    cp -f "${FILES[@]}" "${ANDROID_MODELS_DIR}/"
    echo "  [Android] Staged raw ONNX-GQA into ${ANDROID_MODELS_DIR}"
  fi
  echo "[3/3] Done (raw ONNX-GQA staged)."
  exit 0
fi

echo "[2/3] Converting ONNX-GQA with pure-Rust streaming embedding surgery (mode=${EMBD_QUANT})..."
OUT_BUNDLE="${CACHE_DIR}/functiongemma-270m-it-onnx-gqa-${EMBD_QUANT}.gguf"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${HOME}/.cache/selfware-work/target-mobile}" \
  CARGO_INCREMENTAL=0 \
  cargo run --profile release-fast -j 6 --manifest-path "${REPO_ROOT}/Cargo.toml" \
  -p selfware-mobile --example functiongemma_onnx_siri_eval -- \
  --export-only "${ONNX_PATH}" "${EMBD_QUANT}" "${OUT_BUNDLE}"

BUNDLE_SHA="$(sha256_file "${OUT_BUNDLE}")"
BUNDLE_BYTES="$(wc -c < "${OUT_BUNDLE}" | tr -d ' ')"
BUNDLE_MIB="$(awk -v b="${BUNDLE_BYTES}" 'BEGIN { printf "%.2f", b / 1048576.0 }')"
echo "  [OK] Produced ${OUT_BUNDLE} (${BUNDLE_MIB} MiB, sha256=${BUNDLE_SHA})"

echo "[3/3] Staging bundled FunctionGemma router asset..."
if [[ "${STAGE_IOS}" -eq 1 ]]; then
  mkdir -p "${IOS_MODELS_DIR}"
  cp -f "${OUT_BUNDLE}" "${IOS_MODELS_DIR}/functiongemma-270m-it-bundled.gguf"
  echo "  [iOS] Staged -> ${IOS_MODELS_DIR}/functiongemma-270m-it-bundled.gguf"
fi
if [[ "${STAGE_ANDROID}" -eq 1 ]]; then
  mkdir -p "${ANDROID_MODELS_DIR}"
  cp -f "${OUT_BUNDLE}" "${ANDROID_MODELS_DIR}/functiongemma-270m-it-bundled.gguf"
  echo "  [Android] Staged -> ${ANDROID_MODELS_DIR}/functiongemma-270m-it-bundled.gguf"
fi
echo "Complete! Rebuild iOS (xcodegen + xcodebuild) or Android (./gradlew assembleDebug/bundleRelease) to embed FunctionGemma."
