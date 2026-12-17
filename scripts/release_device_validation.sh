#!/usr/bin/env bash
# =============================================================================
# Selfware Multi-Device Release Validation Harness
# =============================================================================
# Validates a release revision across all reachable local/lab devices and emits
# an honest Markdown sign-off matrix (AGENTS.md Rule 3: never mark unattached
# hardware as verified).
#
# Usage:
#   scripts/release_device_validation.sh [--bin <path>] [--tag v0.10.0-alpha.1] \
#       [--with-docker] [--epyc-host root@host] [--with-android] [--with-ios] \
#       [--apk <path>] [--test-apk <path>] [--xcframework <path>] [--ipa <path>] \
#       [--browserstack-receipts <receipts.json>] [--json-out <receipt.json>] \
#       [--out <report.md>]
# =============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

SELFWARE_BIN="${REPO_ROOT}/target/release-fast/selfware"
RELEASE_TAG=""
RUN_DOCKER=0
EPYC_HOST=""
RUN_ANDROID=0
RUN_IOS=0
APK_ARG=""
TEST_APK_ARG=""
XCFRAMEWORK_ARG=""
IPA_ARG=""
BROWSERSTACK_RECEIPTS=""
JSON_OUT_RECEIPT=""
OUT_REPORT=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bin) SELFWARE_BIN="$2"; shift 2 ;;
    --tag) RELEASE_TAG="$2"; shift 2 ;;
    --with-docker|--with-container) RUN_DOCKER=1; shift ;;
    --epyc-host) EPYC_HOST="$2"; shift 2 ;;
    --with-android) RUN_ANDROID=1; shift ;;
    --with-ios) RUN_IOS=1; shift ;;
    --apk) APK_ARG="$2"; shift 2 ;;
    --test-apk) TEST_APK_ARG="$2"; shift 2 ;;
    --xcframework) XCFRAMEWORK_ARG="$2"; shift 2 ;;
    --ipa) IPA_ARG="$2"; shift 2 ;;
    --browserstack-receipts) BROWSERSTACK_RECEIPTS="$2"; shift 2 ;;
    --json-out) JSON_OUT_RECEIPT="$2"; shift 2 ;;
    --out) OUT_REPORT="$2"; shift 2 ;;
    *) echo "Unknown argument: $1" >&2; exit 2 ;;
  esac
done

PKG_VERSION="$(python3 -c '
import sys
sys.path.insert(0, sys.argv[1])
import resolve_release
print(resolve_release.cargo_package_version(sys.argv[2]))
' "${SCRIPT_DIR}" "${REPO_ROOT}/Cargo.toml")"
RELEASE_TAG="${RELEASE_TAG:-v${PKG_VERSION}}"
GIT_SHA="$(git -C "${REPO_ROOT}" rev-parse --short=12 HEAD)"

echo "=== Selfware Multi-Device Release Validation ==="
echo "  Tag       : ${RELEASE_TAG}"
echo "  Commit    : ${GIT_SHA}"
echo "  Repo root : ${REPO_ROOT}"

python3 "${SCRIPT_DIR}/resolve_release.py" --validate-version "${RELEASE_TAG}" "${REPO_ROOT}/Cargo.toml"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-rel-val-XXXXXX")"
cleanup() {
  local ec=$?
  rm -rf "${WORK_DIR}"
  exit "${ec}"
}
trap cleanup EXIT INT TERM

if [[ ! -x "${SELFWARE_BIN}" ]]; then
  echo "--- Building release-fast selfware binary ---"
  (cd "${REPO_ROOT}" && cargo build --profile release-fast --bin selfware)
  SELFWARE_BIN="${REPO_ROOT}/target/release-fast/selfware"
fi

SELFWARE_BIN_SHA256="$(python3 - "${SELFWARE_BIN}" <<'PY'
import hashlib, os, stat, sys

p = sys.argv[1]
st = os.lstat(p)
if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode) or st.st_size <= 0:
    print(f"FAIL: invalid or empty selfware binary at {p}", file=sys.stderr)
    sys.exit(1)
h = hashlib.sha256()
with open(p, "rb") as fh:
    while True:
        chunk = fh.read(65536)
        if not chunk:
            break
        h.update(chunk)
print(h.hexdigest())
PY
)"
echo "  Binary SHA-256 : ${SELFWARE_BIN_SHA256}"

