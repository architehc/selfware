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
APK_RAW_ARG=""
APK_ARG=""
EXPLICIT_APK=0
EXPLICIT_APK_SHA256=""
TEST_APK_RAW_ARG=""
TEST_APK_ARG=""
EXPLICIT_TEST_APK=0
EXPLICIT_TEST_APK_SHA256=""
XCFRAMEWORK_RAW_ARG=""
XCFRAMEWORK_ARG=""
EXPLICIT_XCFRAMEWORK=0
EXPLICIT_XCFRAMEWORK_SHA256=""
IPA_RAW_ARG=""
IPA_ARG=""
EXPLICIT_IPA=0
EXPLICIT_IPA_SHA256=""
BROWSERSTACK_RECEIPTS=""
JSON_OUT_RECEIPT=""
OUT_REPORT=""

require_opt_arg() {
  if [[ "$2" -lt 2 ]]; then
    echo "Error: $1 requires a value" >&2
    exit 2
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bin) require_opt_arg "$1" "$#"; SELFWARE_BIN="$2"; shift 2 ;;
    --tag) require_opt_arg "$1" "$#"; RELEASE_TAG="$2"; shift 2 ;;
    --with-docker|--with-container) RUN_DOCKER=1; shift ;;
    --epyc-host) require_opt_arg "$1" "$#"; EPYC_HOST="$2"; shift 2 ;;
    --with-android) RUN_ANDROID=1; shift ;;
    --with-ios) RUN_IOS=1; shift ;;
    --apk) require_opt_arg "$1" "$#"; EXPLICIT_APK=1; APK_RAW_ARG="$2"; shift 2 ;;
    --test-apk) require_opt_arg "$1" "$#"; EXPLICIT_TEST_APK=1; TEST_APK_RAW_ARG="$2"; shift 2 ;;
    --xcframework) require_opt_arg "$1" "$#"; EXPLICIT_XCFRAMEWORK=1; XCFRAMEWORK_RAW_ARG="$2"; shift 2 ;;
    --ipa) require_opt_arg "$1" "$#"; EXPLICIT_IPA=1; IPA_RAW_ARG="$2"; shift 2 ;;
    --browserstack-receipts) require_opt_arg "$1" "$#"; BROWSERSTACK_RECEIPTS="$2"; shift 2 ;;
    --json-out) require_opt_arg "$1" "$#"; JSON_OUT_RECEIPT="$2"; shift 2 ;;
    --out) require_opt_arg "$1" "$#"; OUT_REPORT="$2"; shift 2 ;;
    *) echo "Unknown argument: $1" >&2; exit 2 ;;
  esac
done

