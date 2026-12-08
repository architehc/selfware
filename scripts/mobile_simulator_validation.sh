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
APK_PATH_ARG=""
XCFRAMEWORK_PATH_ARG=""
ARTIFACTS_DIR="${REPO_ROOT}/target/mobile-validation-artifacts"
KEEP_EMULATORS=0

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
  --xcframework <path>          Prebuilt SelfwareCore.xcframework directory.
                                If omitted, builds local Rust target(s) + xcframework
  --artifacts-dir <dir>         Directory for screenshots, logs, and reports
                                (default: ./target/mobile-validation-artifacts)
  --keep-emulators              Keep simulators/emulators booted by this script running on exit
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
            APK_PATH_ARG="$(abs_path "$2")"
            shift 2
            ;;
        --xcframework)
            require_arg_value "$1" "$#"
            XCFRAMEWORK_PATH_ARG="$(abs_path "$2")"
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
RESULTS_JSONL="${WORK_DIR}/results.jsonl"
: > "${RESULTS_JSONL}"

mkdir -p "${ARTIFACTS_DIR}" "${ARTIFACTS_DIR}/logs"
LOGS_DIR="${ARTIFACTS_DIR}/logs"

CREATED_MACOS_SWIFT_BUILD=0
CREATED_IOS_FRAMEWORKS_DIR=0
CREATED_IOS_XCFRAMEWORK=0
CREATED_IOS_XCODEPROJ=0
CREATED_ANDROID_JNI_DIR=0
CREATED_ANDROID_SO=0
CREATED_ANDROID_JNI_SO=0

STARTED_IOS_SIM_UDID=""
STARTED_ANDROID_EMU_PID=""
STARTED_ANDROID_EMU_SERIAL=""

PASS_COUNT=0
FAIL_COUNT=0
SKIP_COUNT=0