verify_mobile_report_json() {
  local report_path="$1"
  local platform_kind="$2"
  local require_ipa="${3:-0}"
  python3 - "${report_path}" "${platform_kind}" "${require_ipa}" <<'PY'
import json, re, sys

report_path, platform_kind, require_ipa = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
r = json.load(open(report_path, encoding="utf-8"))
if r.get("overall_status") != "PASS" or r.get("verified") is not True:
    print(f"FAIL: mobile report overall_status={r.get('overall_status')!r} verified={r.get('verified')!r}", file=sys.stderr)
    sys.exit(1)
summary = r.get("summary") or {}
passed = int(summary.get("passed", 0))
failed = int(summary.get("failed", -1))
skipped = int(summary.get("skipped", -1))
if passed <= 0 or failed != 0 or skipped != 0:
    print(f"FAIL: mobile report summary invalid (passed={passed}, failed={failed}, skipped={skipped})", file=sys.stderr)
    sys.exit(1)
arts = r.get("artifacts") or {}
sha_re = re.compile(r"^[0-9a-f]{64}$")

def check_sha(key: str, required: bool) -> str:
    entry = arts.get(key)
    if not isinstance(entry, dict):
        if required:
            print(f"FAIL: mobile report missing required '{key}' SHA-256 artifact entry", file=sys.stderr)
            sys.exit(1)
        return ""
    digest = str(entry.get("sha256", "")).strip().lower()
    if not sha_re.match(digest) or digest == ("0" * 64) or int(entry.get("size_bytes", 0)) <= 0:
        print(f"FAIL: mobile report has invalid '{key}' SHA-256 entry: {entry!r}", file=sys.stderr)
        sys.exit(1)
    return digest

if platform_kind == "android":
    apk_sha = check_sha("apk", True)
    test_apk_sha = check_sha("android_test_apk", False)
    suffix = f", androidTest_sha256={test_apk_sha}" if test_apk_sha else ""
    print(f"{passed} stage(s) passed · apk_sha256={apk_sha}{suffix}")
elif platform_kind == "ios":
    xcfw_sha = check_sha("xcframework", True)
    ipa_sha = check_sha("ipa", require_ipa)
    suffix = f", ipa_sha256={ipa_sha}" if ipa_sha else ""
    print(f"{passed} stage(s) passed · xcframework_sha256={xcfw_sha}{suffix}")
else:
    sys.exit(2)
PY
}

verify_bench_json() {
  local json_path="$1"
  python3 - "${json_path}" <<'PY'
import json, math, sys

r = json.load(open(sys.argv[1], encoding="utf-8"))
assert r["axis1_passed"] == 12 and r["axis2_passed"] == 16
assert r["zero_fabrication_passed"] == 8
perf_matrix = r.get("perf_matrix")
if not isinstance(perf_matrix, list) or len(perf_matrix) == 0:
    print("FAIL: boot --bench JSON missing or empty perf_matrix", file=sys.stderr)
    sys.exit(1)
tps_vals = [
    float(row["decode_tps"])
    for row in perf_matrix
    if isinstance(row, dict)
    and not isinstance(row.get("decode_tps"), bool)
    and isinstance(row.get("decode_tps"), (int, float))
    and math.isfinite(float(row["decode_tps"]))
]
best = max(tps_vals, default=0.0)
if not tps_vals or best <= 0.0:
    print(f"FAIL: boot --bench perf_matrix has no measured decode_tps > 0.0 (peak={best})", file=sys.stderr)
    sys.exit(1)
a3 = f"auto {r['tool_routing_passed']}/{r['tool_routing_total']}, req {r['required_tool_routing_passed']}/{r['required_tool_routing_total']}"
print(f"PASS ({r['total_elapsed_ms']} ms · Axis1 12/12 · Axis2 16/16 · {a3} · peak {best:.1f} tok/s)")
PY
}

verify_auto_toml() {
  local toml_path="$1"
  python3 - "${toml_path}" <<'PY'
import re, sys

raw = open(sys.argv[1], encoding="utf-8").read()
selected = ""
try:
    import tomllib  # Python 3.11+
    parsed = tomllib.loads(raw)
    val = parsed.get("model")
    if isinstance(val, str):
        selected = val.strip()
except ModuleNotFoundError:
    in_section = False
    for line in raw.splitlines():
        stripped = line.split("#", 1)[0].strip()
        if not stripped:
            continue
        if stripped.startswith("[") and stripped.endswith("]"):
            in_section = True
            continue
        if not in_section:
            m = re.match(r"^model\s*=\s*(?:\"([^\"]*)\"|([a-zA-Z0-9_./:-]+))\s*$", stripped)
            if m:
                selected = (m.group(1) if m.group(1) is not None else m.group(2)).strip()
                break
            if stripped.startswith("model") and "=" in stripped:
                rhs = stripped.split("=", 1)[1].strip()
                if len(rhs) >= 2 and rhs[0] == rhs[-1] and rhs[0] in ("\"", chr(39)):
                    selected = rhs[1:-1].strip()
                    break

if not selected:
    print("FAIL: boot --auto TOML missing non-empty top-level model selection", file=sys.stderr)
    sys.exit(1)
print(selected)
PY
}