# Fail closed BEFORE any steps run when an explicit `--apk` / `--test-apk` is missing,
# unreadable, empty, a symlink, or resides under a symlinked parent escaping expected paths.
validate_and_hash_explicit_apk() {
  local raw_input="$1"
  local expected_hex="${2:-}"
  local flag_label="${3:---apk}"
  local py_out resolved_path py_sha shasum_out shasum_hex

  if [[ -z "${raw_input}" ]]; then
    echo "FAIL: explicit ${flag_label} path must not be empty" >&2
    return 1
  fi

  py_out="$(python3 - "${raw_input}" "${expected_hex}" "${flag_label}" <<'PY'
import hashlib, os, pathlib, re, stat, sys

raw_input, expected_raw, flag_label = sys.argv[1], sys.argv[2].strip().lower(), sys.argv[3]
if expected_raw and (not re.match(r"^[0-9a-f]{64}$", expected_raw) or expected_raw == ("0" * 64)):
    print(f"FAIL: invalid expected SHA-256 digest for {flag_label}: {expected_raw}", file=sys.stderr)
    sys.exit(2)

raw_path = pathlib.Path(raw_input)
if ".." in raw_path.parts:
    print(f"FAIL: refusing {flag_label} path containing '..' traversal: {raw_input}", file=sys.stderr)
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
        print(f"FAIL: explicit {flag_label} path does not exist: {raw_input}", file=sys.stderr)
        sys.exit(1)
    except OSError as exc:
        print(f"FAIL: explicit {flag_label} path cannot be stat'd ({raw_input}): {exc}", file=sys.stderr)
        sys.exit(1)

    if stat.S_ISLNK(st.st_mode):
        cur_str = os.fspath(cur)
        allowed = firmlink_targets.get(cur_str) if (sys.platform == "darwin" and not is_leaf) else None
        link_target = os.readlink(cur)
        if allowed is None or link_target not in allowed:
            print(
                f"FAIL: refusing symlink in explicit {flag_label} path ('{cur}' -> '{link_target}') escaping expected paths",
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
        f"FAIL: explicit {flag_label} resolved path '{real_abs}' escapes lexical path '{target_abs}'",
        file=sys.stderr,
    )
    sys.exit(1)

final_st = os.lstat(target_abs)
if stat.S_ISLNK(final_st.st_mode) or not stat.S_ISREG(final_st.st_mode):
    print(f"FAIL: explicit {flag_label} must be a regular non-symlink file: {target_abs}", file=sys.stderr)
    sys.exit(1)
if not os.access(target_abs, os.R_OK):
    print(f"FAIL: explicit {flag_label} file is not readable: {target_abs}", file=sys.stderr)
    sys.exit(1)

open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
try:
    fd = os.open(target_abs, open_flags)
except OSError as exc:
    print(f"FAIL: explicit {flag_label} file could not be opened O_NOFOLLOW ({target_abs}): {exc}", file=sys.stderr)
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
    print(f"FAIL: refusing empty 0-byte explicit {flag_label} file: {target_abs}", file=sys.stderr)
    sys.exit(1)

digest = h.hexdigest()
if expected_raw and digest != expected_raw:
    print(
        f"FAIL: explicit {flag_label} SHA-256 mismatch for {target_abs}: measured {digest} != pinned {expected_raw}",
        file=sys.stderr,
    )
    sys.exit(3)

print(f"{target_abs}|{digest}")
PY
)" || return $?

  IFS='|' read -r resolved_path py_sha <<< "${py_out}"
  if [[ -z "${resolved_path}" ]] || [[ ! "${py_sha}" =~ ^[0-9a-f]{64}$ ]]; then
    echo "FAIL: internal SHA-256 measurement failure for ${flag_label} (${raw_input})" >&2
    return 1
  fi

  if command -v shasum >/dev/null 2>&1; then
    shasum_out="$(shasum -a 256 -- "${resolved_path}" 2>/dev/null)" || {
      echo "FAIL: shasum -a 256 failed on explicit ${flag_label} (${resolved_path})" >&2
      return 1
    }
    shasum_hex="$(printf '%s\n' "${shasum_out}" | awk 'NR==1 {print tolower($1)}')"
    if [[ "${shasum_hex}" != "${py_sha}" ]]; then
      echo "FAIL: shasum -a 256 (${shasum_hex}) disagreed with O_NOFOLLOW digest (${py_sha}) for ${resolved_path}" >&2
      return 3
    fi
    if [[ -n "${expected_hex}" ]] && [[ "${shasum_hex}" != "$(printf '%s' "${expected_hex}" | tr '[:upper:]' '[:lower:]')" ]]; then
      echo "FAIL: shasum -a 256 (${shasum_hex}) mismatched pinned SHA-256 (${expected_hex}) for ${resolved_path}" >&2
      return 3
    fi
  fi

  printf '%s|%s\n' "${resolved_path}" "${py_sha}"
}

