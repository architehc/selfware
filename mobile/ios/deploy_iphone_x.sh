#!/usr/bin/env bash
# Turnkey physical iPhone (iOS 17.0+, iPhone XS/XR or newer) build, signing, GGUF bundling, and
# `xcrun devicectl` install & launch script for Selfware Substrate.
#
# Supports both free Personal Team Apple IDs (--personal-team, using a temporary
# entitlements copy in /tmp so tracked entitlements stay clean) and Paid Apple
# Developer Program teams. Never bypasses Apple code signing on device deploys.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
APP_DIR="${SCRIPT_DIR}/SelfwareSubstrateApp"
XCODEPROJ="${APP_DIR}/SelfwareSubstrate.xcodeproj"
RELEASE_ENTITLEMENTS="${APP_DIR}/Resources/SelfwareSubstrate.release.entitlements"
MODELS_DIR="${APP_DIR}/Resources/Models"
BUNDLED_GGUF_NAME="functiongemma-270m-it-bundled.gguf"
XCFRAMEWORK_ARM64_LIB="${APP_DIR}/Frameworks/SelfwareCore.xcframework/ios-arm64/libselfware_mobile.a"
DEFAULT_GGUF_SEARCH_DIR="${SELFWARE_GGUF_SEARCH_DIR:-${HOME}/.cache/selfware-work/mlx-runs/fg270m-v4}"

TEAM_ID="${SELFWARE_IOS_TEAM_ID:-}"
PERSONAL_TEAM=0
BUNDLE_GGUF="auto"
DEVICE_QUERY=""
CONFIGURATION="Debug"
CUSTOM_BUNDLE_ID=""
USER_DERIVED_DATA=""
DRY_RUN=0
NO_LAUNCH=0

TMP_DIR=""

cleanup() {
    if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
        rm -rf "${TMP_DIR}"
    fi
}
trap cleanup EXIT

usage() {
    cat <<'EOF'
Usage: mobile/ios/deploy_iphone_x.sh [OPTIONS]

Turnkey physical iPhone (iOS 17.0+, iPhone XS/XR or newer, arm64) build, GGUF bundler, and
`xcrun devicectl` installer/launcher for Selfware Substrate.

Options:
  --team-id <TEAM_ID>        Apple Development Team ID (auto-detected from
                             Keychain / Xcode if omitted)
  --personal-team            Use free Personal Team Apple ID mode: creates a
                             temporary entitlements file in /tmp stripping ONLY
                             paid-only increased-memory-limit & CoreNFC keys,
                             and assigns a unique dev bundle ID
                             (design.selfware.substrate.dev.<hash>). Never
                             modifies tracked entitlements or project files.
  --bundle-gguf <PATH|auto|none>
                             Path to a FunctionGemma GGUF to bundle into
                             Resources/Models/functiongemma-270m-it-bundled.gguf
                             (gitignored). Default: auto (picks newest
                             functiongemma-270m-selfware-*-awq-rco-mxfp4.gguf
                             from ~/.cache/selfware-work/mlx-runs/fg270m-v4/).
  --no-bundle-gguf           Skip bundling a GGUF model (same as --bundle-gguf none)
  --device <UDID_or_name>    Target iPhone UDID, CoreDevice ID, or name
                             (auto-detected via `xcrun devicectl list devices`)
  --configuration <Debug|Release>
                             Xcode build configuration (default: Debug)
  --release                  Shorthand for --configuration Release
  --bundle-id <ID>           Override PRODUCT_BUNDLE_IDENTIFIER
  --derived-data <DIR>       Keep Xcode DerivedData in DIR instead of /tmp
  --no-launch                Install on device without launching the app
  --dry-run                  Validate Xcode, device visibility, signing identity,
                             Personal-Team entitlements (if requested), GGUF
                             SHA-256, and run an unsigned arm64-apple-ios17.0
                             build check without modifying the working tree or
                             installing to a device.
  -h, --help                 Show this help message

Environment:
  SELFWARE_IOS_TEAM_ID       Default value for --team-id
  SELFWARE_GGUF_SEARCH_DIR   Override GGUF auto-discovery directory
  DEVELOPER_DIR              Override Xcode developer directory
EOF
}

log_section() {
    printf '\n==> %s\n' "$1"
}

