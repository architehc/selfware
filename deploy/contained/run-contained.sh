#!/bin/bash
# run-contained.sh — run selfware inside a locked-down container:
# no host mounts, no privileges, and egress restricted to the operator-named
# model endpoint only (host iptables DOCKER-USER allowlist).
#
# Usage:
#   deploy/contained/run-contained.sh build
#   ALLOWED_HOST=llm.example.com deploy/contained/run-contained.sh lockdown
#   SELFWARE_ENDPOINT=https://llm.example.com/v1 deploy/contained/run-contained.sh run "task"
#   deploy/contained/run-contained.sh unlock
#
# Optional env for `run`:
#   SELFWARE_MODE=yolo            explicitly opt into yolo mode (default: normal)
#   SELFWARE_FORWARD_API_KEY=1    forward host SELFWARE_API_KEY to SELFWARE_ENDPOINT
set -euo pipefail

# Never export SUDO_PW to child processes even if inherited from the environment.
export -n SUDO_PW 2>/dev/null || true

IMAGE="${IMAGE:-selfware-contained:latest}"
NET_NAME="contained-egress"
NET_SUBNET="172.29.0.0/24"
SELFWARE_BIN="${SELFWARE_BINARY:-/home/rig/harbor-agents/dist/selfware-bullseye}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

run_sudo() {
  if [ -n "${SUDO_PW:-}" ]; then
    sudo -S -p '' "$@" <<< "$SUDO_PW"
  else
    sudo "$@"
  fi
}

endpoint_host_from_url() {
  local url="$1"
  local rest="${url#*://}"
  rest="${rest%%/*}"
  rest="${rest##*@}"
  rest="${rest%%:*}"
  printf '%s' "$rest"
}

resolve_allowed_host() {
  if [ -n "${ALLOWED_HOST:-}" ]; then
    printf '%s' "$ALLOWED_HOST"
    return 0
  fi
  if [ -n "${SELFWARE_ENDPOINT:-}" ]; then
    local derived
    derived="$(endpoint_host_from_url "$SELFWARE_ENDPOINT")"
    if [ -n "$derived" ]; then
      printf '%s' "$derived"
      return 0
    fi
  fi
  echo "error: set ALLOWED_HOST or SELFWARE_ENDPOINT explicitly (no default tunnel host is configured)" >&2
  exit 1
}

case "${1:-}" in
  build)
    unset SUDO_PW
    cp "$SELFWARE_BIN" "$HERE/selfware-bullseye"
    docker build -t "$IMAGE" "$HERE"
    ;;
  lockdown)
    TARGET_HOST="$(resolve_allowed_host)"
    if ! docker network inspect "$NET_NAME" >/dev/null 2>&1; then
      docker network create --subnet "$NET_SUBNET" "$NET_NAME" >/dev/null
    fi
    # Resolve the endpoint's current IPv4 addresses (the contained bridge is v4-only).
    mapfile -t IPS < <(dig +short A "$TARGET_HOST" | grep -E '^[0-9.]+$' | sort -u)
    if [ "${#IPS[@]}" -eq 0 ]; then
      unset SUDO_PW
      echo "cannot resolve $TARGET_HOST (A)" >&2
      exit 1
    fi
    echo "allowing egress to: ${IPS[*]}"
    for ip in "${IPS[@]}"; do
      run_sudo iptables -C DOCKER-USER -s "$NET_SUBNET" -d "$ip" -j ACCEPT 2>/dev/null || \
        run_sudo iptables -I DOCKER-USER -s "$NET_SUBNET" -d "$ip" -j ACCEPT
    done
    run_sudo iptables -C DOCKER-USER -s "$NET_SUBNET" -j DROP 2>/dev/null || \
      run_sudo iptables -A DOCKER-USER -s "$NET_SUBNET" -j DROP
    unset SUDO_PW
    echo "egress locked to $TARGET_HOST for $NET_SUBNET"
    ;;
  unlock)
    SUBNET_REGEX="${NET_SUBNET//./\\.}"
    rules="$(run_sudo iptables-save)"
    RULES=()
    while IFS= read -r line; do
      [ -n "$line" ] && RULES+=("$line")
    done < <(printf '%s\n' "$rules" | grep -E "^-A DOCKER-USER .*${SUBNET_REGEX}" || true)
    for line in "${RULES[@]+"${RULES[@]}"}"; do
      rule_spec="${line#-A }"
      read -r -a rule_args <<< "$rule_spec"
      run_sudo iptables -D "${rule_args[@]}"
    done
    after_rules="$(run_sudo iptables-save)"
    unset SUDO_PW
    remaining="$(printf '%s\n' "$after_rules" | grep -E "^-A DOCKER-USER .*${SUBNET_REGEX}" || true)"
    if [ -n "$remaining" ]; then
      echo "error: failed to remove all DOCKER-USER rules for $NET_SUBNET:" >&2
      printf '%s\n' "$remaining" >&2
      exit 1
    fi
    if docker network inspect "$NET_NAME" >/dev/null 2>&1; then
      docker network rm "$NET_NAME" >/dev/null
    fi
    echo "egress lockdown removed"
    ;;
  run)
    unset SUDO_PW
    shift
    TASK="${*?'usage: run \"task\"'}"
    if [ -z "${SELFWARE_ENDPOINT:-}" ]; then
      echo "error: set SELFWARE_ENDPOINT=https://<allowed-host>/v1 explicitly before running" >&2
      exit 1
    fi
    ENV_ARGS=(-e "SELFWARE_ENDPOINT=$SELFWARE_ENDPOINT")
    if [ "${SELFWARE_FORWARD_API_KEY:-0}" = "1" ] && [ -n "${SELFWARE_API_KEY:-}" ]; then
      ENV_ARGS+=(-e "SELFWARE_API_KEY=$SELFWARE_API_KEY")
    else
      ENV_ARGS+=(-e "SELFWARE_API_KEY=unused")
    fi
    MODE_ARGS=()
    if [ -n "${SELFWARE_MODE:-}" ]; then
      MODE_ARGS=(-m "$SELFWARE_MODE")
    fi
    docker run --rm \
      --network "$NET_NAME" \
      --read-only --tmpfs /tmp:rw,noexec,nosuid,size=256m \
      --cap-drop ALL --security-opt no-new-privileges \
      --memory 4g --cpus 2 --pids-limit 256 \
      "${ENV_ARGS[@]}" \
      "$IMAGE" run "${MODE_ARGS[@]}" -c /etc/selfware/config.toml "$TASK"
    ;;
  *)
    unset SUDO_PW
    echo "usage: $0 build|lockdown|run \"task\"|unlock" >&2
    exit 1
    ;;
esac