validate_and_hash_explicit_xcframework() {
  local raw_input="$1"
  local expected_hex="${2:-}"
  local flag_label="${3:---xcframework}"
  local py_out resolved_path py_sha

  if [[ -z "${raw_input}" ]]; then
    echo "FAIL: explicit ${flag_label} path must not be empty" >&2
    return 1
  fi

  py_out="$(python3 - "${raw_input}" "${expected_hex}" "${flag_label}" <<'PY'
import hashlib, os, pathlib, re, stat, sys

raw_input, expected_raw, flag_label = sys.argv[1], sys.argv[2].strip().lower(), sys.argv[3]
if expected_raw and (not re.match(r"^[0-9a-f]{64}$", expected_raw) or expected_raw == ("0" * 64)):
    print(f"FAIL: invalid expected SHA-256 digest for {flag_label}: {expected_raw}", file=sys.stderr)
    sys.exit(2)

raw_path = pathlib.Path(raw_input)
if ".." in raw_path.parts:
    print(f"FAIL: refusing {flag_label} path containing '..' traversal: {raw_input}", file=sys.stderr)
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
        print(f"FAIL: explicit {flag_label} path does not exist: {raw_input}", file=sys.stderr)
        sys.exit(1)
    except OSError as exc:
        print(f"FAIL: explicit {flag_label} path cannot be stat'd ({raw_input}): {exc}", file=sys.stderr)
        sys.exit(1)

    if stat.S_ISLNK(st.st_mode):
        cur_str = os.fspath(cur)
        allowed = firmlink_targets.get(cur_str) if (sys.platform == "darwin" and not is_leaf) else None
        link_target = os.readlink(cur)
        if allowed is None or link_target not in allowed:
            print(
                f"FAIL: refusing symlink in explicit {flag_label} path ('{cur}' -> '{link_target}') escaping expected paths",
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
        f"FAIL: explicit {flag_label} resolved path '{real_abs}' escapes lexical path '{target_abs}'",
        file=sys.stderr,
    )
    sys.exit(1)

root_p = pathlib.Path(target_abs)
final_st = os.lstat(root_p)
if stat.S_ISLNK(final_st.st_mode) or not stat.S_ISDIR(final_st.st_mode):
    print(f"FAIL: explicit {flag_label} must be a non-symlink bundle directory: {target_abs}", file=sys.stderr)
    sys.exit(1)
if not os.access(target_abs, os.R_OK | os.X_OK):
    print(f"FAIL: explicit {flag_label} directory is not readable: {target_abs}", file=sys.stderr)
    sys.exit(1)
info_plist = root_p / "Info.plist"
if not info_plist.exists() or info_plist.is_symlink() or not info_plist.is_file():
    print(f"FAIL: explicit {flag_label} missing regular Info.plist: {info_plist}", file=sys.stderr)
    sys.exit(1)

open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
entries = []
stack = [root_p]
try:
    while stack:
        cur_dir = stack.pop()
        for name in sorted(os.listdir(cur_dir)):
            child = cur_dir / name
            cst = os.lstat(child)
            if stat.S_ISLNK(cst.st_mode):
                raise ValueError(f"refusing symlink inside {flag_label} bundle: {child}")
            if stat.S_ISDIR(cst.st_mode):
                stack.append(child)
            elif stat.S_ISREG(cst.st_mode):
                entries.append((child.relative_to(root_p).as_posix(), child))
            else:
                raise ValueError(
                    f"refusing non-regular/non-directory entry inside {flag_label} bundle '{root_p}': {child}"
                )
except ValueError as exc:
    print(f"FAIL: {exc}", file=sys.stderr)
    sys.exit(1)

if not entries:
    print(f"FAIL: explicit {flag_label} bundle directory has 0 regular files: {target_abs}", file=sys.stderr)
    sys.exit(1)

entries.sort(key=lambda item: item[0])
bh = hashlib.sha256()
bh.update(b"SELFWARE_DIR_BUNDLE_SHA256_V1\x00")
total_bytes = 0
for rel_posix, fp in entries:
    fh_sha = hashlib.sha256()
    fbytes = 0
    try:
        fd = os.open(os.fspath(fp), open_flags)
    except OSError as exc:
        print(f"FAIL: explicit {flag_label} file could not be opened O_NOFOLLOW ({fp}): {exc}", file=sys.stderr)
        sys.exit(1)
    with os.fdopen(fd, "rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            fbytes += len(chunk)
            fh_sha.update(chunk)
    if fbytes <= 0:
        print(f"FAIL: refusing empty 0-byte file inside {flag_label} bundle: {fp}", file=sys.stderr)
        sys.exit(1)
    total_bytes += fbytes
    bh.update(f"{rel_posix}\x00{fbytes}\x00{fh_sha.hexdigest()}\n".encode("utf-8"))

digest = bh.hexdigest()
if expected_raw and digest != expected_raw:
    print(
        f"FAIL: explicit {flag_label} SHA-256 mismatch for {target_abs}: measured {digest} != pinned {expected_raw}",
        file=sys.stderr,
    )
    sys.exit(3)

print(f"{target_abs}|{digest}")
PY
)" || return $?

  IFS='|' read -r resolved_path py_sha <<< "${py_out}"
  if [[ -z "${resolved_path}" ]] || [[ ! "${py_sha}" =~ ^[0-9a-f]{64}$ ]]; then
    echo "FAIL: internal SHA-256 measurement failure for ${flag_label} (${raw_input})" >&2
    return 1
  fi
  printf '%s|%s\n' "${resolved_path}" "${py_sha}"
}

if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
  PINNED_APK_INFO="$(validate_and_hash_explicit_apk "${APK_RAW_ARG}" "" "--apk")" || exit 1
  IFS='|' read -r APK_ARG EXPLICIT_APK_SHA256 <<< "${PINNED_APK_INFO}"
fi

if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
  PINNED_TEST_APK_INFO="$(validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "" "--test-apk")" || exit 1
  IFS='|' read -r TEST_APK_ARG EXPLICIT_TEST_APK_SHA256 <<< "${PINNED_TEST_APK_INFO}"
fi

if [[ "${EXPLICIT_XCFRAMEWORK}" -eq 1 ]]; then
  PINNED_XCFW_INFO="$(validate_and_hash_explicit_xcframework "${XCFRAMEWORK_RAW_ARG}" "" "--xcframework")" || exit 1
  IFS='|' read -r XCFRAMEWORK_ARG EXPLICIT_XCFRAMEWORK_SHA256 <<< "${PINNED_XCFW_INFO}"
fi