log_info() {
    printf '    %s\n' "$1"
}

log_ok() {
    printf '  [OK]   %s\n' "$1"
}

log_warn() {
    printf '  [WARN] %s\n' "$1"
}

log_err() {
    printf '  [ERR]  %s\n' "$1" >&2
}

require_arg() {
    if [[ $# -lt 2 || -z "$2" ]]; then
        log_err "Option $1 requires a non-empty value."
        usage >&2
        exit 2
    fi
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --team-id)
            require_arg "$@"
            TEAM_ID="$2"
            shift 2
            ;;
        --personal-team)
            PERSONAL_TEAM=1
            shift
            ;;
        --bundle-gguf)
            require_arg "$@"
            BUNDLE_GGUF="$2"
            shift 2
            ;;
        --no-bundle-gguf)
            BUNDLE_GGUF="none"
            shift
            ;;
        --device)
            require_arg "$@"
            DEVICE_QUERY="$2"
            shift 2
            ;;
        --configuration)
            require_arg "$@"
            CONFIGURATION="$2"
            shift 2
            ;;
        --release)
            CONFIGURATION="Release"
            shift
            ;;
        --bundle-id)
            require_arg "$@"
            CUSTOM_BUNDLE_ID="$2"
            shift 2
            ;;
        --derived-data)
            require_arg "$@"
            USER_DERIVED_DATA="$2"
            shift 2
            ;;
        --no-launch)
            NO_LAUNCH=1
            shift
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            log_err "Unknown option: $1"
            usage >&2
            exit 2
            ;;
    esac
done

if [[ "${CONFIGURATION}" != "Debug" && "${CONFIGURATION}" != "Release" ]]; then
    log_err "Invalid --configuration '${CONFIGURATION}'. Expected Debug or Release."
    exit 2
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
    log_err "Physical iOS builds and xcrun devicectl require macOS (Darwin)."
    exit 1
fi

TMP_DIR="$(mktemp -d /tmp/selfware-deploy-iphone-x.XXXXXX)"

resolve_developer_dir() {
    if [[ -n "${DEVELOPER_DIR:-}" && -x "${DEVELOPER_DIR}/usr/bin/xcodebuild" ]]; then
        export DEVELOPER_DIR
        return 0
    fi
    local active_dir=""
    active_dir="$(xcode-select -p 2>/dev/null || true)"
    if [[ -n "${active_dir}" && -x "${active_dir}/usr/bin/xcodebuild" ]]; then
        export DEVELOPER_DIR="${active_dir}"
        return 0
    fi
    if [[ -x "/Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild" ]]; then
        export DEVELOPER_DIR="/Applications/Xcode.app/Contents/Developer"
        return 0
    fi
    local candidate=""
    for candidate in /Applications/Xcode*.app/Contents/Developer; do
        if [[ -x "${candidate}/usr/bin/xcodebuild" ]]; then
            export DEVELOPER_DIR="${candidate}"
            return 0
        fi
    done
    return 1
}

sha256_file() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

print_signing_instructions() {
    cat >&2 <<'EOF'

How to configure valid Apple code signing (Personal Team OR Paid Developer):
  1. Free Personal Team Apple ID (no $99/yr membership required):
     a) Open Xcode -> Settings -> Accounts -> '+' -> Apple Account -> Sign in.
     b) Select your Apple Account -> click 'Manage Certificates...' -> '+' ->
        select 'Apple Development'.
     c) Re-run this script with --personal-team (and optionally --team-id <ID>):
          mobile/ios/deploy_iphone_x.sh --personal-team
     d) On iPhone after install: Settings -> General -> VPN & Device Management
        -> Developer App -> Trust.

  2. Paid Apple Developer Program (enables CoreNFC & increased-memory-limit):
     a) Ensure your Apple Development certificate is in Keychain
        (`security find-identity -v -p codesigning`).
     b) Re-run with your 10-character Team ID:
          mobile/ios/deploy_iphone_x.sh --team-id <TEAM_ID>
EOF
}

