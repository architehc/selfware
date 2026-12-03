#!/usr/bin/env bash
# =============================================================================
# Selfware Multi-Device Release Validation Harness
# =============================================================================
# Validates a release revision across all reachable local/lab devices and emits
# an honest Markdown sign-off matrix (AGENTS.md Rule 3: never mark unattached
# hardware as verified).
#
# Usage:
#   scripts/release_device_validation.sh [--bin <path>] [--tag v0.9.15] \
#       [--with-docker] [--epyc-host root@host] [--out <report.md>]
# =============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

SELFWARE_BIN="${REPO_ROOT}/target/release-fast/selfware"
RELEASE_TAG=""
RUN_DOCKER=0
EPYC_HOST=""
OUT_REPORT=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bin) SELFWARE_BIN="$2"; shift 2 ;;
    --tag) RELEASE_TAG="$2"; shift 2 ;;
    --with-docker) RUN_DOCKER=1; shift ;;
    --epyc-host) EPYC_HOST="$2"; shift 2 ;;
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
cleanup() { rm -rf "${WORK_DIR}"; }
trap cleanup EXIT INT TERM

if [[ ! -x "${SELFWARE_BIN}" ]]; then
  echo "--- Building release-fast selfware binary ---"
  (cd "${REPO_ROOT}" && cargo build --profile release-fast --bin selfware)
  SELFWARE_BIN="${REPO_ROOT}/target/release-fast/selfware"
fi

echo "--- [Device 1] Local Host ($(uname -s)/$(uname -m)): boot --bench + boot --auto ---"
"${SELFWARE_BIN}" --version
"${SELFWARE_BIN}" boot --bench --json > "${WORK_DIR}/local-bench.json"
LOCAL_SUMMARY="$(python3 - "${WORK_DIR}/local-bench.json" <<'PY'
import json, sys
r = json.load(open(sys.argv[1], encoding="utf-8"))
assert r["axis1_passed"] == 12 and r["axis2_passed"] == 16
assert r["zero_fabrication_passed"] == 8
a3 = f"auto {r['tool_routing_passed']}/{r['tool_routing_total']}, req {r['required_tool_routing_passed']}/{r['required_tool_routing_total']}"
best = max((row["decode_tps"] for row in r.get("perf_matrix", [])), default=0.0)
print(f"PASS ({r['total_elapsed_ms']} ms · Axis1 12/12 · Axis2 16/16 · {a3} · peak {best:.1f} tok/s)")
PY
)"
echo "  Local host: ${LOCAL_SUMMARY}"

TMP_AUTO_CFG="${WORK_DIR}/auto.toml"
"${SELFWARE_BIN}" -c "${TMP_AUTO_CFG}" boot --auto >/dev/null
test -f "${TMP_AUTO_CFG}"
echo "  Local boot --auto: PASS"

DOCKER_STATUS="SKIPPED (pass --with-docker to execute)"
if [[ "${RUN_DOCKER}" -eq 1 ]]; then
  if docker info >/dev/null 2>&1; then
    echo "--- [Device 2] Clean Linux Docker Container (tests/run_docker_validation.sh) ---"
    if (cd "${REPO_ROOT}" && bash tests/run_docker_validation.sh); then
      DOCKER_STATUS="PASS (clean rust:1.95-bookworm source build + full validation suite)"
    else
      DOCKER_STATUS="FAIL"
      exit 1
    fi
  else
    DOCKER_STATUS="BLOCKED (docker daemon unavailable)"
    exit 1
  fi
fi

EPYC_STATUS="SKIPPED (pass --epyc-host user@host to execute)"
if [[ -n "${EPYC_HOST}" ]]; then
  echo "--- [Device 3] Remote Linux Host (${EPYC_HOST}): boot --bench ---"
  ssh "${EPYC_HOST}" '/root/selfware-linux-test/target/release-fast/selfware boot --bench --json' > "${WORK_DIR}/epyc-bench.json"
  EPYC_STATUS="$(python3 - "${WORK_DIR}/epyc-bench.json" <<'PY'
import json, sys
r = json.load(open(sys.argv[1], encoding="utf-8"))
assert r["axis1_passed"] == 12 and r["axis2_passed"] == 16
assert r["zero_fabrication_passed"] == 8
a3 = f"auto {r['tool_routing_passed']}/{r['tool_routing_total']}, req {r['required_tool_routing_passed']}/{r['required_tool_routing_total']}"
best = max((row["decode_tps"] for row in r.get("perf_matrix", [])), default=0.0)
print(f"PASS ({r['total_elapsed_ms']} ms · Axis1 12/12 · Axis2 16/16 · {a3} · peak {best:.1f} tok/s)")
PY
)"
  echo "  Remote Linux: ${EPYC_STATUS}"
fi

ADB_STATUS="NOT ATTACHED (no USB/wireless Android device in adb devices)"
if command -v adb >/dev/null 2>&1; then
  DEV_COUNT="$(adb devices | awk 'NR>1 && $2=="device" {c++} END {print c+0}')"
  if [[ "${DEV_COUNT}" -gt 0 ]]; then
    ADB_STATUS="ATTACHED (${DEV_COUNT} Android device(s) detected via adb)"
  fi
fi

REPORT="# Selfware ${RELEASE_TAG} Multi-Device Validation Report (\`${GIT_SHA}\`)

| Target / Device | Result |
| :--- | :--- |
| **Local Host (\`$(uname -s)/$(uname -m)\`)** | ${LOCAL_SUMMARY} |
| **Clean Linux Docker Container** | ${DOCKER_STATUS} |
| **Remote Linux Server** | ${EPYC_STATUS} |
| **Android Device (\`adb\`)** | ${ADB_STATUS} |
| **iOS Device / Simulator** | $(xcodebuild -version >/dev/null 2>&1 && echo "XCODE AVAILABLE ($(xcodebuild -version | head -n 1))" || echo "NOT INSTALLED (CommandLineTools only; full Xcode/simctl required)") |
"

echo ""
echo "${REPORT}"
if [[ -n "${OUT_REPORT}" ]]; then
  printf '%s\n' "${REPORT}" > "${OUT_REPORT}"
  echo "Wrote report to ${OUT_REPORT}"
fi