if [[ "${EXPLICIT_IPA}" -eq 1 ]]; then
  PINNED_IPA_INFO="$(validate_and_hash_explicit_apk "${IPA_RAW_ARG}" "" "--ipa")" || exit 1
  IFS='|' read -r IPA_ARG EXPLICIT_IPA_SHA256 <<< "${PINNED_IPA_INFO}"
fi

if [[ "${RUN_IOS}" -eq 1 ]] && [[ "${EXPLICIT_IPA}" -ne 1 ]]; then
  echo "FAIL: release --with-ios validation requires --ipa <path> so the signed .ipa SHA-256 is pinned and verified" >&2
  exit 1
fi

PKG_VERSION="$(python3 -c '
import sys
sys.path.insert(0, sys.argv[1])
import resolve_release
print(resolve_release.cargo_package_version(sys.argv[2]))
' "${SCRIPT_DIR}" "${REPO_ROOT}/Cargo.toml")"
RELEASE_TAG="${RELEASE_TAG:-v${PKG_VERSION}}"
GIT_SHA="$(git -C "${REPO_ROOT}" rev-parse --short=12 HEAD)"
GIT_COMMIT_SHA="$(git -C "${REPO_ROOT}" rev-parse HEAD)"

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
  local require_ipa="${3:-1}"
  python3 - "${report_path}" "${platform_kind}" "${require_ipa}" <<'PY'
import hashlib, json, os, re, stat, sys

report_path, platform_kind, _require_ipa = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
r = json.load(open(report_path, encoding="utf-8"))
if r.get("overall_status") != "PASS" or r.get("verified") is not True:
    print(f"FAIL: mobile report overall_status={r.get('overall_status')!r} verified={r.get('verified')!r}", file=sys.stderr)
    sys.exit(1)

def as_strict_int(v):
    if isinstance(v, bool) or not isinstance(v, int):
        return None
    return v

placeholder_ids = {
    "dry_run", "dry-run", "skipped", "unexecuted", "simulated", "unverified",
    "none", "null", "placeholder", "mock", "todo", "tbd", "unknown", "fake",
}

def valid_id(v):
    return isinstance(v, str) and bool(v.strip()) and v.strip().lower() not in placeholder_ids and all(ord(c) >= 0x20 for c in v)

summary = r.get("summary") or {}
passed = as_strict_int(summary.get("passed"))
failed = as_strict_int(summary.get("failed"))
skipped = as_strict_int(summary.get("skipped"))
if passed is None or passed <= 0 or failed != 0 or skipped != 0:
    print(f"FAIL: mobile report summary invalid (passed={passed!r}, failed={failed!r}, skipped={skipped!r})", file=sys.stderr)
    sys.exit(1)

exec_tests = as_strict_int(r.get("executed_tests"))
pass_tests = as_strict_int(r.get("passed_tests"))
fail_tests = as_strict_int(r.get("failed_tests", 0))
if exec_tests is None or exec_tests <= 0 or pass_tests is None or pass_tests <= 0 or pass_tests > exec_tests or fail_tests != 0:
    print(
        f"FAIL: mobile report missing positive integer test counts (executed_tests={r.get('executed_tests')!r}, passed_tests={r.get('passed_tests')!r}, failed_tests={r.get('failed_tests')!r})",
        file=sys.stderr,
    )
    sys.exit(1)

if not valid_id(r.get("session_id")):
    print(f"FAIL: mobile report missing or invalid session_id: {r.get('session_id')!r}", file=sys.stderr)
    sys.exit(1)

sha_re = re.compile(r"^[0-9a-f]{64}$")
log_sha = str(r.get("session_log_sha256") or "").strip().lower()
if not sha_re.match(log_sha) or log_sha == ("0" * 64):
    print(f"FAIL: mobile report missing or invalid session_log_sha256: {r.get('session_log_sha256')!r}", file=sys.stderr)
    sys.exit(1)
log_path = r.get("session_log_path")
if isinstance(log_path, str) and log_path.strip() and os.path.exists(log_path):
    lst = os.lstat(log_path)
    if stat.S_ISLNK(lst.st_mode) or not stat.S_ISREG(lst.st_mode) or lst.st_size <= 0:
        print(f"FAIL: mobile report session_log_path is empty/symlink/non-regular: {log_path}", file=sys.stderr)
        sys.exit(1)
    with open(log_path, "rb") as lfh:
        raw_log = lfh.read()
    if not raw_log.decode("utf-8", errors="replace").strip() or hashlib.sha256(raw_log).hexdigest() != log_sha:
        print(f"FAIL: mobile report session_log_path SHA-256 mismatch for {log_path}", file=sys.stderr)
        sys.exit(1)