print_device_instructions() {
    cat >&2 <<'EOF'

How to connect and pair your physical iPhone (iOS 17.0+, iPhone XS/XR or newer):
  1. Connect the iPhone directly via USB (Lightning / USB-C) and unlock it.
  2. Tap 'Trust This Computer' on the iPhone when prompted and enter passcode.
  3. Enable Developer Mode on iPhone:
       Settings -> Privacy & Security -> Developer Mode -> ON (reboot if asked).
  4. Verify visibility from macOS:
       DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcrun devicectl list devices
  5. Re-run with --device "<UDID_or_name>" or omit --device for auto-detection.
EOF
}

log_section "[1/6] Validating Xcode toolchain and iOS project inputs"
if ! resolve_developer_dir; then
    log_err "Full Xcode.app is required (xcodebuild not found in active developer dir or /Applications/Xcode*.app)."
    log_err "Install Xcode from the Mac App Store, then run: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer"
    exit 1
fi
XCODE_VERSION_LINE="$(xcodebuild -version | tr '\n' ' ' | sed 's/[[:space:]]*$//')"
log_ok "DEVELOPER_DIR=${DEVELOPER_DIR}"
log_ok "${XCODE_VERSION_LINE}"

if [[ ! -d "${XCODEPROJ}" ]]; then
    log_err "Xcode project not found: ${XCODEPROJ}"
    exit 1
fi
if [[ ! -f "${RELEASE_ENTITLEMENTS}" ]]; then
    log_err "Entitlements file not found: ${RELEASE_ENTITLEMENTS}"
    exit 1
fi
if [[ ! -f "${XCFRAMEWORK_ARM64_LIB}" ]]; then
    log_err "Missing iOS arm64 Rust static library: ${XCFRAMEWORK_ARM64_LIB}"
    exit 1
fi
XC_LIPO="$(lipo -info "${XCFRAMEWORK_ARM64_LIB}" 2>&1 || true)"
if [[ "${XC_LIPO}" != *"arm64"* ]]; then
    log_err "SelfwareCore.xcframework ios-arm64 slice does not contain arm64: ${XC_LIPO}"
    exit 1
fi
log_ok "Project & SelfwareCore.xcframework (arm64) verified"

log_section "[2/6] Checking signing identity and Apple Team ID"
IDENTITIES_RAW="$(security find-identity -v -p codesigning 2>&1 || true)"
KEYCHAIN_IDENTITY_COUNT=0
KEYCHAIN_TEAM_ID=""
KEYCHAIN_IDENTITY_NAME=""