cleanup() {
    local exit_rc=$?
    set +e

    if [[ "${CREATED_IOS_XCFRAMEWORK}" -eq 1 ]]; then
        rm -rf "${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework"
    fi
    if [[ "${CREATED_IOS_FRAMEWORKS_DIR}" -eq 1 ]]; then
        rmdir "${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp/Frameworks" 2>/dev/null || true
    fi
    if [[ "${CREATED_IOS_XCODEPROJ}" -eq 1 ]]; then
        rm -rf "${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj"
    fi
    if [[ "${CREATED_MACOS_SWIFT_BUILD}" -eq 1 ]]; then
        rm -rf "${REPO_ROOT}/mobile/ios/SelfwareSubstrate/.build"
    fi
    if [[ "${CREATED_ANDROID_SO}" -eq 1 ]]; then
        rm -f "${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so"
    fi
    if [[ "${CREATED_ANDROID_JNI_SO}" -eq 1 ]]; then
        rm -f "${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile_jni.so"
    fi
    if [[ "${CREATED_ANDROID_JNI_DIR}" -eq 1 ]]; then
        rmdir "${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a" 2>/dev/null || true
        rmdir "${REPO_ROOT}/mobile/android/SelfwareSubstrate/app/src/main/jniLibs" 2>/dev/null || true
    fi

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

verify_png_file() {
    local png_path="$1"
    python3 - "${png_path}" <<'PY'
import os, sys
p = sys.argv[1]
if not os.path.isfile(p):
    sys.exit(1)
size = os.path.getsize(p)
if size < 64:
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

    python3 - "${RESULTS_JSONL}" "${stage_id}" "${group}" "${title}" "${status}" "${duration_ms}" "${details}" "${artifact_path}" "${log_path}" <<'PY'
import json, sys
out_path, sid, group, title, status, dur, details, artifact, log_path = sys.argv[1:]
row = {
    "id": sid,
    "group": group,
    "title": title,
    "status": status,
    "duration_ms": int(dur),
    "details": details,
    "artifact": artifact or None,
    "log": log_path or None,
}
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
    (cd "${REPO_ROOT}" && cargo test -p selfware-mobile) >"${log_file}" 2>&1
    rc=$?
    set -e
    t1="$(now_ms)"
    dur="$((t1 - t0))"

    summary="$(python3 - "${log_file}" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
passed = failed = ignored = suites = 0
for m in re.finditer(r"test result:\s+\w+\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;\s+(\d+)\s+ignored", text):
    suites += 1
    passed += int(m.group(1))
    failed += int(m.group(2))
    ignored += int(m.group(3))
print(f"{suites} suite(s): {passed} passed, {failed} failed, {ignored} ignored")
PY
)"

    if [[ "${rc}" -eq 0 ]]; then
        record_result "rust.core" "rust" "Rust Core (cargo test -p selfware-mobile)" \
            "PASS" "${dur}" "${summary}" "" "${log_file}"
    else
        record_result "rust.core" "rust" "Rust Core (cargo test -p selfware-mobile)" \
            "FAIL" "${dur}" "cargo test exited ${rc} (${summary})" "" "${log_file}"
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
    if [[ "${rc}" -eq 0 ]]; then
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "PASS" "${dur}" "${link_summary}" "" "${log_file}"
    else
        record_result "macos.preview" "macos" "macOS SwiftUI Preview (--build-only)" \
            "FAIL" "${dur}" "${link_summary}" "" "${log_file}"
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
    is_ios_runtime = bool(m)
    for d in devices:
        if not d.get("isAvailable", False):
            continue
        udid = d.get("udid", "")
        name = d.get("name", "")
        state = d.get("state", "Shutdown")
        booted = "1" if state == "Booted" else "0"

        if requested != "auto" and udid == requested:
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

        set +e
        (
            set -euo pipefail
            cd "${REPO_ROOT}"
            CARGO_TARGET_DIR="${cargo_target_dir}" cargo rustc --release -p selfware-mobile --target "${rust_target}" --lib --crate-type staticlib
            rm -rf "${xcfw_src}"
            xcodebuild -create-xcframework \
                -library "${cargo_target_dir}/${rust_target}/release/libselfware_mobile.a" \
                -headers "${headers_dir}" \
                -output "${xcfw_src}"
        ) >>"${s1_log}" 2>&1
        rc=$?
        set -e

        if [[ "${rc}" -ne 0 ]] || [[ ! -d "${xcfw_src}" ]]; then
            t1="$(now_ms)"
            record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
                "FAIL" "$((t1 - t0))" "Failed building ${rust_target} / SelfwareCore.xcframework (rc=${rc})" "" "${s1_log}"
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
            return 0
        fi
    fi

    # Stage into mobile/ios/SelfwareSubstrateApp/Frameworks/ and run XcodeGen (cleaned on exit via trap).
    local app_dir="${REPO_ROOT}/mobile/ios/SelfwareSubstrateApp"
    local frameworks_dir="${app_dir}/Frameworks"
    local staged_xcfw="${frameworks_dir}/SelfwareCore.xcframework"
    local xcodeproj="${app_dir}/SelfwareSubstrate.xcodeproj"

    if [[ ! -d "${frameworks_dir}" ]]; then
        CREATED_IOS_FRAMEWORKS_DIR=1
    fi
    if [[ ! -d "${staged_xcfw}" ]]; then
        CREATED_IOS_XCFRAMEWORK=1
    fi
    if [[ ! -d "${xcodeproj}" ]]; then
        CREATED_IOS_XCODEPROJ=1
    fi

    set +e
    (
        set -euo pipefail
        mkdir -p "${frameworks_dir}"
        rm -rf "${staged_xcfw}"
        cp -R "${xcfw_src}" "${staged_xcfw}"
        xcodegen generate \
            --spec "${app_dir}/project.yml" \
            --project "${app_dir}"
    ) >>"${s1_log}" 2>&1
    rc=$?
    set -e
    t1="$(now_ms)"
    dur="$((t1 - t0))"

    if [[ "${rc}" -ne 0 ]] || [[ ! -f "${xcodeproj}/project.pbxproj" ]]; then
        record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
            "FAIL" "${dur}" "XcodeGen project generation failed (rc=${rc})" "" "${s1_log}"
        record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
            "SKIP" "0" "SKIP (blocked by iOS S1 failure)" "" ""
        return 0
    fi

    record_result "ios.s1" "ios" "iOS S1: SelfwareCore.xcframework + XcodeGen" \
        "PASS" "${dur}" "Staged SelfwareCore.xcframework & generated SelfwareSubstrate.xcodeproj (${ios_kind}: ${ios_name})" \
        "" "${s1_log}"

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

    # Check if SelfwareSubstrateTests is configured in the generated Xcode project.
    local has_test_target
    has_test_target="$(python3 - "${xcodeproj}" <<'PY'
import json, subprocess, sys
try:
    raw = subprocess.check_output(
        ["xcodebuild", "-project", sys.argv[1], "-list", "-json"],
        stderr=subprocess.DEVNULL,
        text=True,
    )
    info = json.loads(raw)
    targets = info.get("project", {}).get("targets", [])
    print("1" if "SelfwareSubstrateTests" in targets else "0")
except Exception:
    print("0")
PY
)"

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
        set +e
        if [[ "${#signing_args[@]}" -gt 0 ]]; then
            xcodebuild test \
                -project "${xcodeproj}" \
                -scheme SelfwareSubstrate \
                -configuration Debug \
                -derivedDataPath "${derived_data}" \
                -destination "${destination}" \
                "${signing_args[@]}" >>"${s2_log}" 2>&1
        else
            xcodebuild test \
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

        local xctest_summary
        xctest_summary="$(python3 - "${s2_log}" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
