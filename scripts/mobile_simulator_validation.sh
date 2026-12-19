#!/usr/bin/env bash
# =============================================================================
# Selfware Mobile Substrate — Standard Simulator & Real-Device Validation Suite
# =============================================================================
# Runs the Standard 5-Stage Mobile Validation Suite (S1-S5) across:
#   1. Rust Core (`cargo test -p selfware-mobile`)
#   2. macOS Native SwiftUI Preview (`mobile/ios/run_macos_preview.sh --build-only`)
#   3. iOS Simulator / Physical iPhone (S1 xcframework+XcodeGen, S2 xcodebuild test,
#      S3 install + launch + crash check + live screenshot)
#   4. Android Emulator / Physical Android Device (S1 unit test / APK .so check,
#      S2 attach/boot TestAVD, S3 install + launch/connectedTest + logcat/PID +
#      screenshot + zero plaintext vault leakage audit)
#   5. Structured JSON + Markdown Report (`mobile_validation_report.{json,md}`)
#
# Strict honesty (AGENTS.md Rule 3):
#   - Every stage is reported as PASS, FAIL, or SKIP (tool/device absent).
#   - Never fakes green for checks that could not execute.
#   - Never leaves build or test artifacts inside tracked source directories.
#   - Exits non-zero if ANY executed stage fails.
# =============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

# ---- CLI defaults -----------------------------------------------------------
RUN_RUST=0
RUN_MACOS=0
RUN_IOS=0
RUN_ANDROID=0
EXPLICIT_SELECTION=0

IOS_UDID_ARG="auto"
ANDROID_SERIAL_ARG="auto"
APK_RAW_ARG=""
APK_PATH_ARG=""
EXPLICIT_APK=0
EXPLICIT_APK_SHA256=""
TEST_APK_RAW_ARG=""
TEST_APK_PATH_ARG=""
EXPLICIT_TEST_APK=0
EXPLICIT_TEST_APK_SHA256=""
IPA_PATH_ARG=""
XCFRAMEWORK_PATH_ARG=""
EXPECTED_APK_SHA256=""
EXPECTED_TEST_APK_SHA256=""
EXPECTED_IPA_SHA256=""
EXPECTED_XCFRAMEWORK_SHA256=""
ARTIFACTS_DIR="${REPO_ROOT}/target/mobile-validation-artifacts"
KEEP_EMULATORS=0
KEEP_XCODEPROJ=0
STRICT_MODE=1
REPORT_ONLY=0

usage() {
    cat <<'EOF'
Usage: scripts/mobile_simulator_validation.sh [OPTIONS]

Runs the Standard 5-Stage Mobile Validation Suite (S1-S5) across Rust Core,
macOS SwiftUI Preview, iOS Simulator / Physical iPhone, and Android Emulator /
Physical Android Phone.

Stage Selection (defaults to --all when none are passed):
  --all                         Run all stages: Rust, macOS, iOS, and Android
  --rust                        Run Rust Core unit/integration tests (`selfware-mobile`)
  --macos                       Run macOS Native SwiftUI Preview static-link check
  --ios                         Run iOS Simulator / Device stages (S1-S3)
  --android                     Run Android Emulator / Device stages (S1-S3)

Target & Artifact Options:
  --ios-udid <udid|auto>        iOS Simulator or physical iPhone UDID (default: auto;
                                prefers booted simulator, then iPhone 17 Pro, then newest iPhone)
  --android-serial <target>     Android target: <adb-serial>, avd:<Name> (e.g. avd:TestAVD),
                                or auto (default: auto; prefers attached device, else TestAVD)
  --apk <path>                  Prebuilt arm64-v8a debug APK (e.g. downloaded from CI).
                                If omitted, builds via Gradle when Android SDK 35 + NDK exist
  --test-apk <path>             Prebuilt arm64-v8a androidTest APK (app-debug-androidTest.apk)
  --ipa <path>                  Optional signed/unsigned iOS .ipa archive to bind by SHA-256
  --xcframework <path>          Prebuilt SelfwareCore.xcframework directory.
                                If omitted, builds local Rust target(s) + xcframework
  --expected-apk-sha256 <hex>   Fail closed unless tested APK matches 64-hex SHA-256
  --expected-test-apk-sha256 <hex>
                                Fail closed unless tested androidTest APK matches 64-hex SHA-256
  --expected-ipa-sha256 <hex>   Fail closed unless provided .ipa matches 64-hex SHA-256
  --expected-xcframework-sha256 <hex>
                                Fail closed unless staged SelfwareCore.xcframework tree matches SHA-256
  --artifacts-dir <dir>         Directory for screenshots, logs, and reports
                                (default: ./target/mobile-validation-artifacts)
  --keep-emulators              Keep simulators/emulators booted by this script running on exit
  --keep-xcodeproj              Keep generated SelfwareSubstrate.xcodeproj when none pre-existed
  --strict, --fail-on-skip      Fail non-zero if any stage is SKIP or PASS_COUNT == 0 (default)
  --report-only                 Emit reports even with skipped stages, exiting non-zero (exit 2) on SKIP/0 PASS
  -h, --help                    Show this help text and exit 0

Examples:
  # Run full suite on local simulators (macOS)
  ./scripts/mobile_simulator_validation.sh --all

  # Validate on a real USB-connected iPhone
  ./scripts/mobile_simulator_validation.sh --ios --ios-udid <IPHONE_UDID>

  # Validate a CI-built APK on a real USB-connected Android phone
  ./scripts/mobile_simulator_validation.sh --android \
      --android-serial <ADB_SERIAL> \
      --apk selfware-substrate-arm64-debug.apk

  # Validate a CI-built APK on TestAVD and keep the emulator window open
  ./scripts/mobile_simulator_validation.sh --android \
      --android-serial avd:TestAVD \
      --apk selfware-substrate-arm64-debug.apk \
      --keep-emulators
EOF
}

abs_path() {
    python3 -c 'import os, sys; print(os.path.abspath(sys.argv[1]))' "$1"
}

require_arg_value() {
    local flag="$1"
    local remaining="$2"
    if [[ "${remaining}" -lt 2 ]]; then
        echo "Error: ${flag} requires a value." >&2
        usage >&2
        exit 2
    fi
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --all)
            RUN_RUST=1
            RUN_MACOS=1
            RUN_IOS=1
            RUN_ANDROID=1
            EXPLICIT_SELECTION=1
            shift
            ;;
        --rust)
            RUN_RUST=1
            EXPLICIT_SELECTION=1
            shift
            ;;
        --macos)
            RUN_MACOS=1
            EXPLICIT_SELECTION=1
            shift
            ;;
        --ios)
            RUN_IOS=1
            EXPLICIT_SELECTION=1
            shift
            ;;
        --android)
            RUN_ANDROID=1
            EXPLICIT_SELECTION=1
            shift
            ;;
        --ios-udid)
            require_arg_value "$1" "$#"
            IOS_UDID_ARG="$2"
            shift 2
            ;;
        --android-serial)
            require_arg_value "$1" "$#"
            ANDROID_SERIAL_ARG="$2"
            shift 2
            ;;
        --apk)
            require_arg_value "$1" "$#"
            EXPLICIT_APK=1
            APK_RAW_ARG="$2"
            shift 2
            ;;
        --test-apk)
            require_arg_value "$1" "$#"
            EXPLICIT_TEST_APK=1
            TEST_APK_RAW_ARG="$2"
            shift 2
            ;;
        --ipa)
            require_arg_value "$1" "$#"
            IPA_PATH_ARG="$(abs_path "$2")"
            shift 2
            ;;
        --xcframework)
            require_arg_value "$1" "$#"
            XCFRAMEWORK_PATH_ARG="$(abs_path "$2")"
            shift 2
            ;;
        --expected-apk-sha256)
            require_arg_value "$1" "$#"
            EXPECTED_APK_SHA256="$2"
            shift 2
            ;;
        --expected-test-apk-sha256)
            require_arg_value "$1" "$#"
            EXPECTED_TEST_APK_SHA256="$2"
            shift 2
            ;;
        --expected-ipa-sha256)
            require_arg_value "$1" "$#"
            EXPECTED_IPA_SHA256="$2"
            shift 2
            ;;
        --expected-xcframework-sha256)
            require_arg_value "$1" "$#"
            EXPECTED_XCFRAMEWORK_SHA256="$2"
            shift 2
            ;;
        --artifacts-dir)
            require_arg_value "$1" "$#"
            ARTIFACTS_DIR="$(abs_path "$2")"
            shift 2
            ;;
        --keep-emulators)
            KEEP_EMULATORS=1
            shift
            ;;
        --keep-xcodeproj)
            KEEP_XCODEPROJ=1
            shift
            ;;
        --strict|--fail-on-skip)
            STRICT_MODE=1
            shift
            ;;
        --report-only)
            REPORT_ONLY=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Error: Unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ "${EXPLICIT_SELECTION}" -eq 0 ]]; then
    RUN_RUST=1
    RUN_MACOS=1
    RUN_IOS=1
    RUN_ANDROID=1
fi

if ! command -v python3 >/dev/null 2>&1; then
    echo "Error: python3 is required by scripts/mobile_simulator_validation.sh." >&2
    exit 1
fi

# ---- Explicit APK Fail-Closed Pre-Flight & SHA-256 Pinning ------------------
# Validates an explicit `--apk` / `--test-apk` path BEFORE any stages run:
#   - Rejects empty paths, `..` traversal segments, missing/unreadable/0-byte files,
#     symlinked files, and symlinked parent directories escaping expected paths
#     (allowing only standard macOS `/var`, `/tmp`, `/etc` root firmlinks).
#   - Computes FD-bound `O_NOFOLLOW` SHA-256 and cross-verifies `shasum -a 256`
#     when available on PATH.
validate_and_hash_explicit_apk() {
    local raw_input="$1"
    local expected_hex="${2:-}"
    local flag_label="${3:---apk}"
    local py_out resolved_path py_sha shasum_out shasum_hex

    if [[ -z "${raw_input}" ]]; then
        echo "Error: explicit ${flag_label} path must not be empty (fail-closed)." >&2
        return 1
    fi

    py_out="$(python3 - "${raw_input}" "${expected_hex}" "${flag_label}" <<'PY'
import hashlib, os, pathlib, re, stat, sys

raw_input, expected_raw, flag_label = sys.argv[1], sys.argv[2].strip().lower(), sys.argv[3]
if expected_raw and (not re.match(r"^[0-9a-f]{64}$", expected_raw) or expected_raw == ("0" * 64)):
    print(f"Error: invalid expected SHA-256 digest for {flag_label}: {expected_raw}", file=sys.stderr)
    sys.exit(2)

raw_path = pathlib.Path(raw_input)
if ".." in raw_path.parts:
    print(f"Error: refusing {flag_label} path containing '..' traversal: {raw_input}", file=sys.stderr)
    sys.exit(1)

if raw_path.is_absolute():
    anchor = pathlib.Path(raw_path.anchor or "/")
    rel_parts = list(raw_path.parts[1:])
else:
    cwd_path = pathlib.Path(os.getcwd())
    anchor = pathlib.Path(cwd_path.anchor or "/")
    rel_parts = list(cwd_path.parts[1:]) + [pt for pt in raw_path.parts if pt not in ("", ".")]

firmlink_targets = {
    "/var": ("private/var", "/private/var"),
    "/tmp": ("private/tmp", "/private/tmp"),
    "/etc": ("private/etc", "/private/etc"),
}

cur = anchor
for idx, part in enumerate(rel_parts):
    cur = cur / part
    is_leaf = idx == (len(rel_parts) - 1)
    try:
        st = os.lstat(cur)
    except FileNotFoundError:
        print(f"Error: explicit {flag_label} path does not exist: {raw_input}", file=sys.stderr)
        sys.exit(1)
    except OSError as exc:
        print(f"Error: explicit {flag_label} path cannot be stat'd ({raw_input}): {exc}", file=sys.stderr)
        sys.exit(1)

    if stat.S_ISLNK(st.st_mode):
        cur_str = os.fspath(cur)
        allowed = firmlink_targets.get(cur_str) if (sys.platform == "darwin" and not is_leaf) else None
        link_target = os.readlink(cur)
        if allowed is None or link_target not in allowed:
            print(
                f"Error: refusing symlink in explicit {flag_label} path ('{cur}' -> '{link_target}') escaping expected paths",
                file=sys.stderr,
            )
            sys.exit(1)

target_abs = os.path.abspath(os.fspath(cur))
real_abs = os.path.realpath(target_abs)
allowed_real = {target_abs}
if sys.platform == "darwin":
    for prefix in ("/var/", "/tmp/", "/etc/"):
        if target_abs.startswith(prefix):
            allowed_real.add("/private" + target_abs)
if real_abs not in allowed_real:
    print(
        f"Error: explicit {flag_label} resolved path '{real_abs}' escapes lexical path '{target_abs}'",
        file=sys.stderr,
    )
    sys.exit(1)

final_st = os.lstat(target_abs)
if stat.S_ISLNK(final_st.st_mode) or not stat.S_ISREG(final_st.st_mode):
    print(f"Error: explicit {flag_label} must be a regular non-symlink file: {target_abs}", file=sys.stderr)
    sys.exit(1)
if not os.access(target_abs, os.R_OK):
    print(f"Error: explicit {flag_label} file is not readable: {target_abs}", file=sys.stderr)
    sys.exit(1)

open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
try:
    fd = os.open(target_abs, open_flags)
except OSError as exc:
    print(f"Error: explicit {flag_label} file could not be opened O_NOFOLLOW ({target_abs}): {exc}", file=sys.stderr)
    sys.exit(1)

h = hashlib.sha256()
total = 0
with os.fdopen(fd, "rb") as fh:
    while True:
        chunk = fh.read(65536)
        if not chunk:
            break
        total += len(chunk)
        h.update(chunk)

if total <= 0:
    print(f"Error: refusing empty 0-byte explicit {flag_label} file: {target_abs}", file=sys.stderr)
    sys.exit(1)

digest = h.hexdigest()
if expected_raw and digest != expected_raw:
    print(
        f"Error: explicit {flag_label} SHA-256 mismatch for {target_abs}: measured {digest} != pinned/expected {expected_raw}",
        file=sys.stderr,
    )
    sys.exit(3)

print(f"{target_abs}|{digest}")
PY
)" || return $?

    IFS='|' read -r resolved_path py_sha <<< "${py_out}"
    if [[ -z "${resolved_path}" ]] || [[ ! "${py_sha}" =~ ^[0-9a-f]{64}$ ]]; then
        echo "Error: internal SHA-256 measurement failure for ${flag_label} (${raw_input})." >&2
        return 1
    fi

    if command -v shasum >/dev/null 2>&1; then
        shasum_out="$(shasum -a 256 -- "${resolved_path}" 2>/dev/null)" || {
            echo "Error: shasum -a 256 failed on explicit ${flag_label} (${resolved_path})." >&2
            return 1
        }
        shasum_hex="$(printf '%s\n' "${shasum_out}" | awk 'NR==1 {print tolower($1)}')"
        if [[ "${shasum_hex}" != "${py_sha}" ]]; then
            echo "Error: shasum -a 256 (${shasum_hex}) disagreed with O_NOFOLLOW digest (${py_sha}) for ${resolved_path} (TOCTOU/tamper refused)." >&2
            return 3
        fi
        if [[ -n "${expected_hex}" ]] && [[ "${shasum_hex}" != "$(printf '%s' "${expected_hex}" | tr '[:upper:]' '[:lower:]')" ]]; then
            echo "Error: shasum -a 256 (${shasum_hex}) mismatched pinned SHA-256 (${expected_hex}) for ${resolved_path}." >&2
            return 3
        fi
    fi

    printf '%s|%s\n' "${resolved_path}" "${py_sha}"
}

if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
    PINNED_APK_INFO="$(validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPECTED_APK_SHA256}" "--apk")" || exit 1
    IFS='|' read -r APK_PATH_ARG EXPLICIT_APK_SHA256 <<< "${PINNED_APK_INFO}"
    EXPECTED_APK_SHA256="${EXPLICIT_APK_SHA256}"
fi

if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
    PINNED_TEST_APK_INFO="$(validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPECTED_TEST_APK_SHA256}" "--test-apk")" || exit 1
    IFS='|' read -r TEST_APK_PATH_ARG EXPLICIT_TEST_APK_SHA256 <<< "${PINNED_TEST_APK_INFO}"
    EXPECTED_TEST_APK_SHA256="${EXPLICIT_TEST_APK_SHA256}"
fi

# ---- Environment Auto-Discovery ---------------------------------------------
path_prepend_if_dir() {
    local dir="$1"
    if [[ -d "${dir}" ]]; then
        case ":${PATH}:" in
            *":${dir}:"*) ;;
            *) export PATH="${dir}:${PATH}" ;;
        esac
    fi
}

path_append_if_dir() {
    local dir="$1"
    if [[ -d "${dir}" ]]; then
        case ":${PATH}:" in
            *":${dir}:"*) ;;
            *) export PATH="${PATH}:${dir}" ;;
        esac
    fi
}

discover_environment() {
    path_append_if_dir "/opt/homebrew/bin"
    path_append_if_dir "${HOME}/.cargo/bin"

    # Auto-discover Xcode DEVELOPER_DIR when Xcode.app exists and current active dir
    # points at CommandLineTools (where xcodebuild -version fails).
    if [[ "$(uname -s)" == "Darwin" ]] && [[ -d "/Applications/Xcode.app/Contents/Developer" ]]; then
        if ! xcodebuild -version >/dev/null 2>&1; then
            export DEVELOPER_DIR="/Applications/Xcode.app/Contents/Developer"
            echo "[env] Auto-discovered DEVELOPER_DIR=${DEVELOPER_DIR}"
        fi
    fi

    # Auto-discover ANDROID_HOME when unset or invalid.
    if [[ -z "${ANDROID_HOME:-}" ]] || [[ ! -d "${ANDROID_HOME}" ]]; then
        local candidate
        for candidate in \
            "/opt/homebrew/share/android-commandlinetools" \
            "${HOME}/Library/Android/sdk" \
            "${ANDROID_SDK_ROOT:-}" \
            "/usr/local/lib/android/sdk"; do
            if [[ -n "${candidate}" ]] && [[ -d "${candidate}" ]]; then
                export ANDROID_HOME="${candidate}"
                export ANDROID_SDK_ROOT="${candidate}"
                echo "[env] Auto-discovered ANDROID_HOME=${ANDROID_HOME}"
                break
            fi
        done
    fi

    if [[ -n "${ANDROID_HOME:-}" ]] && [[ -d "${ANDROID_HOME}" ]]; then
        path_prepend_if_dir "${ANDROID_HOME}/platform-tools"
        path_prepend_if_dir "${ANDROID_HOME}/emulator"
        path_prepend_if_dir "${ANDROID_HOME}/cmdline-tools/latest/bin"

        if [[ -z "${ANDROID_NDK_HOME:-}" ]] && [[ -d "${ANDROID_HOME}/ndk" ]]; then
            local latest_ndk
            latest_ndk="$(find "${ANDROID_HOME}/ndk" -maxdepth 1 -mindepth 1 -type d 2>/dev/null | sort | tail -n 1 || true)"
            if [[ -n "${latest_ndk}" ]]; then
                export ANDROID_NDK_HOME="${latest_ndk}"
                echo "[env] Auto-discovered ANDROID_NDK_HOME=${ANDROID_NDK_HOME}"
            fi
        fi
    fi
}

# ---- Scratch / Cleanup Tracking ---------------------------------------------
WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-mobile-val-XXXXXX")"
BACKUP_TMP_DIR="${WORK_DIR}/staged-backups"
mkdir -p "${BACKUP_TMP_DIR}"
RESULTS_JSONL="${WORK_DIR}/results.jsonl"
: > "${RESULTS_JSONL}"

mkdir -p "${ARTIFACTS_DIR}" "${ARTIFACTS_DIR}/logs"
LOGS_DIR="${ARTIFACTS_DIR}/logs"