echo "--- [Device 1] Local Host ($(uname -s)/$(uname -m)): boot --bench + boot --auto ---"
"${SELFWARE_BIN}" --version
"${SELFWARE_BIN}" boot --bench --json > "${WORK_DIR}/local-bench.json"
LOCAL_BENCH_SUMMARY="$(verify_bench_json "${WORK_DIR}/local-bench.json")"
echo "  Local host: ${LOCAL_BENCH_SUMMARY}"

TMP_AUTO_CFG="${WORK_DIR}/auto.toml"
"${SELFWARE_BIN}" -c "${TMP_AUTO_CFG}" boot --auto >/dev/null
test -f "${TMP_AUTO_CFG}"
SELECTED_AUTO_MODEL="$(verify_auto_toml "${TMP_AUTO_CFG}")"
echo "  Local boot --auto: PASS (model = \"${SELECTED_AUTO_MODEL}\")"
LOCAL_SUMMARY="${LOCAL_BENCH_SUMMARY} · boot --auto model=\`${SELECTED_AUTO_MODEL}\` · bin_sha256=\`${SELFWARE_BIN_SHA256}\`"

SKIPPED_OR_UNATTACHED_COUNT=0
SKIPPED_STAGES=()

DOCKER_STATUS="SKIPPED (pass --with-docker or --with-container to execute)"
if [[ "${RUN_DOCKER}" -eq 1 ]]; then
  # shellcheck source=container_runtime.sh
  source "${SCRIPT_DIR}/container_runtime.sh"
  if CONTAINER_RUNTIME="$(detect_container_runtime)"; then
    echo "--- [Device 2] Clean Linux Container (${CONTAINER_RUNTIME}: tests/run_docker_validation.sh) ---"
    if (cd "${REPO_ROOT}" && bash tests/run_docker_validation.sh); then
      DOCKER_STATUS="PASS (${CONTAINER_RUNTIME}: clean rust:1.95-bookworm source build + full validation suite)"
    else
      DOCKER_STATUS="FAIL (${CONTAINER_RUNTIME})"
      exit 1
    fi
  else
    DOCKER_STATUS="BLOCKED (no responsive docker/podman daemon)"
    exit 1
  fi
else
  SKIPPED_OR_UNATTACHED_COUNT="$((SKIPPED_OR_UNATTACHED_COUNT + 1))"
  SKIPPED_STAGES+=("docker:skipped")
fi

EPYC_STATUS="SKIPPED (pass --epyc-host user@host to execute)"
if [[ -n "${EPYC_HOST}" ]]; then
  echo "--- [Device 3] Remote Linux Host (${EPYC_HOST}): boot --bench ---"
  ssh "${EPYC_HOST}" '/root/selfware-linux-test/target/release-fast/selfware boot --bench --json' > "${WORK_DIR}/epyc-bench.json"
  EPYC_STATUS="$(verify_bench_json "${WORK_DIR}/epyc-bench.json")"
  echo "  Remote Linux: ${EPYC_STATUS}"
else
  SKIPPED_OR_UNATTACHED_COUNT="$((SKIPPED_OR_UNATTACHED_COUNT + 1))"
  SKIPPED_STAGES+=("epyc:skipped")
fi

ADB_STATUS="NOT ATTACHED (no USB/wireless Android device in adb devices)"
ANDROID_REPORT_JSON=""
if [[ "${RUN_ANDROID}" -eq 1 ]]; then
  echo "--- [Device 4] Android Device / Emulator: mobile_simulator_validation.sh --android ---"
  ANDROID_EXTRA_ARGS=()
  if [[ -n "${APK_ARG}" ]]; then ANDROID_EXTRA_ARGS+=(--apk "${APK_ARG}"); fi
  if [[ -n "${TEST_APK_ARG}" ]]; then ANDROID_EXTRA_ARGS+=(--test-apk "${TEST_APK_ARG}"); fi
  if bash "${SCRIPT_DIR}/mobile_simulator_validation.sh" --android --strict --artifacts-dir "${WORK_DIR}/mobile-val-android" "${ANDROID_EXTRA_ARGS[@]+"${ANDROID_EXTRA_ARGS[@]}"}"; then
    ANDROID_REPORT_JSON="${WORK_DIR}/mobile-val-android/mobile_validation_report.json"
    ANDROID_VERIFIED_SUMMARY="$(verify_mobile_report_json "${ANDROID_REPORT_JSON}" "android" "0")"
    ADB_STATUS="PASS (mobile_simulator_validation.sh --android --strict · ${ANDROID_VERIFIED_SUMMARY})"
  else
    ADB_STATUS="FAIL (mobile_simulator_validation.sh --android --strict)"
    exit 1
  fi