while IFS= read -r line; do
    if [[ "${line}" =~ \"([^\"]+)\" ]]; then
        id_name="${BASH_REMATCH[1]}"
        if [[ "${id_name}" == *"Apple Development:"* || "${id_name}" == *"iPhone Developer:"* || "${id_name}" == *"Apple Distribution:"* ]]; then
            KEYCHAIN_IDENTITY_COUNT=$((KEYCHAIN_IDENTITY_COUNT + 1))
            if [[ -z "${KEYCHAIN_IDENTITY_NAME}" ]]; then
                KEYCHAIN_IDENTITY_NAME="${id_name}"
                if [[ "${id_name}" =~ \(([A-Z0-9]{10})\)$ ]]; then
                    KEYCHAIN_TEAM_ID="${BASH_REMATCH[1]}"
                fi
            fi
        fi
    fi
done <<< "${IDENTITIES_RAW}"

XCODE_TEAM_INFO="$(python3 - <<'PY' 2>/dev/null || true
import plistlib, subprocess, sys

proc = subprocess.run(
    ["defaults", "export", "com.apple.dt.Xcode", "-"],
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
    check=False,
)
if proc.returncode != 0 or not proc.stdout:
    sys.exit(0)
try:
    data = plistlib.loads(proc.stdout)
except Exception:
    sys.exit(0)

teams = []
for key in ("IDEProvisioningTeamByIdentifier", "IDEProvisioningTeams"):
    val = data.get(key)
    if isinstance(val, dict):
        for entries in val.values():
            if isinstance(entries, list):
                for entry in entries:
                    if isinstance(entry, dict) and entry.get("teamID"):
                        teams.append(entry)
if not teams:
    sys.exit(0)
chosen = teams[0]
tid = str(chosen.get("teamID", "")).strip()
tname = str(chosen.get("teamName", "")).strip().replace("\t", " ")
is_free = "1" if chosen.get("isFreeProvisioningTeam") else "0"
print(f"{tid}\t{tname}\t{is_free}")
PY
)"

XCODE_TEAM_ID=""
XCODE_TEAM_NAME=""
XCODE_TEAM_IS_FREE="0"
if [[ -n "${XCODE_TEAM_INFO}" ]]; then
    IFS=$'\t' read -r XCODE_TEAM_ID XCODE_TEAM_NAME XCODE_TEAM_IS_FREE <<< "${XCODE_TEAM_INFO}"
fi

if [[ -z "${TEAM_ID}" ]]; then
    if [[ -n "${KEYCHAIN_TEAM_ID}" ]]; then
        TEAM_ID="${KEYCHAIN_TEAM_ID}"
    elif [[ -n "${XCODE_TEAM_ID}" ]]; then
        TEAM_ID="${XCODE_TEAM_ID}"
    fi
fi

if [[ "${KEYCHAIN_IDENTITY_COUNT}" -gt 0 ]]; then
    log_ok "Keychain signing identities found: ${KEYCHAIN_IDENTITY_COUNT} (primary: ${KEYCHAIN_IDENTITY_NAME})"
else
    log_warn "No valid Apple Development / Distribution signing identity found in Keychain ('security find-identity -v -p codesigning')."
fi

if [[ -n "${XCODE_TEAM_ID}" ]]; then
    if [[ "${XCODE_TEAM_IS_FREE}" == "1" ]]; then
        log_info "Xcode account team detected: ${XCODE_TEAM_ID} (${XCODE_TEAM_NAME}, Free Personal Team)"
    else
        log_info "Xcode account team detected: ${XCODE_TEAM_ID} (${XCODE_TEAM_NAME}, Paid Developer Team)"
    fi
fi

if [[ -n "${TEAM_ID}" ]]; then
    log_ok "Active Team ID: ${TEAM_ID}"
    if [[ "${XCODE_TEAM_IS_FREE}" == "1" && "${TEAM_ID}" == "${XCODE_TEAM_ID}" && "${PERSONAL_TEAM}" -eq 0 ]]; then
        log_warn "Team ${TEAM_ID} is a Free Personal Team, but --personal-team was not passed."
        log_warn "Paid entitlements (increased-memory-limit, CoreNFC) will fail provisioning on a free account. Re-run with --personal-team."
    fi
else
    log_warn "No Apple Team ID detected from --team-id, Keychain, or Xcode preferences."
fi

log_section "[3/6] Preparing bundle identifier and entitlements"
EFFECTIVE_ENTITLEMENTS="${RELEASE_ENTITLEMENTS}"
BUNDLE_ID="design.selfware.substrate"

if [[ "${PERSONAL_TEAM}" -eq 1 ]]; then
    TMP_ENTITLEMENTS="${TMP_DIR}/SelfwareSubstrate.personal-team.entitlements"
    cp "${RELEASE_ENTITLEMENTS}" "${TMP_ENTITLEMENTS}"
    plutil -remove com.apple.developer.kernel.increased-memory-limit "${TMP_ENTITLEMENTS}" >/dev/null 2>&1 || true
    plutil -remove com.apple.developer.nfc.readersession.formats "${TMP_ENTITLEMENTS}" >/dev/null 2>&1 || true
    plutil -remove com.apple.developer.devicecheck.appattest-environment "${TMP_ENTITLEMENTS}" >/dev/null 2>&1 || true
    plutil -lint "${TMP_ENTITLEMENTS}" >/dev/null
    EFFECTIVE_ENTITLEMENTS="${TMP_ENTITLEMENTS}"

    HASH_SEED="${TEAM_ID:-personal}:${USER:-dev}:$(hostname -s 2>/dev/null || echo mac)"
    DEV_HASH="$(printf '%s' "${HASH_SEED}" | shasum -a 256 | awk '{print substr($1, 1, 8)}')"
    BUNDLE_ID="design.selfware.substrate.dev.${DEV_HASH}"

    log_ok "Personal-Team mode enabled: created temporary entitlements at ${TMP_ENTITLEMENTS}"
    log_info "Stripped paid-only keys: com.apple.developer.kernel.increased-memory-limit, com.apple.developer.nfc.readersession.formats"
    log_info "Tracked file untouched: ${RELEASE_ENTITLEMENTS}"
else
    log_ok "Standard Paid-Developer entitlements: ${RELEASE_ENTITLEMENTS}"
fi

if [[ -n "${CUSTOM_BUNDLE_ID}" ]]; then
    BUNDLE_ID="${CUSTOM_BUNDLE_ID}"
fi
log_ok "Effective PRODUCT_BUNDLE_IDENTIFIER: ${BUNDLE_ID}"

log_section "[4/6] Resolving and verifying FunctionGemma GGUF payload"
RESOLVED_GGUF=""
GGUF_SHA256=""
GGUF_BYTES=0
GGUF_MIB="0.00"

if [[ "${BUNDLE_GGUF}" == "none" ]]; then
    log_info "Skipping GGUF bundling (--bundle-gguf none)."
else
    if [[ "${BUNDLE_GGUF}" == "auto" ]]; then
        RESOLVED_GGUF="$(python3 - "${DEFAULT_GGUF_SEARCH_DIR}" <<'PY'
import pathlib, sys

search_dir = pathlib.Path(sys.argv[1])
if not search_dir.is_dir():
    sys.exit(0)
matches = sorted(
    search_dir.glob("functiongemma-270m-selfware-*-awq-rco-mxfp4.gguf"),
    key=lambda p: (p.stat().st_mtime, p.name),
    reverse=True,
)
if matches:
    print(str(matches[0]))
PY
)"
        if [[ -z "${RESOLVED_GGUF}" ]]; then
            log_warn "No auto-detected GGUF matching functiongemma-270m-selfware-*-awq-rco-mxfp4.gguf in ${DEFAULT_GGUF_SEARCH_DIR}"
        fi
    else
        RESOLVED_GGUF="${BUNDLE_GGUF}"
        if [[ ! -f "${RESOLVED_GGUF}" ]]; then
            log_err "Specified --bundle-gguf file does not exist: ${RESOLVED_GGUF}"
            exit 1
        fi
    fi

    if [[ -n "${RESOLVED_GGUF}" ]]; then
        GGUF_MAGIC="$(LC_ALL=C head -c 4 "${RESOLVED_GGUF}" | od -An -tx1 | tr -d ' \n')"
        if [[ "${GGUF_MAGIC}" != "47475546" ]]; then
            log_err "File does not have a valid GGUF magic header ('GGUF'): ${RESOLVED_GGUF} (got hex ${GGUF_MAGIC})"
            exit 1
        fi
        GGUF_BYTES="$(wc -c < "${RESOLVED_GGUF}" | tr -d ' ')"
        GGUF_MIB="$(awk -v b="${GGUF_BYTES}" 'BEGIN { printf "%.2f", b / 1048576.0 }')"
        GGUF_SHA256="$(sha256_file "${RESOLVED_GGUF}")"
        log_ok "GGUF verified: $(basename "${RESOLVED_GGUF}") (${GGUF_MIB} MiB, ${GGUF_BYTES} bytes)"
        log_info "Path:   ${RESOLVED_GGUF}"
        log_info "SHA256: ${GGUF_SHA256}"

        STAGED_GGUF="${MODELS_DIR}/${BUNDLED_GGUF_NAME}"
        if [[ "${DRY_RUN}" -eq 1 ]]; then
            log_info "Dry-run: would stage into ${STAGED_GGUF} (gitignored; working tree left untouched)."
        else
            mkdir -p "${MODELS_DIR}"
            if git -C "${REPO_ROOT}" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
                if ! git -C "${REPO_ROOT}" check-ignore -q "${STAGED_GGUF}"; then
                    log_err "Safety abort: ${STAGED_GGUF} is NOT gitignored. Refusing to stage weight file into tracked path."
                    exit 1
                fi
            fi
            if cp -c "${RESOLVED_GGUF}" "${STAGED_GGUF}" 2>/dev/null; then
                log_ok "Staged GGUF via APFS clonefile -> ${STAGED_GGUF}"
            else
                cp -f "${RESOLVED_GGUF}" "${STAGED_GGUF}"
                log_ok "Staged GGUF -> ${STAGED_GGUF}"
            fi
        fi
    fi
