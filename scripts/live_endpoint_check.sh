#!/usr/bin/env bash
# Live check against a real OpenAI-compatible endpoint (default:
# llm.selfware.design). Runs a short read-only review task headless and checks
# the structured outcome, not the model's prose:
#   - the endpoint answers /models (an unreachable endpoint FAILS; it is never
#     reported as a skip — AGENTS.md rule 3)
#   - the run ends with exactly one JSON result object whose exit_status
#     equals the process exit code
#   - the answer is non-empty and the citation gate verified at least three
#     path:line citations with none left wrong (live_endpoint_validate.py)
# Writes a one-line summary (and the raw result) to $OUT_DIR for the CI log.
#
# Usage: scripts/live_endpoint_check.sh [path/to/selfware]
# Env:   SELFWARE_ENDPOINT (default https://llm.selfware.design/v1)
#        SELFWARE_API_KEY  (optional; sent as Bearer token when non-empty and != EMPTY)
#        SELFWARE_CONFIG   (default selfware-llm-selfware-design.toml)
#        LIVE_WALL_SECS    (default 900)
#        OUT_DIR           (default ./live-endpoint-out)
set -euo pipefail

BIN="${1:-target/release/selfware}"
ENDPOINT="${SELFWARE_ENDPOINT:-https://llm.selfware.design/v1}"
CONFIG="${SELFWARE_CONFIG:-selfware-llm-selfware-design.toml}"
WALL="${LIVE_WALL_SECS:-900}"
OUT_DIR="${OUT_DIR:-live-endpoint-out}"
mkdir -p "$OUT_DIR"

fail() { echo "LIVE CHECK FAILED: $*" | tee "$OUT_DIR/summary.txt"; exit 1; }

[ -x "$BIN" ] || fail "binary not found at $BIN"
BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")"
[ -f "$CONFIG" ] || fail "config not found at $CONFIG"

PREFLIGHT_HDR=""
PREFLIGHT_BODY=""
WORK=""
cleanup() {
    rm -f "${PREFLIGHT_HDR:-}" "${PREFLIGHT_BODY:-}"
    if [ -n "${WORK:-}" ] && [ -d "${WORK}" ]; then
        rm -rf "${WORK}"
    fi
}
trap cleanup EXIT INT TERM

redact_body_snippet() {
    python3 - "$1" "${2:-300}" <<'PY'
import os, pathlib, re, sys

raw = pathlib.Path(sys.argv[1]).read_bytes()[: int(sys.argv[2])]
text = raw.decode("utf-8", errors="replace")
api_key = os.environ.get("SELFWARE_API_KEY", "").strip()
if api_key and api_key != "EMPTY":
    text = text.replace(api_key, "[REDACTED]")
text = re.sub(r"[\x00-\x08\x0b-\x1f\x7f-\x9f]", "", text)
text = re.sub(r"(?i)\bBearer\s+[^\s\"'<>]+", "Bearer [REDACTED]", text)
text = re.sub(r"\bsk-[A-Za-z0-9_-]{6,}", "sk-[REDACTED]", text)
text = re.sub(
    r"\b(?:gh[pousr]_[A-Za-z0-9_]{6,}|github_pat_[A-Za-z0-9_]{6,}|AKIA[0-9A-Z]{16}|swpq1q[A-Za-z0-9_-]{6,})",
    "[REDACTED]",
    text,
)
text = re.sub(
    r"""(?i)(["']?(?:(?:[A-Za-z0-9_.-]+[_-])?api[_-]?key|(?:access[_-]|auth[_-]|bearer[_-]|id[_-]|refresh[_-]|secret[_-]|session[_-])?token|authorization)["']?\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;}\]]+)""",
    r'\1"[REDACTED]"',
    text,
)
sys.stdout.write(text)
PY
}