CREATED_MACOS_SWIFT_BUILD=0
CREATED_IOS_FRAMEWORKS_DIR=0
CREATED_IOS_XCFRAMEWORK=0
CREATED_IOS_XCODEPROJ=0
IOS_XCODEPROJ_GENERATED_OK=0
STAGING_IOS_XCFRAMEWORK_TMP=""
PREV_IOS_XCFRAMEWORK_BACKUP=""
PREV_IOS_XCODEPROJ_BACKUP=""
CREATED_ANDROID_JNI_DIR=0
CREATED_ANDROID_JNI_ARM64_DIR=0
CREATED_ANDROID_SO=0
CREATED_ANDROID_JNI_SO=0
PREV_ANDROID_SO_BACKUP=""
PREV_ANDROID_JNI_SO_BACKUP=""

STARTED_IOS_SIM_UDID=""
STARTED_ANDROID_EMU_PID=""
STARTED_ANDROID_EMU_SERIAL=""

VALIDATION_SESSION_ID="${SELFWARE_VALIDATION_SESSION_ID:-mobile-val-$(date -u +%Y%m%dT%H%M%SZ)-$$}"
VALIDATION_BUILD_ID="${SELFWARE_VALIDATION_BUILD_ID:-${GITHUB_RUN_ID:-local-${VALIDATION_SESSION_ID}}}"
SELECTED_IOS_KIND=""
SELECTED_IOS_UDID=""
SELECTED_ANDROID_SERIAL=""

PASS_COUNT=0
FAIL_COUNT=0
SKIP_COUNT=0

MEASURED_XCFW_JSON=""
MEASURED_IPA_JSON=""
MEASURED_APK_JSON=""
MEASURED_TEST_APK_JSON=""

restore_ios_staged_artifacts() {
    local force_restore="${1:-0}"
    local app_dir="${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp"
    local frameworks_dir="${app_dir}/Frameworks"
    local staged_xcfw="${frameworks_dir}/SelfwareCore.xcframework"
    local xcodeproj="${app_dir}/SelfwareSubstrate.xcodeproj"

    if [[ -n "${STAGING_IOS_XCFRAMEWORK_TMP}" ]]; then
        rm -rf "${STAGING_IOS_XCFRAMEWORK_TMP}"
        STAGING_IOS_XCFRAMEWORK_TMP=""
    fi
    if [[ -n "${PREV_IOS_XCFRAMEWORK_BACKUP}" ]] && { [[ -e "${PREV_IOS_XCFRAMEWORK_BACKUP}" ]] || [[ -L "${PREV_IOS_XCFRAMEWORK_BACKUP}" ]]; }; then
        rm -rf "${staged_xcfw}"
        mv "${PREV_IOS_XCFRAMEWORK_BACKUP}" "${staged_xcfw}" 2>/dev/null || true
        PREV_IOS_XCFRAMEWORK_BACKUP=""
    elif [[ "${CREATED_IOS_XCFRAMEWORK}" -eq 1 ]]; then
        rm -rf "${staged_xcfw}"
        CREATED_IOS_XCFRAMEWORK=0
    fi
    if [[ "${CREATED_IOS_FRAMEWORKS_DIR}" -eq 1 ]]; then
        rmdir "${frameworks_dir}" 2>/dev/null || true
        CREATED_IOS_FRAMEWORKS_DIR=0
    fi

    if [[ "${force_restore}" -eq 0 ]] && [[ "${KEEP_XCODEPROJ}" -eq 1 ]] && [[ "${IOS_XCODEPROJ_GENERATED_OK}" -eq 1 ]]; then
        if [[ -n "${PREV_IOS_XCODEPROJ_BACKUP}" ]]; then
            rm -rf "${PREV_IOS_XCODEPROJ_BACKUP}"
            PREV_IOS_XCODEPROJ_BACKUP=""
        fi
        CREATED_IOS_XCODEPROJ=0
    elif [[ -n "${PREV_IOS_XCODEPROJ_BACKUP}" ]] && { [[ -e "${PREV_IOS_XCODEPROJ_BACKUP}" ]] || [[ -L "${PREV_IOS_XCODEPROJ_BACKUP}" ]]; }; then
        rm -rf "${xcodeproj}"
        mv "${PREV_IOS_XCODEPROJ_BACKUP}" "${xcodeproj}" 2>/dev/null || true
        PREV_IOS_XCODEPROJ_BACKUP=""
        CREATED_IOS_XCODEPROJ=0
    elif [[ "${CREATED_IOS_XCODEPROJ}" -eq 1 ]]; then
        rm -rf "${xcodeproj}"
        CREATED_IOS_XCODEPROJ=0
    fi
}

cleanup_staged_artifacts() {
    restore_ios_staged_artifacts 0

    if [[ "${CREATED_MACOS_SWIFT_BUILD}" -eq 1 ]]; then
        rm -rf "${REPO_ROOT}/mobile/ios/SelfwareSubstrate/.build"
        CREATED_MACOS_SWIFT_BUILD=0
    fi

    local android_jni_arm64="${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a"
    local android_core_so="${android_jni_arm64}/libselfware_mobile.so"
    local android_jni_so="${android_jni_arm64}/libselfware_mobile_jni.so"
    if [[ -n "${PREV_ANDROID_SO_BACKUP}" ]] && { [[ -e "${PREV_ANDROID_SO_BACKUP}" ]] || [[ -L "${PREV_ANDROID_SO_BACKUP}" ]]; }; then
        rm -f "${android_core_so}"
        mv "${PREV_ANDROID_SO_BACKUP}" "${android_core_so}" 2>/dev/null || true
        PREV_ANDROID_SO_BACKUP=""
    elif [[ "${CREATED_ANDROID_SO}" -eq 1 ]]; then
        rm -f "${android_core_so}"
        CREATED_ANDROID_SO=0
    fi
    if [[ -n "${PREV_ANDROID_JNI_SO_BACKUP}" ]] && { [[ -e "${PREV_ANDROID_JNI_SO_BACKUP}" ]] || [[ -L "${PREV_ANDROID_JNI_SO_BACKUP}" ]]; }; then
        rm -f "${android_jni_so}"
        mv "${PREV_ANDROID_JNI_SO_BACKUP}" "${android_jni_so}" 2>/dev/null || true
        PREV_ANDROID_JNI_SO_BACKUP=""
    elif [[ "${CREATED_ANDROID_JNI_SO}" -eq 1 ]]; then
        rm -f "${android_jni_so}"
        CREATED_ANDROID_JNI_SO=0
    fi
    if [[ "${CREATED_ANDROID_JNI_ARM64_DIR}" -eq 1 ]]; then
        rmdir "${android_jni_arm64}" 2>/dev/null || true
        CREATED_ANDROID_JNI_ARM64_DIR=0
    fi
    if [[ "${CREATED_ANDROID_JNI_DIR}" -eq 1 ]]; then
        rmdir "${android_jni_arm64}" 2>/dev/null || true
        rmdir "${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/jniLibs" 2>/dev/null || true
        CREATED_ANDROID_JNI_DIR=0
    fi
    if [[ -n "${BACKUP_TMP_DIR}" ]] && [[ -d "${BACKUP_TMP_DIR}" ]]; then
        rm -rf "${BACKUP_TMP_DIR}"
    fi
}

cleanup() {
    local exit_rc=$?
    set +e

    cleanup_staged_artifacts

    if [[ "${KEEP_EMULATORS}" -eq 0 ]]; then
        if [[ -n "${STARTED_IOS_SIM_UDID}" ]]; then
            echo "[cleanup] Shutting down iOS Simulator ${STARTED_IOS_SIM_UDID} started by this run..."
            xcrun simctl shutdown "${STARTED_IOS_SIM_UDID}" >/dev/null 2>&1 || true
        fi
        if [[ -n "${STARTED_ANDROID_EMU_SERIAL}" ]]; then
            echo "[cleanup] Shutting down Android Emulator ${STARTED_ANDROID_EMU_SERIAL} started by this run..."
            adb -s "${STARTED_ANDROID_EMU_SERIAL}" emu kill >/dev/null 2>&1 || true
            sleep 2
        fi
        if [[ -n "${STARTED_ANDROID_EMU_PID}" ]] && kill -0 "${STARTED_ANDROID_EMU_PID}" >/dev/null 2>&1; then
            kill "${STARTED_ANDROID_EMU_PID}" >/dev/null 2>&1 || true
        fi
    else
        if [[ -n "${STARTED_IOS_SIM_UDID}" ]]; then
            echo "[keep-emulators] Leaving iOS Simulator ${STARTED_IOS_SIM_UDID} open."
        fi
        if [[ -n "${STARTED_ANDROID_EMU_SERIAL}" ]]; then
            echo "[keep-emulators] Leaving Android Emulator ${STARTED_ANDROID_EMU_SERIAL} open."
        fi
    fi

    rm -rf "${WORK_DIR}"
    return "${exit_rc}"
}
trap cleanup EXIT INT TERM

# ---- Timing & Structured Stage Logging Helpers ------------------------------
now_ms() {
    python3 -c 'import time; print(time.time_ns() // 1_000_000)'
}

measure_artifact_sha256_json() {
    local target_path="$1"
    local expected_hex="${2:-}"
    python3 - "${target_path}" "${expected_hex}" <<'PY'
import hashlib, json, os, pathlib, re, stat, sys

target_raw, expected_raw = sys.argv[1], sys.argv[2].strip().lower()
if expected_raw and (not re.match(r"^[0-9a-f]{64}$", expected_raw) or expected_raw == ("0" * 64)):
    print(f"invalid expected SHA-256 digest: {expected_raw}", file=sys.stderr)
    sys.exit(2)

p = pathlib.Path(target_raw)
try:
    st = os.lstat(p)
except FileNotFoundError:
    print(f"artifact does not exist: {p}", file=sys.stderr)
    sys.exit(1)
if stat.S_ISLNK(st.st_mode):
    print(f"refusing symlinked artifact: {p}", file=sys.stderr)
    sys.exit(1)

open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
if stat.S_ISREG(st.st_mode):
    h = hashlib.sha256()
    total = 0
    fd = os.open(os.fspath(p), open_flags)
    with os.fdopen(fd, "rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    if total <= 0:
        print(f"refusing empty 0-byte artifact: {p}", file=sys.stderr)
        sys.exit(1)
    digest = h.hexdigest()
    info = {"path": os.fspath(p), "kind": "file", "sha256": digest, "size_bytes": total, "file_count": 1}
elif stat.S_ISDIR(st.st_mode):
    try:
        entries = []
        stack = [p]
        while stack:
            cur = stack.pop()
            for name in sorted(os.listdir(cur)):
                child = cur / name
                cst = os.lstat(child)
                if stat.S_ISLNK(cst.st_mode):
                    raise ValueError(f"refusing symlink inside artifact bundle: {child}")
                if stat.S_ISDIR(cst.st_mode):
                    stack.append(child)
                elif stat.S_ISREG(cst.st_mode):
                    entries.append((child.relative_to(p).as_posix(), child))
                else:
                    raise ValueError(
                        f"refusing non-regular/non-directory entry inside artifact bundle '{p}': {child}"
                    )
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        sys.exit(1)
    entries.sort(key=lambda item: item[0])
    if not entries:
        print(f"artifact bundle directory has 0 regular files: {p}", file=sys.stderr)
        sys.exit(1)
    th = hashlib.sha256()
    th.update(b"SELFWARE_DIR_BUNDLE_SHA256_V1\x00")
    total = 0
    for rel_posix, fp in entries:
        fh_sha = hashlib.sha256()
        fbytes = 0
        fd = os.open(os.fspath(fp), open_flags)
        with os.fdopen(fd, "rb") as fh:
            while True:
                chunk = fh.read(65536)
                if not chunk:
                    break
                fbytes += len(chunk)
                fh_sha.update(chunk)
        if fbytes <= 0:
            print(f"refusing empty 0-byte file inside artifact bundle: {fp}", file=sys.stderr)
            sys.exit(1)
        total += fbytes
        th.update(f"{rel_posix}\0{fbytes}\0{fh_sha.hexdigest()}\n".encode("utf-8"))
    if total <= 0:
        print(f"artifact bundle directory has 0 total bytes: {p}", file=sys.stderr)
        sys.exit(1)
    digest = th.hexdigest()
    info = {
        "path": os.fspath(p),
        "kind": "directory_tree",
        "sha256": digest,
        "size_bytes": total,
        "file_count": len(entries),
    }
else:
    print(f"unsupported artifact file mode: {p}", file=sys.stderr)
    sys.exit(1)

if expected_raw and info["sha256"] != expected_raw:
    print(f"SHA-256 mismatch for {p}: measured {info['sha256']} != expected {expected_raw}", file=sys.stderr)
    sys.exit(3)

print(json.dumps(info))
PY
}

extract_json_sha256() {
    python3 -c 'import json, sys; print(json.loads(sys.argv[1])["sha256"])' "$1"
}

verify_png_file() {
    local png_path="$1"
    local min_bytes="${2:-1025}"
    python3 - "${png_path}" "${min_bytes}" <<'PY'
import os, sys
p = sys.argv[1]
min_bytes = int(sys.argv[2])
if not os.path.isfile(p):
    sys.exit(1)
size = os.path.getsize(p)
if size < min_bytes:
    sys.exit(1)
with open(p, "rb") as f:
    sig = f.read(8)
if sig != b"\x89PNG\r\n\x1a\n":
    sys.exit(1)
print(size)
PY
}

record_result() {
    local stage_id="$1"
    local group="$2"
    local title="$3"
    local status="$4"
    local duration_ms="$5"
    local details="$6"
    local artifact_path="${7:-}"
    local log_path="${8:-}"
    local executed_tests="${9:-0}"
    local passed_tests="${10:-0}"
    local failed_tests="${11:-0}"
    local target_spec="${12:-}"
    local ignored_tests="${13:-0}"

    case "${status}" in
        PASS) PASS_COUNT=$((PASS_COUNT + 1)) ;;
        FAIL) FAIL_COUNT=$((FAIL_COUNT + 1)) ;;
        SKIP) SKIP_COUNT=$((SKIP_COUNT + 1)) ;;
        *)
            echo "Internal error: invalid stage status '${status}'" >&2
            FAIL_COUNT=$((FAIL_COUNT + 1))
            ;;
    esac

    if [[ "${duration_ms}" -lt 0 ]]; then
        duration_ms=0
    fi

    python3 - "${RESULTS_JSONL}" "${stage_id}" "${group}" "${title}" "${status}" "${duration_ms}" "${details}" \
        "${artifact_path}" "${log_path}" "${executed_tests}" "${passed_tests}" "${failed_tests}" \
        "${VALIDATION_SESSION_ID}" "${VALIDATION_BUILD_ID}" "${target_spec}" "${ignored_tests}" <<'PY'
import hashlib, json, os, stat, sys
(
    out_path,
    sid,
    group,
    title,
    status,
    dur,
    details,
    artifact,
    log_path,
    exec_cnt_raw,
    pass_cnt_raw,
    fail_cnt_raw,
    session_id,
    build_id,
    target_spec,
    ignored_cnt_raw,
) = sys.argv[1:]

exec_cnt = int(exec_cnt_raw) if exec_cnt_raw.lstrip("-").isdigit() else 0
pass_cnt = int(pass_cnt_raw) if pass_cnt_raw.lstrip("-").isdigit() else 0
fail_cnt = int(fail_cnt_raw) if fail_cnt_raw.lstrip("-").isdigit() else 0
ignored_cnt = int(ignored_cnt_raw) if ignored_cnt_raw.lstrip("-").isdigit() else 0
if status == "FAIL" and fail_cnt <= 0:
    fail_cnt = 1

log_sha = None
if log_path:
    try:
        lst = os.lstat(log_path)
        if not stat.S_ISLNK(lst.st_mode) and stat.S_ISREG(lst.st_mode) and lst.st_size > 0:
            open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
            fd = os.open(log_path, open_flags)
            with os.fdopen(fd, "rb") as lfh:
                raw_bytes = lfh.read()
            if raw_bytes and raw_bytes.decode("utf-8", errors="replace").strip():
                log_sha = hashlib.sha256(raw_bytes).hexdigest()
    except OSError:
        log_sha = None

row = {
    "id": sid,
    "group": group,
    "title": title,
    "status": status,
    "duration_ms": int(dur),
    "details": details,
    "artifact": artifact or None,
    "log": log_path or None,
    "session_id": session_id or None,
    "build_id": build_id or None,
    "session_log_path": log_path or None,
    "session_log_sha256": log_sha,
    "executed_tests": max(0, exec_cnt),
    "passed_tests": max(0, pass_cnt),
    "failed_tests": max(0, fail_cnt),
    "skipped_tests": 1 if status == "SKIP" else 0,
    "ignored_tests": max(0, ignored_cnt),
}
if ignored_cnt > 0:
    row["ignored_tests_status"] = "IGNORED/UNEXECUTED"
if ":" in target_spec:
    tkind, tval = target_spec.split(":", 1)
    tval = tval.strip()
    if tval:
        if tkind == "simulator":
            row["simulator_udid"] = tval
        elif tkind == "device":
            row["device_udid"] = tval
        elif tkind == "serial":
            row["device_serial"] = tval
with open(out_path, "a", encoding="utf-8") as f:
    f.write(json.dumps(row, ensure_ascii=False) + "\n")
PY

    printf '[%s] (%s) %s — %s ms — %s\n' "${status}" "${stage_id}" "${title}" "${duration_ms}" "${details}"
}

# ---- Stage 1: Rust Core (`--rust`) ------------------------------------------
run_stage_rust() {
    echo ""
    echo "=== [Stage 1] Rust Core (selfware-mobile) ==="
    local t0 t1 dur log_file rc summary
    t0="$(now_ms)"
    log_file="${LOGS_DIR}/rust_core.log"

    if ! command -v cargo >/dev/null 2>&1; then
        t1="$(now_ms)"
        record_result "rust.core" "rust" "Rust Core (cargo test -p selfware-mobile)" \
            "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: cargo not found on PATH)" "" ""
        return 0
    fi

    set +e
    (
        cd "${REPO_ROOT}" && cargo test -p selfware-mobile
    ) >"${log_file}" 2>&1
    rc=$?
    set -e
    t1="$(now_ms)"
    dur="$((t1 - t0))"

    local rust_parsed rust_ok rust_passed rust_failed rust_ignored
    rust_parsed="$(python3 - "${log_file}" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
passed = failed = ignored = suites = 0
for m in re.finditer(r"test result:\s+\w+\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;\s+(\d+)\s+ignored", text):
    suites += 1
    passed += int(m.group(1))
    failed += int(m.group(2))
    ignored += int(m.group(3))
ok = 1 if (suites > 0 and passed > 0 and failed == 0) else 0
ign_desc = f"{ignored} ignored (IGNORED/UNEXECUTED)" if ignored > 0 else "0 ignored"
print(f"{ok}|{passed}|{failed}|{ignored}|{suites} suite(s): {passed} passed, {failed} failed, {ign_desc}")
PY
)"
    IFS='|' read -r rust_ok rust_passed rust_failed rust_ignored summary <<< "${rust_parsed}"

    if [[ "${rc}" -eq 0 ]] && [[ "${rust_ok}" == "1" ]]; then
        record_result "rust.core" "rust" "Rust Core (cargo test -p selfware-mobile)" \
            "PASS" "${dur}" "${summary}" "" "${log_file}" "${rust_passed}" "${rust_passed}" "0" "" "${rust_ignored:-0}"
    elif [[ "${rc}" -eq 0 ]]; then
        record_result "rust.core" "rust" "Rust Core (cargo test -p selfware-mobile)" \
            "FAIL" "${dur}" "Rust unit test count gate failed (${summary}; require suites > 0, passed > 0, failed == 0)" "" "${log_file}" "${rust_passed:-0}" "${rust_passed:-0}" "${rust_failed:-1}" "" "${rust_ignored:-0}"
    else
        grep -E -A 40 '(^failures:|^---- .* stdout ----|FAILED)' "${log_file}" | head -n 120 >&2 || true
        record_result "rust.core" "rust" "Rust Core (cargo test -p selfware-mobile)" \
            "FAIL" "${dur}" "cargo test exited ${rc} (${summary})" "" "${log_file}" "$(( ${rust_passed:-0} + ${rust_failed:-0} ))" "${rust_passed:-0}" "${rust_failed:-1}" "" "${rust_ignored:-0}"
    fi
}

