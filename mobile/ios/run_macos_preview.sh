#!/usr/bin/env bash
set -euo pipefail

# Native macOS 14+ Live Preview launcher for Selfware Substrate (24-widget Voice Morph Canvas).
# Builds `libselfware_mobile.a` in release mode and links `SelfwareSubstrateMacApp` directly
# against it using SwiftPM (`swift build` / `swift run`) — no full Xcode project required.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
PACKAGE_DIR="${REPO_ROOT}/mobile/ios/SelfwareSubstrate"

BUILD_ONLY=false
SWIFT_CONFIG="debug"

usage() {
    cat <<'EOF'
Usage: mobile/ios/run_macos_preview.sh [OPTIONS]

Options:
  --build-only   Compile Rust staticlib and link SelfwareSubstrateMacApp without launching GUI
  --release      Build the SwiftUI wrapper in release configuration (Rust is always --release)
  -h, --help     Show this help message

Environment:
  CARGO_TARGET_DIR     Cargo target directory (default: <repo>/target)
  SELFWARE_MODELS_DIR  Local GGUF weights directory (default: ~/Library/Application Support/selfware/boot)
  SELFWARE_VAULT_DIR   Encrypted AES-256-GCM vault directory (default: ~/Library/Application Support/SelfwareSubstrate/vault)
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --build-only)
            BUILD_ONLY=true
            shift
            ;;
        --release)
            SWIFT_CONFIG="release"
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "Error: SelfwareSubstrateMacApp requires macOS 14+ (Darwin)." >&2
    exit 1
fi

if [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
    if [[ "${CARGO_TARGET_DIR}" = /* ]]; then
        TARGET_DIR="${CARGO_TARGET_DIR}"
    else
        TARGET_DIR="$(cd "${REPO_ROOT}" && mkdir -p "${CARGO_TARGET_DIR}" && cd "${CARGO_TARGET_DIR}" && pwd)"
    fi
else
    TARGET_DIR="${REPO_ROOT}/target"
fi

echo "==> [1/3] Building pure-Rust selfware-mobile staticlib (--release)..."
(
    cd "${REPO_ROOT}"
    CARGO_TARGET_DIR="${TARGET_DIR}" cargo build --release -p selfware-mobile
)

LIB_DIR="${TARGET_DIR}/release"
STATIC_LIB="${LIB_DIR}/libselfware_mobile.a"
if [[ ! -f "${STATIC_LIB}" ]]; then
    echo "Error: expected static library not found at ${STATIC_LIB}" >&2
    exit 1
fi

export SELFWARE_MOBILE_LIB_DIR="${LIB_DIR}"
export SELFWARE_MODELS_DIR="${SELFWARE_MODELS_DIR:-${SELFWARE_BOOT_DIR:-${HOME}/Library/Application Support/selfware/boot}}"

echo "==> [2/3] Linking SelfwareSubstrateMacApp against ${STATIC_LIB}"
echo "    Models dir: ${SELFWARE_MODELS_DIR}"

if [[ "${BUILD_ONLY}" == "true" ]]; then
    swift build \
        --package-path "${PACKAGE_DIR}" \
        -c "${SWIFT_CONFIG}" \
        --product SelfwareSubstrateMacApp
    BIN_DIR="$(swift build --package-path "${PACKAGE_DIR}" -c "${SWIFT_CONFIG}" --show-bin-path)"
    BIN_PATH="${BIN_DIR}/SelfwareSubstrateMacApp"
    if [[ ! -x "${BIN_PATH}" ]]; then
        echo "Error: built binary not found at ${BIN_PATH}" >&2
        exit 1
    fi
    echo "==> [3/3] Build verified: ${BIN_PATH}"
    exit 0
fi

echo "==> [3/3] Launching SelfwareSubstrateMacApp (100% on-device macOS Metal preview)..."
exec swift run \
    --package-path "${PACKAGE_DIR}" \
    -c "${SWIFT_CONFIG}" \
    SelfwareSubstrateMacApp