matches = re.findall(r"Executed\s+(\d+)\s+tests?,\s+with\s+(\d+)\s+failures?", text)
if matches:
    # Last line is typically the aggregate suite summary.
    total, fails = matches[-1]
    print(f"Executed {total} test(s), {fails} failure(s)")
else:
    print("no XCTest summary parsed")
PY
)"
        if [[ "${rc}" -eq 0 ]]; then
            s2_ok=1
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "PASS" "${dur}" "${ios_name} (${ios_udid}): ${xctest_summary}" "" "${s2_log}"
        else
            record_result "ios.s2" "ios" "iOS S2: Simulator Boot + SelfwareSubstrateTests" \
                "FAIL" "${dur}" "xcodebuild test exited ${rc} on ${ios_name} (${xctest_summary})" "" "${s2_log}"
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
        local launch_out app_pid png_bytes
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

        set +e
        launch_out="$(xcrun simctl launch "${ios_udid}" design.selfware.substrate 2>&1)"
        rc=$?
        set -e
        printf '%s\n' "${launch_out}" >> "${s3_log}"
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "xcrun simctl launch failed (rc=${rc})" "" "${s3_log}"
            return 0
        fi

        app_pid="$(printf '%s\n' "${launch_out}" | awk '/design\.selfware\.substrate:/ && !found {print $2; found=1}')"
        sleep 4

        local alive=0
        if [[ -n "${app_pid}" ]] && kill -0 "${app_pid}" >/dev/null 2>&1; then
            alive=1
        fi
        # Cross-check simulator launchctl table as well.
        local launchctl_line
        launchctl_line="$(xcrun simctl spawn "${ios_udid}" launchctl list 2>/dev/null | awk '/design\.selfware\.substrate/ && !found {print; found=1}' || true)"
        echo "[ios.s3] pid=${app_pid:-none} alive=${alive} launchctl=${launchctl_line:-none}" >> "${s3_log}"

        if [[ "${alive}" -ne 1 ]]; then
            t1="$(now_ms)"
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "$((t1 - t0))" "SelfwareSubstrate process (pid=${app_pid:-unknown}) exited/crashed within 4s of launch" "" "${s3_log}"
            return 0
        fi

        set +e
        xcrun simctl io "${ios_udid}" screenshot "${screenshot_path}" >>"${s3_log}" 2>&1
        rc=$?
        set -e
        png_bytes="$(verify_png_file "${screenshot_path}" 2>/dev/null || true)"
        t1="$(now_ms)"
        dur="$((t1 - t0))"

        if [[ "${rc}" -eq 0 ]] && [[ -n "${png_bytes}" ]]; then
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "PASS" "${dur}" "Installed & running (pid=${app_pid}, 4s zero-crash verified); screenshot ${png_bytes} B" \
                "${screenshot_path}" "${s3_log}"
        else
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "${dur}" "App running (pid=${app_pid}) but screenshot capture failed (rc=${rc})" \
                "" "${s3_log}"
        fi
    else
        # Physical USB iPhone via xcrun devicectl.
        set +e
        xcrun devicectl device install app --device "${ios_udid}" "${app_bundle}" >>"${s3_log}" 2>&1
        rc=$?
        if [[ "${rc}" -eq 0 ]]; then
            xcrun devicectl device process launch --device "${ios_udid}" design.selfware.substrate >>"${s3_log}" 2>&1
            rc=$?
        fi
        set -e
        t1="$(now_ms)"
        dur="$((t1 - t0))"

        if [[ "${rc}" -eq 0 ]]; then
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "PASS" "${dur}" "Installed & launched on physical iOS device ${ios_name} (${ios_udid}) via devicectl (simctl screenshot N/A on physical hardware)" \
                "" "${s3_log}"
        else
            record_result "ios.s3" "ios" "iOS S3: Install, Launch, Crash Check & Live Screenshot" \
                "FAIL" "${dur}" "Physical iOS device install/launch failed (rc=${rc}; verify signing team/trust)" \
                "" "${s3_log}"
        fi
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
    local t0 t1 dur s1_log rc resolved_apk="" s1_status="SKIP" s1_detail=""
    t0="$(now_ms)"
    s1_log="${LOGS_DIR}/android_s1_build_unit.log"
    : > "${s1_log}"

    if [[ -n "${APK_PATH_ARG}" ]]; then
        if [[ ! -f "${APK_PATH_ARG}" ]]; then
            t1="$(now_ms)"
            record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                "FAIL" "$((t1 - t0))" "Explicit --apk path does not exist: ${APK_PATH_ARG}" "" "${s1_log}"
            record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
            return 0
        fi
        resolved_apk="${APK_PATH_ARG}"
    fi

    if [[ "${has_android_35}" -eq 1 ]] && [[ "${has_gradle}" -eq 1 ]]; then
        echo "[android.s1] Running gradle :app:testDebugUnitTest..." >> "${s1_log}"
        set +e
        (cd "${android_proj}" && gradle :app:testDebugUnitTest --no-daemon --stacktrace) >>"${s1_log}" 2>&1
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

        if [[ -z "${resolved_apk}" ]]; then
            local jni_dir="${android_proj}/app/src/main/jniLibs/arm64-v8a"
            local core_so="${jni_dir}/libselfware_mobile.so"
            if [[ ! -f "${core_so}" ]] && [[ "${has_ndk}" -eq 1 ]] && command -v cargo-ndk >/dev/null 2>&1; then
                if [[ ! -d "${android_proj}/app/src/main/jniLibs" ]]; then
                    CREATED_ANDROID_JNI_DIR=1
                fi
                CREATED_ANDROID_SO=1
                echo "[android.s1] Building arm64-v8a libselfware_mobile.so via cargo-ndk..." >> "${s1_log}"
                set +e
                (cd "${REPO_ROOT}" && cargo ndk -t arm64-v8a -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs build --release -p selfware-mobile) >>"${s1_log}" 2>&1
                rc=$?
                set -e
                if [[ "${rc}" -ne 0 ]]; then
                    t1="$(now_ms)"
                    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                        "FAIL" "$((t1 - t0))" "cargo ndk arm64-v8a build failed (rc=${rc})" "" "${s1_log}"
                    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    return 0
                fi
            fi

            if [[ -f "${core_so}" ]] && [[ "${has_ndk}" -eq 1 ]]; then
                echo "[android.s1] Assembling debug APK via gradle :app:assembleDebug..." >> "${s1_log}"
                set +e
                (cd "${android_proj}" && gradle :app:assembleDebug --no-daemon --stacktrace) >>"${s1_log}" 2>&1
                rc=$?
                set -e
                if [[ "${rc}" -eq 0 ]] && [[ -f "${android_proj}/app/build/outputs/apk/debug/app-debug.apk" ]]; then
                    resolved_apk="${android_proj}/app/build/outputs/apk/debug/app-debug.apk"
                else
                    t1="$(now_ms)"
                    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
                        "FAIL" "$((t1 - t0))" "gradle :app:assembleDebug failed (rc=${rc})" "" "${s1_log}"
                    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                        "SKIP" "0" "SKIP (blocked by Android S1 failure)" "" ""
                    return 0
                fi
            fi
        fi

        if [[ -n "${resolved_apk}" ]]; then
            if verify_apk_native_libs "${resolved_apk}" "${s1_log}"; then
                s1_status="PASS"
                s1_detail="gradle :app:testDebugUnitTest passed & APK verified (libselfware_mobile.so + libselfware_mobile_jni.so)"
            else
                s1_status="FAIL"
                s1_detail="APK missing lib/arm64-v8a/libselfware_mobile.so or libselfware_mobile_jni.so (${resolved_apk})"
            fi
        else
            s1_status="PASS"
            s1_detail="gradle :app:testDebugUnitTest passed (no --apk and Android NDK/cargo-ndk absent for local APK assembly)"
        fi
    elif [[ -n "${resolved_apk}" ]]; then
        if verify_apk_native_libs "${resolved_apk}" "${s1_log}"; then
            s1_status="PASS"
            s1_detail="APK verified (lib/arm64-v8a/libselfware_mobile.so + libselfware_mobile_jni.so present); JVM unit tests skipped (Android SDK platform 35 absent)"
        else
            s1_status="FAIL"
            s1_detail="APK missing required arm64-v8a native libraries (${resolved_apk})"
        fi
    else
        s1_status="SKIP"
        s1_detail="SKIP (tool/device absent: Android SDK platform 35 missing and no --apk provided)"
    fi

    t1="$(now_ms)"
    record_result "android.s1" "android" "Android S1: JVM Unit Tests & APK Native Libs" \
        "${s1_status}" "$((t1 - t0))" "${s1_detail}" "" "${s1_log}"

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
        local model abi api_lvl
        model="$(adb -s "${android_serial}" shell getprop ro.product.model 2>/dev/null | tr -d '\r\n' || true)"
        abi="$(adb -s "${android_serial}" shell getprop ro.product.cpu.abi 2>/dev/null | tr -d '\r\n' || true)"
        api_lvl="$(adb -s "${android_serial}" shell getprop ro.build.version.sdk 2>/dev/null | tr -d '\r\n' || true)"
        s2_detail="${s2_detail} [model=${model:-unknown}, abi=${abi:-unknown}, api=${api_lvl:-unknown}]"
    fi

    t1="$(now_ms)"
    record_result "android.s2" "android" "Android S2: Device Attach / TestAVD Boot" \
        "${s2_status}" "$((t1 - t0))" "${s2_detail}" "" "${s2_log}"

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

    # Install APK.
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

    # Run instrumentation tests if androidTest sources exist and Gradle + SDK 35 are available.
    local instr_note="direct MainActivity launch"
    local test_apk="${android_proj}/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
    if [[ "${has_android_35}" -eq 1 ]] && [[ "${has_gradle}" -eq 1 ]] \
        && [[ -d "${android_proj}/app/src/androidTest" ]] \
        && [[ -n "$(find "${android_proj}/app/src/androidTest" -type f \( -name '*.kt' -o -name '*.java' \) 2>/dev/null | awk 'NR==1')" ]]; then
        echo "[android.s3] Running gradle :app:connectedDebugAndroidTest..." >> "${s3_log}"
        set +e
        (cd "${android_proj}" && ANDROID_SERIAL="${android_serial}" gradle :app:connectedDebugAndroidTest --no-daemon --stacktrace) >>"${s3_log}" 2>&1
        rc=$?
        set -e
        if [[ "${rc}" -ne 0 ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "gradle :app:connectedDebugAndroidTest failed on ${android_serial} (rc=${rc})" "" "${s3_log}"
            return 0
        fi
        instr_note="connectedDebugAndroidTest PASS + MainActivity launch"
    elif [[ -f "${test_apk}" ]]; then
        echo "[android.s3] Installing & running prebuilt androidTest APK..." >> "${s3_log}"
        set +e
        adb -s "${android_serial}" install -r "${test_apk}" >>"${s3_log}" 2>&1
        rc=$?
        if [[ "${rc}" -eq 0 ]]; then
            adb -s "${android_serial}" shell am instrument -w design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner >>"${s3_log}" 2>&1
            rc=$?
        fi
        set -e
        if [[ "${rc}" -ne 0 ]] || grep -q "FAILURES!!!" "${s3_log}"; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Prebuilt androidTest instrumentation failed on ${android_serial} (rc=${rc})" "" "${s3_log}"
            return 0
        fi
        instr_note="prebuilt androidTest PASS + MainActivity launch"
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
    local vault_audit_note="vault audit clean"
    local run_as_probe
    run_as_probe="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate ls no_backup 2>&1" | tr -d '\r' || true)"
    if printf '%s\n' "${run_as_probe}" | grep -iE "not debuggable|Permission denied|unknown package" >/dev/null; then
        vault_audit_note="vault run-as inspection skipped (non-debuggable build)"
    else
        local vault_files plaintext_leaks bad_enc_files f magic
        vault_files="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate find no_backup/vault -type f 2>/dev/null" | tr -d '\r' || true)"
        plaintext_leaks=""
        bad_enc_files=""
        while IFS= read -r f; do
            [[ -z "${f}" ]] && continue
            case "${f}" in
                *.json|*.swl|*.txt|*.db|*.sqlite|*.key)
                    plaintext_leaks="${plaintext_leaks} ${f}"
                    ;;
                *.enc)
                    magic="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate head -c 4 '${f}' 2>/dev/null" | tr -d '\r' || true)"
                    if [[ "${magic}" != "SWMV" ]]; then
                        bad_enc_files="${bad_enc_files} ${f}(magic=${magic:-empty})"
                    fi
                    ;;
            esac
        done <<< "${vault_files}"

        # Also verify no raw plaintext .key file in no_backup/.
        local raw_keys
        raw_keys="$(adb -s "${android_serial}" shell "run-as design.selfware.substrate find no_backup -maxdepth 2 -type f -name '*.key' 2>/dev/null" | tr -d '\r' || true)"
        if [[ -n "${raw_keys}" ]]; then
            plaintext_leaks="${plaintext_leaks} ${raw_keys}"
        fi

        if [[ -n "${plaintext_leaks}" ]] || [[ -n "${bad_enc_files}" ]]; then
            t1="$(now_ms)"
            record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
                "FAIL" "$((t1 - t0))" "Plaintext vault leakage detected: plaintext=[${plaintext_leaks}] invalid_enc=[${bad_enc_files}]" \
                "${screenshot_path}" "${s3_log}"
            return 0
        fi
        vault_audit_note="0 plaintext vault leaks verified (SWMV AES-256-GCM)"
    fi

    t1="$(now_ms)"
    dur="$((t1 - t0))"
    record_result "android.s3" "android" "Android S3: Install, Launch, Crash/Vault Audit & Screenshot" \
        "PASS" "${dur}" "${instr_note}; pid=${app_pid} alive 5s; 0 fatal logcat errors; ${vault_audit_note}; screenshot ${png_bytes} B" \
        "${screenshot_path}" "${s3_log}"
}