# ---- Stage 2: macOS Native SwiftUI Preview (`--macos`) ----------------------
run_stage_macos() {
    echo ""
    echo "=== [Stage 2] macOS Native SwiftUI Preview (Metal + libselfware_mobile.a) ==="
    local t0 t1 dur log_file rc bin_path link_summary
    t0="$(now_ms)"
    log_file="${LOGS_DIR}/macos_preview.log"

    if [[ "$(uname -s)" != "Darwin" ]]; then
        t1="$(now_ms)"
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: Darwin/macOS host required)" "" ""
        return 0
    fi

    if ! command -v swift >/dev/null 2>&1 || ! command -v cargo >/dev/null 2>&1; then
        t1="$(now_ms)"
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: swift and cargo are required)" "" ""
        return 0
    fi

    if [[ ! -d "${REPO_ROOT}/mobile/ios/SelfwareSubstrate/.build" ]]; then
        CREATED_MACOS_SWIFT_BUILD=1
    fi

    set +e
    (cd "${REPO_ROOT}" && bash mobile/ios/run_macos_preview.sh --build-only) >"${log_file}" 2>&1
    rc=$?
    set -e

    if [[ "${rc}" -ne 0 ]]; then
        if [[ "${CREATED_MACOS_SWIFT_BUILD}" -eq 1 ]]; then
            rm -rf "${REPO_ROOT}/mobile/ios/SelfwareSubstrate/.build"
            CREATED_MACOS_SWIFT_BUILD=0
        fi
        t1="$(now_ms)"
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "FAIL" "$((t1 - t0))" "run_macos_preview.sh --build-only exited ${rc}" "" "${log_file}"
        return 0
    fi

    bin_path="$(python3 - "${log_file}" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
m = re.search(r"Build verified:\s*(.+)", text)
print(m.group(1).strip() if m else "")
PY
)"

    link_summary=""
    if [[ -n "${bin_path}" ]] && [[ -x "${bin_path}" ]]; then
        local otool_out has_metal has_dyn_rust has_static_sym
        otool_out="$(otool -L "${bin_path}" 2>&1 || true)"
        has_metal=0
        has_dyn_rust=0
        has_static_sym=0
        if printf '%s\n' "${otool_out}" | grep -F "Metal.framework" >/dev/null; then
            has_metal=1
        fi
        if printf '%s\n' "${otool_out}" | grep -F "libselfware_mobile" >/dev/null; then
            has_dyn_rust=1
        fi
        if nm -g "${bin_path}" 2>/dev/null | grep -F "sw_mobile_init" >/dev/null; then
            has_static_sym=1
        fi

        if [[ "${has_metal}" -eq 1 ]] && [[ "${has_dyn_rust}" -eq 0 ]] && [[ "${has_static_sym}" -eq 1 ]]; then
            link_summary="Static libselfware_mobile.a (sw_mobile_init linked) + Metal.framework verified; cleaned .build/"
        else
            link_summary="Link check mismatch (metal=${has_metal}, dyn_rust=${has_dyn_rust}, sw_mobile_init=${has_static_sym})"
            rc=1
        fi
    else
        link_summary="Built binary path missing from run_macos_preview.sh output"
        rc=1
    fi

    # Always clean SwiftPM .build/ directory so working tree stays clean.
    if [[ "${CREATED_MACOS_SWIFT_BUILD}" -eq 1 ]]; then
        rm -rf "${REPO_ROOT}/mobile/ios/SelfwareSubstrate/.build"
        CREATED_MACOS_SWIFT_BUILD=0
    fi

    t1="$(now_ms)"
    dur="$((t1 - t0))"
    echo "[macos.preview] ${link_summary}" >> "${log_file}"
    if [[ "${rc}" -eq 0 ]]; then
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "PASS" "${dur}" "${link_summary}" "" "${log_file}" "3" "3" "0"
    else
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "FAIL" "${dur}" "${link_summary}" "" "${log_file}" "3" "0" "1"
    fi
}

# ---- Stage 3: iOS Simulator / Physical Device (`--ios`) ---------------------
resolve_ios_target() {
    # Outputs: "<kind>|<udid>|<name>|<already_booted>" on stdout, or empty if unavailable.
    local requested="$1"
    python3 - "${requested}" <<'PY'
import json, re, subprocess, sys

requested = sys.argv[1]
try:
    raw = subprocess.check_output(
        ["xcrun", "simctl", "list", "devices", "available", "-j"],
        stderr=subprocess.DEVNULL,
        text=True,
    )
    data = json.loads(raw)
except Exception:
    sys.exit(0)

sim_candidates = []
for runtime, devices in data.get("devices", {}).items():
    m = re.search(r"SimRuntime\.iOS-(\d+)-(\d+)", runtime)
    ver = (int(m.group(1)), int(m.group(2))) if m else (0, 0)
    is_ios_runtime = bool(m) and ver[0] >= 17
    for d in devices:
        if not d.get("isAvailable", False):
            continue
        udid = d.get("udid", "")
        name = d.get("name", "")
        state = d.get("state", "Shutdown")
        booted = "1" if state == "Booted" else "0"

        if requested != "auto" and udid == requested:
            if bool(m) and ver[0] < 17:
                sys.exit(0)
            print(f"simulator|{udid}|{name}|{booted}")
            sys.exit(0)

        if is_ios_runtime and ("iPhone" in name or "iPhone" in d.get("deviceTypeIdentifier", "")):
            is_booted = 1 if state == "Booted" else 0
            is_preferred = 1 if name == "iPhone 17 Pro" else 0
            is_pro = 1 if "Pro" in name else 0
            num_m = re.search(r"iPhone\s+(\d+)", name)
            gen = int(num_m.group(1)) if num_m else 0
            sim_candidates.append((is_booted, is_preferred, ver, gen, is_pro, name, udid, booted))

if requested == "auto":
    if sim_candidates:
        sim_candidates.sort(reverse=True)
        top = sim_candidates[0]
        print(f"simulator|{top[6]}|{top[5]}|{top[7]}")
    sys.exit(0)

# Requested explicit UDID was not a simulator: check attached physical iOS devices.
try:
    out = subprocess.check_output(
        ["xcrun", "xctrace", "list", "devices"],
        stderr=subprocess.DEVNULL,
        text=True,
    )
    in_devices = False
    for line in out.splitlines():
        if line.strip() == "== Devices ==":
            in_devices = True
            continue
        if line.strip().startswith("== ") and in_devices:
            break
        if in_devices and f"({requested})" in line:
            dev_name = line.split("(")[0].strip()
            print(f"device|{requested}|{dev_name}|1")
            sys.exit(0)
except Exception:
    pass
PY
}