else
  if command -v adb >/dev/null 2>&1; then
    DEV_COUNT="$(adb devices | awk 'NR>1 && $2=="device" {c++} END {print c+0}')"
    if [[ "${DEV_COUNT}" -gt 0 ]]; then
      ADB_STATUS="ATTACHED (${DEV_COUNT} Android device(s) detected via adb; validation not executed — pass --with-android)"
      SKIPPED_STAGES+=("adb:unvalidated")
    else
      SKIPPED_STAGES+=("adb:not_attached")
    fi
  else
    SKIPPED_STAGES+=("adb:not_attached")
  fi
  SKIPPED_OR_UNATTACHED_COUNT="$((SKIPPED_OR_UNATTACHED_COUNT + 1))"
fi

IOS_REPORT_JSON=""
if [[ "${RUN_IOS}" -eq 1 ]]; then
  echo "--- [Device 5] iOS Simulator / Device: mobile_simulator_validation.sh --ios ---"
  IOS_EXTRA_ARGS=()
  IOS_REQUIRE_IPA="0"
  if [[ -n "${XCFRAMEWORK_ARG}" ]]; then IOS_EXTRA_ARGS+=(--xcframework "${XCFRAMEWORK_ARG}"); fi
  if [[ -n "${IPA_ARG}" ]]; then
    IOS_EXTRA_ARGS+=(--ipa "${IPA_ARG}")
    IOS_REQUIRE_IPA="1"
  fi
  if bash "${SCRIPT_DIR}/mobile_simulator_validation.sh" --ios --strict --artifacts-dir "${WORK_DIR}/mobile-val-ios" "${IOS_EXTRA_ARGS[@]+"${IOS_EXTRA_ARGS[@]}"}"; then
    IOS_REPORT_JSON="${WORK_DIR}/mobile-val-ios/mobile_validation_report.json"
    IOS_VERIFIED_SUMMARY="$(verify_mobile_report_json "${IOS_REPORT_JSON}" "ios" "${IOS_REQUIRE_IPA}")"
    IOS_STATUS="PASS (mobile_simulator_validation.sh --ios --strict · ${IOS_VERIFIED_SUMMARY})"
  else
    IOS_STATUS="FAIL (mobile_simulator_validation.sh --ios --strict)"
    exit 1
  fi
else
  if xcodebuild -version >/dev/null 2>&1; then
    IOS_STATUS="TOOLCHAIN ONLY ($(xcodebuild -version | head -n 1); validation not executed — pass --with-ios)"
    SKIPPED_STAGES+=("ios:toolchain_only")
  else
    IOS_STATUS="NOT INSTALLED (CommandLineTools only; full Xcode/simctl required)"
    SKIPPED_STAGES+=("ios:not_installed")
  fi
  SKIPPED_OR_UNATTACHED_COUNT="$((SKIPPED_OR_UNATTACHED_COUNT + 1))"
fi

BROWSERSTACK_STATUS=""
BS_INGEST_JSON=""
if [[ -n "${BROWSERSTACK_RECEIPTS}" ]]; then
  echo "--- [Device 6] BrowserStack Artifact-Bound Receipts: mobile_device_matrix.py ingest-browserstack ---"
  BS_INGEST_JSON="${WORK_DIR}/browserstack-ingest.json"
  if python3 "${SCRIPT_DIR}/mobile_device_matrix.py" ingest-browserstack "${BROWSERSTACK_RECEIPTS}" --require-artifact-sha256 --json > "${BS_INGEST_JSON}"; then
    BS_SUMMARY="$(python3 - "${BS_INGEST_JSON}" <<'PY'
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
ing = d.get("ingestion") or {}
acc = int(ing.get("accepted_count", 0))
rej = int(ing.get("rejected_count", -1))
if d.get("ok") is not True or acc <= 0 or rej != 0:
    sys.exit(1)
