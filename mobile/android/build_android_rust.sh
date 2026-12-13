#!/usr/bin/env bash
# Canonical Android Rust (`libselfware_mobile.so`) + C99 JNI (`libselfware_mobile_jni.so`)
# build script with mandatory Android 15/16 & Google Play 16 KB ELF page alignment.
#
# Usage:
#   mobile/android/build_android_rust.sh [--abi arm64-v8a|x86_64|all] [--api 29] [--profile release|debug] [--skip-jni] [--skip-verify]
#
# Environment overrides:
#   ANDROID_NDK_HOME / ANDROID_NDK_ROOT / ANDROID_HOME / ANDROID_SDK_ROOT
#   CARGO_TARGET_DIR

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
ANDROID_PROJECT_DIR="${SCRIPT_DIR}/SelfwareSubstrate"
JNI_LIBS_ROOT="${ANDROID_PROJECT_DIR}/app/src/main/jniLibs"
JNI_SRC="${ANDROID_PROJECT_DIR}/app/src/main/cpp/selfware_jni.c"
INCLUDE_DIR="${REPO_ROOT}/crates/selfware-mobile/include"
VERIFIER_PY="${REPO_ROOT}/scripts/verify_android_16kb_elf.py"

ABI_MODE="arm64-v8a"
ANDROID_API="${ANDROID_API:-29}"
PROFILE="release"
SKIP_JNI=0
SKIP_VERIFY=0

usage() {
    cat <<'EOF'
Usage: mobile/android/build_android_rust.sh [options]

Options:
  --abi <arm64-v8a|x86_64|all>  Target Android ABI(s) to build (default: arm64-v8a)
  --api <level>                 Android API level for NDK clang wrappers (default: 29)
  --profile <release|debug>     Cargo build profile (default: release)
  --skip-jni                    Build only libselfware_mobile.so (skip libselfware_mobile_jni.so)
  --skip-verify                 Skip post-build 16 KB ELF verification
  -h, --help                    Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --abi)
            [[ $# -ge 2 ]] || { echo "error: --abi requires a value" >&2; exit 2; }
            ABI_MODE="$2"
            shift 2
            ;;
        --api)
            [[ $# -ge 2 ]] || { echo "error: --api requires a value" >&2; exit 2; }
            ANDROID_API="$2"
            shift 2
            ;;
        --profile)
            [[ $# -ge 2 ]] || { echo "error: --profile requires a value" >&2; exit 2; }
            PROFILE="$2"
            shift 2
            ;;
        --skip-jni)
            SKIP_JNI=1
            shift
            ;;
        --skip-verify)
            SKIP_VERIFY=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

case "${PROFILE}" in
    release)
        CARGO_PROFILE_ARGS=(--release)
        PROFILE_DIR="release"
        ;;
    debug)
        CARGO_PROFILE_ARGS=()
        PROFILE_DIR="debug"
        ;;
    *)
        echo "error: unsupported --profile '${PROFILE}' (expected release or debug)" >&2
        exit 2
        ;;
esac

case "${ABI_MODE}" in
    arm64-v8a)
        ABIS=("arm64-v8a")
        ;;
    x86_64)
        ABIS=("x86_64")
        ;;
    all)
        ABIS=("arm64-v8a" "x86_64")
        ;;
    *)
        echo "error: unsupported --abi '${ABI_MODE}' (expected arm64-v8a, x86_64, or all)" >&2
        exit 2
        ;;
esac

resolve_ndk_home() {
    local candidate=""
    for candidate in \
        "${ANDROID_NDK_HOME:-}" \
        "${ANDROID_NDK_ROOT:-}" \
        "${ANDROID_NDK_LATEST_HOME:-}"; do
        if [[ -n "${candidate}" && -d "${candidate}/toolchains/llvm/prebuilt" ]]; then
            printf '%s\n' "${candidate}"
            return 0
        fi
    done

    local sdk_root=""
    for sdk_root in \
        "${ANDROID_HOME:-}" \
        "${ANDROID_SDK_ROOT:-}" \
        "/opt/homebrew/share/android-commandlinetools" \
        "${HOME}/Library/Android/sdk" \
        "/usr/local/lib/android/sdk"; do
        if [[ -n "${sdk_root}" && -d "${sdk_root}/ndk" ]]; then
            candidate="$(find "${sdk_root}/ndk" -maxdepth 1 -mindepth 1 -type d | sort -V | tail -n 1)"
            if [[ -n "${candidate}" && -d "${candidate}/toolchains/llvm/prebuilt" ]]; then
                printf '%s\n' "${candidate}"
                return 0
            fi
        fi
    done

    return 1
}

NDK_HOME="$(resolve_ndk_home)" || {
    echo "error: Android NDK not found. Set ANDROID_NDK_HOME or install NDK r27+ under ANDROID_HOME/ndk/." >&2
    exit 1
}

HOST_TAG=""
case "$(uname -s)" in
    Darwin) HOST_TAG="darwin-x86_64" ;;
    Linux)  HOST_TAG="linux-x86_64" ;;
    *)
        echo "error: unsupported host OS '$(uname -s)'" >&2
        exit 1
        ;;