fi

log_section "[5/6] Inspecting physical iOS devices via xcrun devicectl"
DEVICES_JSON="${TMP_DIR}/devicectl_devices.json"
DEVICE_CORE_ID=""
DEVICE_UDID=""
DEVICE_NAME=""
DEVICE_PRODUCT=""
DEVICE_OS=""
DEVICE_PAIRING=""
DEVICE_DDI=""
DEVICE_TRANSPORT=""
DEVICE_COUNT=0

if xcrun devicectl list devices --json-output "${DEVICES_JSON}" >/dev/null 2>&1 && [[ -f "${DEVICES_JSON}" ]]; then
    DEVICE_PARSE_OUT="$(python3 - "${DEVICES_JSON}" "${DEVICE_QUERY}" <<'PY'
import json, sys

path = sys.argv[1]
query = sys.argv[2].strip().lower()
with open(path, "r", encoding="utf-8") as fh:
    data = json.load(fh)
devices = data.get("result", {}).get("devices", [])
ios_devices = [
    d for d in devices
    if str(d.get("hardwareProperties", {}).get("platform", "")).lower() == "ios"
]

def fmt(d):
    hp = d.get("hardwareProperties", {})
    dp = d.get("deviceProperties", {})
    cp = d.get("connectionProperties", {})
    return "\t".join([
        str(d.get("identifier", "")),
        str(hp.get("udid", "")),
        str(dp.get("name", "")).replace("\t", " "),
        str(hp.get("productType", "")),
        str(dp.get("osVersionNumber", "")),
        str(cp.get("pairingState", "unknown")),
        "true" if dp.get("ddiServicesAvailable") else "false",
        str(cp.get("transportType", "unknown")),
    ])