suite_ev = r.get("suite_evidence")
if not isinstance(suite_ev, dict) or not suite_ev:
    print("FAIL: mobile report missing non-empty suite_evidence", file=sys.stderr)
    sys.exit(1)
for s_name, s_obj in suite_ev.items():
    if not isinstance(s_obj, dict):
        print(f"FAIL: suite_evidence.{s_name} is not an object", file=sys.stderr)
        sys.exit(1)
    se = as_strict_int(s_obj.get("executed_tests"))
    sp = as_strict_int(s_obj.get("passed_tests"))
    sf = as_strict_int(s_obj.get("failed_tests", 0))
    slsha = str(s_obj.get("session_log_sha256") or "").strip().lower()
    if s_obj.get("status") != "passed" or se is None or se <= 0 or sp is None or sp <= 0 or sf != 0:
        print(f"FAIL: suite_evidence.{s_name} lacks positive passing integer counts: {s_obj!r}", file=sys.stderr)
        sys.exit(1)
    if not valid_id(s_obj.get("session_id")) or not sha_re.match(slsha) or slsha == ("0" * 64):
        print(f"FAIL: suite_evidence.{s_name} missing session_id or session_log_sha256", file=sys.stderr)
        sys.exit(1)

arts = r.get("artifacts") or {}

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
    if not valid_id(r.get("device_serial")):
        print(f"FAIL: Android mobile report missing valid device_serial: {r.get('device_serial')!r}", file=sys.stderr)
        sys.exit(1)
    apk_sha = check_sha("apk", True)
    test_apk_sha = check_sha("android_test_apk", True)
    print(f"{passed} stage(s) / {pass_tests} test(s) passed · apk_sha256={apk_sha}, androidTest_sha256={test_apk_sha}")
elif platform_kind == "ios":
    if not (valid_id(r.get("simulator_udid")) or valid_id(r.get("device_udid"))):
        print("FAIL: iOS mobile report missing valid simulator_udid or device_udid", file=sys.stderr)
        sys.exit(1)
    xcfw_sha = check_sha("xcframework", True)
    ipa_sha = check_sha("ipa", True)
    print(f"{passed} stage(s) / {pass_tests} test(s) passed · xcframework_sha256={xcfw_sha}, ipa_sha256={ipa_sha}")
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
RESOLVED_APK_SHA=""
RESOLVED_TEST_APK_SHA=""
if [[ "${RUN_ANDROID}" -eq 1 ]]; then
  echo "--- [Device 4] Android Device / Emulator: mobile_simulator_validation.sh --android ---"
  ANDROID_EXTRA_ARGS=()
  if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
    validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null || exit 1
    ANDROID_EXTRA_ARGS+=(--apk "${APK_ARG}" --expected-apk-sha256 "${EXPLICIT_APK_SHA256}")
  fi
  if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
    validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" >/dev/null || exit 1
    ANDROID_EXTRA_ARGS+=(--test-apk "${TEST_APK_ARG}" --expected-test-apk-sha256 "${EXPLICIT_TEST_APK_SHA256}")
  fi
  if bash "${SCRIPT_DIR}/mobile_simulator_validation.sh" --android --strict --artifacts-dir "${WORK_DIR}/mobile-val-android" "${ANDROID_EXTRA_ARGS[@]+"${ANDROID_EXTRA_ARGS[@]}"}"; then
    ANDROID_REPORT_JSON="${WORK_DIR}/mobile-val-android/mobile_validation_report.json"
    ANDROID_RECEIPT_JSON="${WORK_DIR}/mobile-val-android/mobile_artifact_bound_receipt.json"
    if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
      validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null || exit 1
      python3 - "${ANDROID_REPORT_JSON}" "${EXPLICIT_APK_SHA256}" <<'PY'
import json, sys
rep = json.load(open(sys.argv[1], encoding="utf-8"))
got = str(((rep.get("artifacts") or {}).get("apk") or {}).get("sha256") or "").strip().lower()
exp = sys.argv[2].strip().lower()
if got != exp:
    print(f"FAIL: Android report apk.sha256 ({got!r}) != pinned EXPLICIT_APK_SHA256 ({exp!r})", file=sys.stderr)
    sys.exit(1)
PY
    fi
    if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
      validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" >/dev/null || exit 1
      python3 - "${ANDROID_REPORT_JSON}" "${EXPLICIT_TEST_APK_SHA256}" <<'PY'
import json, sys
rep = json.load(open(sys.argv[1], encoding="utf-8"))
got = str(((rep.get("artifacts") or {}).get("android_test_apk") or {}).get("sha256") or "").strip().lower()
exp = sys.argv[2].strip().lower()
if got != exp:
    print(f"FAIL: Android report android_test_apk.sha256 ({got!r}) != pinned EXPLICIT_TEST_APK_SHA256 ({exp!r})", file=sys.stderr)
    sys.exit(1)