# ---- Stage 5: Emit Structured JSON + Markdown Reports -----------------------
emit_reports() {
    local report_json="${ARTIFACTS_DIR}/mobile_validation_report.json"
    local report_md="${ARTIFACTS_DIR}/mobile_validation_report.md"
    local git_sha host_os host_arch xcode_ver adb_ver

    git_sha="$(git -C "${REPO_ROOT}" rev-parse --short=12 HEAD 2>/dev/null || echo "unknown")"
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

    python3 - "${RESULTS_JSONL}" "${report_json}" "${report_md}" "${git_sha}" "${host_os}" "${host_arch}" \
        "${xcode_ver}" "${adb_ver}" "${ARTIFACTS_DIR}" "${DEVELOPER_DIR:-}" "${ANDROID_HOME:-}" <<'PY'
import datetime, json, os, sys

(
    jsonl_path,
    report_json_path,
    report_md_path,
    git_sha,
    host_os,
    host_arch,
    xcode_ver,
    adb_ver,
    artifacts_dir,
    developer_dir,
    android_home,
) = sys.argv[1:]

stages = []
with open(jsonl_path, encoding="utf-8") as f:
    for line in f:
        line = line.strip()
        if line:
            stages.append(json.loads(line))

passed = sum(1 for s in stages if s["status"] == "PASS")
failed = sum(1 for s in stages if s["status"] == "FAIL")
skipped = sum(1 for s in stages if s["status"] == "SKIP")
total_ms = sum(int(s.get("duration_ms", 0)) for s in stages)

if failed > 0:
    overall = "FAIL"
elif passed > 0 and skipped == 0:
    overall = "PASS"
elif passed > 0 and skipped > 0:
    overall = "PASS_WITH_SKIPS"
else:
    overall = "SKIPPED"

screenshots = {}
for name in ("ios_simulator_phi.png", "android_emulator_phi.png"):
    p = os.path.join(artifacts_dir, name)
    if os.path.isfile(p) and os.path.getsize(p) > 0:
        screenshots[name] = {"path": p, "bytes": os.path.getsize(p)}

now_utc = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

payload = {
    "schema_version": 1,
    "generated_at_utc": now_utc,
    "git_commit": git_sha,
    "host": {
        "os": host_os,
        "arch": host_arch,
        "developer_dir": developer_dir or None,
        "xcode": xcode_ver,
        "android_home": android_home or None,
        "adb": adb_ver,
    },
    "overall_status": overall,
    "summary": {
        "total": len(stages),
        "passed": passed,
        "failed": failed,
        "skipped": skipped,
        "total_duration_ms": total_ms,
    },
    "artifacts_dir": artifacts_dir,
    "screenshots": screenshots,
    "stages": stages,
}

with open(report_json_path, "w", encoding="utf-8") as f:
    json.dump(payload, f, indent=2, ensure_ascii=False)
    f.write("\n")

lines = [
    f"# Selfware Mobile Substrate Validation Report (`{git_sha}`)",
    "",
    f"- **Generated (UTC):** `{now_utc}`",
    f"- **Host:** `{host_os}/{host_arch}`",
    f"- **Xcode:** `{xcode_ver}`",
    f"- **Android SDK (`ANDROID_HOME`):** `{android_home or 'unset'}`",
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

if screenshots:
    lines.extend(["", "## Captured Live Screenshots", ""])
    for name, info in screenshots.items():
        lines.append(f"- `{name}` — `{info['bytes']}` bytes (`{info['path']}`)")

lines.append("")
with open(report_md_path, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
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
exit 0