print(f"COUNT\t{len(ios_devices)}")
for d in ios_devices:
    print(f"LIST\t{fmt(d)}")

selected = None
if query:
    for d in ios_devices:
        hp = d.get("hardwareProperties", {})
        dp = d.get("deviceProperties", {})
        candidates = [
            str(d.get("identifier", "")).lower(),
            str(hp.get("udid", "")).lower(),
            str(dp.get("name", "")).lower(),
            str(hp.get("productType", "")).lower(),
        ]
        if any(query == c or query in c for c in candidates if c):
            selected = d
            break
elif ios_devices:
    def score(d):
        hp = d.get("hardwareProperties", {})
        cp = d.get("connectionProperties", {})
        dp = d.get("deviceProperties", {})
        return (
            1 if cp.get("pairingState") == "paired" else 0,
            1 if dp.get("ddiServicesAvailable") else 0,
            1 if str(hp.get("deviceType", "")).lower() == "iphone" else 0,
            1 if cp.get("transportType") == "wired" else 0,
        )
    selected = sorted(ios_devices, key=score, reverse=True)[0]

if selected is not None:
    print(f"SELECTED\t{fmt(selected)}")
PY
)"
    while IFS=$'\t' read -r kind f1 f2 f3 f4 f5 f6 f7 f8; do
        case "${kind}" in
            COUNT)
                DEVICE_COUNT="${f1}"
                ;;
            LIST)
                log_info "Visible iOS device: ${f3} (${f4}, iOS ${f5}, UDID=${f2}, pairing=${f6}, ddi=${f7}, transport=${f8})"
                ;;
            SELECTED)
                DEVICE_CORE_ID="${f1}"
                DEVICE_UDID="${f2}"
                DEVICE_NAME="${f3}"
                DEVICE_PRODUCT="${f4}"
                DEVICE_OS="${f5}"
                DEVICE_PAIRING="${f6}"
                DEVICE_DDI="${f7}"
                DEVICE_TRANSPORT="${f8}"
                ;;
        esac
    done <<< "${DEVICE_PARSE_OUT}"
else
    log_warn "xcrun devicectl list devices failed to query CoreDevice."
fi

if [[ -n "${DEVICE_CORE_ID}" ]]; then
    log_ok "Selected device: ${DEVICE_NAME} (${DEVICE_PRODUCT}, iOS ${DEVICE_OS}, UDID=${DEVICE_UDID})"
    if [[ "${DEVICE_PAIRING}" != "paired" ]]; then
        log_warn "Device '${DEVICE_NAME}' reports pairingState=${DEVICE_PAIRING} (ddiServicesAvailable=${DEVICE_DDI}). Unlock iPhone and tap 'Trust This Computer' before installing."
    fi