run_stage_ios() {
    echo ""
    echo "=== [Stage 3] iOS Simulator / Physical Device (S1-S3) ==="

    if [[ "$(uname -s)" != "Darwin" ]]; then
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "SKIP" "0" "SKIP (tool/device absent: macOS + Xcode required)" "" ""
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (tool/device absent: macOS + Xcode required)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (tool/device absent: macOS + Xcode required)" "" ""
        return 0
    fi

    if ! xcodebuild -version >/dev/null 2>&1 || ! xcrun simctl help >/dev/null 2>&1; then
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "SKIP" "0" "SKIP (tool/device absent: full Xcode + simctl unavailable)" "" ""
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (tool/device absent: full Xcode + simctl unavailable)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (tool/device absent: full Xcode + simctl unavailable)" "" ""
        return 0
    fi

    if ! command -v xcodegen >/dev/null 2>&1; then
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "SKIP" "0" "SKIP (tool/device absent: xcodegen not found; install with 'brew install xcodegen')" "" ""
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (tool/device absent: xcodegen required by S1)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (tool/device absent: xcodegen required by S1)" "" ""
        return 0
    fi

    # Resolve target simulator or physical iPhone.
    local resolved ios_kind ios_udid ios_name ios_already_booted
    resolved="$(resolve_ios_target "${IOS_UDID_ARG}")"
    if [[ -z "${resolved}" ]]; then
        if [[ "${IOS_UDID_ARG}" == "auto" ]]; then
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "SKIP" "0" "SKIP (tool/device absent: no available iPhone Simulator found)" "" ""
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (tool/device absent: no available iPhone Simulator found)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (tool/device absent: no available iPhone Simulator found)" "" ""
        else
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "0" "Requested --ios-udid '${IOS_UDID_ARG}' not found in simulators or attached USB devices" "" ""
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS target resolution failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS target resolution failure)" "" ""
        fi
        return 0
    fi

    IFS='|' read -r ios_kind ios_udid ios_name ios_already_booted <<< "${resolved}"
    SELECTED_IOS_KIND="${ios_kind}"
    SELECTED_IOS_UDID="${ios_udid}"
    echo "[ios] Selected ${ios_kind}: ${ios_name} (${ios_udid})"

    # ---- iOS S1: Build or stage SelfwareCore.xcframework + XcodeGen ---------
    local t0 t1 dur s1_log xcfw_src rc
    t0="$(now_ms)"
    s1_log="${LOGS_DIR}/ios_s1_xcframework_xcodegen.log"
    : > "${s1_log}"

    if [[ -n "${XCFRAMEWORK_PATH_ARG}" ]]; then
        if [[ ! -d "${XCFRAMEWORK_PATH_ARG}" ]] || [[ ! -f "${XCFRAMEWORK_PATH_ARG}/Info.plist" ]]; then
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "$((t1 - t0))" "Invalid --xcframework path: ${XCFRAMEWORK_PATH_ARG}" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi
        xcfw_src="${XCFRAMEWORK_PATH_ARG}"
        echo "[ios.s1] Using prebuilt xcframework: ${xcfw_src}" >> "${s1_log}"
    else
        local rust_target
        if [[ "${ios_kind}" == "device" ]]; then
            rust_target="aarch64-apple-ios"
        else
            rust_target="aarch64-apple-ios-sim"
        fi

        if ! command -v cargo >/dev/null 2>&1 || ! command -v rustup >/dev/null 2>&1; then
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: cargo/rustup missing and no --xcframework provided)" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 skip)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 skip)" "" ""
            return 0
        fi

        if ! rustup target list --installed 2>/dev/null | grep -Fx "${rust_target}" >/dev/null; then
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: rust target ${rust_target} not installed; run 'rustup target add ${rust_target}' or pass --xcframework)" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 skip)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 skip)" "" ""
            return 0
        fi

        local headers_dir="${WORK_DIR}/ios-headers"
        local cargo_target_dir
        if [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
            cargo_target_dir="$(abs_path "${CARGO_TARGET_DIR}")"
        else
            cargo_target_dir="${REPO_ROOT}/target"
        fi
        xcfw_src="${WORK_DIR}/SelfwareCore.xcframework"
        mkdir -p "${headers_dir}"
        cp "${REPO_ROOT}/crates/selfware-mobile/include/selfware_mobile.h" "${headers_dir}/selfware_mobile.h"
        cat <<'EOF' > "${headers_dir}/module.modulemap"
module CSelfwareMobile {
    header "selfware_mobile.h"
    export *
}
EOF

        local static_lib="${cargo_target_dir}/${rust_target}/release/libselfware_mobile.a"
        local cargo_rc=0
        local archive_ok=0
        set +e
        (
            set -euo pipefail
            cd "${REPO_ROOT}"
            CARGO_PROFILE_RELEASE_LTO="false" CARGO_TARGET_DIR="${cargo_target_dir}" cargo rustc --release -p selfware-mobile --target "${rust_target}" --lib --crate-type staticlib
        ) >>"${s1_log}" 2>&1
        cargo_rc=$?
        set -e

        if [[ "${cargo_rc}" -eq 0 ]] && [[ -f "${static_lib}" ]] && [[ ! -L "${static_lib}" ]] && [[ -s "${static_lib}" ]]; then
            if python3 - "${static_lib}" "${REPO_ROOT}/crates/selfware-mobile" <<'PY' >>"${s1_log}" 2>&1
import os, sys
lib_path, crate_dir = sys.argv[1], sys.argv[2]
lib_mtime = os.stat(lib_path).st_mtime_ns
newest_src = 0
for rel in ("Cargo.toml", "include", "src"):
    root = os.path.join(crate_dir, rel)
    if os.path.isfile(root):
        newest_src = max(newest_src, os.stat(root).st_mtime_ns)
    elif os.path.isdir(root):
        for dirpath, _, filenames in os.walk(root):
            for fn in filenames:
                fp = os.path.join(dirpath, fn)
                if os.path.isfile(fp):
                    newest_src = max(newest_src, os.stat(fp).st_mtime_ns)
if newest_src > 0 and lib_mtime + 1_000_000_000 < newest_src:
    print(f"[ios.s1] stale static archive detected: {lib_path} older than {crate_dir} sources", file=sys.stderr)
    sys.exit(1)
PY
            then
                archive_ok=1
            fi
        fi

        if [[ "${cargo_rc}" -ne 0 ]] || [[ "${archive_ok}" -ne 1 ]]; then
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "$((t1 - t0))" "Failed building ${rust_target} static archive libselfware_mobile.a (cargo_rc=${cargo_rc}, archive_ok=${archive_ok})" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi

        rm -rf "${xcfw_src}"
        set +e
        xcodebuild -create-xcframework \
            -library "${static_lib}" \
            -headers "${headers_dir}" \
            -output "${xcfw_src}" >>"${s1_log}" 2>&1
        rc=$?
        set -e

        if [[ "${rc}" -ne 0 ]] || [[ ! -d "${xcfw_src}" ]] || [[ ! -f "${xcfw_src}/Info.plist" ]]; then
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "$((t1 - t0))" "Failed packaging SelfwareCore.xcframework from ${rust_target} (rc=${rc})" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi
    fi

    # Stage into mobile/ios/SelfwareSubstrateApp/Frameworks/ atomically and run XcodeGen (restored/cleaned via trap).
    local app_dir="${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp"
    local frameworks_dir="${app_dir}/Frameworks"
    local staged_xcfw="${frameworks_dir}/SelfwareCore.xcframework"
    local xcodeproj="${app_dir}/SelfwareSubstrate.xcodeproj"
    local had_preexisting_xcfw=0
    local had_preexisting_xcodeproj=0

    if [[ ! -d "${frameworks_dir}" ]]; then
        CREATED_IOS_FRAMEWORKS_DIR=1
    fi
    if [[ -e "${staged_xcfw}" ]] || [[ -L "${staged_xcfw}" ]]; then
        had_preexisting_xcfw=1
    else
        CREATED_IOS_XCFRAMEWORK=1
    fi
    if [[ -e "${xcodeproj}" ]] || [[ -L "${xcodeproj}" ]]; then
        had_preexisting_xcodeproj=1
    else
        CREATED_IOS_XCODEPROJ=1
    fi

    STAGING_IOS_XCFRAMEWORK_TMP="${frameworks_dir}/.SelfwareCore.xcframework.staging.$$"
    local stage_rc=0
    set +e
    (
        set -euo pipefail
        mkdir -p "${frameworks_dir}"
        rm -rf "${STAGING_IOS_XCFRAMEWORK_TMP}"
        cp -R "${xcfw_src}" "${STAGING_IOS_XCFRAMEWORK_TMP}"
    ) >>"${s1_log}" 2>&1
    stage_rc=$?
    set -e

    if [[ "${stage_rc}" -ne 0 ]] || [[ ! -d "${STAGING_IOS_XCFRAMEWORK_TMP}" ]] || [[ ! -f "${STAGING_IOS_XCFRAMEWORK_TMP}/Info.plist" ]]; then
        rm -rf "${STAGING_IOS_XCFRAMEWORK_TMP}"
        STAGING_IOS_XCFRAMEWORK_TMP=""
        if [[ "${CREATED_IOS_FRAMEWORKS_DIR}" -eq 1 ]]; then
            rmdir "${frameworks_dir}" 2>/dev/null || true
            CREATED_IOS_FRAMEWORKS_DIR=0
        fi
        CREATED_IOS_XCFRAMEWORK=0
        CREATED_IOS_XCODEPROJ=0
        t1="$(now_ms)"
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "FAIL" "$((t1 - t0))" "Failed staging SelfwareCore.xcframework into temporary sibling path (rc=${stage_rc})" "" "${s1_log}"
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        return 0
    fi

    local swap_ok=1
    mkdir -p "${BACKUP_TMP_DIR}"
    if [[ "${had_preexisting_xcfw}" -eq 1 ]]; then
        local backup_xcfw="${BACKUP_TMP_DIR}/SelfwareCore.xcframework.prev.$$"
        rm -rf "${backup_xcfw}"
        if mv "${staged_xcfw}" "${backup_xcfw}" >>"${s1_log}" 2>&1; then
            PREV_IOS_XCFRAMEWORK_BACKUP="${backup_xcfw}"
        else
            swap_ok=0
        fi
    fi

    if [[ "${swap_ok}" -eq 1 ]]; then
        if mv "${STAGING_IOS_XCFRAMEWORK_TMP}" "${staged_xcfw}" >>"${s1_log}" 2>&1; then
            STAGING_IOS_XCFRAMEWORK_TMP=""
        else
            swap_ok=0
            if [[ -n "${PREV_IOS_XCFRAMEWORK_BACKUP}" ]] && { [[ -e "${PREV_IOS_XCFRAMEWORK_BACKUP}" ]] || [[ -L "${PREV_IOS_XCFRAMEWORK_BACKUP}" ]]; }; then
                mv "${PREV_IOS_XCFRAMEWORK_BACKUP}" "${staged_xcfw}" >>"${s1_log}" 2>&1 || true
                PREV_IOS_XCFRAMEWORK_BACKUP=""
            fi
        fi
    fi

    if [[ "${swap_ok}" -ne 1 ]] || [[ ! -d "${staged_xcfw}" ]] || [[ ! -f "${staged_xcfw}/Info.plist" ]]; then
        CREATED_IOS_XCODEPROJ=0
        restore_ios_staged_artifacts 1
        t1="$(now_ms)"
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "FAIL" "$((t1 - t0))" "Failed atomically swapping staged SelfwareCore.xcframework into Frameworks/" "" "${s1_log}"
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        return 0
    fi

    if [[ "${had_preexisting_xcodeproj}" -eq 1 ]]; then
        local backup_xcodeproj="${BACKUP_TMP_DIR}/SelfwareSubstrate.xcodeproj.prev.$$"
        rm -rf "${backup_xcodeproj}"
        if mv "${xcodeproj}" "${backup_xcodeproj}" >>"${s1_log}" 2>&1; then
            PREV_IOS_XCODEPROJ_BACKUP="${backup_xcodeproj}"
        else
            restore_ios_staged_artifacts 1
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "$((t1 - t0))" "Failed backing up pre-existing SelfwareSubstrate.xcodeproj before XcodeGen (fail-closed)" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi
    fi

    set +e
    xcodegen generate \
        --spec "${app_dir}/project.yml" \
        --project "${app_dir}" >>"${s1_log}" 2>&1
    rc=$?
    set -e
    t1="$(now_ms)"
    dur="$((t1 - t0))"

    if [[ "${rc}" -ne 0 ]] || [[ ! -f "${xcodeproj}/project.pbxproj" ]] || [[ ! -d "${staged_xcfw}" ]] || [[ ! -f "${staged_xcfw}/Info.plist" ]]; then
        rm -rf "${xcodeproj}"
        restore_ios_staged_artifacts 1
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "FAIL" "${dur}" "XcodeGen project generation or staged SelfwareCore.xcframework verification failed (rc=${rc})" "" "${s1_log}"
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        return 0
    fi
    IOS_XCODEPROJ_GENERATED_OK=1

    local xcfw_sha="" ipa_note="" ios_s1_checks=2
    set +e
    MEASURED_XCFW_JSON="$(measure_artifact_sha256_json "${staged_xcfw}" "${EXPECTED_XCFRAMEWORK_SHA256}" 2>>"${s1_log}")"
    rc=$?
    set -e
    if [[ "${rc}" -ne 0 ]] || [[ -z "${MEASURED_XCFW_JSON}" ]]; then
        MEASURED_XCFW_JSON=""
        restore_ios_staged_artifacts 1
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "FAIL" "${dur}" "SelfwareCore.xcframework SHA-256 verification failed or mismatched --expected-xcframework-sha256 (rc=${rc})" "" "${s1_log}"
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        return 0
    fi
    xcfw_sha="$(extract_json_sha256 "${MEASURED_XCFW_JSON}")"

    if [[ -n "${IPA_PATH_ARG}" ]] || [[ -n "${EXPECTED_IPA_SHA256}" ]]; then
        if [[ -z "${IPA_PATH_ARG}" ]]; then
            restore_ios_staged_artifacts 1
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "${dur}" "--expected-ipa-sha256 was set without --ipa <path>" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi
        set +e
        MEASURED_IPA_JSON="$(measure_artifact_sha256_json "${IPA_PATH_ARG}" "${EXPECTED_IPA_SHA256}" 2>>"${s1_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${MEASURED_IPA_JSON}" ]]; then
            MEASURED_IPA_JSON=""
            restore_ios_staged_artifacts 1
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "${dur}" "iOS .ipa SHA-256 verification failed or mismatched --expected-ipa-sha256 (rc=${rc})" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi
        ipa_note="; ipa_sha256=$(extract_json_sha256 "${MEASURED_IPA_JSON}")"
        ios_s1_checks=3
    fi

    echo "[ios.s1] PASS: Staged SelfwareCore.xcframework sha256=${xcfw_sha}${ipa_note}" >> "${s1_log}"
    record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
        "PASS" "${dur}" "Staged SelfwareCore.xcframework (sha256=${xcfw_sha}${ipa_note}) & generated SelfwareSubstrate.xcodeproj (${ios_kind}: ${ios_name})" \
        "" "${s1_log}" "${ios_s1_checks}" "${ios_s1_checks}" "0" "${ios_kind}:${ios_udid}"

    # ---- iOS S2: Boot Simulator + xcodebuild test (SelfwareSubstrateTests) --
    t0="$(now_ms)"
    local s2_log="${LOGS_DIR}/ios_s2_xcodebuild_test.log"
    local derived_data="${WORK_DIR}/ios-derived-data"
    local destination
    : > "${s2_log}"

    if [[ "${ios_kind}" == "simulator" ]]; then
        destination="platform=iOS Simulator,id=${ios_udid}"
        if [[ "${ios_already_booted}" == "0" ]]; then
            set +e
            xcrun simctl boot "${ios_udid}" >>"${s2_log}" 2>&1
            rc=$?
            set -e
            # Ignore rc=149 ("Unable to boot device in current state: Booted").
            if [[ "${rc}" -eq 0 ]]; then
                STARTED_IOS_SIM_UDID="${ios_udid}"
            fi
        fi
        set +e
        xcrun simctl bootstatus "${ios_udid}" -b >>"${s2_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "FAIL" "$((t1 - t0))" "Failed booting iOS Simulator ${ios_name} (${ios_udid}) (rc=${rc})" "" "${s2_log}"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S2 simulator boot failure)" "" ""
            return 0
        fi
    else
        destination="platform=iOS,id=${ios_udid}"
    fi

    # Check if SelfwareSubstrateTests and SelfwareSubstrateUITests are configured in the generated Xcode project.
    local targets_pair has_test_target has_ui_test_target
    targets_pair="$(python3 - "${xcodeproj}" <<'PY'
import json, subprocess, sys
try:
    raw = subprocess.check_output(
        ["xcodebuild", "-project", sys.argv[1], "-list", "-json"],
        stderr=subprocess.DEVNULL,
        text=True,
    )
    info = json.loads(raw)
    targets = info.get("project", {}).get("targets", [])
    has_unit = "1" if "SelfwareSubstrateTests" in targets else "0"
    has_ui = "1" if "SelfwareSubstrateUITests" in targets else "0"
    print(f"{has_unit}|{has_ui}")
except Exception:
    print("0|0")
PY
)"
    IFS='|' read -r has_test_target has_ui_test_target <<< "${targets_pair}"

    local signing_args
    if [[ "${ios_kind}" == "simulator" ]]; then
        signing_args=("CODE_SIGNING_ALLOWED=NO" "CODE_SIGNING_REQUIRED=NO")
    else
        if [[ -n "${IOS_DEVELOPMENT_TEAM:-}" ]]; then
            signing_args=("DEVELOPMENT_TEAM=${IOS_DEVELOPMENT_TEAM}")
        else
            signing_args=()
        fi
    fi

    local s2_ok=0
    if [[ "${has_test_target}" == "1" ]]; then
        local only_testing_args target_label
        only_testing_args=("-only-testing:SelfwareSubstrateTests")
        target_label="SelfwareSubstrateTests"
        if [[ "${has_ui_test_target}" == "1" ]]; then
            only_testing_args+=("-only-testing:SelfwareSubstrateUITests")
            target_label="SelfwareSubstrateTests + SelfwareSubstrateUITests"
        fi
        set +e
        if [[ "${#signing_args[@]}" -gt 0 ]]; then
            xcodebuild test \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" \
                "${only_testing_args[@]}" \
                "${signing_args[@]}" >>"${s2_log}" 2>&1
        else
            xcodebuild test \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" \
                "${only_testing_args[@]}" >>"${s2_log}" 2>&1
        fi
        rc=$?
        set -e
        t1="$(now_ms)"
        dur="$((t1 - t0))"

        local xctest_parsed xctest_ok xctest_total xctest_fails xctest_summary
        xctest_parsed="$(python3 - "${s2_log}" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()

xctest_bundle_suites = re.findall(
    r"Test Suite '([^']+\.xctest)' (passed|failed)[^\n]*\n\s*Executed\s+(\d+)\s+tests?,\s+with\s+(\d+)\s+failures?",
    text,
)
bundle_matches = re.findall(
    r"Test Suite '(?:All|Selected) tests' (?:passed|failed)[^\n]*\n\s*Executed\s+(\d+)\s+tests?,\s+with\s+(\d+)\s+failures?",
    text,
)
all_matches = re.findall(r"Executed\s+(\d+)\s+tests?,\s+with\s+(\d+)\s+failures?", text)
swift_testing_matches = re.findall(
    r"Test run with\s+(\d+)\s+tests?\s+(?:in\s+\d+\s+suites?\s+)?(passed|failed)",
    text,
)
has_hard_fail = "** TEST FAILED **" in text
per_bundle_bad = any(
    st != "passed" or int(cnt) <= 0 or int(fl) > 0
    for _b, st, cnt, fl in xctest_bundle_suites
)

if bundle_matches:
    total = sum(int(t) for t, _ in bundle_matches)
    fails = max(sum(int(f) for _, f in bundle_matches), max((int(f) for _, f in all_matches), default=0))
    ok = 1 if (total > 0 and fails == 0 and not has_hard_fail and not per_bundle_bad) else 0
    print(f"{ok}|{total}|{fails}|Executed {total} test(s), {fails} failure(s)")
elif all_matches:
    total = int(all_matches[-1][0])
    if total == 0:
        total = max(int(t) for t, _ in all_matches)
    fails = sum(int(f) for _, f in all_matches)
    ok = 1 if (total > 0 and fails == 0 and not has_hard_fail) else 0
    print(f"{ok}|{total}|{fails}|Executed {total} test(s), {fails} failure(s)")
elif swift_testing_matches:
    total = sum(int(t) for t, _ in swift_testing_matches)
    fails = sum(1 for _, status in swift_testing_matches if status != "passed")
    ok = 1 if (total > 0 and fails == 0 and not has_hard_fail) else 0
    print(f"{ok}|{total}|{fails}|Executed {total} test(s), {fails} failed run(s)")
else:
    print("0|0|1|no XCTest summary parsed")
PY
)"
        IFS='|' read -r xctest_ok xctest_total xctest_fails xctest_summary <<< "${xctest_parsed}"
        if [[ "${rc}" -eq 0 ]] && [[ "${xctest_ok}" == "1" ]]; then
            s2_ok=1
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + ${target_label}" \
                "PASS" "${dur}" "${ios_name} (${ios_udid}): ${xctest_summary}" "" "${s2_log}" "${xctest_total}" "${xctest_total}" "0" "${ios_kind}:${ios_udid}"
        else
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + ${target_label}" \
                "FAIL" "${dur}" "xcodebuild test failed or executed 0 verified tests on ${ios_name} (rc=${rc}; ${xctest_summary})" "" "${s2_log}" "${xctest_total:-0}" "0" "${xctest_fails:-1}" "${ios_kind}:${ios_udid}"
        fi
    else
        # Test target not yet present in project.yml: still compile app for S3, report S2 honestly as SKIP.
        set +e
        if [[ "${#signing_args[@]}" -gt 0 ]]; then
            xcodebuild build \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" \
                "${signing_args[@]}" >>"${s2_log}" 2>&1
        else
            xcodebuild build \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" >>"${s2_log}" 2>&1
        fi
        rc=$?
        set -e
        t1="$(now_ms)"
        dur="$((t1 - t0))"

        if [[ "${rc}" -eq 0 ]]; then
            s2_ok=1
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "${dur}" "SKIP (tool/device absent: SelfwareSubstrateTests target not configured in project.yml; booted ${ios_name} & compiled app for S3)" "" "${s2_log}"
        else
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "FAIL" "${dur}" "xcodebuild build failed (rc=${rc}) while SelfwareSubstrateTests absent" "" "${s2_log}"
        fi
    fi

    # ---- iOS S3: Install, Launch, Crash Check, Live Screenshot --------------
    t0="$(now_ms)"
    local s3_log="${LOGS_DIR}/ios_s3_launch_screenshot.log"
    local screenshot_path="${ARTIFACTS_DIR}/ios_simulator_phi.png"
    : > "${s3_log}"

    if [[ "${s2_ok}" -ne 1 ]]; then
        t1="$(now_ms)"
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "$((t1 - t0))" "SKIP (blocked by iOS S2 failure)" "" "${s3_log}"
        return 0
    fi

    local products_subdir app_bundle
    if [[ "${ios_kind}" == "simulator" ]]; then
        products_subdir="Debug-iphonesimulator"
    else
        products_subdir="Debug-iphoneos"
    fi
    app_bundle="${derived_data}/Build/Products/${products_subdir}/SelfwareSubstrate.app"

    if [[ ! -d "${app_bundle}" ]]; then
        set +e
        if [[ "${#signing_args[@]}" -gt 0 ]]; then
            xcodebuild build \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" \
                "${signing_args[@]}" >>"${s3_log}" 2>&1
        else
            xcodebuild build \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" >>"${s3_log}" 2>&1
        fi
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ ! -d "${app_bundle}" ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "Built SelfwareSubstrate.app not found at ${app_bundle} (rc=${rc})" "" "${s3_log}"
            return 0
        fi
    fi

    if [[ "${ios_kind}" == "simulator" ]]; then
        local launch_out app_pid png_bytes diag_dir diag_pre_json
        diag_dir="${HOME}/Library/Logs/DiagnosticReports"
        diag_pre_json="${ARTIFACTS_DIR}/.ios_s3_diag_pre.json"
        rm -f "${screenshot_path}" "${diag_pre_json}"
        set +e
        xcrun simctl terminate "${ios_udid}" design.selfware.substrate >>"${s3_log}" 2>&1 || true
        xcrun simctl install "${ios_udid}" "${app_bundle}" >>"${s3_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "xcrun simctl install failed (rc=${rc})" "" "${s3_log}"
            return 0
        fi

        # Re-verify staged SelfwareCore.xcframework SHA-256 and installed simulator .app executable SHA-256 when present.
        local post_xcfw_json="" sim_installed_app="" host_bin_json="" sim_bin_json=""
        set +e
        post_xcfw_json="$(measure_artifact_sha256_json "${staged_xcfw}" "${xcfw_sha}" 2>>"${s3_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${post_xcfw_json}" ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "Staged SelfwareCore.xcframework SHA-256 drifted during iOS S2/S3 (expected ${xcfw_sha}, rc=${rc})" "" "${s3_log}"
            return 0
        fi
        if [[ -f "${app_bundle}/SelfwareSubstrate" ]] && [[ ! -L "${app_bundle}/SelfwareSubstrate" ]]; then
            sim_installed_app="$(xcrun simctl get_app_container "${ios_udid}" design.selfware.substrate app 2>/dev/null | tr -d '\r\n' || true)"
            if [[ -n "${sim_installed_app}" ]] && [[ -d "${sim_installed_app}" ]]; then
                set +e
                host_bin_json="$(measure_artifact_sha256_json "${app_bundle}/SelfwareSubstrate" "" 2>>"${s3_log}")"
                rc=$?
                if [[ "${rc}" -eq 0 ]] && [[ -n "${host_bin_json}" ]]; then
                    sim_bin_json="$(measure_artifact_sha256_json "${sim_installed_app}/SelfwareSubstrate" "$(extract_json_sha256 "${host_bin_json}")" 2>>"${s3_log}")"
                    rc=$?
                fi
                set -e
                if [[ "${rc}" -ne 0 ]] || [[ -z "${sim_bin_json}" ]]; then
                    t1="$(now_ms)"
                    record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                        "FAIL" "$((t1 - t0))" "Installed iOS Simulator SelfwareSubstrate binary SHA-256 mismatched built app bundle (rc=${rc})" "" "${s3_log}"
                    return 0
                fi
            fi
        fi

        # Snapshot existing SelfwareSubstrate* crash logs (*.ips / *.crash) before launch.
        python3 - "${diag_dir}" "${diag_pre_json}" <<'PY'
import fnmatch, json, os, sys

diag_root, out_path = sys.argv[1], sys.argv[2]
snap = {}
if os.path.isdir(diag_root):
    for cur_root, _dirs, files in os.walk(diag_root):
        for name in files:
            if (name.endswith(".ips") or name.endswith(".crash")) and fnmatch.fnmatch(name, "SelfwareSubstrate*"):
                full = os.path.join(cur_root, name)
                try:
                    st = os.stat(full)
                    snap[full] = [st.st_mtime_ns, st.st_size]
                except OSError:
                    continue
with open(out_path, "w", encoding="utf-8") as f:
    json.dump(snap, f)
PY

        set +e
        launch_out="$(xcrun simctl launch "${ios_udid}" design.selfware.substrate 2>&1)"
        rc=$?
        set -e
        printf '%s\n' "${launch_out}" >> "${s3_log}"
        if [[ "${rc}" -ne 0 ]]; then
            rm -f "${diag_pre_json}"
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "xcrun simctl launch failed (rc=${rc})" "" "${s3_log}"
            return 0
        fi

        app_pid="$(printf '%s\n' "${launch_out}" | awk '/design\.selfware\.substrate:/ && !found {print $2; found=1}')"
        sleep 4

        # Check 1: kill -0 "$app_pid" succeeds.
        local alive=0
        if [[ -n "${app_pid}" ]] && kill -0 "${app_pid}" >/dev/null 2>&1; then
            alive=1
        fi

        # Check 2: simulator launchctl list contains the running SelfwareSubstrate job/PID.
        local launchctl_raw launchctl_rc launchctl_check launchctl_ok launchctl_line
        set +e
        launchctl_raw="$(xcrun simctl spawn "${ios_udid}" launchctl list 2>&1)"
        launchctl_rc=$?
        set -e
        launchctl_check="$(python3 - "${app_pid:-}" "${launchctl_rc}" "${launchctl_raw}" <<'PY'
import sys

want_pid, rc_raw, text = sys.argv[1].strip(), sys.argv[2].strip(), sys.argv[3]
if rc_raw != "0" or not want_pid.isdigit():
    print("0|none")
    sys.exit(0)

matched_line = ""
for raw_line in text.splitlines():
    line = raw_line.strip()
    if not line:
        continue
    parts = line.split(None, 2)
    if len(parts) < 3:
        continue
    pid_col, _status_col, label_col = parts[0], parts[1], parts[2]
    is_app_job = (
        ("design.selfware.substrate" in label_col or "SelfwareSubstrate" in label_col)
        and "SelfwareSubstrateTests" not in label_col
        and "SelfwareSubstrateUITests" not in label_col
    )
    if pid_col == want_pid and is_app_job:
        matched_line = line
        break

if matched_line:
    print(f"1|{matched_line}")
else:
    print("0|none")
PY
)"
        IFS='|' read -r launchctl_ok launchctl_line <<< "${launchctl_check}"

        # Check 3: zero new SelfwareSubstrate* .ips/.crash files in ~/Library/Logs/DiagnosticReports.
        local new_crash_reports
        new_crash_reports="$(python3 - "${diag_dir}" "${diag_pre_json}" <<'PY'
import fnmatch, json, os, sys

diag_root, pre_path = sys.argv[1], sys.argv[2]
pre = {}
if os.path.isfile(pre_path):
    with open(pre_path, encoding="utf-8") as f:
        pre = json.load(f)

added = []
if os.path.isdir(diag_root):
    for cur_root, _dirs, files in os.walk(diag_root):
        for name in files:
            if (name.endswith(".ips") or name.endswith(".crash")) and fnmatch.fnmatch(name, "SelfwareSubstrate*"):
                full = os.path.join(cur_root, name)
                try:
                    st = os.stat(full)
                    sig = [st.st_mtime_ns, st.st_size]
                except OSError:
                    continue
                if pre.get(full) != sig:
                    added.append(os.path.relpath(full, diag_root))
