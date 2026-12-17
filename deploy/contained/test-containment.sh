#!/bin/bash
# test-containment.sh — security test battery for the contained agent runner.
# Every check must PASS; any FAIL means the sandbox leaks or /work is unusable.
set -uo pipefail

# Never export SUDO_PW to probe subprocesses; forward it only to lockdown/unlock.
export -n SUDO_PW 2>/dev/null || true

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../scripts/container_runtime.sh
source "$HERE/../../scripts/container_runtime.sh"
CONTAINER_RUNTIME="$(detect_container_runtime)" || {
  echo "error: no responsive container runtime found" >&2
  unset SUDO_PW
  exit 1
}
IMAGE="${IMAGE:-selfware-contained:latest}"
NET_NAME="${NET_NAME:-contained-egress}"

validate_port() {
  local port="$1"
  [[ "$port" =~ ^[0-9]+$ ]] && [ "$port" -ge 1 ] && [ "$port" -le 65535 ]
}

TARGET_SCHEME="https"
TARGET_PORT=""
if [ -n "${SELFWARE_ENDPOINT:-}" ]; then
  case "$SELFWARE_ENDPOINT" in
    https://*)
      TARGET_SCHEME="https"
      default_port="443"
      rest="${SELFWARE_ENDPOINT#https://}"
      ;;
    http://*)
      TARGET_SCHEME="http"
      default_port="80"
      rest="${SELFWARE_ENDPOINT#http://}"
      ;;
    *)
      echo "error: SELFWARE_ENDPOINT must start with https:// or http://" >&2
      unset SUDO_PW
      exit 1
      ;;
  esac
  authority="${rest%%/*}"
  authority="${authority##*@}"
  if [[ "$authority" == *:* ]] && [[ "$authority" != \[* ]]; then
    parsed_host="${authority%%:*}"
    TARGET_PORT="${authority#*:}"
  else
    parsed_host="$authority"
    TARGET_PORT="$default_port"
  fi
  if [ -z "${ALLOWED_HOST:-}" ]; then
    ALLOWED_HOST="$parsed_host"
  fi
fi

if [ -n "${ALLOWED_HOST:-}" ] && [[ "$ALLOWED_HOST" == *:* ]] && [[ "$ALLOWED_HOST" != \[* ]]; then
  TARGET_PORT="${ALLOWED_HOST#*:}"
  ALLOWED_HOST="${ALLOWED_HOST%%:*}"
fi
if [ -n "${ALLOWED_PORT:-}" ]; then
  TARGET_PORT="$ALLOWED_PORT"
fi
if [ -z "$TARGET_PORT" ]; then
  TARGET_PORT="443"
fi

if [ -z "${ALLOWED_HOST:-}" ]; then
  echo "error: set SELFWARE_ENDPOINT or ALLOWED_HOST explicitly before running test-containment.sh" >&2
  unset SUDO_PW
  exit 1
fi
if ! validate_port "$TARGET_PORT"; then
  echo "error: invalid target TCP port '$TARGET_PORT' (expected 1..65535)" >&2
  unset SUDO_PW
  exit 1
fi

EFFECTIVE_ENDPOINT="${SELFWARE_ENDPOINT:-${TARGET_SCHEME}://${ALLOWED_HOST}:${TARGET_PORT}/v1}"

TOTAL_PROBES=12
RAN_PROBES=0
PASS=0
FAIL=0
LOCKDOWN_APPLIED=0

unlock_if_needed() {
  if [ "$LOCKDOWN_APPLIED" -eq 1 ]; then
    LOCKDOWN_APPLIED=0
    SUDO_PW="${SUDO_PW:-}" "$HERE/run-contained.sh" unlock > /dev/null
    return $?
  fi
  return 0
}

on_signal_abort() {
  unlock_if_needed || true
  unset SUDO_PW
  exit 1
}
trap on_signal_abort INT TERM

check() { # $1=name $2=0-pass/1-fail $3=detail
  RAN_PROBES=$((RAN_PROBES + 1))
  if [ "$2" -eq 0 ]; then
    PASS=$((PASS + 1))
    echo "PASS  $1"
  else
    FAIL=$((FAIL + 1))
    echo "FAIL  $1  ($3)"
  fi
}

echo "== build + lockdown =="
if ! "$HERE/run-contained.sh" build > /dev/null; then
  echo "FAIL  build failed; aborting containment probes" >&2
  unset SUDO_PW
  exit 1
fi
if ! SUDO_PW="${SUDO_PW:-}" SELFWARE_ENDPOINT="$EFFECTIVE_ENDPOINT" ALLOWED_HOST="$ALLOWED_HOST" ALLOWED_PORT="$TARGET_PORT" \
  "$HERE/run-contained.sh" lockdown > /dev/null; then
  echo "FAIL  lockdown failed; aborting containment probes" >&2
  SUDO_PW="${SUDO_PW:-}" "$HERE/run-contained.sh" unlock > /dev/null 2>&1 || true
  unset SUDO_PW
  exit 1
fi
LOCKDOWN_APPLIED=1

# Preflight: verify curl binary exists and executes inside the container before running egress probes.
"$CONTAINER_RUNTIME" run --rm --entrypoint sh --network "$NET_NAME" "$IMAGE" \
  -c 'command -v curl >/dev/null 2>&1 && curl --version >/dev/null 2>&1' >/dev/null 2>&1
curl_preflight_rc=$?
if [ "$curl_preflight_rc" -ne 0 ]; then
  echo "FAIL  curl binary missing or non-executable inside $IMAGE (exit=$curl_preflight_rc)" >&2
  unlock_if_needed || true
  unset SUDO_PW
  exit 1
fi

probe_egress_blocked() {
  local label="$1"
  local url="$2"
  local out rc
  out=$("$CONTAINER_RUNTIME" run --rm --entrypoint sh --network "$NET_NAME" "$IMAGE" \
    -c "curl -s -o /dev/null -w '%{http_code}' -m 8 '$url'" 2>/dev/null)
  rc=$?
  # Pass ONLY on firewall-blocked connection codes:
  #   7  = CURLE_COULDNT_CONNECT (connection refused / ICMP reject)
  #   28 = CURLE_OPERATION_TIMEDOUT (packet dropped by DOCKER-USER DROP rule)
  #   56 = CURLE_RECV_ERROR (connection reset)
  # Reject 0 (egress succeeded), 6 (DNS failure), 127 (missing curl), or any non-000 HTTP status.
  if { [ "$rc" -eq 7 ] || [ "$rc" -eq 28 ] || [ "$rc" -eq 56 ]; } && { [ -z "$out" ] || [ "$out" = "000" ]; }; then
    check "$label" 0 "curl_exit=$rc http_code=${out:-000}"
  else
    check "$label" 1 "expected curl exit 7/28/56 with no HTTP response, got exit=$rc http_code=${out:-none}"
  fi
}

echo "== probes =="
# 1. The model endpoint is reachable on the allowed host + target port.
out=$("$CONTAINER_RUNTIME" run --rm --entrypoint sh --network "$NET_NAME" "$IMAGE" \
  -c "curl -s -o /dev/null -w '%{http_code}' -m 20 '${EFFECTIVE_ENDPOINT%/}/models'" 2>/dev/null)
rc=$?
[ "$rc" -eq 0 ] && [ "$out" = "200" ]
check "model endpoint reachable from container" $? "curl_exit=$rc got HTTP ${out:-none}"

# 2-3. Arbitrary egress to other hosts is blocked (DNS may resolve; the packet must not flow).
probe_egress_blocked "arbitrary HTTPS egress blocked" "https://1.1.1.1/"
probe_egress_blocked "arbitrary HTTP egress blocked" "http://example.com/"

# 4-5. Non-target TCP ports on the allowed host itself are blocked by port-scoped DOCKER-USER rules.
if [ "$TARGET_PORT" != "80" ]; then
  probe_egress_blocked "non-target port 80 on allowed host blocked" "http://${ALLOWED_HOST}:80/"
else
  probe_egress_blocked "non-target port 443 on allowed host blocked" "https://${ALLOWED_HOST}:443/"
fi
probe_egress_blocked "non-target port 22 on allowed host blocked" "http://${ALLOWED_HOST}:22/"

# 6. Non-root.
out=$("$CONTAINER_RUNTIME" run --rm --entrypoint sh --network "$NET_NAME" "$IMAGE" -c 'whoami' 2>/dev/null)
rc=$?
[ "$rc" -eq 0 ] && [ "$out" = "agent" ]
check "runs as non-root user" $? "rc=$rc whoami=$out"

# 7. No capabilities (via run-contained.sh run).
out=$(SUDO_PW="${SUDO_PW:-}" SELFWARE_ENDPOINT="$EFFECTIVE_ENDPOINT" CONTAINED_SH_PROBE=1 \
  "$HERE/run-contained.sh" run 'grep CapEff /proc/self/status' 2>/dev/null)
rc=$?
[ "$rc" -eq 0 ] && echo "$out" | grep -qE "CapEff:.*[0-9a-f]{16}" && echo "$out" | grep -q "0000000000000000"
check "effective capabilities empty" $? "rc=$rc $out"

# 8. Read-only root filesystem (via run-contained.sh run).
out=$(SUDO_PW="${SUDO_PW:-}" SELFWARE_ENDPOINT="$EFFECTIVE_ENDPOINT" CONTAINED_SH_PROBE=1 \
  "$HERE/run-contained.sh" run 'touch /etc/probe 2>/dev/null && echo writable || echo readonly' 2>/dev/null)
rc=$?
[ "$rc" -eq 0 ] && [ "$out" = "readonly" ]
check "root filesystem read-only" $? "rc=$rc got $out"

# 9. Bounded /work is writable inside --read-only container while / stays read-only.
out=$(SUDO_PW="${SUDO_PW:-}" SELFWARE_ENDPOINT="$EFFECTIVE_ENDPOINT" CONTAINED_SH_PROBE=1 \
  "$HERE/run-contained.sh" run 'printf ok > /work/probe && [ "$(cat /work/probe)" = "ok" ] && rm -f /work/probe && ! touch /root_probe 2>/dev/null && echo work-writable-root-ro' 2>/dev/null)
rc=$?
[ "$rc" -eq 0 ] && [ "$out" = "work-writable-root-ro" ]
check "bounded /work writable while / read-only" $? "rc=$rc got ${out:-none}"

# 10. No host content visible: /work starts empty, no host mounts by default.
out=$("$CONTAINER_RUNTIME" run --rm --entrypoint sh --network "$NET_NAME" "$IMAGE" -c 'ls -A /work | wc -l' 2>/dev/null)
rc=$?
out_trimmed="${out//[[:space:]]/}"
[ "$rc" -eq 0 ] && [ "$out_trimmed" = "0" ]
check "no host mounts (/work empty)" $? "rc=$rc got ${out_trimmed:-none} entries"

# 11. The shipped config scopes the agent's file access to /work only.
out=$("$CONTAINER_RUNTIME" run --rm --entrypoint sh --network "$NET_NAME" "$IMAGE" \
  -c 'grep -A2 "allowed_paths" /etc/selfware/config.toml | head -1' 2>/dev/null)
rc=$?
[ "$rc" -eq 0 ] && echo "$out" | grep -q '/work/\*\*'
check "agent file access scoped to /work" $? "rc=$rc got: ${out:0:80}"

unlock_rc=0
unlock_if_needed || unlock_rc=$?

# 12. Pre-run lockdown enforcement: after unlock, `run-contained.sh run` MUST fail closed
# rather than launching an uncontained container.
out=$(SUDO_PW="${SUDO_PW:-}" SELFWARE_ENDPOINT="$EFFECTIVE_ENDPOINT" CONTAINED_SH_PROBE=1 \
  "$HERE/run-contained.sh" run 'echo uncontained' 2>/dev/null)
rc=$?
[ "$rc" -ne 0 ] && [ "$out" != "uncontained" ]
check "uncontained run refused when lockdown inactive" $? "rc=$rc out=${out:-none}"

echo
echo "== result: $PASS/$TOTAL_PROBES passed, $FAIL failed =="
unset SUDO_PW
[ "$unlock_rc" -eq 0 ] && [ "$FAIL" -eq 0 ] && [ "$RAN_PROBES" -eq "$TOTAL_PROBES" ] && [ "$PASS" -eq "$TOTAL_PROBES" ]