else
    if [[ -n "${DEVICE_QUERY}" ]]; then
        log_warn "No visible iOS device matched --device '${DEVICE_QUERY}' (total visible iOS devices: ${DEVICE_COUNT})."
    else
        log_warn "No physical iOS device detected via xcrun devicectl."
    fi
fi

if [[ -n "${USER_DERIVED_DATA}" ]]; then
    DERIVED_DATA_DIR="${USER_DERIVED_DATA}"
    mkdir -p "${DERIVED_DATA_DIR}"
else
    DERIVED_DATA_DIR="${TMP_DIR}/DerivedData"
fi

if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_section "[6/6] Dry-run: unsigned arm64-apple-ios17.0 xcodebuild verification"
    BUILD_LOG="${TMP_DIR}/xcodebuild_dry_run.log"
    if xcodebuild \
        -project "${XCODEPROJ}" \
        -scheme SelfwareSubstrate \
        -configuration "${CONFIGURATION}" \
        -sdk iphoneos \
        -destination 'generic/platform=iOS' \
        -derivedDataPath "${DERIVED_DATA_DIR}" \
        ARCHS=arm64 \
        ONLY_ACTIVE_ARCH=NO \
        IPHONEOS_DEPLOYMENT_TARGET=17.0 \
        PRODUCT_BUNDLE_IDENTIFIER="${BUNDLE_ID}" \
        CODE_SIGN_ENTITLEMENTS="${EFFECTIVE_ENTITLEMENTS}" \
        CODE_SIGNING_ALLOWED=NO \
        CODE_SIGNING_REQUIRED=NO \
        CODE_SIGN_IDENTITY="" \
        build >"${BUILD_LOG}" 2>&1; then
        BUILT_APP="${DERIVED_DATA_DIR}/Build/Products/${CONFIGURATION}-iphoneos/SelfwareSubstrate.app"
        BUILT_BIN="${BUILT_APP}/SelfwareSubstrate"
        LIPO_OUT="$(lipo -info "${BUILT_BIN}" 2>&1 || true)"
        MINOS_LINE="$(vtool -show-build "${BUILT_BIN}" 2>/dev/null | awk '/minos/{print $2; exit}' || true)"
        SDK_LINE="$(vtool -show-build "${BUILT_BIN}" 2>/dev/null | awk '/sdk/{print $2; exit}' || true)"
        log_ok "Unsigned arm64-apple-ios17.0 build SUCCEEDED (${CONFIGURATION})"
        log_info "Binary arch:  ${LIPO_OUT}"
        log_info "Mach-O minos: iOS ${MINOS_LINE:-unknown} (SDK ${SDK_LINE:-unknown})"
    else
        log_err "Unsigned arm64-apple-ios17.0 build FAILED. Tail of ${BUILD_LOG}:"
        tail -n 40 "${BUILD_LOG}" >&2
        exit 1
    fi

    printf '\n=== Dry-Run Readiness Summary ===\n'
    printf '  Xcode toolchain:     READY (%s)\n' "${XCODE_VERSION_LINE}"
    printf '  iOS 17.0 arm64:      PASS (minos=%s, config=%s)\n' "${MINOS_LINE:-17.0}" "${CONFIGURATION}"
    printf '  Bundle ID:           %s\n' "${BUNDLE_ID}"
    if [[ "${PERSONAL_TEAM}" -eq 1 ]]; then
        printf '  Entitlements mode:   PERSONAL_TEAM (temp plist in /tmp; tracked file untouched)\n'
    else
        printf '  Entitlements mode:   RELEASE_PAID (%s)\n' "${RELEASE_ENTITLEMENTS}"
    fi
    if [[ -n "${RESOLVED_GGUF}" ]]; then
        printf '  Bundled GGUF:        READY (%s, %s MiB, sha256=%s...)\n' "$(basename "${RESOLVED_GGUF}")" "${GGUF_MIB}" "${GGUF_SHA256:0:16}"
    else
        printf '  Bundled GGUF:        SKIPPED\n'
    fi
    if [[ -n "${DEVICE_CORE_ID}" ]]; then
        printf '  Physical device:     %s (%s, iOS %s, transport=%s, pairing=%s, ddi=%s)\n' "${DEVICE_NAME}" "${DEVICE_PRODUCT}" "${DEVICE_OS}" "${DEVICE_TRANSPORT}" "${DEVICE_PAIRING}" "${DEVICE_DDI}"
    else
        printf '  Physical device:     NONE_DETECTED\n'
    fi
    if [[ "${KEYCHAIN_IDENTITY_COUNT}" -gt 0 && -n "${TEAM_ID}" ]]; then
        printf '  Code signing:        READY (team=%s, identities=%d)\n' "${TEAM_ID}" "${KEYCHAIN_IDENTITY_COUNT}"
    else
        printf '  Code signing:        ACTION_REQUIRED (team=%s, keychain_identities=%d)\n' "${TEAM_ID:-none}" "${KEYCHAIN_IDENTITY_COUNT}"
        print_signing_instructions
    fi
    exit 0