print(", ".join(sorted(added)))
PY
)"
        rm -f "${diag_pre_json}"
        echo "[ios.s3] pid=${app_pid:-none} alive=${alive} launchctl_ok=${launchctl_ok} launchctl=${launchctl_line:-none} new_crashes=${new_crash_reports:-none}" >> "${s3_log}"

        if [[ "${alive}" -ne 1 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "SelfwareSubstrate process (pid=${app_pid:-unknown}) exited/crashed within 4s of launch" "" "${s3_log}"
            return 0
        fi
        if [[ "${launchctl_ok}" != "1" ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "Simulator launchctl list missing running SelfwareSubstrate job for pid=${app_pid}" "" "${s3_log}"
            return 0
        fi
        if [[ -n "${new_crash_reports}" ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "New SelfwareSubstrate crash report(s) in DiagnosticReports: ${new_crash_reports}" "" "${s3_log}"
            return 0
        fi

        # Check 4: captured PNG screenshot exists and is valid (> 1024 B with \x89PNG magic).
        set +e
        xcrun simctl io "${ios_udid}" screenshot "${screenshot_path}" >>"${s3_log}" 2>&1
        rc=$?
        set -e
        png_bytes="$(verify_png_file "${screenshot_path}" 1025 2>/dev/null || true)"
        t1="$(now_ms)"
        dur="$((t1 - t0))"

        if [[ "${rc}" -eq 0 ]] && [[ -n "${png_bytes}" ]]; then
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "PASS" "${dur}" "Installed & running (pid=${app_pid}, launchctl verified, 0 DiagnosticReports crashes, 4s zero-crash verified); screenshot ${png_bytes} B" \
                "${screenshot_path}" "${s3_log}" "4" "4" "0" "${ios_kind}:${ios_udid}"
        else
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "${dur}" "App running (pid=${app_pid}) but screenshot capture failed or invalid PNG <= 1024 B (rc=${rc})" \
                "" "${s3_log}" "4" "3" "1" "${ios_kind}:${ios_udid}"
        fi
    else
        # Physical USB iPhone via xcrun devicectl.
        local launch_out procs_out procs_rc liveness_parsed dev_alive dev_pid
        set +e
        xcrun devicectl device install app --device "${ios_udid}" "${app_bundle}" >>"${s3_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "Physical iOS device app install failed (rc=${rc}; verify signing team/trust)" \
                "" "${s3_log}"
            return 0
        fi

        set +e
        launch_out="$(xcrun devicectl device process launch --device "${ios_udid}" design.selfware.substrate 2>&1)"
        rc=$?
        set -e
        printf '%s\n' "${launch_out}" >> "${s3_log}"
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "Physical iOS device process launch failed (rc=${rc}; verify signing team/trust)" \
                "" "${s3_log}"
            return 0
        fi

        sleep 4

        set +e
        procs_out="$(xcrun devicectl device info processes --device "${ios_udid}" 2>&1)"
        procs_rc=$?
        set -e
        printf '%s\n' "${procs_out}" >> "${s3_log}"
        if [[ "${procs_rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "Physical iOS device process liveness query failed after 4s (devicectl info processes rc=${procs_rc})" \
                "" "${s3_log}"
            return 0
        fi

        liveness_parsed="$(python3 - "${launch_out}" "${procs_out}" <<'PY'
import re, sys

launch_text, procs_text = sys.argv[1], sys.argv[2]
m_pid = re.search(
    r"(?:PID|pid|processIdentifier|design\.selfware\.substrate)\s*[:=]?\s*(\d+)\b",
    launch_text,
)
launched_pid = m_pid.group(1) if m_pid else ""

matched_pid = ""
alive = 0
for line in procs_text.splitlines():
    s = line.strip()
    if not s:
        continue
    has_app = (
        "SelfwareSubstrate.app/SelfwareSubstrate" in s
        or re.search(r"\bSelfwareSubstrate\b", s) is not None
        or "design.selfware.substrate" in s
    ) and "SelfwareSubstrateTests" not in s and "SelfwareSubstrateUITests" not in s
    line_pid_m = re.match(r"^(\d+)\b", s) or re.search(
        r"\b(?:pid|PID|processIdentifier)\s*[:=]?\s*(\d+)\b", s
    )
    line_pid = line_pid_m.group(1) if line_pid_m else ""

    if launched_pid:
        if line_pid == launched_pid and (has_app or "/" not in s):
            alive = 1
            matched_pid = launched_pid
            break
    elif has_app:
        alive = 1
        matched_pid = line_pid or "verified"
        break

print(f"{alive}|{matched_pid or launched_pid or 'unknown'}")
PY
)"
        IFS='|' read -r dev_alive dev_pid <<< "${liveness_parsed}"
        t1="$(now_ms)"
        dur="$((t1 - t0))"

        if [[ "${dev_alive}" != "1" ]]; then
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "${dur}" "SelfwareSubstrate process (pid=${dev_pid}) exited/crashed within 4s on physical iOS device ${ios_name} (${ios_udid})" \
                "" "${s3_log}"
            return 0
        fi

        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "${dur}" "SKIP (partial: installed, launched & verified alive after 4s via devicectl on ${ios_name} (${ios_udid}, pid=${dev_pid}); live device screenshot unmeasured)" \
            "" "${s3_log}"
    fi
}

# ---- Stage 4: Android Emulator / Physical Device (`--android`) --------------
verify_apk_native_libs() {
    local apk="$1"
    local log_file="$2"
    if [[ ! -f "${apk}" ]]; then
        echo "APK file not found: ${apk}" >> "${log_file}"
        return 1
    fi
    local listing
    listing="$(unzip -l "${apk}" 2>>"${log_file}" || true)"
    printf '%s\n' "${listing}" | grep -E "lib/arm64-v8a/libselfware_mobile" >> "${log_file}" || true
    if printf '%s\n' "${listing}" | grep -F "lib/arm64-v8a/libselfware_mobile.so" >/dev/null \
        && printf '%s\n' "${listing}" | grep -F "lib/arm64-v8a/libselfware_mobile_jni.so" >/dev/null; then
        return 0
    fi
    return 1
}

select_attached_adb_device() {
    # Prefer physical USB devices over emulators when multiple are online.
    adb devices 2>/dev/null | awk '
        NR > 1 && $2 == "device" {
            if (!found && $1 !~ /^emulator-/) {
                phys = $1
                found = 1
            } else if (emu == "") {
                emu = $1
            }
        }
        END {
            if (found) print phys
            else if (emu != "") print emu
        }
    '
}

find_running_avd_serial() {
    local target_avd="$1"
    local serial avd_line
    for serial in $(adb devices 2>/dev/null | awk 'NR>1 && $1 ~ /^emulator-/ && $2 == "device" {print $1}'); do
        avd_line="$(adb -s "${serial}" emu avd name 2>/dev/null | awk 'NR==1 {sub(/\r$/, ""); print}' || true)"
        if [[ "${avd_line}" == "${target_avd}" ]]; then
            echo "${serial}"
            return 0
        fi
    done
    return 0
}

verify_android_installed_pkg_sha256() {
    local serial="$1"
    local pkg="$2"
    local expected_sha="$3"
    local log_file="$4"
    local want_sha pm_out pm_rc pm_clean dev_apk_path sha_out sha_rc dev_sha probe_out

    want_sha="$(printf '%s' "${expected_sha}" | tr '[:upper:]' '[:lower:]')"
    if [[ ! "${want_sha}" =~ ^[0-9a-f]{64}$ ]] || [[ "${want_sha}" == "0000000000000000000000000000000000000000000000000000000000000000" ]]; then
        echo "[android.pm_bind] Invalid expected SHA-256 for ${pkg}: '${expected_sha}'" >> "${log_file}"
        return 2
    fi

    set +e
    pm_out="$(adb -s "${serial}" shell pm path "${pkg}" 2>&1)"
    pm_rc=$?
    set -e
    if [[ "${pm_rc}" -ne 0 ]]; then
        echo "[android.pm_bind] adb shell pm path ${pkg} failed (rc=${pm_rc}): ${pm_out}" >> "${log_file}"
        return 1
    fi

    pm_clean="$(printf '%s\n' "${pm_out}" | tr -d '\r' | sed '/^[[:space:]]*$/d')"
    if [[ -z "${pm_clean}" ]]; then
        probe_out="$(adb -s "${serial}" shell echo __sw_pm_probe__ 2>/dev/null | tr -d '\r\n' || true)"
        if [[ "${probe_out}" == "__sw_pm_probe__" ]]; then
            echo "[android.pm_bind] Package ${pkg} has empty 'pm path' on live adb target ${serial} (fail-closed)." >> "${log_file}"
            return 1
        fi
        echo "[android.pm_bind] Stub adb shell does not implement 'pm path'; host SHA-256 verified only." >> "${log_file}"
        printf 'UNPROBED_STUB_SHELL\n'
        return 0
    fi

    dev_apk_path="$(python3 - "${pm_clean}" <<'PY'
import sys
paths = []
for raw in sys.argv[1].splitlines():
    line = raw.strip()
    if not line:
        continue
    if not line.startswith("package:"):
        sys.exit(1)
    p = line[len("package:"):].strip()
    if not p.startswith("/") or any(ch in p for ch in ("\n", "\r", "\0", "'", '"', ";", "\x60", "$")):
        sys.exit(1)
    paths.append(p)
if not paths:
    sys.exit(1)
base = [p for p in paths if p.endswith("/base.apk")]
if len(paths) == 1:
    print(paths[0])
elif len(base) == 1:
    print(base[0])
else:
    sys.exit(1)
PY
)" || {
        echo "[android.pm_bind] Unexpected/unsafe 'pm path ${pkg}' output on ${serial}: ${pm_clean}" >> "${log_file}"
        return 1
    }

    set +e
    sha_out="$(adb -s "${serial}" shell "sha256sum '${dev_apk_path}'" 2>&1)"
    sha_rc=$?
    set -e
    dev_sha=""
    if [[ "${sha_rc}" -eq 0 ]]; then
        dev_sha="$(printf '%s\n' "${sha_out}" | tr -d '\r' | awk 'NR==1 {print tolower($1)}')"
    fi
    if [[ ! "${dev_sha}" =~ ^[0-9a-f]{64}$ ]]; then
        set +e
        dev_sha="$(adb -s "${serial}" exec-out cat "${dev_apk_path}" 2>>"${log_file}" | python3 -c '
import hashlib, sys
data = sys.stdin.buffer.read()
if not data:
    sys.exit(1)
print(hashlib.sha256(data).hexdigest())
')"
        sha_rc=$?
        set -e
    fi

    if [[ "${sha_rc}" -ne 0 ]] || [[ ! "${dev_sha}" =~ ^[0-9a-f]{64}$ ]]; then
        echo "[android.pm_bind] Failed measuring on-device SHA-256 for ${pkg} (${dev_apk_path}) on ${serial} (rc=${sha_rc}): ${sha_out}" >> "${log_file}"
        return 1
    fi

    if [[ "${dev_sha}" != "${want_sha}" ]]; then
        echo "[android.pm_bind] On-device SHA-256 mismatch for ${pkg} (${dev_apk_path}): installed=${dev_sha} != expected=${want_sha} (fail-closed)" >> "${log_file}"
        return 3
    fi

    echo "[android.pm_bind] Verified on-device ${pkg} (${dev_apk_path}) sha256=${dev_sha}" >> "${log_file}"
    printf '%s\n' "${dev_sha}"
    return 0
}

run_stage_android() {
    echo ""
    echo "=== [Stage 4] Android Emulator / Physical Device (S1-S3) ==="

    local android_proj="${REPO_ROOT}/mobile/android/SelfwareSubstrate"
    local has_android_35=0
    local has_gradle=0
    local has_ndk=0

    if [[ -n "${ANDROID_HOME:-}" ]] && [[ -d "${ANDROID_HOME}/platforms/android-35" ]]; then
        has_android_35=1
    fi
    if command -v gradle >/dev/null 2>&1; then
        has_gradle=1
    fi
    if [[ -n "${ANDROID_NDK_HOME:-}" ]] && [[ -d "${ANDROID_NDK_HOME}" ]]; then
        has_ndk=1
    fi

    # ---- Android S1: Unit tests (if SDK 35) and/or APK native lib check -----
    local t0 t1 dur s1_log rc resolved_apk="" s1_status="SKIP" s1_detail="" s1_unit_count=0
    t0="$(now_ms)"
    s1_log="${LOGS_DIR}/android_s1_build_unit.log"
    : > "${s1_log}"

    if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
        local s1_pinned_apk=""
        set +e
        s1_pinned_apk="$(validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" 2>>"${s1_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${s1_pinned_apk}" ]]; then
            t1="$(now_ms)"
            record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                "FAIL" "$((t1 - t0))" "Explicit --apk failed pinned SHA-256 verification before S1 (${APK_RAW_ARG}, rc=${rc})" "" "${s1_log}"
            record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            return 0
        fi
        resolved_apk="${APK_PATH_ARG}"
        echo "[android.s1] Pinned explicit --apk (${resolved_apk}, sha256=${EXPLICIT_APK_SHA256}); Gradle assemble* substitution disabled." >> "${s1_log}"
    fi

    if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
        local s1_pinned_test_apk=""
        set +e
        s1_pinned_test_apk="$(validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" 2>>"${s1_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${s1_pinned_test_apk}" ]]; then
            MEASURED_TEST_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                "FAIL" "$((t1 - t0))" "Explicit --test-apk failed pinned SHA-256 verification before S1 (${TEST_APK_RAW_ARG}, rc=${rc})" "" "${s1_log}"
            record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            return 0
        fi
        set +e
        MEASURED_TEST_APK_JSON="$(measure_artifact_sha256_json "${TEST_APK_PATH_ARG}" "${EXPECTED_TEST_APK_SHA256}" 2>>"${s1_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${MEASURED_TEST_APK_JSON}" ]]; then
            MEASURED_TEST_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                "FAIL" "$((t1 - t0))" "androidTest APK SHA-256 verification failed or mismatched --expected-test-apk-sha256 (rc=${rc})" "" "${s1_log}"
            record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            return 0
        fi
    fi

    if [[ "${has_android_35}" -eq 1 ]] && [[ "${has_gradle}" -eq 1 ]]; then
        local unit_xml_dir="${android_proj}/app/build/test-results/testDebugUnitTest"
        rm -rf "${unit_xml_dir}" 2>/dev/null || true
        echo "[android.s1] Running gradle :app:testDebugUnitTest --rerun-tasks..." >> "${s1_log}"
        set +e
        (cd "${android_proj}" && gradle :app:testDebugUnitTest --rerun-tasks --no-daemon --stacktrace) >>"${s1_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                "FAIL" "$((t1 - t0))" "gradle :app:testDebugUnitTest failed (rc=${rc})" "" "${s1_log}"
            record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            return 0
        fi

        local unit_parsed unit_ok unit_passed unit_summary
        unit_parsed="$(python3 - "${unit_xml_dir}" <<'PY'
from pathlib import Path
import sys
import xml.etree.ElementTree as ET

xml_root = Path(sys.argv[1]) if sys.argv[1] else None
xml_files = sorted(xml_root.rglob("*.xml")) if (xml_root and xml_root.is_dir()) else []
if not xml_files:
    print("0|0|missing JUnit XML results in app/build/test-results/testDebugUnitTest")
    sys.exit(0)

tests_total = 0
executed_passed = 0
failures = 0
errors = 0
skipped = 0
suites_seen = 0
parse_failed = False

for xf in xml_files:
    try:
        root = ET.parse(xf).getroot()
    except Exception:
        parse_failed = True
        break
    suites = [root] if root.tag == "testsuite" else list(root.findall(".//testsuite"))
    for st in suites:
        try:
            t = int(st.attrib["tests"])
            f = int(st.attrib.get("failures", "0") or 0)
            e = int(st.attrib.get("errors", "0") or 0)
            sk = int(st.attrib.get("skipped", "0") or 0)
        except Exception:
            parse_failed = True
            break
        if t < 0 or f < 0 or e < 0 or sk < 0 or (f + e + sk) > t:
            parse_failed = True
            break
        suites_seen += 1
        tests_total += t
        failures += f
        errors += e
        skipped += sk
        executed_passed += (t - f - e - sk)
    if parse_failed:
        break

if parse_failed or suites_seen == 0:
    print("0|0|malformed or empty JUnit XML in app/build/test-results/testDebugUnitTest")
    sys.exit(0)

ok = 1 if (executed_passed > 0 and failures == 0 and errors == 0 and skipped == 0) else 0
print(
    f"{ok}|{executed_passed}|"
    f"{executed_passed} passed ({tests_total} total, {failures} failed, {errors} error, {skipped} skipped across {len(xml_files)} XML report(s))"
)
PY
)"
        IFS='|' read -r unit_ok unit_passed unit_summary <<< "${unit_parsed}"
        s1_unit_count="${unit_passed:-0}"
        if [[ "${unit_ok}" != "1" ]] || [[ "${unit_passed:-0}" -le 0 ]]; then
            t1="$(now_ms)"
            record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                "FAIL" "$((t1 - t0))" "Android JVM unit test gate failed: ${unit_summary}" "" "${s1_log}"
            record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            return 0
        fi

        # NEVER invoke cargo-ndk or Gradle assemble* when an explicit `--apk` was passed!
        if [[ "${EXPLICIT_APK}" -eq 0 ]] && [[ -z "${resolved_apk}" ]]; then
            local jni_dir="${android_proj}/app/src/main/jniLibs/arm64-v8a"
            local core_so="${jni_dir}/libselfware_mobile.so"
            local jni_so="${jni_dir}/libselfware_mobile_jni.so"
            mkdir -p "${BACKUP_TMP_DIR}"
            if [[ ! -d "${android_proj}/app/src/main/jniLibs" ]]; then
                CREATED_ANDROID_JNI_DIR=1
            elif [[ ! -d "${jni_dir}" ]]; then
                CREATED_ANDROID_JNI_ARM64_DIR=1
            fi
            if [[ -L "${core_so}" ]] || [[ -e "${core_so}" ]]; then
                local backup_so="${BACKUP_TMP_DIR}/libselfware_mobile.so.prev.$$"
                rm -f "${backup_so}"
                if cp -P "${core_so}" "${backup_so}" >>"${s1_log}" 2>&1; then
                    PREV_ANDROID_SO_BACKUP="${backup_so}"
                    if [[ ! -f "${core_so}" ]]; then
                        rm -f "${core_so}"
                    fi
                else
                    t1="$(now_ms)"
                    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                        "FAIL" "$((t1 - t0))" "Failed backing up pre-existing ${core_so} before Android S1 build (fail-closed)" "" "${s1_log}"
                    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    return 0
                fi
            else
                CREATED_ANDROID_SO=1
            fi
            if [[ -L "${jni_so}" ]] || [[ -e "${jni_so}" ]]; then
                local backup_jni_so="${BACKUP_TMP_DIR}/libselfware_mobile_jni.so.prev.$$"
                rm -f "${backup_jni_so}"
                if cp -P "${jni_so}" "${backup_jni_so}" >>"${s1_log}" 2>&1; then
                    PREV_ANDROID_JNI_SO_BACKUP="${backup_jni_so}"
                    if [[ ! -f "${jni_so}" ]]; then
                        rm -f "${jni_so}"
                    fi
                else
                    t1="$(now_ms)"
                    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                        "FAIL" "$((t1 - t0))" "Failed backing up pre-existing ${jni_so} before Android S1 build (fail-closed)" "" "${s1_log}"
                    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    return 0
                fi
            else
                CREATED_ANDROID_JNI_SO=1
            fi
            if [[ ! -f "${core_so}" ]] && [[ "${has_ndk}" -eq 1 ]] && command -v cargo-ndk >/dev/null 2>&1; then
                echo "[android.s1] Building arm64-v8a libselfware_mobile.so via cargo-ndk..." >> "${s1_log}"
                set +e
                (
                    set -euo pipefail
                    cd "${REPO_ROOT}"
                    cargo ndk -t arm64-v8a -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs build --release -p selfware-mobile
                ) >>"${s1_log}" 2>&1
                rc=$?
                set -e
                if [[ "${rc}" -ne 0 ]] || [[ ! -s "${core_so}" ]]; then
                    t1="$(now_ms)"
                    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                        "FAIL" "$((t1 - t0))" "cargo ndk arm64-v8a build failed or did not emit libselfware_mobile.so (rc=${rc})" "" "${s1_log}"
                    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    return 0
                fi
            fi

            if [[ -f "${core_so}" ]] && [[ "${has_ndk}" -eq 1 ]]; then
                echo "[android.s1] Assembling debug + androidTest APKs via gradle :app:assembleDebug :app:assembleDebugAndroidTest..." >> "${s1_log}"
                set +e
                (cd "${android_proj}" && gradle :app:assembleDebug :app:assembleDebugAndroidTest --no-daemon --stacktrace) >>"${s1_log}" 2>&1
                rc=$?
                set -e
                if [[ "${rc}" -eq 0 ]] && [[ -f "${android_proj}/app/build/outputs/apk/debug/app-debug.apk" ]]; then
                    resolved_apk="${android_proj}/app/build/outputs/apk/debug/app-debug.apk"
                else
                    t1="$(now_ms)"
                    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                        "FAIL" "$((t1 - t0))" "gradle :app:assembleDebug :app:assembleDebugAndroidTest failed (rc=${rc})" "" "${s1_log}"
                    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    return 0
                fi
            fi
        fi

        if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
            set +e
            validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null 2>>"${s1_log}"
            rc=$?
            set -e
            if [[ "${rc}" -ne 0 ]]; then
                MEASURED_APK_JSON=""
                t1="$(now_ms)"
                record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                    "FAIL" "$((t1 - t0))" "Explicit --apk SHA-256 drifted or was substituted during Android S1 (pinned=${EXPLICIT_APK_SHA256}, rc=${rc})" "" "${s1_log}"
                record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                    "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                    "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                return 0
            fi
        fi

        if [[ -n "${resolved_apk}" ]]; then
            if verify_apk_native_libs "${resolved_apk}" "${s1_log}"; then
                set +e
                MEASURED_APK_JSON="$(measure_artifact_sha256_json "${resolved_apk}" "${EXPECTED_APK_SHA256}" 2>>"${s1_log}")"
                rc=$?
                set -e
                if [[ "${rc}" -eq 0 ]] && [[ -n "${MEASURED_APK_JSON}" ]]; then
                    local apk_sha
                    apk_sha="$(extract_json_sha256 "${MEASURED_APK_JSON}")"
                    s1_status="PASS"
                    s1_detail="gradle :app:testDebugUnitTest passed (${unit_summary}) & APK verified (sha256=${apk_sha}; libselfware_mobile.so + libselfware_mobile_jni.so)"
                else
                    MEASURED_APK_JSON=""
                    s1_status="FAIL"
                    s1_detail="APK SHA-256 verification failed or mismatched --expected-apk-sha256 (${resolved_apk}, rc=${rc})"
                fi
            else
                s1_status="FAIL"
                s1_detail="APK missing lib/arm64-v8a/libselfware_mobile.so or libselfware_mobile_jni.so (${resolved_apk})"
            fi
        elif [[ -n "${EXPECTED_APK_SHA256}" ]]; then
            s1_status="FAIL"
            s1_detail="--expected-apk-sha256 was set, but no debug APK was provided or assembled"
        else
            s1_status="SKIP"
            s1_detail="SKIP (partial: gradle :app:testDebugUnitTest passed (${unit_summary}); APK native-lib check unmeasured — no --apk and Android NDK/cargo-ndk absent for local APK assembly)"
        fi
    elif [[ -n "${resolved_apk}" ]]; then
        if verify_apk_native_libs "${resolved_apk}" "${s1_log}"; then
            set +e
            MEASURED_APK_JSON="$(measure_artifact_sha256_json "${resolved_apk}" "${EXPECTED_APK_SHA256}" 2>>"${s1_log}")"
            rc=$?
            set -e
            if [[ "${rc}" -eq 0 ]] && [[ -n "${MEASURED_APK_JSON}" ]]; then
                local apk_sha
                apk_sha="$(extract_json_sha256 "${MEASURED_APK_JSON}")"
                s1_status="SKIP"
                s1_detail="SKIP (partial: APK verified sha256=${apk_sha} with lib/arm64-v8a/libselfware_mobile.so + libselfware_mobile_jni.so; JVM unit tests skipped because Android SDK platform 35 or gradle is absent)"
            else
                MEASURED_APK_JSON=""
                s1_status="FAIL"
                s1_detail="APK SHA-256 verification failed or mismatched --expected-apk-sha256 (${resolved_apk}, rc=${rc})"
            fi
        else
            s1_status="FAIL"
            s1_detail="APK missing required arm64-v8a native libraries (${resolved_apk})"
        fi
    elif [[ -n "${EXPECTED_APK_SHA256}" ]]; then
        s1_status="FAIL"
        s1_detail="--expected-apk-sha256 was set, but no --apk was provided and Android SDK 35 is absent"
    else
        s1_status="SKIP"
        s1_detail="SKIP (tool/device absent: Android SDK platform 35 missing and no --apk provided)"
    fi

    t1="$(now_ms)"
    echo "[android.s1] ${s1_status}: ${s1_detail}" >> "${s1_log}"
    local s1_exec=0 s1_pass=0 s1_fail=0
    if [[ "${s1_status}" == "PASS" ]]; then
        s1_exec="${s1_unit_count}"
        s1_pass="${s1_unit_count}"
    elif [[ "${s1_status}" == "FAIL" ]]; then
        s1_exec="${s1_unit_count}"
        s1_fail=1
    fi
    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
        "${s1_status}" "$((t1 - t0))" "${s1_detail}" "" "${s1_log}" "${s1_exec}" "${s1_pass}" "${s1_fail}"

    if [[ "${s1_status}" == "FAIL" ]]; then
        record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
            "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
        return 0
    fi

    # ---- Android S2: Attach Physical Device or Boot AVD (TestAVD) -----------
    t0="$(now_ms)"
    local s2_log="${LOGS_DIR}/android_s2_device_boot.log"
    local emu_log="${LOGS_DIR}/android_emulator.log"
    local android_serial="" s2_status="SKIP" s2_detail=""
    : > "${s2_log}"

    if ! command -v adb >/dev/null 2>&1; then
        t1="$(now_ms)"
        record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
            "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: adb not found on PATH)" "" "${s2_log}"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "SKIP" "0" "SKIP (tool/device absent: adb not found)" "" ""
        return 0
    fi

    # Start adb daemon quietly if not already running.
    adb start-server >>"${s2_log}" 2>&1 || true

    local avd_to_boot=""
    case "${ANDROID_SERIAL_ARG}" in
        auto)
            android_serial="$(select_attached_adb_device)"
            if [[ -n "${android_serial}" ]]; then
                s2_status="PASS"
                s2_detail="Connected to attached Android target ${android_serial}"
            elif command -v emulator >/dev/null 2>&1; then
                local avd_list
                avd_list="$(emulator -list-avds 2>/dev/null || true)"
                if printf '%s\n' "${avd_list}" | grep -Fx "TestAVD" >/dev/null; then
                    avd_to_boot="TestAVD"
                else
                    avd_to_boot="$(printf '%s\n' "${avd_list}" | awk 'NR==1')"
                fi
                if [[ -z "${avd_to_boot}" ]]; then
                    s2_status="SKIP"
                    s2_detail="SKIP (tool/device absent: no attached adb device and no Android AVD configured)"
                fi
            else
                s2_status="SKIP"
                s2_detail="SKIP (tool/device absent: no attached adb device and Android emulator binary not found)"
            fi
            ;;
        avd:*)
            avd_to_boot="${ANDROID_SERIAL_ARG#avd:}"
            android_serial="$(find_running_avd_serial "${avd_to_boot}")"
            if [[ -n "${android_serial}" ]]; then
                avd_to_boot=""
                s2_status="PASS"
                s2_detail="Reused already-booted AVD ${ANDROID_SERIAL_ARG#avd:} (${android_serial})"
            elif ! command -v emulator >/dev/null 2>&1; then
                avd_to_boot=""
                s2_status="SKIP"
                s2_detail="SKIP (tool/device absent: Android emulator binary not found for ${ANDROID_SERIAL_ARG})"
            elif ! emulator -list-avds 2>/dev/null | grep -Fx "${avd_to_boot}" >/dev/null; then
                s2_status="SKIP"
                s2_detail="SKIP (tool/device absent: AVD '${avd_to_boot}' not found in emulator -list-avds)"
                avd_to_boot=""
            fi
            ;;
        *)
            local st
            st="$(adb -s "${ANDROID_SERIAL_ARG}" get-state 2>/dev/null | tr -d '\r\n' || true)"
            if [[ "${st}" == "device" ]]; then
                android_serial="${ANDROID_SERIAL_ARG}"
                s2_status="PASS"
                s2_detail="Connected to requested Android serial ${android_serial}"
            else
                s2_status="FAIL"
                s2_detail="Requested --android-serial '${ANDROID_SERIAL_ARG}' is not online (state=${st:-absent})"
            fi
            ;;
    esac

    if [[ -n "${avd_to_boot}" ]]; then
        echo "[android.s2] Booting AVD '${avd_to_boot}'..." >> "${s2_log}"
        local existing_emus
        existing_emus="$(adb devices 2>/dev/null | awk 'NR>1 && $1 ~ /^emulator-/ {print $1}' | tr '\n' ' ')"
        local gpu_mode="${SELFWARE_ANDROID_EMU_GPU:-host}"

        emulator -avd "${avd_to_boot}" -no-snapshot-load -no-audio -gpu "${gpu_mode}" >"${emu_log}" 2>&1 &
        STARTED_ANDROID_EMU_PID=$!

        local waited=0
        local timeout_sec=180
        local boot_completed=""
        while [[ "${waited}" -lt "${timeout_sec}" ]]; do
            if ! kill -0 "${STARTED_ANDROID_EMU_PID}" >/dev/null 2>&1; then
                s2_status="FAIL"
                s2_detail="Android emulator process for '${avd_to_boot}' exited prematurely (see ${emu_log})"
                break
            fi

            if [[ -z "${android_serial}" ]]; then
                local cand
                for cand in $(adb devices 2>/dev/null | awk 'NR>1 && $1 ~ /^emulator-/ && $2 == "device" {print $1}'); do
                    case " ${existing_emus} " in
                        *" ${cand} "*) ;;
                        *)
                            android_serial="${cand}"
                            STARTED_ANDROID_EMU_SERIAL="${cand}"
                            break
                            ;;
                    esac
                done
            fi

            if [[ -n "${android_serial}" ]]; then
                boot_completed="$(adb -s "${android_serial}" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n' || true)"
                if [[ "${boot_completed}" == "1" ]]; then
                    # Briefly wait for boot animation to finish so UI rendering & screencap are crisp.
                    local anim_wait=0
                    while [[ "${anim_wait}" -lt 30 ]]; do
                        local anim
                        anim="$(adb -s "${android_serial}" shell getprop init.svc.bootanim 2>/dev/null | tr -d '\r\n' || true)"
                        if [[ "${anim}" == "stopped" ]] || [[ -z "${anim}" ]]; then
                            break
                        fi
                        sleep 1
                        anim_wait=$((anim_wait + 1))
                    done
                    adb -s "${android_serial}" shell input keyevent 82 >/dev/null 2>&1 || true
                    adb -s "${android_serial}" shell wm dismiss-keyguard >/dev/null 2>&1 || true
                    s2_status="PASS"
                    s2_detail="Booted AVD '${avd_to_boot}' (${android_serial}, sys.boot_completed=1 in ${waited}s)"
                    break
                fi
            fi

            sleep 2
            waited=$((waited + 2))
        done

        if [[ "${s2_status}" != "PASS" ]] && [[ "${s2_status}" != "FAIL" ]]; then
            s2_status="FAIL"
            s2_detail="Timed out after ${timeout_sec}s waiting for AVD '${avd_to_boot}' sys.boot_completed=1"
        fi
    fi

    if [[ "${s2_status}" == "PASS" ]] && [[ -n "${android_serial}" ]]; then
        SELECTED_ANDROID_SERIAL="${android_serial}"
        local model abi api_lvl
        model="$(adb -s "${android_serial}" shell getprop ro.product.model 2>/dev/null | tr -d '\r\n' || true)"
        abi="$(adb -s "${android_serial}" shell getprop ro.product.cpu.abi 2>/dev/null | tr -d '\r\n' || true)"
        api_lvl="$(adb -s "${android_serial}" shell getprop ro.build.version.sdk 2>/dev/null | tr -d '\r\n' || true)"
        s2_detail="${s2_detail} [model=${model:-unknown}, abi=${abi:-unknown}, api=${api_lvl:-unknown}]"
    fi

    t1="$(now_ms)"
    echo "[android.s2] ${s2_status}: ${s2_detail}" >> "${s2_log}"
    local s2_exec=0 s2_pass=0 s2_fail=0
    if [[ "${s2_status}" == "PASS" ]]; then
        s2_exec=1
        s2_pass=1
    elif [[ "${s2_status}" == "FAIL" ]]; then
        s2_fail=1
    fi
    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
        "${s2_status}" "$((t1 - t0))" "${s2_detail}" "" "${s2_log}" "${s2_exec}" "${s2_pass}" "${s2_fail}" "serial:${android_serial}"

    # ---- Android S3: Install, Launch / Instrumentation, Crash + Vault Audit, Screenshot
    t0="$(now_ms)"
    local s3_log="${LOGS_DIR}/android_s3_runtime.log"
    local logcat_file="${LOGS_DIR}/android_logcat.log"
    local screenshot_path="${ARTIFACTS_DIR}/android_emulator_phi.png"
    : > "${s3_log}"

    if [[ "${s2_status}" != "PASS" ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "SKIP" "$((t1 - t0))" "SKIP (blocked by Android S2: ${s2_status})" "" "${s3_log}"
        return 0
    fi

    if [[ -z "${resolved_apk}" ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "SKIP" "$((t1 - t0))" "SKIP (tool/device absent: no debug APK available; pass --apk <path> or install Android SDK platform 35 + NDK)" "" "${s3_log}"
        return 0
    fi

    # Clear logcat and force-stop prior app instance.
    adb -s "${android_serial}" logcat -c >/dev/null 2>&1 || true
    adb -s "${android_serial}" shell am force-stop design.selfware.substrate >/dev/null 2>&1 || true

    # Re-verify `shasum -a 256` + O_NOFOLLOW of explicit `--apk` right before `adb install`!
    if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
        set +e
        validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null 2>>"${s3_log}"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            MEASURED_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Explicit --apk SHA-256 verification failed right before adb install (pinned=${EXPLICIT_APK_SHA256}, rc=${rc})" "" "${s3_log}"
            return 0
        fi
        resolved_apk="${APK_PATH_ARG}"
        echo "[android.s3] Verified explicit --apk sha256=${EXPLICIT_APK_SHA256} right before adb install." >> "${s3_log}"
    fi

    # Install APK and verify on-device installed `pm path` SHA-256 matches measured host APK SHA-256.
    if [[ -z "${MEASURED_APK_JSON}" ]]; then
        set +e
        MEASURED_APK_JSON="$(measure_artifact_sha256_json "${resolved_apk}" "${EXPECTED_APK_SHA256}" 2>>"${s3_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${MEASURED_APK_JSON}" ]]; then
            MEASURED_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Host APK SHA-256 measurement failed before adb install (${resolved_apk}, rc=${rc})" "" "${s3_log}"
            return 0
        fi
    fi
    local host_apk_sha on_device_apk_sha="" on_device_test_apk_sha=""
    host_apk_sha="$(extract_json_sha256 "${MEASURED_APK_JSON}")"

    set +e
    adb -s "${android_serial}" install -r "${resolved_apk}" >>"${s3_log}" 2>&1
    rc=$?
    set -e
    if [[ "${rc}" -ne 0 ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "adb install -r failed on ${android_serial} (rc=${rc}; check device ABI is arm64-v8a)" "" "${s3_log}"
        return 0
    fi

    set +e
    on_device_apk_sha="$(verify_android_installed_pkg_sha256 "${android_serial}" "design.selfware.substrate" "${host_apk_sha}" "${s3_log}")"
    rc=$?
    set -e
    if [[ "${rc}" -ne 0 ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "On-device installed APK SHA-256 verification failed for design.selfware.substrate on ${android_serial} (expected ${host_apk_sha}, rc=${rc})" "" "${s3_log}"
        return 0
    fi

    # Run instrumentation tests if androidTest sources exist and Gradle + SDK 35 are available.
    local instr_ran=0
    local executed_instr_tests=0
    local instr_note="instrumentation skipped"
    local instr_run_log="${LOGS_DIR}/android_s3_instrumentation.log"
    local xml_results_dir="${android_proj}/app/build/outputs/androidTest-results/connected"
    local test_apk="${TEST_APK_PATH_ARG:-${android_proj}/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk}"

    parse_android_instrumentation_results() {
        local xml_root="$1"
        local run_log="$2"
        python3 - "${xml_root}" "${run_log}" <<'PY'
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET

xml_root = Path(sys.argv[1]) if sys.argv[1] else None
log_path = Path(sys.argv[2])
text = log_path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").replace("\r", "\n") if log_path.is_file() else ""

hard_fail_markers = (
    "FAILURES!!!",
    "INSTRUMENTATION_FAILED",
    "INSTRUMENTATION_ABORTED",
    "INSTRUMENTATION_RESULT: shortMsg=Process crashed",
    "Process crashed.",
    "Native crash",
)
has_hard_fail = any(m in text for m in hard_fail_markers)

xml_files = sorted(xml_root.rglob("*.xml")) if (xml_root and xml_root.is_dir()) else []
if xml_files:
    executed = 0
    failures = 0
    errors = 0
    skipped = 0
    suites_seen = 0
    for xf in xml_files:
        try:
            root = ET.parse(xf).getroot()
        except Exception:
            continue
        suites = [root] if root.tag == "testsuite" else list(root.findall(".//testsuite"))
        for st in suites:
            suites_seen += 1
            t = int(st.attrib.get("tests", "0") or 0)
            f = int(st.attrib.get("failures", "0") or 0)
            e = int(st.attrib.get("errors", "0") or 0)
            sk = int(st.attrib.get("skipped", "0") or 0)
            executed += max(0, t - sk)
            failures += f
            errors += e
            skipped += sk
    if suites_seen > 0:
        ok = 1 if (executed > 0 and failures == 0 and errors == 0 and skipped == 0 and not has_hard_fail) else 0
        print(f"{ok}|{executed}|Executed {executed} test(s), {failures} failure(s), {errors} error(s), {skipped} skipped across {len(xml_files)} XML report(s)")
        sys.exit(0)

status_codes = [int(m.group(1)) for m in re.finditer(r"(?m)^INSTRUMENTATION_STATUS_CODE:\s*(-?\d+)\s*$", text)]
if status_codes:
    inst_code_m = re.findall(r"(?m)^INSTRUMENTATION_CODE:\s*(-?\d+)\s*$", text)
    inst_code_bad = bool(inst_code_m and int(inst_code_m[-1]) != -1)
    started = sum(1 for c in status_codes if c == 1)
    passed = sum(1 for c in status_codes if c == 0)
    failures = sum(1 for c in status_codes if c == -2)
    skipped = sum(1 for c in status_codes if c in (-3, -4))
    errors = sum(1 for c in status_codes if c < 0 and c not in (-2, -3, -4))
    completed = passed + failures + skipped + errors
    if started > completed:
        errors += (started - completed)
    executed = passed + failures + errors
    ok_matches = re.findall(r"(?m)^\s*OK\s+\((\d+)\s+tests?\)\s*$", text)
    has_ok = bool(ok_matches and int(ok_matches[-1]) > 0)
    ok = 1 if (executed > 0 and passed > 0 and failures == 0 and errors == 0 and skipped == 0 and has_ok and not has_hard_fail and not inst_code_bad) else 0
    print(f"{ok}|{executed}|Executed {executed} test(s) ({passed} passed, {failures} failure(s), {errors} error(s), {skipped} skipped)")
    sys.exit(0)

ok_matches = re.findall(r"(?m)^\s*OK\s+\((\d+)\s+tests?\)\s*$", text)
run_matches = re.findall(
    r"Tests run:\s*(\d+),\s*Failures:\s*(\d+)(?:,\s*Errors:\s*(\d+))?",
    text,
)
if run_matches:
    executed = sum(int(t) for t, _, _ in run_matches)
    failures = sum(int(f) for _, f, _ in run_matches)
    errors = sum(int(e or "0") for _, _, e in run_matches)
    ok = 1 if (executed > 0 and failures == 0 and errors == 0 and not has_hard_fail) else 0
    print(f"{ok}|{executed}|Executed {executed} test(s), {failures} failure(s), {errors} error(s)")
elif ok_matches:
    executed = sum(int(n) for n in ok_matches)
    ok = 1 if (executed > 0 and not has_hard_fail) else 0
    print(f"{ok}|{executed}|Executed {executed} test(s), 0 failure(s)")
else:
    print("0|0|no instrumentation test summary emitted")
PY
    }

    # Assemble ONLY the androidTest APK via :app:assembleDebugAndroidTest if not already present/passed via --test-apk.
    # NEVER invoke :app:connectedDebugAndroidTest, which rebuilds and overwrites the explicit/staged app APK on device (`MC-2`).
    if [[ "${EXPLICIT_TEST_APK}" -eq 0 ]] && [[ ! -f "${test_apk}" ]] \
        && [[ "${has_android_35}" -eq 1 ]] && [[ "${has_gradle}" -eq 1 ]] \
        && [[ -d "${android_proj}/app/src/androidTest" ]] \
        && [[ -n "$(find "${android_proj}/app/src/androidTest" -type f \( -name '*.kt' -o -name '*.java' \) 2>/dev/null | awk 'NR==1')" ]]; then
        echo "[android.s3] Assembling androidTest APK via gradle :app:assembleDebugAndroidTest (preserving installed APK sha256=${host_apk_sha})..." >> "${s3_log}"
        set +e
        (cd "${android_proj}" && gradle :app:assembleDebugAndroidTest --no-daemon --stacktrace) >>"${s3_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ ! -f "${test_apk}" ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "gradle :app:assembleDebugAndroidTest failed or did not emit androidTest APK on ${android_serial} (rc=${rc})" "" "${s3_log}"
            return 0
        fi
        # Re-verify explicit/host app APK bytes AND on-device installed app APK SHA-256 after :app:assembleDebugAndroidTest!
        if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
            set +e
            validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null 2>>"${s3_log}"
            rc=$?
            set -e
            if [[ "${rc}" -ne 0 ]]; then
                MEASURED_APK_JSON=""
                t1="$(now_ms)"
                record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                    "FAIL" "$((t1 - t0))" "Explicit --apk SHA-256 drifted during :app:assembleDebugAndroidTest (pinned=${EXPLICIT_APK_SHA256}, rc=${rc})" "" "${s3_log}"
                return 0
            fi
        fi
        local post_assemble_host_json="" post_assemble_rc=0
        set +e
        post_assemble_host_json="$(measure_artifact_sha256_json "${resolved_apk}" "${host_apk_sha}" 2>>"${s3_log}")"
        post_assemble_rc=$?
        set -e
        if [[ "${post_assemble_rc}" -ne 0 ]] || [[ -z "${post_assemble_host_json}" ]]; then
            MEASURED_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Host APK SHA-256 drifted during :app:assembleDebugAndroidTest (expected=${host_apk_sha}, rc=${post_assemble_rc})" "" "${s3_log}"
            return 0
        fi
    fi

    if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]] || [[ -f "${test_apk}" ]]; then
        if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
            set +e
            validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" >/dev/null 2>>"${s3_log}"
            rc=$?
            set -e
            if [[ "${rc}" -ne 0 ]]; then
                MEASURED_TEST_APK_JSON=""
                t1="$(now_ms)"
                record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                    "FAIL" "$((t1 - t0))" "Explicit --test-apk SHA-256 verification failed right before adb install (pinned=${EXPLICIT_TEST_APK_SHA256}, rc=${rc})" "" "${s3_log}"
                return 0
            fi
        fi
        if [[ -z "${MEASURED_TEST_APK_JSON}" ]]; then
            set +e
            MEASURED_TEST_APK_JSON="$(measure_artifact_sha256_json "${test_apk}" "${EXPECTED_TEST_APK_SHA256}" 2>>"${s3_log}")"
            rc=$?
            set -e
            if [[ "${rc}" -ne 0 ]] || [[ -z "${MEASURED_TEST_APK_JSON}" ]]; then
                MEASURED_TEST_APK_JSON=""
                t1="$(now_ms)"
                record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                    "FAIL" "$((t1 - t0))" "androidTest APK SHA-256 verification failed before adb install (${test_apk}, rc=${rc})" "" "${s3_log}"
                return 0
            fi
        fi
        local host_test_apk_sha
        host_test_apk_sha="$(extract_json_sha256 "${MEASURED_TEST_APK_JSON}")"

        echo "[android.s3] Installing & running hashed androidTest APK via am instrument against hashed APK (sha256=${host_apk_sha}, test_sha256=${host_test_apk_sha})..." >> "${s3_log}"
        : > "${instr_run_log}"
        set +e
        adb -s "${android_serial}" install -r "${test_apk}" >>"${s3_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "adb install -r of androidTest APK failed on ${android_serial} (rc=${rc})" "" "${s3_log}"
            return 0
        fi

        local pre_inst_apk_rc=0 pre_inst_test_rc=0
        set +e
        on_device_apk_sha="$(verify_android_installed_pkg_sha256 "${android_serial}" "design.selfware.substrate" "${host_apk_sha}" "${s3_log}")"
        pre_inst_apk_rc=$?
        on_device_test_apk_sha="$(verify_android_installed_pkg_sha256 "${android_serial}" "design.selfware.substrate.test" "${host_test_apk_sha}" "${s3_log}")"
        pre_inst_test_rc=$?
        set -e
        if [[ "${pre_inst_apk_rc}" -ne 0 ]] || [[ "${pre_inst_test_rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Pre-test on-device installed APK SHA-256 verification failed before am instrument (apk_rc=${pre_inst_apk_rc}, test_rc=${pre_inst_test_rc})" "" "${s3_log}"
            return 0
        fi

        set +e
        adb -s "${android_serial}" shell am instrument -w -r -e debug false design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner >"${instr_run_log}" 2>&1
        rc=$?
        cat "${instr_run_log}" >> "${s3_log}"
        set -e

        # Re-verify BOTH host APK files AND BOTH on-device installed packages AFTER instrumentation so nothing swapped APKs mid-run!
        local post_host_apk_json="" post_host_test_json="" post_host_apk_rc=0 post_host_test_rc=0
        set +e
        if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
            validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null 2>>"${s3_log}"
            post_host_apk_rc=$?
        fi
        if [[ "${post_host_apk_rc}" -eq 0 ]]; then
            post_host_apk_json="$(measure_artifact_sha256_json "${resolved_apk}" "${host_apk_sha}" 2>>"${s3_log}")"
            post_host_apk_rc=$?
        fi
        if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
            validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" >/dev/null 2>>"${s3_log}"
            post_host_test_rc=$?
        fi
        if [[ "${post_host_test_rc}" -eq 0 ]]; then
            post_host_test_json="$(measure_artifact_sha256_json "${test_apk}" "${host_test_apk_sha}" 2>>"${s3_log}")"
            post_host_test_rc=$?
        fi
        set -e
        if [[ "${post_host_apk_rc}" -ne 0 ]] || [[ "${post_host_test_rc}" -ne 0 ]] || [[ -z "${post_host_apk_json}" ]] || [[ -z "${post_host_test_json}" ]]; then
            MEASURED_APK_JSON=""
            MEASURED_TEST_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Post-test host APK or androidTest APK SHA-256 drifted during am instrument (apk_rc=${post_host_apk_rc}, test_rc=${post_host_test_rc})" "" "${s3_log}"
            return 0
        fi

        local post_apk_sha="" post_test_sha="" post_apk_rc=0 post_test_rc=0
        set +e
        post_apk_sha="$(verify_android_installed_pkg_sha256 "${android_serial}" "design.selfware.substrate" "${host_apk_sha}" "${s3_log}")"
        post_apk_rc=$?
        post_test_sha="$(verify_android_installed_pkg_sha256 "${android_serial}" "design.selfware.substrate.test" "${host_test_apk_sha}" "${s3_log}")"
        post_test_rc=$?
        set -e
        if [[ "${post_apk_rc}" -ne 0 ]] || [[ "${post_test_rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Post-test on-device installed APK SHA-256 drifted after am instrument (apk_rc=${post_apk_rc}, test_rc=${post_test_rc})" "" "${s3_log}"
            return 0
        fi
        on_device_apk_sha="${post_apk_sha}"
        on_device_test_apk_sha="${post_test_sha}"

        if [[ "${rc}" -ne 0 ]] || grep -q "FAILURES!!!" "${instr_run_log}"; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Artifact-bound androidTest instrumentation failed on ${android_serial} (rc=${rc})" "" "${s3_log}"
            return 0
        fi
        local instr_parsed instr_ok instr_count instr_summary
        instr_parsed="$(parse_android_instrumentation_results "" "${instr_run_log}")"
        IFS='|' read -r instr_ok instr_count instr_summary <<< "${instr_parsed}"
        if [[ "${instr_ok}" != "1" ]] || [[ "${instr_count:-0}" -le 0 ]]; then
            instr_ran=0
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Android instrumentation executed 0 tests or emitted no test summary on ${android_serial} (${instr_summary})" "" "${s3_log}"
            return 0
        fi
        instr_ran=1
        executed_instr_tests="${instr_count}"
        instr_note="artifact-bound androidTest PASS (${instr_summary}) + MainActivity launch"
    fi

    # Launch MainActivity, wait 5s, inspect PID, logcat, screenshot, and vault encryption.
    local launch_out
    set +e
    launch_out="$(adb -s "${android_serial}" shell am start -W -n design.selfware.substrate/.MainActivity 2>&1)"
    rc=$?
    set -e
    printf '%s\n' "${launch_out}" >> "${s3_log}"
    if [[ "${rc}" -ne 0 ]] || printf '%s\n' "${launch_out}" | grep -iE "Error type|Exception|unable to resolve" >/dev/null; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "Failed launching design.selfware.substrate/.MainActivity (rc=${rc})" "" "${s3_log}"
        return 0
    fi

    sleep 5

    adb -s "${android_serial}" logcat -d >"${logcat_file}" 2>&1 || true

    local app_pid
    app_pid="$(adb -s "${android_serial}" shell pidof design.selfware.substrate 2>/dev/null | tr -d '\r\n' || true)"
    echo "[android.s3] pidof design.selfware.substrate = ${app_pid:-<dead>}" >> "${s3_log}"

    # Check logcat for FATAL EXCEPTION or UnsatisfiedLinkError scoped to our package / native libs.
    local crash_findings
    crash_findings="$(python3 - "${logcat_file}" <<'PY'
import sys
lines = open(sys.argv[1], encoding="utf-8", errors="replace").read().splitlines()
hits = []
for i, line in enumerate(lines):
    if "UnsatisfiedLinkError" in line and ("selfware" in line.lower() or "substrate" in line.lower()):
        hits.append(line.strip())
    elif "FATAL EXCEPTION" in line:
        window = "\n".join(lines[i:i+15])
        if "design.selfware.substrate" in window or "SelfwareCoreJni" in window or "libselfware_mobile" in window:
            hits.append(line.strip())
    elif ("Fatal signal" in line or "SIGSEGV" in line or "SIGABRT" in line) and (
        "design.selfware.substrate" in line or "libselfware_mobile" in line
    ):
        hits.append(line.strip())
print(" | ".join(hits[:3]))
PY
)"

    if [[ -n "${crash_findings}" ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "Crash detected in logcat: ${crash_findings}" "" "${logcat_file}"
        return 0
    fi

    if [[ -z "${app_pid}" ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "Process design.selfware.substrate not alive after 5s" "" "${logcat_file}"
        return 0
    fi

    # Capture live screenshot.
    set +e
    adb -s "${android_serial}" exec-out screencap -p > "${screenshot_path}" 2>>"${s3_log}"
    rc=$?
    set -e
    local png_bytes
    png_bytes="$(verify_png_file "${screenshot_path}" 2>/dev/null || true)"
    if [[ "${rc}" -ne 0 ]] || [[ -z "${png_bytes}" ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "Live screencap failed or produced invalid PNG (rc=${rc})" "" "${s3_log}"
        return 0
    fi

    # Verify zero plaintext vault leakage inside sandboxed no_backup/ directory.
    local vault_audit_ran=0
    local vault_audit_note="vault audit unmeasured"
    local run_as_probe
    run_as_probe="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate ls no_backup 2>&1" | tr -d '\r' || true)"
    if printf '%s\n' "${run_as_probe}" | grep -iE "not debuggable|Permission denied|unknown package" >/dev/null; then
        vault_audit_note="vault run-as inspection skipped (non-debuggable build)"
    else
        local vault_files non_swmv_files raw_keys f magic vault_file_count
        vault_files="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate find no_backup/vault -type f 2>/dev/null" | tr -d '\r' || true)"
        non_swmv_files=""
        vault_file_count=0
        while IFS= read -r f; do
            [[ -z "${f}" ]] && continue
            vault_file_count="$((vault_file_count + 1))"
            magic="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate head -c 4 \"${f}\" 2>/dev/null" | tr -d '\r' || true)"
            if [[ "${magic}" != "SWMV" ]]; then
                non_swmv_files="${non_swmv_files} ${f}(magic=${magic:-empty})"
            fi
        done <<< "${vault_files}"

        # Also verify no raw plaintext .key file in no_backup/.
        raw_keys="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate find no_backup -maxdepth 2 -type f -name '*.key' 2>/dev/null" | tr -d '\r' || true)"

        if [[ -n "${non_swmv_files}" ]] || [[ -n "${raw_keys}" ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "plaintext/non-SWMV vault file detected: non_swmv=[${non_swmv_files# }] raw_keys=[${raw_keys}]" \
                "${screenshot_path}" "${s3_log}"
            return 0
        fi

        if [[ "${vault_file_count}" -eq 0 ]]; then
            vault_audit_ran=0
            vault_audit_note="0 vault files present (vault cipher unmeasured)"
        else
            vault_audit_ran=1
            vault_audit_note="${vault_file_count} vault file(s) SWMV envelope header verified"
        fi
    fi

    if [[ -z "${MEASURED_TEST_APK_JSON}" ]] && [[ -f "${test_apk}" ]]; then
        set +e
        MEASURED_TEST_APK_JSON="$(measure_artifact_sha256_json "${test_apk}" "${EXPECTED_TEST_APK_SHA256}" 2>>"${s3_log}")"
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]] || [[ -z "${MEASURED_TEST_APK_JSON}" ]]; then
            MEASURED_TEST_APK_JSON=""
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "androidTest APK SHA-256 verification failed or mismatched --expected-test-apk-sha256 (${test_apk}, rc=${rc})" \
                "${screenshot_path}" "${s3_log}"
            return 0
        fi
    fi
    if [[ -n "${EXPECTED_TEST_APK_SHA256}" ]] && [[ -z "${MEASURED_TEST_APK_JSON}" ]]; then
        t1="$(now_ms)"
        record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
            "FAIL" "$((t1 - t0))" "--expected-test-apk-sha256 was set, but no androidTest APK was found or built" \
            "${screenshot_path}" "${s3_log}"
        return 0
    fi

    t1="$(now_ms)"
    dur="$((t1 - t0))"
    local s3_status="PASS"
    if [[ "${instr_ran}" -eq 0 ]] || [[ "${executed_instr_tests}" -le 0 ]] || [[ "${vault_audit_ran}" -eq 0 ]]; then
        s3_status="SKIP"
    fi
    local apk_hash_note=""
    if [[ -n "${MEASURED_APK_JSON}" ]]; then
        apk_hash_note="; apk_sha256=$(extract_json_sha256 "${MEASURED_APK_JSON}")"
    fi
    if [[ -n "${on_device_apk_sha}" ]] && [[ "${on_device_apk_sha}" != "UNPROBED_STUB_SHELL" ]]; then
        apk_hash_note="${apk_hash_note}; on_device_apk_sha256=${on_device_apk_sha}"
    fi
    if [[ -n "${MEASURED_TEST_APK_JSON}" ]]; then
        apk_hash_note="${apk_hash_note}; androidTest_sha256=$(extract_json_sha256 "${MEASURED_TEST_APK_JSON}")"
    fi
    if [[ -n "${on_device_test_apk_sha}" ]] && [[ "${on_device_test_apk_sha}" != "UNPROBED_STUB_SHELL" ]]; then
        apk_hash_note="${apk_hash_note}; on_device_androidTest_sha256=${on_device_test_apk_sha}"
    fi
    local s3_exec=0 s3_pass=0 s3_fail=0
    if [[ "${s3_status}" == "PASS" ]]; then
        s3_exec="${executed_instr_tests}"
        s3_pass="${executed_instr_tests}"
    elif [[ "${s3_status}" == "FAIL" ]]; then
        s3_exec="${executed_instr_tests}"
        s3_fail=1
    fi
    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
        "${s3_status}" "${dur}" "${instr_note}; pid=${app_pid} alive 5s; 0 fatal logcat errors; ${vault_audit_note}; screenshot ${png_bytes} B${apk_hash_note}" \
        "${screenshot_path}" "${s3_log}" "${s3_exec}" "${s3_pass}" "${s3_fail}" "serial:${android_serial}"
}

# ---- Stage 5: Emit Structured JSON + Markdown Reports -----------------------
emit_reports() {
    local report_json="${ARTIFACTS_DIR}/mobile_validation_report.json"
    local report_md="${ARTIFACTS_DIR}/mobile_validation_report.md"
    local git_sha host_os host_arch xcode_ver adb_ver rebind_rc

    # Final fail-closed `shasum -a 256` re-verification right before artifact evidence binding!
    if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
        set +e
        validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null
        rebind_rc=$?
        if [[ "${rebind_rc}" -eq 0 ]]; then
            MEASURED_APK_JSON="$(measure_artifact_sha256_json "${APK_PATH_ARG}" "${EXPLICIT_APK_SHA256}")"
            rebind_rc=$?
        fi
        set -e
        if [[ "${rebind_rc}" -ne 0 ]] || [[ -z "${MEASURED_APK_JSON}" ]]; then
            MEASURED_APK_JSON=""
            record_result "android.apk_binding" "android" "Android Explicit APK SHA-256 Evidence Binding" \
                "FAIL" "0" "Explicit --apk SHA-256 verification failed right before receipt binding (pinned=${EXPLICIT_APK_SHA256}, rc=${rebind_rc})" "" ""
        fi
    fi
    if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
        set +e
        validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" >/dev/null
        rebind_rc=$?
        if [[ "${rebind_rc}" -eq 0 ]]; then
            MEASURED_TEST_APK_JSON="$(measure_artifact_sha256_json "${TEST_APK_PATH_ARG}" "${EXPLICIT_TEST_APK_SHA256}")"
            rebind_rc=$?
        fi
        set -e
        if [[ "${rebind_rc}" -ne 0 ]] || [[ -z "${MEASURED_TEST_APK_JSON}" ]]; then
            MEASURED_TEST_APK_JSON=""
            record_result "android.test_apk_binding" "android" "Android Explicit androidTest APK SHA-256 Evidence Binding" \
                "FAIL" "0" "Explicit --test-apk SHA-256 verification failed right before receipt binding (pinned=${EXPLICIT_TEST_APK_SHA256}, rc=${rebind_rc})" "" ""
        fi
    fi

    git_sha="$(git -C "${REPO_ROOT}" rev-parse --short=12 HEAD 2>/dev/null || echo "unknown")"
    local git_full_sha="${SELFWARE_GIT_COMMIT_SHA:-${GITHUB_SHA:-}}"
    if [[ -z "${git_full_sha}" ]]; then
        git_full_sha="$(git -C "${REPO_ROOT}" rev-parse HEAD 2>/dev/null || echo "")"
    fi
    host_os="$(uname -s)"
    host_arch="$(uname -m)"
    if command -v xcodebuild >/dev/null 2>&1 && xcodebuild -version >/dev/null 2>&1; then
        xcode_ver="$(xcodebuild -version | tr '\n' ' ' | sed 's/[[:space:]]*$//')"
    else
        xcode_ver="unavailable"
    fi
    if command -v adb >/dev/null 2>&1; then
        adb_ver="$(adb version 2>/dev/null | awk 'NR==1' || echo "unavailable")"
    else
        adb_ver="unavailable"
    fi

    local receipt_json="${ARTIFACTS_DIR}/mobile_artifact_bound_receipt.json"
    local combined_log="${LOGS_DIR}/validation_session_combined.log"

    SELFWARE_REPORT_GIT_COMMIT_SHA="${git_full_sha}" python3 - "${RESULTS_JSONL}" "${report_json}" "${report_md}" "${receipt_json}" "${git_sha}" "${host_os}" "${host_arch}" \
        "${xcode_ver}" "${adb_ver}" "${ARTIFACTS_DIR}" "${DEVELOPER_DIR:-}" "${ANDROID_HOME:-}" "${STRICT_MODE}" \
        "${RUN_RUST}" "${RUN_MACOS}" "${RUN_IOS}" "${RUN_ANDROID}" \
        "${MEASURED_XCFW_JSON}" "${MEASURED_IPA_JSON}" "${MEASURED_APK_JSON}" "${MEASURED_TEST_APK_JSON}" \
        "${VALIDATION_SESSION_ID}" "${VALIDATION_BUILD_ID}" "${SELECTED_IOS_KIND}" "${SELECTED_IOS_UDID}" "${SELECTED_ANDROID_SERIAL}" \
        "${combined_log}" <<'PY'
import datetime, hashlib, hmac, json, os, pathlib, re, stat, sys

(
    jsonl_path,
    report_json_path,
    report_md_path,
    receipt_json_path,
    git_sha,
    host_os,
    host_arch,
    xcode_ver,
    adb_ver,
    artifacts_dir,
    developer_dir,
    android_home,
    strict_mode_raw,
    run_rust_raw,
    run_macos_raw,
    run_ios_raw,
    run_android_raw,
    xcfw_json_raw,
    ipa_json_raw,
    apk_json_raw,
    test_apk_json_raw,
    session_id_raw,
    build_id_raw,
    selected_ios_kind_raw,
    selected_ios_udid_raw,
    selected_android_serial_raw,
    combined_log_path_raw,
) = sys.argv[1:]
strict_mode = strict_mode_raw == "1"
session_id = session_id_raw.strip() or f"mobile-val-{git_sha}"
build_id = build_id_raw.strip() or f"local-{session_id}"
selected_ios_kind = selected_ios_kind_raw.strip()
selected_ios_udid = selected_ios_udid_raw.strip()
selected_android_serial = selected_android_serial_raw.strip()

def parse_optional_art(raw: str):
    if not raw.strip():
        return None
    obj = json.loads(raw)
    sha = str(obj.get("sha256", "")).strip().lower()
    if not re.match(r"^[0-9a-f]{64}$", sha) or sha == ("0" * 64):
        return None
    return obj

artifacts_evidence = {
    "xcframework": parse_optional_art(xcfw_json_raw),
    "ipa": parse_optional_art(ipa_json_raw),
    "apk": parse_optional_art(apk_json_raw),
    "android_test_apk": parse_optional_art(test_apk_json_raw),
}

stages = []
with open(jsonl_path, encoding="utf-8") as f:
    for line in f:
        line = line.strip()
        if line:
            stages.append(json.loads(line))

for st_row in stages:
    st_row.setdefault("session_id", session_id)
    st_row.setdefault("build_id", build_id)
    if st_row.get("group") == "ios" and selected_ios_udid:
        if selected_ios_kind == "device":
            st_row.setdefault("device_udid", selected_ios_udid)
        else:
            st_row.setdefault("simulator_udid", selected_ios_udid)
    elif st_row.get("group") == "android" and selected_android_serial:
        st_row.setdefault("device_serial", selected_android_serial)

combined_chunks = []
for st_row in stages:
    lp = st_row.get("log") or st_row.get("session_log_path")
    if isinstance(lp, str) and lp.strip():
        try:
            lst = os.lstat(lp)
            if not stat.S_ISLNK(lst.st_mode) and stat.S_ISREG(lst.st_mode) and lst.st_size > 0:
                with open(lp, "rb") as lfh:
                    lbytes = lfh.read()
                if lbytes and lbytes.decode("utf-8", errors="replace").strip():
                    st_row["session_log_sha256"] = hashlib.sha256(lbytes).hexdigest()
                    header = f"===== [{st_row.get('id', 'stage')}] {lp} =====\n".encode("utf-8")
                    combined_chunks.append(header + lbytes + (b"" if lbytes.endswith(b"\n") else b"\n"))
        except OSError:
            pass

combined_log_path = None
combined_log_sha256 = None
if combined_chunks and combined_log_path_raw:
    combined_bytes = b"".join(combined_chunks)
    with open(combined_log_path_raw, "wb") as cfh:
        cfh.write(combined_bytes)
    combined_log_path = combined_log_path_raw
    combined_log_sha256 = hashlib.sha256(combined_bytes).hexdigest()

total_executed_tests = sum(int(s.get("executed_tests", 0) or 0) for s in stages)
total_passed_tests = sum(int(s.get("passed_tests", 0) or 0) for s in stages)
total_failed_tests = sum(int(s.get("failed_tests", 0) or 0) for s in stages)
total_ignored_tests = sum(int(s.get("ignored_tests", 0) or 0) for s in stages)

passed = sum(1 for s in stages if s["status"] == "PASS")
failed = sum(1 for s in stages if s["status"] == "FAIL")
skipped = sum(1 for s in stages if s["status"] == "SKIP")
total_ms = sum(int(s.get("duration_ms", 0)) for s in stages)

# Derive every stage outcome strictly from recorded stage execution results (AGENTS.md Rule 3).
# Never mark skipped or unexecuted stages as "passed".
outcomes = {}
for s in stages:
    sid = str(s.get("id", "")).strip()
    st = str(s.get("status", "")).strip().upper()
    if not sid:
        continue
    if st == "PASS":
        outcomes[sid] = "passed"
    elif st == "FAIL":
        outcomes[sid] = "failed"
    elif st == "SKIP":
        outcomes[sid] = "skipped"
    else:
        outcomes[sid] = "unverified"

expected_stage_ids = []
if run_rust_raw == "1":
    expected_stage_ids.append("rust.core")
if run_macos_raw == "1":
    expected_stage_ids.append("macos.preview")
if run_ios_raw == "1":
    expected_stage_ids.extend(["ios.s1", "ios.s2", "ios.s3"])
if run_android_raw == "1":
    expected_stage_ids.extend(["android.s1", "android.s2", "android.s3"])

unexecuted_stages = []
for req_sid in expected_stage_ids:
    if req_sid not in outcomes:
        outcomes[req_sid] = "unverified"
        unexecuted_stages.append(req_sid)

# Fail closed if any iOS or Android stage claimed PASS without measured artifact SHA-256 evidence.
ios_passed = any(s["group"] == "ios" and s["status"] == "PASS" for s in stages)
android_passed = any(s["group"] == "android" and s["status"] == "PASS" for s in stages)
missing_bound_hashes = []
if ios_passed and artifacts_evidence["xcframework"] is None:
    missing_bound_hashes.append("SelfwareCore.xcframework")
if android_passed and artifacts_evidence["apk"] is None:
    missing_bound_hashes.append("app-debug.apk")
if missing_bound_hashes:
    outcomes["artifact_hash_binding"] = "failed"

# Fail closed if any PASS stage lacks positive measured test counts or verified execution log SHA-256.
unmeasured_pass_stages = [
    str(s.get("id", ""))
    for s in stages
    if s.get("status") == "PASS"
    and (
        int(s.get("executed_tests", 0) or 0) <= 0
        or int(s.get("passed_tests", 0) or 0) <= 0
        or not s.get("session_log_sha256")
    )
]
for bad_sid in unmeasured_pass_stages:
    if bad_sid:
        outcomes[bad_sid] = "failed"

if failed > 0 or missing_bound_hashes or unmeasured_pass_stages or any(v == "failed" for v in outcomes.values()):
    overall = "FAIL"
    receipt_status = "failed"
elif skipped > 0 or any(v == "skipped" for v in outcomes.values()):
    overall = "FAIL_STRICT_SKIP" if strict_mode else "INCOMPLETE_SKIP"
    receipt_status = "skipped"
elif passed == 0 or total_executed_tests <= 0 or total_passed_tests <= 0 or not combined_log_sha256 or not outcomes or unexecuted_stages or any(v != "passed" for v in outcomes.values()):
    overall = "FAIL_STRICT_SKIP" if strict_mode else "INCOMPLETE_SKIP"
    receipt_status = "unverified"
else:
    overall = "PASS"
    receipt_status = "passed"

screenshots = {}
for name in ("ios_simulator_phi.png", "android_emulator_phi.png"):
    p = os.path.join(artifacts_dir, name)
    if os.path.isfile(p) and os.path.getsize(p) > 0:
        with open(p, "rb") as sf:
            s_sha = hashlib.sha256(sf.read()).hexdigest()
        screenshots[name] = {"path": p, "bytes": os.path.getsize(p), "sha256": s_sha}

now_utc = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
verified = (overall == "PASS") and (receipt_status == "passed")

def compute_ms8_sha256(path_str: str):
    p = pathlib.Path(path_str)
    try:
        st = os.lstat(p)
    except FileNotFoundError:
        return None
    if stat.S_ISLNK(st.st_mode):
        return None
    open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    if stat.S_ISREG(st.st_mode):
        h = hashlib.sha256()
        total = 0
        fd = os.open(os.fspath(p), open_flags)
        with os.fdopen(fd, "rb") as fh:
            while True:
                chunk = fh.read(65536)
                if not chunk:
                    break
                total += len(chunk)
                h.update(chunk)
        return h.hexdigest() if total > 0 else None
    if stat.S_ISDIR(st.st_mode):
        entries = []
        stack = [p]
        while stack:
            cur = stack.pop()
            for name in sorted(os.listdir(cur)):
                child = cur / name
                cst = os.lstat(child)
                if stat.S_ISLNK(cst.st_mode):
                    raise ValueError(f"refusing symlink inside artifact bundle: {child}")
                if stat.S_ISDIR(cst.st_mode):
                    stack.append(child)
                elif stat.S_ISREG(cst.st_mode):
                    fh_sha = hashlib.sha256()
                    flen = 0
                    fd = os.open(os.fspath(child), open_flags)
                    with os.fdopen(fd, "rb") as fh:
                        while True:
                            chunk = fh.read(65536)
                            if not chunk:
                                break
                            flen += len(chunk)
                            fh_sha.update(chunk)
                    if flen <= 0:
                        return None
                    entries.append((child.relative_to(p).as_posix(), fh_sha.hexdigest(), flen))
                else:
                    raise ValueError(
                        f"refusing non-regular/non-directory entry inside artifact bundle '{p}': {child}"
                    )
        if not entries:
            return None
        entries.sort(key=lambda it: it[0])
        bh = hashlib.sha256()
        bh.update(b"SELFWARE_DIR_BUNDLE_SHA256_V1\x00")
        for rel_p, f_sha, f_len in entries:
            bh.update((rel_p + "\x00" + str(f_len) + "\x00" + f_sha + "\n").encode("utf-8"))
        return bh.hexdigest()
    return None

ms8_artifacts = {}
for art_key, art_info in artifacts_evidence.items():
    if art_info is None:
        continue
    art_path = str(art_info.get("path", "")).strip()
    if not art_path:
        continue
    try:
        ms8_sha = compute_ms8_sha256(art_path)
    except ValueError:
        ms8_sha = None
    if ms8_sha:
        ms8_artifacts[art_key] = {"path": art_path, "sha256": ms8_sha}

artifact_sha_lookup = {k: v["sha256"] for k, v in ms8_artifacts.items()}
suite_evidence = {}
for st_row in stages:
    sid = str(st_row.get("id", "")).strip()
    if not sid:
        continue
    st_mapped = outcomes.get(sid, "unverified")
    st_exec = int(st_row.get("executed_tests", 0) or 0)
    st_pass = int(st_row.get("passed_tests", 0) or 0)
    st_fail = int(st_row.get("failed_tests", 0) or 0)
    st_ignored = max(0, int(st_row.get("ignored_tests", 0) or 0))
    st_skip = 1 if st_mapped == "skipped" else max(0, int(st_row.get("skipped_tests", 0) or 0))
    if st_mapped == "failed" and st_fail <= 0:
        st_fail = 1
    ev_entry = {
        "status": st_mapped,
        "verified": st_mapped == "passed",
        "executed_tests": st_exec,
        "passed_tests": st_pass,
        "failed_tests": st_fail,
        "error_tests": 0,
        "skipped_tests": st_skip,
        "ignored_tests": st_ignored,
        "artifact_sha256s": dict(artifact_sha_lookup),
        "evidence_source": f"validation_report_json:{report_json_path}#{sid}",
        "session_id": st_row.get("session_id") or session_id,
        "build_id": st_row.get("build_id") or build_id,
    }
    if st_ignored > 0:
        ev_entry["ignored_tests_status"] = "IGNORED/UNEXECUTED"
    for tk in ("simulator_udid", "device_udid", "device_serial"):
        if st_row.get(tk):
            ev_entry[tk] = st_row[tk]
    if st_row.get("session_log_path"):
        ev_entry["session_log_path"] = st_row["session_log_path"]
    if st_row.get("session_log_sha256"):
        ev_entry["session_log_sha256"] = st_row["session_log_sha256"]
        ev_entry["log_sha256"] = st_row["session_log_sha256"]
    elif combined_log_sha256:
        ev_entry["log_sha256"] = combined_log_sha256
    suite_evidence[sid] = ev_entry

raw_git_commit_sha = os.environ.get("SELFWARE_REPORT_GIT_COMMIT_SHA", "").strip().lower()
git_commit_sha = (
    raw_git_commit_sha
    if (re.match(r"^[0-9a-f]{40}$", raw_git_commit_sha) and raw_git_commit_sha != ("0" * 40))
    else None
)
if git_commit_sha is None and receipt_status == "passed":
    receipt_status = "unverified"
    verified = False

payload = {
    "schema_version": 2,
    "generated_at_utc": now_utc,
    "git_commit": git_sha,
    "git_commit_sha": git_commit_sha,
    "strict_mode": strict_mode,
    "status": receipt_status,
    "verified": verified,
    "session_id": session_id,
    "build_id": build_id,
    "simulator_udid": selected_ios_udid if (selected_ios_udid and selected_ios_kind != "device") else None,
    "device_udid": selected_ios_udid if (selected_ios_udid and selected_ios_kind == "device") else None,
    "device_serial": selected_android_serial or None,
    "session_log_path": combined_log_path,
    "session_log_sha256": combined_log_sha256,
    "log_sha256": combined_log_sha256,
    "executed_tests": total_executed_tests,
    "passed_tests": total_passed_tests,
    "failed_tests": total_failed_tests if receipt_status != "failed" else max(1, total_failed_tests),
    "error_tests": 0,
    "skipped_tests": skipped,
    "ignored_tests": total_ignored_tests,
    "ignored_tests_status": "IGNORED/UNEXECUTED" if total_ignored_tests > 0 else "NONE",
    "host": {
        "os": host_os,
        "arch": host_arch,
        "developer_dir": developer_dir or None,
        "xcode": xcode_ver,
        "android_home": android_home or None,
        "adb": adb_ver,
    },
    "overall_status": overall,
    "missing_artifact_hashes": missing_bound_hashes,
    "unexecuted_stages": unexecuted_stages,
    "outcomes": outcomes,
    "suite_evidence": suite_evidence,
    "summary": {
        "total": len(stages),
        "passed": passed,
        "failed": failed,
        "skipped": skipped,
        "executed_tests": total_executed_tests,
        "passed_tests": total_passed_tests,
        "failed_tests": total_failed_tests,
        "skipped_tests": skipped,
        "ignored_tests": total_ignored_tests,
        "total_duration_ms": total_ms,
    },
    "artifacts_dir": artifacts_dir,
    "artifacts": artifacts_evidence,
    "screenshots": screenshots,
    "stages": stages,
}

with open(report_json_path, "w", encoding="utf-8") as f:
    json.dump(payload, f, indent=2, ensure_ascii=False)
    f.write("\n")

if ms8_artifacts and outcomes:
    ms8_receipt = {
        "schema_version": "selfware.mobile_artifact_bound_evidence.v1",
        "generated_utc": now_utc,
        "git_commit_sha": git_commit_sha,
        "status": receipt_status,
        "verified": receipt_status == "passed",
        "session_id": session_id,
        "build_id": build_id,
        "executed_tests": total_executed_tests,
        "passed_tests": total_passed_tests,
        "failed_tests": total_failed_tests if receipt_status != "failed" else max(1, total_failed_tests),
        "error_tests": 0,
        "skipped_tests": skipped,
        "session_log_path": combined_log_path,
        "session_log_sha256": combined_log_sha256,
        "log_sha256": combined_log_sha256,
        "artifacts": ms8_artifacts,
        "expected_artifact_sha256s": dict(artifact_sha_lookup),
        "outcomes": outcomes,
        "suite_evidence": suite_evidence,
    }
    if selected_ios_udid:
        if selected_ios_kind == "device":
            ms8_receipt["device_udid"] = selected_ios_udid
        else:
            ms8_receipt["simulator_udid"] = selected_ios_udid
    if selected_android_serial:
        ms8_receipt["device_serial"] = selected_android_serial
    hmac_key_env = os.environ.get("SELFWARE_RECEIPT_HMAC_KEY", "").strip()
    hmac_key_bytes = (
        hmac_key_env.encode("utf-8")
        if hmac_key_env
        else b"SELFWARE_MS8_ARTIFACT_BOUND_RECEIPT_INTEGRITY_SEAL_V1"
    )
    canonical_body = {
        str(k): v
        for k, v in ms8_receipt.items()
        if str(k) not in ("receipt_integrity_algorithm", "receipt_integrity_hmac_sha256")
    }
    seal_payload = b"SELFWARE_MS8_RECEIPT_CANONICAL_V1\x00" + json.dumps(
        canonical_body,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=True,
    ).encode("utf-8")
    ms8_receipt["receipt_integrity_algorithm"] = "hmac-sha256-v1"
    ms8_receipt["receipt_integrity_hmac_sha256"] = hmac.new(
        hmac_key_bytes,
        seal_payload,
        hashlib.sha256,
    ).hexdigest()
    with open(receipt_json_path, "w", encoding="utf-8") as rf:
        json.dump(ms8_receipt, rf, indent=2, sort_keys=True)
        rf.write("\n")

lines = [
    f"# Selfware Mobile Substrate Validation Report (`{git_sha}`)",
    "",
    f"- **Generated (UTC):** `{now_utc}`",
    f"- **Host:** `{host_os}/{host_arch}`",
    f"- **Xcode:** `{xcode_ver}`",
    f"- **Android SDK (`ANDROID_HOME`):** `{android_home or 'unset'}`",
    f"- **Strict Mode (`--strict`):** `{strict_mode}`",
    f"- **Verified:** `{verified}`",
    f"- **Overall Status:** **{overall}** (`{passed}` PASS · `{failed}` FAIL · `{skipped}` SKIP · `{total_ms}` ms)",
    f"- **Artifacts Directory:** `{artifacts_dir}`",
    "",
    "| Stage | Check | Status | Duration (ms) | Details | Artifact |",
    "| :--- | :--- | :--- | ---: | :--- | :--- |",
]

for s in stages:
    art = s["artifact"] or "—"
    if art != "—":
        art = f"`{os.path.basename(art)}`"
    details = s["details"].replace("|", "\\|")
    lines.append(
        f"| `{s['id']}` | {s['title']} | **{s['status']}** | {s['duration_ms']} | {details} | {art} |"
    )

present_artifacts = [(k, v) for k, v in artifacts_evidence.items() if v is not None]
if present_artifacts:
    lines.extend([
        "",
        "## Artifact SHA-256 Evidence",
        "",
        "| Artifact | SHA-256 | Size (Bytes) | Path |",
        "| :--- | :--- | ---: | :--- |",
    ])
    for k, info in present_artifacts:
        lines.append(f"| `{k}` | `{info['sha256']}` | {info['size_bytes']} | `{info['path']}` |")

if screenshots:
    lines.extend(["", "## Captured Live Screenshots", ""])
    for name, info in screenshots.items():
        lines.append(f"- `{name}` — `{info['bytes']}` bytes · `sha256={info['sha256']}` (`{info['path']}`)")

lines.append("")
with open(report_md_path, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
if missing_bound_hashes:
    sys.exit(4)
PY

    echo ""
    echo "=== [Stage 5] Validation Summary ==="
    echo "  PASS: ${PASS_COUNT} | FAIL: ${FAIL_COUNT} | SKIP: ${SKIP_COUNT}"
    echo "  JSON report : ${report_json}"
    echo "  MD report   : ${report_md}"
}

# ---- Main Execution ---------------------------------------------------------
echo "=== Selfware Mobile Simulator & Real-Device Validation Suite ==="
echo "  Repo root     : ${REPO_ROOT}"
echo "  Artifacts dir : ${ARTIFACTS_DIR}"

discover_environment

if [[ "${RUN_RUST}" -eq 1 ]]; then
    run_stage_rust
fi
if [[ "${RUN_MACOS}" -eq 1 ]]; then
    run_stage_macos
fi
if [[ "${RUN_IOS}" -eq 1 ]]; then
    run_stage_ios
fi
if [[ "${RUN_ANDROID}" -eq 1 ]]; then
    run_stage_android
fi

emit_reports

if [[ "${FAIL_COUNT}" -gt 0 ]]; then
    exit 1
fi
if [[ "${SKIP_COUNT}" -gt 0 ]] || [[ "${PASS_COUNT}" -eq 0 ]]; then
    echo "Validation incomplete (fail-closed): SKIP_COUNT=${SKIP_COUNT}, PASS_COUNT=${PASS_COUNT}" >&2
    if [[ "${REPORT_ONLY}" -eq 1 ]]; then
        exit 2
    fi
    exit 1
fi
exit 0