esac

NDK_BIN="${NDK_HOME}/toolchains/llvm/prebuilt/${HOST_TAG}/bin"
if [[ ! -d "${NDK_BIN}" ]]; then
    echo "error: NDK LLVM bin directory not found at ${NDK_BIN}" >&2
    exit 1
fi

CARGO_TARGET_ROOT="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
PAGE_SIZE_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384"

echo "Using Android NDK: ${NDK_HOME}"
echo "Using NDK LLVM bin: ${NDK_BIN}"
echo "Using Cargo target dir: ${CARGO_TARGET_ROOT}"
echo "Building ABIs: ${ABIS[*]} (API ${ANDROID_API}, profile ${PROFILE})"

BUILT_SOS=()

for abi in "${ABIS[@]}"; do
    case "${abi}" in
        arm64-v8a)
            RUST_TARGET="aarch64-linux-android"
            CC_PREFIX="aarch64-linux-android${ANDROID_API}"
            ENV_TRIPLE_LOWER="aarch64_linux_android"
            ENV_TRIPLE_UPPER="AARCH64_LINUX_ANDROID"
            ;;
        x86_64)
            RUST_TARGET="x86_64-linux-android"
            CC_PREFIX="x86_64-linux-android${ANDROID_API}"
            ENV_TRIPLE_LOWER="x86_64_linux_android"
            ENV_TRIPLE_UPPER="X86_64_LINUX_ANDROID"
            ;;
    esac

    CLANG_BIN="${NDK_BIN}/${CC_PREFIX}-clang"
    CLANGXX_BIN="${NDK_BIN}/${CC_PREFIX}-clang++"
    AR_BIN="${NDK_BIN}/llvm-ar"

    if [[ ! -x "${CLANG_BIN}" ]]; then
        echo "error: NDK clang wrapper not found or not executable: ${CLANG_BIN}" >&2
        exit 1
    fi

    echo "=== [${abi}] Building Rust libselfware_mobile.so (${RUST_TARGET}) with 16 KB ELF page alignment ==="
    (
        cd "${REPO_ROOT}"
        env \
            "CC_${ENV_TRIPLE_LOWER}=${CLANG_BIN}" \
            "CXX_${ENV_TRIPLE_LOWER}=${CLANGXX_BIN}" \
            "AR_${ENV_TRIPLE_LOWER}=${AR_BIN}" \
            "CARGO_TARGET_${ENV_TRIPLE_UPPER}_LINKER=${CLANG_BIN}" \
            "CARGO_TARGET_${ENV_TRIPLE_UPPER}_RUSTFLAGS=${PAGE_SIZE_RUSTFLAGS}" \
            cargo build "${CARGO_PROFILE_ARGS[@]}" -p selfware-mobile --target "${RUST_TARGET}"
    )

    RUST_SO="${CARGO_TARGET_ROOT}/${RUST_TARGET}/${PROFILE_DIR}/libselfware_mobile.so"
    if [[ ! -f "${RUST_SO}" ]]; then
        echo "error: expected built library not found at ${RUST_SO}" >&2
        exit 1
    fi

    STAGE_DIR="${JNI_LIBS_ROOT}/${abi}"
    mkdir -p "${STAGE_DIR}"
    cp -f "${RUST_SO}" "${STAGE_DIR}/libselfware_mobile.so"
    BUILT_SOS+=("${STAGE_DIR}/libselfware_mobile.so")
    echo "Staged ${STAGE_DIR}/libselfware_mobile.so"

    if [[ "${SKIP_JNI}" -eq 0 ]]; then
        echo "=== [${abi}] Compiling C99 JNI libselfware_mobile_jni.so with 16 KB ELF page alignment ==="
        JNI_SO="${STAGE_DIR}/libselfware_mobile_jni.so"
        "${CLANG_BIN}" \
            -shared \
            -fPIC \
            -std=c99 \
            -Wall \
            -Wextra \
            -Werror \
            -Wl,-z,max-page-size=16384 \
            -Wl,-z,common-page-size=16384 \
            -Wl,-soname,libselfware_mobile_jni.so \
            -I"${INCLUDE_DIR}" \
            "${JNI_SRC}" \
            -L"${STAGE_DIR}" \
            -lselfware_mobile \
            -llog \
            -ldl \
            -latomic \
            -lm \
            -o "${JNI_SO}"
        BUILT_SOS+=("${JNI_SO}")
        echo "Staged ${JNI_SO}"
    fi
done

if [[ "${SKIP_VERIFY}" -eq 0 ]]; then
    if [[ -f "${VERIFIER_PY}" ]]; then
        echo "=== Verifying 16 KB ELF page alignment on staged native libraries ==="
        python3 "${VERIFIER_PY}" "${BUILT_SOS[@]}"
    else
        echo "warning: verifier script not found at ${VERIFIER_PY}; skipping ELF verification" >&2
    fi
fi

echo "Done: Android native libraries built and staged under ${JNI_LIBS_ROOT}."