PY
    fi
    ANDROID_VERIFIED_SUMMARY="$(verify_mobile_report_json "${ANDROID_REPORT_JSON}" "android" "1")"
    ANDROID_PARSED_ARTS="$(python3 - "${ANDROID_REPORT_JSON}" <<'PY'
import json, sys
arts = json.load(open(sys.argv[1], encoding="utf-8"))["artifacts"]
print(f"{arts['apk']['path']}|{arts['apk']['sha256']}|{arts['android_test_apk']['path']}|{arts['android_test_apk']['sha256']}")
PY
)"
    IFS='|' read -r RESOLVED_APK_PATH RESOLVED_APK_SHA RESOLVED_TEST_APK_PATH RESOLVED_TEST_APK_SHA <<< "${ANDROID_PARSED_ARTS}"
    python3 "${SCRIPT_DIR}/verify_mobile_artifact_bound_evidence.py" \
      --verify-receipt "${ANDROID_RECEIPT_JSON}" \
      --require-release-grade-evidence \
      --strict-provenance \
      --expected-commit-sha "${GIT_COMMIT_SHA}" \
      --required-artifacts apk,android_test_apk \
      --artifact "apk=${RESOLVED_APK_PATH}" \
      --artifact "android_test_apk=${RESOLVED_TEST_APK_PATH}" \
      --expected-artifact-sha256 "apk=${RESOLVED_APK_SHA}" \
      --expected-artifact-sha256 "android_test_apk=${RESOLVED_TEST_APK_SHA}" >/dev/null
    ADB_STATUS="PASS (mobile_simulator_validation.sh --android --strict · ${ANDROID_VERIFIED_SUMMARY})"
  else
    ADB_STATUS="FAIL (mobile_simulator_validation.sh --android --strict)"
    exit 1
  fi
else
  if command -v adb >/dev/null 2>&1; then
    ADB_DEV_RAW="$(adb devices)"
    DEV_COUNT="$(printf '%s\n' "${ADB_DEV_RAW}" | awk 'NR>1 && $2=="device" {c++} END {print c+0}')"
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
RESOLVED_XCFW_SHA=""
RESOLVED_IPA_SHA=""
if [[ "${RUN_IOS}" -eq 1 ]]; then
  echo "--- [Device 5] iOS Simulator / Device: mobile_simulator_validation.sh --ios ---"
  IOS_EXTRA_ARGS=()
  if [[ "${EXPLICIT_XCFRAMEWORK}" -eq 1 ]]; then
    validate_and_hash_explicit_xcframework "${XCFRAMEWORK_RAW_ARG}" "${EXPLICIT_XCFRAMEWORK_SHA256}" "--xcframework" >/dev/null || exit 1
    IOS_EXTRA_ARGS+=(--xcframework "${XCFRAMEWORK_ARG}" --expected-xcframework-sha256 "${EXPLICIT_XCFRAMEWORK_SHA256}")
  fi
  validate_and_hash_explicit_apk "${IPA_RAW_ARG}" "${EXPLICIT_IPA_SHA256}" "--ipa" >/dev/null || exit 1
  IOS_EXTRA_ARGS+=(--ipa "${IPA_ARG}" --expected-ipa-sha256 "${EXPLICIT_IPA_SHA256}")
  if bash "${SCRIPT_DIR}/mobile_simulator_validation.sh" --ios --strict --artifacts-dir "${WORK_DIR}/mobile-val-ios" "${IOS_EXTRA_ARGS[@]+"${IOS_EXTRA_ARGS[@]}"}"; then
    IOS_REPORT_JSON="${WORK_DIR}/mobile-val-ios/mobile_validation_report.json"
    IOS_RECEIPT_JSON="${WORK_DIR}/mobile-val-ios/mobile_artifact_bound_receipt.json"
    if [[ "${EXPLICIT_XCFRAMEWORK}" -eq 1 ]]; then
      validate_and_hash_explicit_xcframework "${XCFRAMEWORK_RAW_ARG}" "${EXPLICIT_XCFRAMEWORK_SHA256}" "--xcframework" >/dev/null || exit 1
      python3 - "${IOS_REPORT_JSON}" "${EXPLICIT_XCFRAMEWORK_SHA256}" <<'PY'
import json, sys
rep = json.load(open(sys.argv[1], encoding="utf-8"))
got = str(((rep.get("artifacts") or {}).get("xcframework") or {}).get("sha256") or "").strip().lower()
exp = sys.argv[2].strip().lower()
if got != exp:
    print(f"FAIL: iOS report xcframework.sha256 ({got!r}) != pinned EXPLICIT_XCFRAMEWORK_SHA256 ({exp!r})", file=sys.stderr)
    sys.exit(1)
