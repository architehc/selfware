#!/bin/bash
# run-contained.sh — run selfware inside a locked-down container:
# no host mounts by default, bounded writable /work tmpfs, no privileges, and
# egress restricted to the operator-named model endpoint host + TCP port only
# (comment-tagged host iptables DOCKER-USER allowlist).
#
# Usage:
#   deploy/contained/run-contained.sh build
#   SELFWARE_ENDPOINT=https://llm.example.com/v1 deploy/contained/run-contained.sh lockdown
#   SELFWARE_ENDPOINT=https://llm.example.com/v1 deploy/contained/run-contained.sh run "task"
#   deploy/contained/run-contained.sh unlock
#
# Optional env for `run`:
#   SELFWARE_MODE=yolo                     explicitly opt into yolo mode (default: normal)
#   SELFWARE_FORWARD_API_KEY=1             forward host SELFWARE_API_KEY to SELFWARE_ENDPOINT
#   SELFWARE_CONTAINED_WORKDIR=/abs/dir    bind-mount validated non-symlink host dir at /work
set -euo pipefail

# Never export SUDO_PW to child processes even if inherited from the environment.
export -n SUDO_PW 2>/dev/null || true

IMAGE="${IMAGE:-selfware-contained:latest}"
NET_NAME="${NET_NAME:-contained-egress}"
NET_SUBNET="${NET_SUBNET:-172.29.0.0/24}"
SELFWARE_BIN="${SELFWARE_BINARY:-/home/rig/harbor-agents/dist/selfware-bullseye}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../scripts/container_runtime.sh
source "$HERE/../../scripts/container_runtime.sh"

if [[ ! "$NET_NAME" =~ ^[A-Za-z0-9_.:-]+$ ]]; then
  unset SUDO_PW
  echo "error: invalid NET_NAME '$NET_NAME'" >&2
  exit 1
fi
COMMENT_TAG="selfware-contained:${NET_NAME}"

run_sudo() {
  if [ -n "${SUDO_PW:-}" ]; then
    sudo -S -p '' "$@" <<< "$SUDO_PW"
  else
    sudo "$@"
  fi
}

validate_port() {
  local port="$1"
  if [[ ! "$port" =~ ^[0-9]+$ ]]; then
    return 1
  fi
  if [ "$port" -lt 1 ] || [ "$port" -gt 65535 ]; then
    return 1
  fi
  return 0
}

parse_endpoint_target() {
  local url="$1"
  local scheme default_port rest authority host port
  case "$url" in
    https://*)
      scheme="https"
      default_port="443"
      rest="${url#https://}"
      ;;
    http://*)
      scheme="http"
      default_port="80"
      rest="${url#http://}"
      ;;
    *)
      echo "error: SELFWARE_ENDPOINT must start with https:// or http:// (got '$url')" >&2
      return 1
      ;;
  esac

  authority="${rest%%/*}"
  authority="${authority%%\?*}"
  authority="${authority%%#*}"
  if [[ "$authority" == *"@"* ]]; then
    authority="${authority##*@}"
  fi

  if [[ "$authority" == \[*\]* ]]; then
    host="${authority#\[}"
    host="${host%%\]*}"
    local after_bracket="${authority#*\]}"
    if [[ -z "$after_bracket" ]]; then
      port="$default_port"
    elif [[ "$after_bracket" == :* ]]; then
      port="${after_bracket#:}"
    else
      echo "error: malformed IPv6 authority in SELFWARE_ENDPOINT '$url'" >&2
      return 1
    fi
  elif [[ "$authority" == *:* ]]; then
    host="${authority%%:*}"
    port="${authority#*:}"
  else
    host="$authority"
    port="$default_port"
  fi

  if [ -z "$host" ]; then
    echo "error: empty target host in SELFWARE_ENDPOINT '$url'" >&2
    return 1
  fi
  if ! validate_port "$port"; then
    echo "error: invalid target TCP port '$port' in SELFWARE_ENDPOINT (expected 1..65535)" >&2
    return 1
  fi

  TARGET_SCHEME="$scheme"
  TARGET_HOST="$host"
  TARGET_PORT="$port"
  return 0
}