fi

# Real device deploy path: strictly enforce valid Apple signing and paired device.
if [[ -z "${DEVICE_CORE_ID}" ]]; then
    log_err "Cannot deploy: no target physical iPhone detected."
    print_device_instructions
    exit 1
fi

if [[ "${DEVICE_PAIRING}" != "paired" ]]; then
    log_err "Cannot deploy: device '${DEVICE_NAME}' is not paired (pairingState=${DEVICE_PAIRING})."
    print_device_instructions
    exit 1
fi

if [[ -z "${TEAM_ID}" ]]; then
    log_err "Cannot deploy: no Apple Team ID available. Apple code signing is required for physical devices."
    print_signing_instructions
    exit 1
fi

if [[ "${KEYCHAIN_IDENTITY_COUNT}" -eq 0 ]]; then
    log_err "Cannot deploy: no valid Apple Development/Distribution signing certificate in Keychain."
    print_signing_instructions
    exit 1
fi

log_section "[6/6] Building signed arm64 app, installing, and launching on ${DEVICE_NAME}"
DEST_SPEC="generic/platform=iOS"
if [[ -n "${DEVICE_UDID}" ]]; then
    DEST_SPEC="platform=iOS,id=${DEVICE_UDID}"
fi

xcodebuild \
    -project "${XCODEPROJ}" \
    -scheme SelfwareSubstrate \
    -configuration "${CONFIGURATION}" \
    -sdk iphoneos \
    -destination "${DEST_SPEC}" \
    -derivedDataPath "${DERIVED_DATA_DIR}" \
    -allowProvisioningUpdates \
    ARCHS=arm64 \
    IPHONEOS_DEPLOYMENT_TARGET=17.0 \
    CODE_SIGN_STYLE=Automatic \
    DEVELOPMENT_TEAM="${TEAM_ID}" \
    PRODUCT_BUNDLE_IDENTIFIER="${BUNDLE_ID}" \
    CODE_SIGN_ENTITLEMENTS="${EFFECTIVE_ENTITLEMENTS}" \
    build

BUILT_APP="${DERIVED_DATA_DIR}/Build/Products/${CONFIGURATION}-iphoneos/SelfwareSubstrate.app"
if [[ ! -d "${BUILT_APP}" ]]; then
    log_err "Expected built app bundle not found at ${BUILT_APP}"
    exit 1
fi
log_ok "Signed app bundle built: ${BUILT_APP}"

log_info "Installing onto ${DEVICE_NAME} (${DEVICE_CORE_ID})..."
xcrun devicectl device install app --device "${DEVICE_CORE_ID}" "${BUILT_APP}"
log_ok "Installed ${BUNDLE_ID} onto ${DEVICE_NAME}"

if [[ "${NO_LAUNCH}" -eq 0 ]]; then
    log_info "Launching ${BUNDLE_ID} on ${DEVICE_NAME}..."
    if ! xcrun devicectl device process launch --device "${DEVICE_CORE_ID}" "${BUNDLE_ID}"; then
        if [[ "${PERSONAL_TEAM}" -eq 1 ]]; then
            log_warn "Launch did not complete. On first Personal-Team install, open iPhone Settings -> General -> VPN & Device Management -> Trust your Developer App, then re-launch."
        fi
        exit 1
    fi
    log_ok "Launched ${BUNDLE_ID} on ${DEVICE_NAME}"
else
    log_info "Skipping launch (--no-launch)."
fi