PY
    fi
    validate_and_hash_explicit_apk "${IPA_RAW_ARG}" "${EXPLICIT_IPA_SHA256}" "--ipa" >/dev/null || exit 1
    python3 - "${IOS_REPORT_JSON}" "${EXPLICIT_IPA_SHA256}" <<'PY'
import json, sys
rep = json.load(open(sys.argv[1], encoding="utf-8"))
got = str(((rep.get("artifacts") or {}).get("ipa") or {}).get("sha256") or "").strip().lower()
exp = sys.argv[2].strip().lower()
if got != exp:
    print(f"FAIL: iOS report ipa.sha256 ({got!r}) != pinned EXPLICIT_IPA_SHA256 ({exp!r})", file=sys.stderr)
    sys.exit(1)
PY
    IOS_VERIFIED_SUMMARY="$(verify_mobile_report_json "${IOS_REPORT_JSON}" "ios" "1")"
    IOS_PARSED_ARTS="$(python3 - "${IOS_REPORT_JSON}" <<'PY'
import json, sys
arts = json.load(open(sys.argv[1], encoding="utf-8"))["artifacts"]
print(f"{arts['xcframework']['path']}|{arts['xcframework']['sha256']}|{arts['ipa']['path']}|{arts['ipa']['sha256']}")
PY
)"
    IFS='|' read -r RESOLVED_XCFW_PATH RESOLVED_XCFW_SHA RESOLVED_IPA_PATH RESOLVED_IPA_SHA <<< "${IOS_PARSED_ARTS}"
    VER_XCFW_PATH="${XCFRAMEWORK_ARG:-${RESOLVED_XCFW_PATH}}"
    python3 "${SCRIPT_DIR}/verify_mobile_artifact_bound_evidence.py" \
      --verify-receipt "${IOS_RECEIPT_JSON}" \
      --require-release-grade-evidence \
      --strict-provenance \
      --expected-commit-sha "${GIT_COMMIT_SHA}" \
      --required-artifacts xcframework,ipa \
      --artifact "xcframework=${VER_XCFW_PATH}" \
      --artifact "ipa=${RESOLVED_IPA_PATH}" \
      --expected-artifact-sha256 "xcframework=${RESOLVED_XCFW_SHA}" \
      --expected-artifact-sha256 "ipa=${RESOLVED_IPA_SHA}" >/dev/null
    IOS_STATUS="PASS (mobile_simulator_validation.sh --ios --strict · ${IOS_VERIFIED_SUMMARY})"
  else
    IOS_STATUS="FAIL (mobile_simulator_validation.sh --ios --strict)"
    exit 1
  fi