resolve_allowed_target() {
  TARGET_SCHEME="https"
  TARGET_HOST=""
  TARGET_PORT=""

  if [ -n "${SELFWARE_ENDPOINT:-}" ]; then
    parse_endpoint_target "$SELFWARE_ENDPOINT" || exit 1
  fi

  if [ -n "${ALLOWED_HOST:-}" ]; then
    if [[ "$ALLOWED_HOST" == *:* ]] && [[ "$ALLOWED_HOST" != \[* ]]; then
      TARGET_HOST="${ALLOWED_HOST%%:*}"
      TARGET_PORT="${ALLOWED_HOST#*:}"
    else
      TARGET_HOST="$ALLOWED_HOST"
      if [ -z "$TARGET_PORT" ]; then
        TARGET_PORT="443"
      fi
    fi
  fi

  if [ -n "${ALLOWED_PORT:-}" ]; then
    TARGET_PORT="$ALLOWED_PORT"
  fi

  if [ -z "$TARGET_HOST" ]; then
    echo "error: set SELFWARE_ENDPOINT or ALLOWED_HOST explicitly (no default tunnel host is configured)" >&2
    exit 1
  fi
  if [ -z "$TARGET_PORT" ]; then
    TARGET_PORT="443"
  fi
  if ! validate_port "$TARGET_PORT"; then
    echo "error: invalid target TCP port '$TARGET_PORT' (expected 1..65535)" >&2
    exit 1
  fi
}

resolve_work_mount_args() {
  WORK_MOUNT_ARGS=()
  if [ -z "${SELFWARE_CONTAINED_WORKDIR:-}" ]; then
    WORK_MOUNT_ARGS=(--tmpfs "/work:rw,noexec,nosuid,nodev,size=512m,mode=1777")
    return 0
  fi

  local raw_dir="$SELFWARE_CONTAINED_WORKDIR"
  if [[ "$raw_dir" != /* ]]; then
    echo "error: SELFWARE_CONTAINED_WORKDIR must be an absolute path (got '$raw_dir')" >&2
    exit 1
  fi
  case "/${raw_dir}/" in
    *"/../"*|*"/./"*)
      echo "error: SELFWARE_CONTAINED_WORKDIR must not contain '.' or '..' traversal segments ('$raw_dir')" >&2
      exit 1
      ;;
  esac
  if [ -L "$raw_dir" ]; then
    echo "error: refusing symlinked SELFWARE_CONTAINED_WORKDIR '$raw_dir'" >&2
    exit 1
  fi
  if [ ! -d "$raw_dir" ]; then
    echo "error: SELFWARE_CONTAINED_WORKDIR does not exist or is not a directory: '$raw_dir'" >&2
    exit 1
  fi

  # Reject symlinked ancestor components (allowing standard Darwin /tmp and /var OS firmlinks).
  local cur="$raw_dir"
  local uname_s
  uname_s="$(uname -s 2>/dev/null || printf 'Linux')"
  while [ -n "$cur" ] && [ "$cur" != "/" ]; do
    if [ -L "$cur" ]; then
      if [ "$uname_s" = "Darwin" ] && { [ "$cur" = "/tmp" ] || [ "$cur" = "/var" ]; }; then
        :
      else
        echo "error: refusing symlinked ancestor '$cur' in SELFWARE_CONTAINED_WORKDIR '$raw_dir'" >&2
        exit 1
      fi
    fi
    cur="${cur%/*}"
  done

  local real_dir
  real_dir="$(cd "$raw_dir" && pwd -P)"
  case "$real_dir" in
    /|/bin|/boot|/boot/*|/dev|/dev/*|/etc|/etc/*|/home|/Users|/lib|/lib64|/opt|/proc|/proc/*|/root|/root/*|/run|/sbin|/srv|/sys|/sys/*|/tmp|/usr|/var|/private|/private/etc|/private/etc/*|/private/tmp|/private/var|/System|/System/*|/Library|/Applications|/Volumes)
      echo "error: refusing broad or sensitive system directory '$real_dir' for SELFWARE_CONTAINED_WORKDIR" >&2
      exit 1
      ;;
  esac
  case "/${real_dir}/" in
    *"/.ssh/"*|*"/.aws/"*|*"/.gnupg/"*|*"/.kube/"*|*"/.git/"*)
      echo "error: refusing sensitive credential or .git directory '$real_dir' for SELFWARE_CONTAINED_WORKDIR" >&2
      exit 1
      ;;
  esac
  if [ -e "$real_dir/.ssh" ] || [ -L "$real_dir/.ssh" ] || \
     [ -e "$real_dir/.aws" ] || [ -L "$real_dir/.aws" ] || \
     [ -e "$real_dir/.gnupg" ] || [ -L "$real_dir/.gnupg" ]; then
    echo "error: refusing directory containing sensitive credential dot-directories (.ssh/.aws/.gnupg): '$real_dir'" >&2
    exit 1
  fi
  if [ -n "${HOME:-}" ]; then
    local real_home=""
    if [ -d "$HOME" ]; then
      real_home="$(cd "$HOME" 2>/dev/null && pwd -P || printf '%s' "$HOME")"
    else
      real_home="$HOME"
    fi
    if [ "$real_dir" = "$HOME" ] || [ "$real_dir" = "$real_home" ]; then
      echo "error: refusing full HOME directory '$real_dir' for SELFWARE_CONTAINED_WORKDIR; use a dedicated subdirectory" >&2
      exit 1
    fi
    case "$real_home" in
      "${real_dir}/"*)
        echo "error: refusing ancestor directory '$real_dir' containing HOME '$real_home' for SELFWARE_CONTAINED_WORKDIR" >&2
        exit 1
        ;;
    esac
    case "$real_dir" in
      "${real_home}/."*| "${HOME}/."*)
        echo "error: refusing sensitive HOME dot-directory '$real_dir' for SELFWARE_CONTAINED_WORKDIR" >&2
        exit 1
        ;;
    esac
  fi

  WORK_MOUNT_ARGS=(--mount "type=bind,source=${real_dir},target=/work")
}

verify_lockdown_active() {
  local runtime="$1"
  if container_is_podman "$runtime"; then
    echo "error: Podman does not enforce Docker DOCKER-USER egress lockdown; refusing container execution" >&2
    return 1
  fi
  if ! "$runtime" network inspect "$NET_NAME" >/dev/null 2>&1; then
    echo "error: containment network '$NET_NAME' does not exist; run '$0 lockdown' before '$0 run'" >&2
    return 1
  fi

  local ipv6_enabled=""
  ipv6_enabled="$("$runtime" network inspect --format '{{.EnableIPv6}}' "$NET_NAME" 2>/dev/null || true)"
  if [ "$ipv6_enabled" = "true" ]; then
    local ip6_chain=""
    if ! ip6_chain="$(run_sudo ip6tables -S DOCKER-USER 2>/dev/null)"; then
      echo "error: network '$NET_NAME' has IPv6 enabled and ip6tables DOCKER-USER could not be verified" >&2
      return 1
    fi
    local ip6_drop_ok=0
    local ip6_return_before_drop=0
    local ip6_line
    while IFS= read -r ip6_line; do
      case "$ip6_line" in
        *"-j RETURN"*)
          if [ "$ip6_drop_ok" -eq 0 ]; then
            ip6_return_before_drop=1
          fi
          ;;
        *"$COMMENT_TAG"*"-j DROP"*)
          ip6_drop_ok=1
          ;;
      esac
    done <<< "$ip6_chain"
    if [ "$ip6_drop_ok" -ne 1 ] || [ "$ip6_return_before_drop" -ne 0 ]; then
      echo "error: network '$NET_NAME' has IPv6 enabled without active ip6tables DOCKER-USER DROP lockdown" >&2
      return 1
    fi
  fi

  local chain_rules=""
  if ! chain_rules="$(run_sudo iptables -S DOCKER-USER 2>/dev/null)"; then
    echo "error: unable to verify active iptables DOCKER-USER egress lockdown before container launch" >&2
    return 1
  fi

  local accept_seen=0
  local drop_seen=0
  local accept_before_drop=0
  local return_before_drop=0
  local line
  while IFS= read -r line; do
    case "$line" in
      -A\ DOCKER-USER*)
        if [[ "$line" == *"$COMMENT_TAG"* ]] && [[ "$line" == *"--dport $TARGET_PORT "* ]] && [[ "$line" == *"-j ACCEPT"* ]]; then
          accept_seen=1
          if [ "$drop_seen" -eq 0 ]; then
            accept_before_drop=1
          fi
        elif [[ "$line" == *"$COMMENT_TAG"* ]] && [[ "$line" != *" -d "* ]] && [[ "$line" == *"-j DROP"* ]]; then
          drop_seen=1
        elif [[ "$line" == "-A DOCKER-USER -j RETURN" ]] || [[ "$line" == *"-j RETURN" && "$line" != *" -s "* && "$line" != *" -d "* ]]; then
          if [ "$drop_seen" -eq 0 ]; then
            return_before_drop=1
          fi
        fi
        ;;
    esac
  done <<< "$chain_rules"

  if [ "$accept_seen" -ne 1 ] || [ "$drop_seen" -ne 1 ]; then
    echo "error: active DOCKER-USER lockdown rules for $COMMENT_TAG (TCP/$TARGET_PORT + subnet DROP) are missing; run '$0 lockdown' first" >&2
    return 1
  fi
  if [ "$accept_before_drop" -ne 1 ]; then
    echo "error: DOCKER-USER DROP rule precedes ACCEPT rule for $COMMENT_TAG; re-run '$0 unlock' and '$0 lockdown'" >&2
    return 1
  fi
  if [ "$return_before_drop" -ne 0 ]; then
    echo "error: DOCKER-USER RETURN rule precedes $COMMENT_TAG DROP rule (egress is NOT locked down)" >&2
    return 1
  fi
  return 0
}

case "${1:-}" in
  build)
    unset SUDO_PW
    CONTAINER_RUNTIME="$(detect_container_runtime)"
    cp "$SELFWARE_BIN" "$HERE/selfware-bullseye"
    FORMAT_ARGS=()
    if container_is_podman "$CONTAINER_RUNTIME"; then
      FORMAT_ARGS=("--format" "docker")
    fi
    "$CONTAINER_RUNTIME" build "${FORMAT_ARGS[@]+"${FORMAT_ARGS[@]}"}" -t "$IMAGE" "$HERE"
    ;;
  lockdown)
    CONTAINER_RUNTIME="$(detect_container_runtime)"
    if container_is_podman "$CONTAINER_RUNTIME"; then
      unset SUDO_PW
      if container_is_rootless_podman "$CONTAINER_RUNTIME"; then
        echo "error: rootless Podman bypasses host DOCKER-USER iptables rules; use rootful Docker or host firewall enforcement for egress lockdown" >&2
      else
        echo "error: Podman (including rootful Podman) does not use Docker's DOCKER-USER iptables chain; cannot verify or claim egress lockdown" >&2
      fi
      exit 1
    fi
    resolve_allowed_target
    if ! "$CONTAINER_RUNTIME" network inspect "$NET_NAME" >/dev/null 2>&1; then
      "$CONTAINER_RUNTIME" network create --subnet "$NET_SUBNET" "$NET_NAME" >/dev/null
    fi
    # Resolve the endpoint's current IPv4 addresses (the contained bridge is v4-only).
    if [[ "$TARGET_HOST" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]]; then
      IPS=("$TARGET_HOST")
    else
      IPS=()
      while IFS= read -r resolved_ip; do
        [ -n "$resolved_ip" ] && IPS+=("$resolved_ip")
      done < <(dig +short A "$TARGET_HOST" | grep -E '^[0-9.]+$' | sort -u || true)
    fi
    if [ "${#IPS[@]}" -eq 0 ]; then
      unset SUDO_PW
      echo "cannot resolve $TARGET_HOST (A)" >&2
      exit 1
    fi
    echo "allowing TCP/$TARGET_PORT egress to: ${IPS[*]}"
    # Insert subnet DROP ahead of Docker's default trailing RETURN rule first, then
    # insert port-scoped target ACCEPT rules at the top of DOCKER-USER ahead of DROP.
    run_sudo iptables -C DOCKER-USER -s "$NET_SUBNET" -m comment --comment "$COMMENT_TAG" -j DROP 2>/dev/null || \
      run_sudo iptables -I DOCKER-USER -s "$NET_SUBNET" -m comment --comment "$COMMENT_TAG" -j DROP
    for ip in "${IPS[@]}"; do
      run_sudo iptables -C DOCKER-USER -s "$NET_SUBNET" -d "$ip" -p tcp --dport "$TARGET_PORT" -m comment --comment "$COMMENT_TAG" -j ACCEPT 2>/dev/null || \
        run_sudo iptables -I DOCKER-USER -s "$NET_SUBNET" -d "$ip" -p tcp --dport "$TARGET_PORT" -m comment --comment "$COMMENT_TAG" -j ACCEPT
    done
    if ! verify_lockdown_active "$CONTAINER_RUNTIME"; then
      unset SUDO_PW
      exit 1
    fi
    unset SUDO_PW
    echo "egress locked to $TARGET_HOST:$TARGET_PORT (tcp) for $NET_SUBNET [$COMMENT_TAG]"
    ;;
  unlock)
    rules="$(run_sudo iptables-save)"
    RULES=()
    while IFS= read -r line; do
      [ -n "$line" ] && RULES+=("$line")
    done < <(printf '%s\n' "$rules" | grep -E "^-A DOCKER-USER " | grep -F -- "$COMMENT_TAG" || true)
    for line in "${RULES[@]+"${RULES[@]}"}"; do
      rule_spec="${line#-A }"
      read -r -a rule_args <<< "$rule_spec"
      for idx in "${!rule_args[@]}"; do
        arg_val="${rule_args[$idx]}"
        if [[ "$arg_val" == \"*\" ]]; then
          arg_val="${arg_val#\"}"
          arg_val="${arg_val%\"}"
          rule_args[$idx]="$arg_val"
        fi
      done
      run_sudo iptables -D "${rule_args[@]}"
    done
    after_rules="$(run_sudo iptables-save)"
    unset SUDO_PW
    remaining="$(printf '%s\n' "$after_rules" | grep -E "^-A DOCKER-USER " | grep -F -- "$COMMENT_TAG" || true)"
    if [ -n "$remaining" ]; then
      echo "error: failed to remove all DOCKER-USER rules for $COMMENT_TAG ($NET_SUBNET):" >&2
      printf '%s\n' "$remaining" >&2
      exit 1
    fi
    CONTAINER_RUNTIME="$(detect_container_runtime)"
    if "$CONTAINER_RUNTIME" network inspect "$NET_NAME" >/dev/null 2>&1; then
      "$CONTAINER_RUNTIME" network rm "$NET_NAME" >/dev/null
    fi
    echo "egress lockdown removed"
    ;;
  run)
    CONTAINER_RUNTIME="$(detect_container_runtime)"
    shift
    TASK="${*?'usage: run \"task\"'}"
    if [ -z "${SELFWARE_ENDPOINT:-}" ]; then
      unset SUDO_PW
      echo "error: set SELFWARE_ENDPOINT=https://<allowed-host>/v1 explicitly before running" >&2
      exit 1
    fi
    if ! parse_endpoint_target "$SELFWARE_ENDPOINT" >/dev/null; then
      unset SUDO_PW
      exit 1
    fi
    if ! verify_lockdown_active "$CONTAINER_RUNTIME"; then
      unset SUDO_PW
      exit 1
    fi
    unset SUDO_PW
    resolve_work_mount_args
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
    if [ "${CONTAINED_SH_PROBE:-0}" = "1" ]; then
      "$CONTAINER_RUNTIME" run --rm \
        --entrypoint sh \
        --network "$NET_NAME" \
        --read-only --tmpfs /tmp:rw,noexec,nosuid,nodev,size=256m \
        "${WORK_MOUNT_ARGS[@]+"${WORK_MOUNT_ARGS[@]}"}" \
        --cap-drop ALL --security-opt no-new-privileges \
        --memory 4g --cpus 2 --pids-limit 256 \
        "${ENV_ARGS[@]}" \
        "$IMAGE" -c "$TASK"
    else
      "$CONTAINER_RUNTIME" run --rm \
        --network "$NET_NAME" \
        --read-only --tmpfs /tmp:rw,noexec,nosuid,nodev,size=256m \
        "${WORK_MOUNT_ARGS[@]+"${WORK_MOUNT_ARGS[@]}"}" \
        --cap-drop ALL --security-opt no-new-privileges \
        --memory 4g --cpus 2 --pids-limit 256 \
        "${ENV_ARGS[@]}" \
        "$IMAGE" run "${MODE_ARGS[@]+"${MODE_ARGS[@]}"}" -c /etc/selfware/config.toml "$TASK"
    fi
    ;;
  *)
    unset SUDO_PW
    echo "usage: $0 build|lockdown|run \"task\"|unlock" >&2
    exit 1
    ;;
esac