# 1. Reachability: a failure here is a failure, never a skip.
PREFLIGHT_HDR="$(mktemp)"
PREFLIGHT_BODY="$(mktemp)"
CURL_ARGS=(
    -sS
    -m 20
    -A "selfware-ci/0.9.23"
    -H "Accept: application/json"
    -H "ngrok-skip-browser-warning: 1"
)
CURL_RC=0
if [ -n "${SELFWARE_API_KEY:-}" ] && [ "${SELFWARE_API_KEY:-EMPTY}" != "EMPTY" ]; then
    SAFE_API_KEY="$(printf '%s' "$SELFWARE_API_KEY" | tr -d '\r\n' | sed 's/\\/\\\\/g; s/"/\\"/g')"
    HTTP_STATUS="$(printf 'header = "Authorization: Bearer %s"\n' "$SAFE_API_KEY" | curl -K - "${CURL_ARGS[@]}" -D "$PREFLIGHT_HDR" -o "$PREFLIGHT_BODY" -w '%{http_code}' "$ENDPOINT/models")" || CURL_RC=$?
else
    HTTP_STATUS="$(curl "${CURL_ARGS[@]}" -D "$PREFLIGHT_HDR" -o "$PREFLIGHT_BODY" -w '%{http_code}' "$ENDPOINT/models")" || CURL_RC=$?
fi
if [ "$CURL_RC" -ne 0 ] || [ "$HTTP_STATUS" != "200" ]; then
    printf 'Endpoint preflight failed: %s/models returned HTTP %s (curl exit %s)\n' "$ENDPOINT" "${HTTP_STATUS:-000}" "$CURL_RC" >&2
    echo "Diagnostic headers:" >&2
    tr -d '\r' < "$PREFLIGHT_HDR" | grep -iE '^(server|ngrok-error-code|x-ngrok-error-code|cf-ray|x-colibri-auth-required|x-request-id):' >&2 || true
    echo "Response body (first 300 bytes, redacted):" >&2
    redact_body_snippet "$PREFLIGHT_BODY" 300 >&2 || true
    echo >&2
    fail "endpoint $ENDPOINT/models not reachable (HTTP ${HTTP_STATUS:-000}, curl exit $CURL_RC)"
fi
redact_body_snippet "$PREFLIGHT_BODY" 1048576 > "$OUT_DIR/models.json"
rm -f "$PREFLIGHT_HDR" "$PREFLIGHT_BODY"
PREFLIGHT_HDR=""
PREFLIGHT_BODY=""

# 2. A small, deterministic read-only review in a throwaway copy of the repo.
WORK="$(mktemp -d)"
git archive HEAD | tar -x -C "$WORK"
cp "$CONFIG" "$WORK/live.toml"
(cd "$WORK" && git init -q -b main && git add -A && git -c user.email=ci@local -c user.name=ci commit -qm fixture)

PROMPT='Read src/agent/llm_wait.rs. Report the three most important functions or types it defines. For each, give one sentence on what it does and cite it as `name` (path:line) using the exact line where it is defined. Do not modify any files.'

if ! "$BIN" trust "$WORK/live.toml" -q > /dev/null 2>&1; then
    fail "selfware trust failed for $WORK/live.toml"
fi
BEFORE_STATUS="$(cd "$WORK" && git status --porcelain)"
set +e
(cd "$WORK" && "$BIN" --config live.toml --mode normal --no-color \
    --output-format json --max-wall-secs "$WALL" -p "$PROMPT") \
    > "$OUT_DIR/result.json" 2> "$OUT_DIR/stderr.txt"
CODE=$?
set -e

AFTER_STATUS="$(cd "$WORK" && git status --porcelain)"
if [ "$AFTER_STATUS" != "$BEFORE_STATUS" ]; then
    fail "read-only review dirtied git worktree: $AFTER_STATUS"
fi

# 3. Structured checks on the result object (scripts/live_endpoint_validate.py:
#    exactly one result, non-empty answer, >=3 verified citations, none wrong).
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
python3 "$SCRIPT_DIR/live_endpoint_validate.py" "$OUT_DIR/result.json" "$CODE" \
    > "$OUT_DIR/summary.txt" || { cat "$OUT_DIR/summary.txt"; exit 1; }
cat "$OUT_DIR/summary.txt"