print(f"PASS ({acc} artifact-bound receipt(s) verified, 0 rejected)")
PY
)"
    BROWSERSTACK_STATUS="${BS_SUMMARY}"
  else
    BROWSERSTACK_STATUS="FAIL (ingest-browserstack --require-artifact-sha256 rejected receipts)"
    exit 1
  fi
fi

BS_ROW=""
if [[ -n "${BROWSERSTACK_STATUS}" ]]; then
  BS_ROW="| **BrowserStack Cloud Matrix** | ${BROWSERSTACK_STATUS} |
"
fi

REPORT="# Selfware ${RELEASE_TAG} Multi-Device Validation Report (\`${GIT_SHA}\`)

| Target / Device | Result |
| :--- | :--- |
| **Local Host (\`$(uname -s)/$(uname -m)\`)** | ${LOCAL_SUMMARY} |
| **Clean Linux Docker Container** | ${DOCKER_STATUS} |
| **Remote Linux Server** | ${EPYC_STATUS} |
| **Android Device (\`adb\`)** | ${ADB_STATUS} |
| **iOS Device / Simulator** | ${IOS_STATUS} |
${BS_ROW}"

echo ""
echo "${REPORT}"
if [[ -n "${OUT_REPORT}" ]]; then
  printf '%s\n' "${REPORT}" > "${OUT_REPORT}"
  echo "Wrote report to ${OUT_REPORT}"
fi

if [[ -n "${JSON_OUT_RECEIPT}" ]]; then
  python3 - "${JSON_OUT_RECEIPT}" "${RELEASE_TAG}" "${GIT_SHA}" "${SELFWARE_BIN}" "${SELFWARE_BIN_SHA256}" \
    "${SKIPPED_OR_UNATTACHED_COUNT}" "${LOCAL_SUMMARY}" "${DOCKER_STATUS}" "${EPYC_STATUS}" \
    "${ADB_STATUS}" "${IOS_STATUS}" "${BROWSERSTACK_STATUS}" \
    "${ANDROID_REPORT_JSON}" "${IOS_REPORT_JSON}" "${BS_INGEST_JSON}" "${SKIPPED_STAGES[*]:-}" <<'PY'
import datetime, json, os, sys

(
    out_path,
    tag,
    git_sha,
    bin_path,
    bin_sha,
    skipped_raw,
    local_sum,
    docker_st,
    epyc_st,
    adb_st,
    ios_st,
    bs_st,
    android_json_path,
    ios_json_path,
    bs_json_path,
    skipped_list_raw,
) = sys.argv[1:]
skipped_count = int(skipped_raw)
all_verified = skipped_count == 0

artifacts = {
    "selfware_bin": {"path": bin_path, "sha256": bin_sha},
}
if android_json_path and os.path.isfile(android_json_path):
    ar = json.load(open(android_json_path, encoding="utf-8"))
    for k in ("apk", "android_test_apk"):
        if (ar.get("artifacts") or {}).get(k):
            artifacts[k] = ar["artifacts"][k]
if ios_json_path and os.path.isfile(ios_json_path):
    ir = json.load(open(ios_json_path, encoding="utf-8"))
    for k in ("xcframework", "ipa"):
        if (ir.get("artifacts") or {}).get(k):
            artifacts[k] = ir["artifacts"][k]
if bs_json_path and os.path.isfile(bs_json_path):
    br = json.load(open(bs_json_path, encoding="utf-8"))
    artifacts["browserstack_verified_hashes"] = (br.get("ingestion") or {}).get("verified_artifact_hashes", {})

receipt = {
    "schema_version": 1,
    "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "release_tag": tag,
    "git_commit": git_sha,
    "status": "passed" if all_verified else "incomplete",
    "verified": all_verified,
    "skipped_or_unattached_count": skipped_count,
    "skipped_stages": [tok for tok in skipped_list_raw.split() if tok],
    "artifacts": artifacts,
    "targets": {
        "local_host": local_sum,
        "docker_container": docker_st,
        "remote_linux": epyc_st,
        "android": adb_st,
        "ios": ios_st,
        "browserstack": bs_st or None,
    },
}
with open(out_path, "w", encoding="utf-8") as fh:
    json.dump(receipt, fh, indent=2)
    fh.write("\n")
PY
  echo "Wrote JSON receipt to ${JSON_OUT_RECEIPT}"
fi

if [[ "${SKIPPED_OR_UNATTACHED_COUNT}" -gt 0 ]]; then
  echo "Release device validation incomplete (fail-closed): ${SKIPPED_OR_UNATTACHED_COUNT} stage(s) skipped, unattached, or toolchain-only (${SKIPPED_STAGES[*]})." >&2
  exit 2
fi