else
  if XCODE_VER_RAW="$(xcodebuild -version 2>/dev/null)"; then
    XCODE_VER_FIRST="${XCODE_VER_RAW%%$'\n'*}"
    IOS_STATUS="TOOLCHAIN ONLY (${XCODE_VER_FIRST}; validation not executed — pass --with-ios)"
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
  EFF_APK_SHA="${EXPLICIT_APK_SHA256:-${RESOLVED_APK_SHA}}"
  EFF_TEST_APK_SHA="${EXPLICIT_TEST_APK_SHA256:-${RESOLVED_TEST_APK_SHA}}"
  EFF_IPA_SHA="${EXPLICIT_IPA_SHA256:-${RESOLVED_IPA_SHA}}"
  EFF_XCFW_SHA="${EXPLICIT_XCFRAMEWORK_SHA256:-${RESOLVED_XCFW_SHA}}"
  if [[ -z "${EFF_APK_SHA}" ]] || [[ -z "${EFF_TEST_APK_SHA}" ]] || [[ -z "${EFF_IPA_SHA}" ]] || [[ -z "${EFF_XCFW_SHA}" ]]; then
    echo "FAIL: --browserstack-receipts requires pinned/measured SHA-256 digests for all 4 release artifacts (--apk, --test-apk, --ipa, --xcframework)" >&2
    exit 1
  fi
  BS_INGEST_JSON="${WORK_DIR}/browserstack-ingest.json"
  if python3 "${SCRIPT_DIR}/mobile_device_matrix.py" ingest-browserstack "${BROWSERSTACK_RECEIPTS}" \
      --require-artifact-sha256 \
      --require-release-grade-evidence \
      --expected-artifact-sha256 "apk=${EFF_APK_SHA}" \
      --expected-artifact-sha256 "android_test_apk=${EFF_TEST_APK_SHA}" \
      --expected-artifact-sha256 "ipa=${EFF_IPA_SHA}" \
      --expected-artifact-sha256 "xcframework=${EFF_XCFW_SHA}" \
      --json > "${BS_INGEST_JSON}"; then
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
    BROWSERSTACK_STATUS="FAIL (ingest-browserstack --require-artifact-sha256 --require-release-grade-evidence rejected receipts)"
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
  if [[ "${EXPLICIT_APK}" -eq 1 ]]; then
    validate_and_hash_explicit_apk "${APK_RAW_ARG}" "${EXPLICIT_APK_SHA256}" "--apk" >/dev/null || exit 1
  fi
  if [[ "${EXPLICIT_TEST_APK}" -eq 1 ]]; then
    validate_and_hash_explicit_apk "${TEST_APK_RAW_ARG}" "${EXPLICIT_TEST_APK_SHA256}" "--test-apk" >/dev/null || exit 1
  fi
  if [[ "${EXPLICIT_XCFRAMEWORK}" -eq 1 ]]; then
    validate_and_hash_explicit_xcframework "${XCFRAMEWORK_RAW_ARG}" "${EXPLICIT_XCFRAMEWORK_SHA256}" "--xcframework" >/dev/null || exit 1
  fi
  if [[ "${EXPLICIT_IPA}" -eq 1 ]]; then
    validate_and_hash_explicit_apk "${IPA_RAW_ARG}" "${EXPLICIT_IPA_SHA256}" "--ipa" >/dev/null || exit 1
  fi
  SELFWARE_RELEASE_GIT_COMMIT_SHA="${GIT_COMMIT_SHA}" python3 - "${JSON_OUT_RECEIPT}" "${RELEASE_TAG}" "${GIT_SHA}" "${SELFWARE_BIN}" "${SELFWARE_BIN_SHA256}" \
    "${SKIPPED_OR_UNATTACHED_COUNT}" "${LOCAL_SUMMARY}" "${DOCKER_STATUS}" "${EPYC_STATUS}" \
    "${ADB_STATUS}" "${IOS_STATUS}" "${BROWSERSTACK_STATUS}" \
    "${ANDROID_REPORT_JSON}" "${IOS_REPORT_JSON}" "${BS_INGEST_JSON}" "${SKIPPED_STAGES[*]:-}" \
    "${EXPLICIT_APK_SHA256}" "${EXPLICIT_TEST_APK_SHA256}" "${EXPLICIT_XCFRAMEWORK_SHA256}" "${EXPLICIT_IPA_SHA256}" <<'PY'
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
    pinned_apk_sha,
    pinned_test_apk_sha,
    pinned_xcfw_sha,
    pinned_ipa_sha,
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
if pinned_apk_sha and "apk" in artifacts:
    if str(artifacts["apk"].get("sha256", "")).strip().lower() != pinned_apk_sha.strip().lower():
        print("FAIL: receipt apk.sha256 drifted from pinned EXPLICIT_APK_SHA256", file=sys.stderr)
        sys.exit(1)
if pinned_test_apk_sha and "android_test_apk" in artifacts:
    if str(artifacts["android_test_apk"].get("sha256", "")).strip().lower() != pinned_test_apk_sha.strip().lower():
        print("FAIL: receipt android_test_apk.sha256 drifted from pinned EXPLICIT_TEST_APK_SHA256", file=sys.stderr)
        sys.exit(1)
if ios_json_path and os.path.isfile(ios_json_path):
    ir = json.load(open(ios_json_path, encoding="utf-8"))
    for k in ("xcframework", "ipa"):
        if (ir.get("artifacts") or {}).get(k):
            artifacts[k] = ir["artifacts"][k]
if pinned_xcfw_sha and "xcframework" in artifacts:
    if str(artifacts["xcframework"].get("sha256", "")).strip().lower() != pinned_xcfw_sha.strip().lower():
        print("FAIL: receipt xcframework.sha256 drifted from pinned EXPLICIT_XCFRAMEWORK_SHA256", file=sys.stderr)
        sys.exit(1)
if pinned_ipa_sha and "ipa" in artifacts:
    if str(artifacts["ipa"].get("sha256", "")).strip().lower() != pinned_ipa_sha.strip().lower():
        print("FAIL: receipt ipa.sha256 drifted from pinned EXPLICIT_IPA_SHA256", file=sys.stderr)
        sys.exit(1)
if bs_json_path and os.path.isfile(bs_json_path):
    br = json.load(open(bs_json_path, encoding="utf-8"))
    artifacts["browserstack_verified_hashes"] = (br.get("ingestion") or {}).get("verified_artifact_hashes", {})

receipt = {
    "schema_version": 1,
    "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "release_tag": tag,
    "git_commit": git_sha,
    "git_commit_sha": os.environ.get("SELFWARE_RELEASE_GIT_COMMIT_SHA", "").strip().lower() or None,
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
