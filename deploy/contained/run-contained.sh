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

if [[ ! "$NET_NAME" =~ ^[A-Za-z0-9][A-Za-z0-9_.:-]*$ ]]; then
  unset SUDO_PW
  echo "error: invalid NET_NAME '$NET_NAME'" >&2
  exit 1
fi
COMMENT_TAG="selfware-contained:${NET_NAME}"
TARGET_SCHEME="https"
TARGET_HOST=""
TARGET_PORT=""
TARGET_IP=""
TARGET_IPS=()

run_sudo() {
  if [ -n "${SUDO_PW:-}" ]; then
    sudo -S -p '' "$@" <<< "$SUDO_PW"
  else
    sudo "$@"
  fi
}

run_iptables() {
  run_sudo iptables "$@"
}

run_ip6tables() {
  run_sudo ip6tables "$@"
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

resolve_target_ips() {
  local host="$1"
  TARGET_IPS=()
  TARGET_IP=""
  if ipv4_cidr_bits "${host}/32" 1 >/dev/null 2>&1; then
    TARGET_IPS=("$host")
    TARGET_IP="$host"
    return 0
  fi

  local resolved_ip=""
  if command -v dig >/dev/null 2>&1; then
    while IFS= read -r resolved_ip; do
      if [ -n "$resolved_ip" ] && ipv4_cidr_bits "${resolved_ip}/32" 1 >/dev/null 2>&1; then
        TARGET_IPS+=("$resolved_ip")
      fi
    done < <(dig +short A "$host" | grep -E '^[0-9.]+$' | sort -u || true)
  elif command -v getent >/dev/null 2>&1; then
    while IFS= read -r resolved_ip; do
      if [ -n "$resolved_ip" ] && ipv4_cidr_bits "${resolved_ip}/32" 1 >/dev/null 2>&1; then
        TARGET_IPS+=("$resolved_ip")
      fi
    done < <(getent ahostsv4 "$host" 2>/dev/null | awk '{print $1}' | sort -u || true)
  fi

  if [ "${#TARGET_IPS[@]}" -eq 0 ]; then
    echo "cannot resolve $host (A)" >&2
    return 1
  fi
  TARGET_IP="${TARGET_IPS[0]}"
  return 0
}

resolve_allowed_target() {
  TARGET_SCHEME="https"
  TARGET_HOST=""
  TARGET_PORT=""
  TARGET_IP=""
  TARGET_IPS=()

  if [ -n "${SELFWARE_ENDPOINT:-}" ]; then
    parse_endpoint_target "$SELFWARE_ENDPOINT" || return 1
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
    return 1
  fi
  if [ -z "$TARGET_PORT" ]; then
    TARGET_PORT="443"
  fi
  if ! validate_port "$TARGET_PORT"; then
    echo "error: invalid target TCP port '$TARGET_PORT' (expected 1..65535)" >&2
    return 1
  fi
  resolve_target_ips "$TARGET_HOST" || return 1
  return 0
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
    *"/.ssh/"*|*"/.aws/"*|*"/.gnupg/"*|*"/.kube/"*|*"/.git/"*|*"/.docker/"*|*"/.cargo/"*)
      echo "error: refusing sensitive credential or .git directory '$real_dir' for SELFWARE_CONTAINED_WORKDIR" >&2
      exit 1
      ;;
  esac
  if [ -e "$real_dir/.ssh" ] || [ -L "$real_dir/.ssh" ] || \
     [ -e "$real_dir/.aws" ] || [ -L "$real_dir/.aws" ] || \
     [ -e "$real_dir/.gnupg" ] || [ -L "$real_dir/.gnupg" ] || \
     [ -e "$real_dir/.kube" ] || [ -L "$real_dir/.kube" ] || \
     [ -e "$real_dir/.git" ] || [ -L "$real_dir/.git" ] || \
     [ -e "$real_dir/.docker" ] || [ -L "$real_dir/.docker" ] || \
     [ -e "$real_dir/.cargo/credentials" ] || [ -L "$real_dir/.cargo/credentials" ] || \
     [ -e "$real_dir/.cargo/credentials.toml" ] || [ -L "$real_dir/.cargo/credentials.toml" ] || \
     compgen -G "$real_dir/.cargo/credentials*" >/dev/null 2>&1; then
    echo "error: refusing directory containing sensitive credential or VCS dot-directories (.ssh/.aws/.gnupg/.kube/.git/.docker/.cargo/credentials*): '$real_dir'" >&2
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

hex_nibble_to_bits() {
  case "$1" in
    0) printf '0000' ;;
    1) printf '0001' ;;
    2) printf '0010' ;;
    3) printf '0011' ;;
    4) printf '0100' ;;
    5) printf '0101' ;;
    6) printf '0110' ;;
    7) printf '0111' ;;
    8) printf '1000' ;;
    9) printf '1001' ;;
    a|A) printf '1010' ;;
    b|B) printf '1011' ;;
    c|C) printf '1100' ;;
    d|D) printf '1101' ;;
    e|E) printf '1110' ;;
    f|F) printf '1111' ;;
    *) return 1 ;;
  esac
}

ipv4_cidr_bits() {
  local cidr="$1"
  local require_slash="${2:-0}"
  local addr="" plen=""

  if [[ "$cidr" == */* ]]; then
    addr="${cidr%%/*}"
    plen="${cidr#*/}"
    if [[ "$plen" == */* ]] || [[ ! "$plen" =~ ^[0-9]{1,2}$ ]]; then
      return 1
    fi
    plen=$((10#$plen))
    if [ "$plen" -lt 0 ] || [ "$plen" -gt 32 ]; then
      return 1
    fi
  else
    if [ "$require_slash" = "1" ]; then
      return 1
    fi
    addr="$cidr"
    plen=32
  fi

  if [[ ! "$addr" =~ ^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]]; then
    return 1
  fi
  local o1=$((10#${BASH_REMATCH[1]}))
  local o2=$((10#${BASH_REMATCH[2]}))
  local o3=$((10#${BASH_REMATCH[3]}))
  local o4=$((10#${BASH_REMATCH[4]}))
  if [ "$o1" -gt 255 ] || [ "$o2" -gt 255 ] || [ "$o3" -gt 255 ] || [ "$o4" -gt 255 ]; then
    return 1
  fi

  local hex8=""
  hex8="$(printf '%02x%02x%02x%02x' "$o1" "$o2" "$o3" "$o4")"
  local bits="" i ch nib
  for ((i = 0; i < 8; i++)); do
    ch="${hex8:$i:1}"
    nib="$(hex_nibble_to_bits "$ch")" || return 1
    bits="${bits}${nib}"
  done
  printf '%s %s\n' "$plen" "$bits"
}

ipv4_cidr_exact_match() {
  local rule_cidr="$1"
  local expected_cidr="$2"
  local require_rule_slash="${3:-0}"
  local r_parsed="" e_parsed="" r_plen="" r_bits="" e_plen="" e_bits=""
  r_parsed="$(ipv4_cidr_bits "$rule_cidr" "$require_rule_slash")" || return 1
  e_parsed="$(ipv4_cidr_bits "$expected_cidr" 1)" || return 1
  r_plen="${r_parsed%% *}"
  r_bits="${r_parsed#* }"
  e_plen="${e_parsed%% *}"
  e_bits="${e_parsed#* }"
  [ "$r_plen" -eq "$e_plen" ] && [ "${r_bits:0:$r_plen}" = "${e_bits:0:$e_plen}" ]
}

ipv4_cidr_overlaps() {
  local cidr_a="$1"
  local cidr_b="$2"
  local a_parsed="" b_parsed="" a_plen="" a_bits="" b_plen="" b_bits="" min_p=0
  # Fail closed (return 0 = overlaps) if either CIDR cannot be parsed cleanly.
  a_parsed="$(ipv4_cidr_bits "$cidr_a" 0)" || return 0
  b_parsed="$(ipv4_cidr_bits "$cidr_b" 1)" || return 0
  a_plen="${a_parsed%% *}"
  a_bits="${a_parsed#* }"
  b_plen="${b_parsed%% *}"
  b_bits="${b_parsed#* }"
  if [ "$a_plen" -le "$b_plen" ]; then
    min_p="$a_plen"
  else
    min_p="$b_plen"
  fi
  [ "${a_bits:0:$min_p}" = "${b_bits:0:$min_p}" ]
}

ipv6_cidr_bits() {
  local cidr="$1"
  local require_slash="${2:-0}"
  local addr="" plen=""

  if [[ "$cidr" == */* ]]; then
    addr="${cidr%%/*}"
    plen="${cidr#*/}"
    if [[ "$plen" == */* ]] || [[ ! "$plen" =~ ^[0-9]{1,3}$ ]]; then
      return 1
    fi
    plen=$((10#$plen))
    if [ "$plen" -lt 0 ] || [ "$plen" -gt 128 ]; then
      return 1
    fi
  else
    if [ "$require_slash" = "1" ]; then
      return 1
    fi
    addr="$cidr"
    plen=128
  fi

  [ -n "$addr" ] || return 1
  if [[ "$addr" == *:::* ]]; then
    return 1
  fi

  # Expand optional trailing embedded IPv4 (e.g. ::ffff:192.0.2.1).
  if [[ "$addr" == *.* ]]; then
    local last_seg="${addr##*:}"
    local prefix_part="${addr%:*}"
    if [[ ! "$last_seg" =~ ^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]]; then
      return 1
    fi
    local v4_1=$((10#${BASH_REMATCH[1]}))
    local v4_2=$((10#${BASH_REMATCH[2]}))
    local v4_3=$((10#${BASH_REMATCH[3]}))
    local v4_4=$((10#${BASH_REMATCH[4]}))
    if [ "$v4_1" -gt 255 ] || [ "$v4_2" -gt 255 ] || [ "$v4_3" -gt 255 ] || [ "$v4_4" -gt 255 ]; then
      return 1
    fi
    local mapped_hex=""
    mapped_hex="$(printf '%02x%02x:%02x%02x' "$v4_1" "$v4_2" "$v4_3" "$v4_4")"
    if [[ "$addr" == ::* ]] && [[ "$prefix_part" == ":" ]]; then
      addr="::${mapped_hex}"
    else
      addr="${prefix_part}:${mapped_hex}"
    fi
  fi

  local left_part="" right_part=""
  local left_groups=() right_groups=()
  local missing=0
  if [[ "$addr" == *::* ]]; then
    left_part="${addr%%::*}"
    right_part="${addr#*::}"
    if [[ "$right_part" == *::* ]]; then
      return 1
    fi
    if [ -n "$left_part" ]; then
      if [[ "$left_part" == :* ]] || [[ "$left_part" == *: ]]; then
        return 1
      fi
      IFS=':' read -r -a left_groups <<< "$left_part"
    fi
    if [ -n "$right_part" ]; then
      if [[ "$right_part" == :* ]] || [[ "$right_part" == *: ]]; then
        return 1
      fi
      IFS=':' read -r -a right_groups <<< "$right_part"
    fi
    missing=$((8 - ${#left_groups[@]} - ${#right_groups[@]}))
    if [ "$missing" -lt 1 ]; then
      return 1
    fi
  else
    if [[ "$addr" == :* ]] || [[ "$addr" == *: ]]; then
      return 1
    fi
    IFS=':' read -r -a left_groups <<< "$addr"
    if [ "${#left_groups[@]}" -ne 8 ]; then
      return 1
    fi
    missing=0
  fi

  local all_groups=() g="" idx=0
  for g in "${left_groups[@]+"${left_groups[@]}"}"; do
    all_groups+=("$g")
  done
  for ((idx = 0; idx < missing; idx++)); do
    all_groups+=("0")
  done
  for g in "${right_groups[@]+"${right_groups[@]}"}"; do
    all_groups+=("$g")
  done
  if [ "${#all_groups[@]}" -ne 8 ]; then
    return 1
  fi

  local hex32="" hex4=""
  for g in "${all_groups[@]}"; do
    if [[ ! "$g" =~ ^[0-9A-Fa-f]{1,4}$ ]]; then
      return 1
    fi
    hex4="$(printf '%04x' "0x$g")"
    hex32="${hex32}${hex4}"
  done

  local bits="" ch="" nib=""
  for ((idx = 0; idx < 32; idx++)); do
    ch="${hex32:$idx:1}"
    nib="$(hex_nibble_to_bits "$ch")" || return 1
    bits="${bits}${nib}"
  done
  printf '%s %s\n' "$plen" "$bits"
}

ipv6_cidr_exact_match() {
  local rule_cidr="$1"
  local expected_cidr="$2"
  local require_rule_slash="${3:-0}"
  local r_parsed="" e_parsed="" r_plen="" r_bits="" e_plen="" e_bits=""
  r_parsed="$(ipv6_cidr_bits "$rule_cidr" "$require_rule_slash")" || return 1
  e_parsed="$(ipv6_cidr_bits "$expected_cidr" 1)" || return 1
  r_plen="${r_parsed%% *}"
  r_bits="${r_parsed#* }"
  e_plen="${e_parsed%% *}"
  e_bits="${e_parsed#* }"
  [ "$r_plen" -eq "$e_plen" ] && [ "${r_bits:0:$r_plen}" = "${e_bits:0:$e_plen}" ]
}

ipv6_cidr_overlaps() {
  local cidr_a="$1"
  local cidr_b="$2"
  local a_parsed="" b_parsed="" a_plen="" a_bits="" b_plen="" b_bits="" min_p=0
  a_parsed="$(ipv6_cidr_bits "$cidr_a" 0)" || return 0
  b_parsed="$(ipv6_cidr_bits "$cidr_b" 1)" || return 0
  a_plen="${a_parsed%% *}"
  a_bits="${a_parsed#* }"
  b_plen="${b_parsed%% *}"
  b_bits="${b_parsed#* }"
  if [ "$a_plen" -le "$b_plen" ]; then
    min_p="$a_plen"
  else
    min_p="$b_plen"
  fi
  [ "${a_bits:0:$min_p}" = "${b_bits:0:$min_p}" ]
}

tokenize_iptables_rule() {
  local line="$1"
  RULE_TOKENS=()
  local len=${#line}
  local i=0 ch="" cur="" in_quotes=0 token_started=0

  while [ "$i" -lt "$len" ]; do
    ch="${line:$i:1}"
    if [ "$in_quotes" -eq 1 ]; then
      if [ "$ch" = "\\" ] && [ $((i + 1)) -lt "$len" ]; then
        i=$((i + 1))
        cur="${cur}${line:$i:1}"
      elif [ "$ch" = "\"" ]; then
        in_quotes=0
      else
        cur="${cur}${ch}"
      fi
    else
      case "$ch" in
        " "|$'\t'|$'\r')
          if [ "$token_started" -eq 1 ]; then
            RULE_TOKENS+=("$cur")
            cur=""
            token_started=0
          fi
          ;;
        "\"")
          in_quotes=1
          token_started=1
          ;;
        *)
          cur="${cur}${ch}"
          token_started=1
          ;;
      esac
    fi
    i=$((i + 1))
  done

  if [ "$in_quotes" -ne 0 ]; then
    return 1
  fi
  if [ "$token_started" -eq 1 ]; then
    RULE_TOKENS+=("$cur")
  fi
  return 0
}

inspect_containment_network() {
  local runtime="$1"
  ACTUAL_IPV4_SUBNET=""
  ACTUAL_IPV6_SUBNET=""
  NET_IPV6_ENABLED="false"

  if ! "$runtime" network inspect "$NET_NAME" >/dev/null 2>&1; then
    echo "error: containment network '$NET_NAME' does not exist; run '$0 lockdown' before '$0 run'" >&2
    return 1
  fi

  local ipv6_flag=""
  ipv6_flag="$("$runtime" network inspect --format '{{.EnableIPv6}}' "$NET_NAME" 2>/dev/null || true)"
  ipv6_flag="${ipv6_flag//$'\r'/}"
  ipv6_flag="${ipv6_flag//$'\n'/}"

  local subnets_raw=""
  subnets_raw="$("$runtime" network inspect --format '{{range .IPAM.Config}}{{.Subnet}}{{"\n"}}{{end}}' "$NET_NAME" 2>/dev/null || true)"

  # Fallback to raw JSON inspection if `--format` returned JSON or empty output.
  local trimmed_subnets="${subnets_raw//[[:space:]]/}"
  if [ -z "$trimmed_subnets" ] || [[ "$trimmed_subnets" == \[* ]] || [[ "$trimmed_subnets" == \{* ]]; then
    local json_raw=""
    json_raw="$("$runtime" network inspect "$NET_NAME" 2>/dev/null || true)"
    if [ -n "$json_raw" ]; then
      if [[ "$ipv6_flag" != "true" ]] && [[ "$ipv6_flag" != "false" ]]; then
        if printf '%s\n' "$json_raw" | grep -Eq '"EnableIPv6"[[:space:]]*:[[:space:]]*true'; then
          ipv6_flag="true"
        elif printf '%s\n' "$json_raw" | grep -Eq '"EnableIPv6"[[:space:]]*:[[:space:]]*false'; then
          ipv6_flag="false"
        fi
      fi
      subnets_raw="$(printf '%s\n' "$json_raw" | grep -oE '"Subnet"[[:space:]]*:[[:space:]]*"[^"]*"' | sed 's/.*"Subnet"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/' || true)"
    fi
  fi

  local v4_subnets=()
  local v6_subnets=()
  local cand=""
  while IFS= read -r cand; do
    cand="${cand//$'\r'/}"
    cand="${cand#"${cand%%[![:space:]]*}"}"
    cand="${cand%"${cand##*[![:space:]]}"}"
    [ -n "$cand" ] || continue
    if [[ "$cand" == "<no value>" ]]; then
      continue
    fi
    if [[ "$cand" == *:* ]]; then
      if ! ipv6_cidr_bits "$cand" 1 >/dev/null 2>&1; then
        echo "error: invalid IPv6 subnet '$cand' reported by '$runtime network inspect $NET_NAME'; refusing DOCKER-USER verification" >&2
        return 1
      fi
      v6_subnets+=("$cand")
    else
      if ! ipv4_cidr_bits "$cand" 1 >/dev/null 2>&1; then
        echo "error: invalid IPv4 subnet '$cand' reported by '$runtime network inspect $NET_NAME'; refusing DOCKER-USER verification" >&2
        return 1
      fi
      v4_subnets+=("$cand")
    fi
  done <<< "$subnets_raw"

  if [ "${#v4_subnets[@]}" -eq 0 ]; then
    echo "error: cannot determine live IPv4 subnet for containment network '$NET_NAME' to verify DOCKER-USER egress lockdown" >&2
    return 1
  fi
  if [ "${#v4_subnets[@]}" -gt 1 ]; then
    echo "error: containment network '$NET_NAME' has multiple IPv4 subnets (${v4_subnets[*]}); refusing ambiguous DOCKER-USER lockdown" >&2
    return 1
  fi
  ACTUAL_IPV4_SUBNET="${v4_subnets[0]}"

  if [ "$ipv6_flag" = "true" ] || [ "${#v6_subnets[@]}" -gt 0 ]; then
    NET_IPV6_ENABLED="true"
    if [ "${#v6_subnets[@]}" -eq 0 ]; then
      echo "error: network '$NET_NAME' has IPv6 enabled without an inspectable IPv6 subnet for ip6tables DOCKER-USER verification" >&2
      return 1
    fi
    if [ "${#v6_subnets[@]}" -gt 1 ]; then
      echo "error: network '$NET_NAME' has multiple IPv6 subnets (${v6_subnets[*]}); refusing ambiguous ip6tables DOCKER-USER lockdown" >&2
      return 1
    fi
    ACTUAL_IPV6_SUBNET="${v6_subnets[0]}"
  fi
  return 0
}

chain_is_provably_non_accepting() {
  local family="$1"
  local chain_name="$2"
  local subnet="$3"
  local visited="$4"
  local depth="${5:-1}"

  if [ -z "$chain_name" ] || [ "$depth" -gt 16 ]; then
    return 1
  fi
  if [[ ! "$chain_name" =~ ^[A-Za-z0-9_.:-]+$ ]] || [[ "$chain_name" == -* ]]; then
    return 1
  fi
  case " $visited " in
    *" $chain_name "*)
      return 1
      ;;
  esac

  local sub_rules=""
  if [ "$family" = "ipv6" ]; then
    sub_rules="$(run_sudo ip6tables -S "$chain_name" 2>/dev/null)" || return 1
  else
    sub_rules="$(run_sudo iptables -S "$chain_name" 2>/dev/null)" || return 1
  fi
  [ -n "$sub_rules" ] || return 1

  local next_visited="${visited} ${chain_name}"
  local saw_chain_header=0
  local sub_line=""
  while IFS= read -r sub_line; do
    sub_line="${sub_line//$'\r'/}"
    [ -n "$sub_line" ] || continue
    if ! tokenize_iptables_rule "$sub_line"; then
      return 1
    fi
    if [ "${#RULE_TOKENS[@]}" -lt 2 ]; then
      return 1
    fi
    if [ "${RULE_TOKENS[0]}" = "-N" ] && [ "${RULE_TOKENS[1]}" = "$chain_name" ]; then
      saw_chain_header=1
      continue
    fi
    if [ "${RULE_TOKENS[0]}" != "-A" ] || [ "${RULE_TOKENS[1]}" != "$chain_name" ]; then
      return 1
    fi

    local s_src="" s_src_neg=0 s_src_count=0
    local s_target="" s_target_count=0 s_goto="" s_goto_count=0
    local s_neg=0 s_idx=2 s_tok=""
    while [ "$s_idx" -lt "${#RULE_TOKENS[@]}" ]; do
      s_tok="${RULE_TOKENS[$s_idx]}"
      if [ "$s_tok" = "!" ]; then
        s_neg=1
        s_idx=$((s_idx + 1))
        continue
      fi
      case "$s_tok" in
        -s|--source|--src)
          [ $((s_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || return 1
          s_src="${RULE_TOKENS[$((s_idx + 1))]}"
          s_src_neg="$s_neg"
          s_src_count=$((s_src_count + 1))
          s_idx=$((s_idx + 2))
          ;;
        -d|--destination|--dst|-p|--protocol|--dport|--destination-port|--sport|--source-port|-i|--in-interface|-o|--out-interface|-m|--match|--comment)
          [ $((s_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || return 1
          s_idx=$((s_idx + 2))
          ;;
        -j|--jump)
          [ $((s_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || return 1
          s_target="${RULE_TOKENS[$((s_idx + 1))]}"
          s_target_count=$((s_target_count + 1))
          s_idx=$((s_idx + 2))
          ;;
        -g|--goto)
          [ $((s_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || return 1
          s_goto="${RULE_TOKENS[$((s_idx + 1))]}"
          s_goto_count=$((s_goto_count + 1))
          s_idx=$((s_idx + 2))
          ;;
        *)
          s_idx=$((s_idx + 1))
          ;;
      esac
      s_neg=0
    done

    if [ "$s_target_count" -gt 1 ] || [ "$s_goto_count" -gt 1 ] || \
       { [ "$s_target_count" -gt 0 ] && [ "$s_goto_count" -gt 0 ]; }; then
      return 1
    fi

    if [ "$s_src_count" -eq 1 ] && [ "$s_src_neg" -eq 0 ] && [ -n "$s_src" ]; then
      if [ "$family" = "ipv6" ]; then
        if ! ipv6_cidr_overlaps "$s_src" "$subnet"; then
          continue
        fi
      else
        if ! ipv4_cidr_overlaps "$s_src" "$subnet"; then
          continue
        fi
      fi
    fi

    # Inside a sub-chain entered via `-j`, `-g <next>` replaces the sub-chain frame
    # (and could escape via RETURN or accept traffic); fail closed on matching `-g`.
    if [ -n "$s_goto" ]; then
      return 1
    fi
    if [ -z "$s_target" ]; then
      continue
    fi
    case "$s_target" in
      DROP|REJECT|RETURN|LOG|NFLOG|ULOG|MARK|CONNMARK|TCPMSS|AUDIT)
        continue
        ;;
      ACCEPT)
        return 1
        ;;
      *)
        if ! chain_is_provably_non_accepting "$family" "$s_target" "$subnet" "$next_visited" $((depth + 1)); then
          return 1
        fi
        ;;
    esac
  done <<< "$sub_rules"

  [ "$saw_chain_header" -eq 1 ]
}

verify_lockdown_active() {
  local runtime="$1"
  if container_is_podman "$runtime"; then
    echo "error: Podman does not enforce Docker DOCKER-USER egress lockdown; refusing container execution" >&2
    return 1
  fi

  if [ -z "${TARGET_HOST:-}" ] || [ -z "${TARGET_PORT:-}" ]; then
    resolve_allowed_target || return 1
  elif [ -z "${TARGET_IP:-}" ] || [ "${#TARGET_IPS[@]}" -eq 0 ]; then
    resolve_target_ips "$TARGET_HOST" || return 1
  fi

  inspect_containment_network "$runtime" || return 1

  if [ "$NET_IPV6_ENABLED" = "true" ]; then
    local ip6_chain=""
    if ! ip6_chain="$(run_sudo ip6tables -S DOCKER-USER 2>/dev/null)"; then
      echo "error: network '$NET_NAME' has IPv6 enabled and ip6tables DOCKER-USER could not be verified" >&2
      return 1
    fi
    local ip6_drop_seen=0
    local ip6_line=""
    while IFS= read -r ip6_line; do
      ip6_line="${ip6_line//$'\r'/}"
      [ -n "$ip6_line" ] || continue
      if ! tokenize_iptables_rule "$ip6_line"; then
        echo "error: malformed rule in ip6tables DOCKER-USER: $ip6_line" >&2
        return 1
      fi
      if [ "${#RULE_TOKENS[@]}" -lt 2 ] || [ "${RULE_TOKENS[0]}" != "-A" ] || [ "${RULE_TOKENS[1]}" != "DOCKER-USER" ]; then
        continue
      fi

      local r6_src="" r6_src_neg=0 r6_src_count=0 r6_dst_count=0 r6_proto="" r6_dport=""
      local r6_comment="" r6_comment_count=0 r6_has_our_comment=0
      local r6_target="" r6_goto="" r6_neg=0 r6_any_neg=0 r6_extra=0
      local r6_mods=() r6_idx=2 r6_tok=""
      while [ "$r6_idx" -lt "${#RULE_TOKENS[@]}" ]; do
        r6_tok="${RULE_TOKENS[$r6_idx]}"
        if [ "$r6_tok" = "!" ]; then
          r6_neg=1
          r6_any_neg=1
          r6_idx=$((r6_idx + 1))
          continue
        fi
        case "$r6_tok" in
          -s|--source|--src)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -s in ip6tables DOCKER-USER" >&2; return 1; }
            r6_src="${RULE_TOKENS[$((r6_idx + 1))]}"
            r6_src_neg="$r6_neg"
            r6_src_count=$((r6_src_count + 1))
            r6_idx=$((r6_idx + 2))
            ;;
          -d|--destination|--dst)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -d in ip6tables DOCKER-USER" >&2; return 1; }
            r6_dst_count=$((r6_dst_count + 1))
            r6_idx=$((r6_idx + 2))
            ;;
          -p|--protocol)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -p in ip6tables DOCKER-USER" >&2; return 1; }
            r6_proto="${RULE_TOKENS[$((r6_idx + 1))]}"
            r6_idx=$((r6_idx + 2))
            ;;
          --dport|--destination-port)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated --dport in ip6tables DOCKER-USER" >&2; return 1; }
            r6_dport="${RULE_TOKENS[$((r6_idx + 1))]}"
            r6_idx=$((r6_idx + 2))
            ;;
          -m|--match)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -m in ip6tables DOCKER-USER" >&2; return 1; }
            r6_mods+=("${RULE_TOKENS[$((r6_idx + 1))]}")
            r6_idx=$((r6_idx + 2))
            ;;
          --comment)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated --comment in ip6tables DOCKER-USER" >&2; return 1; }
            r6_comment="${RULE_TOKENS[$((r6_idx + 1))]}"
            r6_comment_count=$((r6_comment_count + 1))
            if [ "$r6_comment" = "$COMMENT_TAG" ]; then
              r6_has_our_comment=1
            fi
            r6_idx=$((r6_idx + 2))
            ;;
          -j|--jump)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -j in ip6tables DOCKER-USER" >&2; return 1; }
            if [ -n "$r6_target" ] || [ -n "$r6_goto" ]; then
              echo "error: duplicate jump/goto target in ip6tables DOCKER-USER: $ip6_line" >&2
              return 1
            fi
            r6_target="${RULE_TOKENS[$((r6_idx + 1))]}"
            r6_idx=$((r6_idx + 2))
            ;;
          -g|--goto)
            [ $((r6_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -g in ip6tables DOCKER-USER" >&2; return 1; }
            if [ -n "$r6_target" ] || [ -n "$r6_goto" ]; then
              echo "error: duplicate jump/goto target in ip6tables DOCKER-USER: $ip6_line" >&2
              return 1
            fi
            r6_goto="${RULE_TOKENS[$((r6_idx + 1))]}"
            r6_idx=$((r6_idx + 2))
            ;;
          *)
            r6_extra=$((r6_extra + 1))
            r6_idx=$((r6_idx + 1))
            ;;
        esac
        r6_neg=0
      done

      if [ "$r6_has_our_comment" -eq 1 ]; then
        if [ "$r6_comment_count" -ne 1 ] || [ "$r6_comment" != "$COMMENT_TAG" ] || \
           [ "$r6_target" != "DROP" ] || [ "$r6_any_neg" -ne 0 ] || \
           [ "$r6_extra" -ne 0 ] || [ -n "$r6_goto" ] || [ "$r6_src_count" -ne 1 ] || \
           [ "$r6_dst_count" -ne 0 ] || [ -n "$r6_proto" ] || [ -n "$r6_dport" ]; then
          echo "error: invalid ip6tables DOCKER-USER rule for $COMMENT_TAG (expected full-subnet DROP for $ACTUAL_IPV6_SUBNET): $ip6_line" >&2
          return 1
        fi
        local m6=""
        for m6 in "${r6_mods[@]+"${r6_mods[@]}"}"; do
          if [ "$m6" != "comment" ]; then
            echo "error: unexpected match module '$m6' on ip6tables DOCKER-USER DROP rule for $COMMENT_TAG" >&2
            return 1
          fi
        done
        if ! ipv6_cidr_exact_match "$r6_src" "$ACTUAL_IPV6_SUBNET" 1; then
          echo "error: ip6tables DOCKER-USER DROP subnet '$r6_src' does not match live network '$NET_NAME' IPv6 subnet '$ACTUAL_IPV6_SUBNET'" >&2
          return 1
        fi
        ip6_drop_seen=1
      elif [ "$ip6_drop_seen" -eq 0 ]; then
        if [ "$r6_src_count" -ne 1 ] || [ "$r6_src_neg" -ne 0 ] || [ -z "$r6_src" ] || \
           ipv6_cidr_overlaps "$r6_src" "$ACTUAL_IPV6_SUBNET"; then
          if [ -n "$r6_goto" ]; then
            echo "error: ip6tables DOCKER-USER GOTO ($r6_goto) rule precedes $COMMENT_TAG DROP rule for IPv6 subnet $ACTUAL_IPV6_SUBNET" >&2
            return 1
          elif [ -n "$r6_target" ]; then
            case "$r6_target" in
              DROP|REJECT|LOG|NFLOG|ULOG|MARK|CONNMARK|TCPMSS|AUDIT)
                ;;
              ACCEPT|RETURN)
                echo "error: ip6tables DOCKER-USER $r6_target rule precedes $COMMENT_TAG DROP rule for IPv6 subnet $ACTUAL_IPV6_SUBNET" >&2
                return 1
                ;;
              *)
                if ! chain_is_provably_non_accepting "ipv6" "$r6_target" "$ACTUAL_IPV6_SUBNET" "DOCKER-USER" 1; then
                  echo "error: untagged ip6tables DOCKER-USER jump to '$r6_target' precedes $COMMENT_TAG DROP rule for IPv6 subnet $ACTUAL_IPV6_SUBNET and is not provably non-accepting" >&2
                  return 1
                fi
                ;;
            esac
          fi
        fi
      fi
    done <<< "$ip6_chain"
    if [ "$ip6_drop_seen" -ne 1 ]; then
      echo "error: network '$NET_NAME' has IPv6 enabled ($ACTUAL_IPV6_SUBNET) without active ip6tables DOCKER-USER DROP lockdown" >&2
      return 1
    fi
  fi

  local chain_rules=""
  if ! chain_rules="$(run_sudo iptables -S DOCKER-USER 2>/dev/null)"; then
    echo "error: unable to verify active iptables DOCKER-USER egress lockdown before container launch" >&2
    return 1
  fi

  local drop_seen=0
  local matched_ips=()
  local line=""
  while IFS= read -r line; do
    line="${line//$'\r'/}"
    [ -n "$line" ] || continue
    if ! tokenize_iptables_rule "$line"; then
      echo "error: malformed rule in iptables DOCKER-USER: $line" >&2
      return 1
    fi
    if [ "${#RULE_TOKENS[@]}" -lt 2 ] || [ "${RULE_TOKENS[0]}" != "-A" ] || [ "${RULE_TOKENS[1]}" != "DOCKER-USER" ]; then
      continue
    fi

    local r_src="" r_src_neg=0 r_src_count=0
    local r_dst="" r_dst_count=0
    local r_proto="" r_dport="" r_comment="" r_comment_count=0 r_has_our_comment=0
    local r_target="" r_goto=""
    local r_neg=0 r_any_neg=0 r_extra=0
    local r_mods=() r_idx=2 r_tok=""
    while [ "$r_idx" -lt "${#RULE_TOKENS[@]}" ]; do
      r_tok="${RULE_TOKENS[$r_idx]}"
      if [ "$r_tok" = "!" ]; then
        r_neg=1
        r_any_neg=1
        r_idx=$((r_idx + 1))
        continue
      fi
      case "$r_tok" in
        -s|--source|--src)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -s in iptables DOCKER-USER" >&2; return 1; }
          r_src="${RULE_TOKENS[$((r_idx + 1))]}"
          r_src_neg="$r_neg"
          r_src_count=$((r_src_count + 1))
          r_idx=$((r_idx + 2))
          ;;
        -d|--destination|--dst)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -d in iptables DOCKER-USER" >&2; return 1; }
          r_dst="${RULE_TOKENS[$((r_idx + 1))]}"
          r_dst_count=$((r_dst_count + 1))
          r_idx=$((r_idx + 2))
          ;;
        -p|--protocol)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -p in iptables DOCKER-USER" >&2; return 1; }
          r_proto="$(printf '%s' "${RULE_TOKENS[$((r_idx + 1))]}" | tr '[:upper:]' '[:lower:]')"
          r_idx=$((r_idx + 2))
          ;;
        --dport|--destination-port)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated --dport in iptables DOCKER-USER" >&2; return 1; }
          r_dport="${RULE_TOKENS[$((r_idx + 1))]}"
          r_idx=$((r_idx + 2))
          ;;
        -m|--match)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -m in iptables DOCKER-USER" >&2; return 1; }
          r_mods+=("${RULE_TOKENS[$((r_idx + 1))]}")
          r_idx=$((r_idx + 2))
          ;;
        --comment)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated --comment in iptables DOCKER-USER" >&2; return 1; }
          r_comment="${RULE_TOKENS[$((r_idx + 1))]}"
          r_comment_count=$((r_comment_count + 1))
          if [ "$r_comment" = "$COMMENT_TAG" ]; then
            r_has_our_comment=1
          fi
          r_idx=$((r_idx + 2))
          ;;
        -j|--jump)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -j in iptables DOCKER-USER" >&2; return 1; }
          if [ -n "$r_target" ] || [ -n "$r_goto" ]; then
            echo "error: duplicate jump/goto target in iptables DOCKER-USER: $line" >&2
            return 1
          fi
          r_target="${RULE_TOKENS[$((r_idx + 1))]}"
          r_idx=$((r_idx + 2))
          ;;
        -g|--goto)
          [ $((r_idx + 1)) -lt "${#RULE_TOKENS[@]}" ] || { echo "error: truncated -g in iptables DOCKER-USER" >&2; return 1; }
          if [ -n "$r_target" ] || [ -n "$r_goto" ]; then
            echo "error: duplicate jump/goto target in iptables DOCKER-USER: $line" >&2
            return 1
          fi
          r_goto="${RULE_TOKENS[$((r_idx + 1))]}"
          r_idx=$((r_idx + 2))
          ;;
        *)
          r_extra=$((r_extra + 1))
          r_idx=$((r_idx + 1))
          ;;
      esac
      r_neg=0
    done

    if [ "$r_has_our_comment" -eq 1 ]; then
      if [ "$r_comment_count" -ne 1 ] || [ "$r_comment" != "$COMMENT_TAG" ]; then
        echo "error: malformed or duplicate comment tag in DOCKER-USER rule: $line" >&2
        return 1
      fi
      if [ "$r_target" = "ACCEPT" ]; then
        if [ "$r_any_neg" -ne 0 ] || [ "$r_extra" -ne 0 ] || [ -n "$r_goto" ]; then
          echo "error: unexpected flags or negation on DOCKER-USER ACCEPT rule for $COMMENT_TAG: $line" >&2
          return 1
        fi
        local mod=""
        for mod in "${r_mods[@]+"${r_mods[@]}"}"; do
          if [ "$mod" != "tcp" ] && [ "$mod" != "comment" ]; then
            echo "error: unexpected match module '$mod' on DOCKER-USER ACCEPT rule for $COMMENT_TAG: $line" >&2
            return 1
          fi
        done
        if [ "$r_src_count" -ne 1 ] || ! ipv4_cidr_exact_match "$r_src" "$ACTUAL_IPV4_SUBNET" 1; then
          echo "error: DOCKER-USER ACCEPT source '${r_src:-<missing>}' for $COMMENT_TAG does not match live network '$NET_NAME' subnet '$ACTUAL_IPV4_SUBNET'" >&2
          return 1
        fi
        if [ "$r_proto" != "tcp" ] || [ "$r_dport" != "$TARGET_PORT" ]; then
          echo "error: DOCKER-USER ACCEPT protocol/port ('${r_proto:-<none>}/${r_dport:-<none>}') for $COMMENT_TAG does not match exact tcp/$TARGET_PORT" >&2
          return 1
        fi
        if [ "$r_dst_count" -ne 1 ] || [ -z "$r_dst" ]; then
          echo "error: DOCKER-USER ACCEPT rule for $COMMENT_TAG is missing exact -d <target_ip>/32 constraint: $line" >&2
          return 1
        fi
        local matched_target="" candidate_ip=""
        for candidate_ip in "${TARGET_IPS[@]}"; do
          if ipv4_cidr_exact_match "$r_dst" "${candidate_ip}/32" 0; then
            matched_target="$candidate_ip"
            break
          fi
        done
        if [ -z "$matched_target" ]; then
          echo "error: DOCKER-USER ACCEPT destination '$r_dst' for $COMMENT_TAG does not match allowed target (${TARGET_IPS[*]})/32" >&2
          return 1
        fi
        if [ "$drop_seen" -ne 0 ]; then
          echo "error: DOCKER-USER DROP rule precedes ACCEPT rule for $COMMENT_TAG; re-run '$0 unlock' and '$0 lockdown'" >&2
          return 1
        fi
        local already_seen=0 seen_ip=""
        for seen_ip in "${matched_ips[@]+"${matched_ips[@]}"}"; do
          if [ "$seen_ip" = "$matched_target" ]; then
            already_seen=1
            break
          fi
        done
        if [ "$already_seen" -eq 0 ]; then
          matched_ips+=("$matched_target")
        fi
      elif [ "$r_target" = "DROP" ]; then
        if [ "$r_any_neg" -ne 0 ] || [ "$r_extra" -ne 0 ] || [ -n "$r_goto" ] || \
           [ "$r_dst_count" -ne 0 ] || [ -n "$r_proto" ] || [ -n "$r_dport" ]; then
          echo "error: DOCKER-USER DROP rule for $COMMENT_TAG must be an unrestricted full-subnet catch-all DROP: $line" >&2
          return 1
        fi
        local drop_mod=""
        for drop_mod in "${r_mods[@]+"${r_mods[@]}"}"; do
          if [ "$drop_mod" != "comment" ]; then
            echo "error: unexpected match module '$drop_mod' on DOCKER-USER DROP rule for $COMMENT_TAG: $line" >&2
            return 1
          fi
        done
        if [ "$r_src_count" -ne 1 ] || ! ipv4_cidr_exact_match "$r_src" "$ACTUAL_IPV4_SUBNET" 1; then
          echo "error: DOCKER-USER DROP source '${r_src:-<missing>}' for $COMMENT_TAG does not match live network '$NET_NAME' subnet '$ACTUAL_IPV4_SUBNET'" >&2
          return 1
        fi
        drop_seen=1
      else
        echo "error: unexpected DOCKER-USER target '${r_target:-${r_goto:-<none>}}' on $COMMENT_TAG rule: $line" >&2
        return 1
      fi
    elif [ "$drop_seen" -eq 0 ]; then
      if [ "$r_src_count" -ne 1 ] || [ "$r_src_neg" -ne 0 ] || [ -z "$r_src" ] || \
         ipv4_cidr_overlaps "$r_src" "$ACTUAL_IPV4_SUBNET"; then
        if [ -n "$r_goto" ]; then
          echo "error: untagged DOCKER-USER GOTO ($r_goto) rule precedes $COMMENT_TAG DROP rule for subnet $ACTUAL_IPV4_SUBNET (egress is NOT locked down)" >&2
          return 1
        elif [ -n "$r_target" ]; then
          case "$r_target" in
            DROP|REJECT|LOG|NFLOG|ULOG|MARK|CONNMARK|TCPMSS|AUDIT)
              ;;
            RETURN)
              echo "error: DOCKER-USER RETURN rule precedes $COMMENT_TAG DROP rule (egress is NOT locked down)" >&2
              return 1
              ;;
            ACCEPT)
              echo "error: untagged DOCKER-USER ACCEPT rule precedes $COMMENT_TAG DROP rule for subnet $ACTUAL_IPV4_SUBNET (egress is NOT locked down)" >&2
              return 1
              ;;
            *)
              if ! chain_is_provably_non_accepting "ipv4" "$r_target" "$ACTUAL_IPV4_SUBNET" "DOCKER-USER" 1; then
                echo "error: untagged DOCKER-USER jump to '$r_target' precedes $COMMENT_TAG DROP rule for subnet $ACTUAL_IPV4_SUBNET and is not provably non-accepting (egress is NOT locked down)" >&2
                return 1
              fi
              ;;
          esac
        fi
      fi
    fi
  done <<< "$chain_rules"

  if [ "${#matched_ips[@]}" -ne "${#TARGET_IPS[@]}" ] || [ "$drop_seen" -ne 1 ]; then
    echo "error: active DOCKER-USER lockdown rules for $COMMENT_TAG (TCP/$TARGET_PORT + subnet DROP) are missing; run '$0 lockdown' first" >&2
    return 1
  fi
  return 0
}

# Inspect a single line from saved firewall rules and match exact `--comment "$COMMENT_TAG"`
# on `-A DOCKER-USER ...` without substring or whitespace-splitting hazards.
# Return codes:
#   0 = exact single `--comment "$COMMENT_TAG"` match (`RULE_TOKENS` populated)
#   1 = not a matching rule
#   2 = malformed `DOCKER-USER` rule or duplicate `--comment` matching `$COMMENT_TAG` (fail closed)
docker_user_rule_matches_tag() {
  local raw_line="$1"
  raw_line="${raw_line//$'\r'/}"
  [ -n "$raw_line" ] || return 1
  if [[ ! "$raw_line" =~ ^-A[[:space:]]+DOCKER-USER([[:space:]]|$) ]]; then
    return 1
  fi
  if ! tokenize_iptables_rule "$raw_line"; then
    echo "error: malformed DOCKER-USER rule during unlock: $raw_line" >&2
    return 2
  fi
  if [ "${#RULE_TOKENS[@]}" -lt 2 ] || [ "${RULE_TOKENS[0]}" != "-A" ] || [ "${RULE_TOKENS[1]}" != "DOCKER-USER" ]; then
    return 1
  fi

  local u_comment="" u_comment_count=0 u_has_our_comment=0 u_idx=2 u_tok=""
  while [ "$u_idx" -lt "${#RULE_TOKENS[@]}" ]; do
    u_tok="${RULE_TOKENS[$u_idx]}"
    if [ "$u_tok" = "!" ]; then
      u_idx=$((u_idx + 1))
      continue
    fi
    case "$u_tok" in
      --comment)
        if [ $((u_idx + 1)) -ge "${#RULE_TOKENS[@]}" ]; then
          echo "error: truncated --comment in DOCKER-USER rule during unlock: $raw_line" >&2
          return 2
        fi
        u_comment="${RULE_TOKENS[$((u_idx + 1))]}"
        u_comment_count=$((u_comment_count + 1))
        if [ "$u_comment" = "$COMMENT_TAG" ]; then
          u_has_our_comment=1
        fi
        u_idx=$((u_idx + 2))
        ;;
      -s|--source|--src|-d|--destination|--dst|-p|--protocol|--dport|--destination-port|--sport|--source-port|-i|--in-interface|-o|--out-interface|-m|--match|-j|--jump|-g|--goto)
        if [ $((u_idx + 1)) -ge "${#RULE_TOKENS[@]}" ]; then
          echo "error: truncated option '$u_tok' in DOCKER-USER rule during unlock: $raw_line" >&2
          return 2
        fi
        u_idx=$((u_idx + 2))
        ;;
      *)
        u_idx=$((u_idx + 1))
        ;;
    esac
  done

  if [ "$u_has_our_comment" -eq 1 ]; then
    if [ "$u_comment_count" -ne 1 ] || [ "$u_comment" != "$COMMENT_TAG" ]; then
      echo "error: duplicate --comment flags on DOCKER-USER rule matching $COMMENT_TAG during unlock: $raw_line" >&2
      return 2
    fi
    return 0
  fi
  return 1
}

case "${1:-}" in
  build)
    unset SUDO_PW
    CONTAINER_RUNTIME="$(detect_container_runtime)"
    if [ ! -f "$SELFWARE_BIN" ]; then
      echo "error: SELFWARE_BINARY '$SELFWARE_BIN' does not exist or is not a regular file" >&2
      exit 1
    fi
    if [ -L "$HERE/selfware-bullseye" ]; then
      rm -f "$HERE/selfware-bullseye"
    fi
    if [ ! -e "$HERE/selfware-bullseye" ] || [ ! "$SELFWARE_BIN" -ef "$HERE/selfware-bullseye" ]; then
      cp "$SELFWARE_BIN" "$HERE/selfware-bullseye"
    fi
    if command -v sha256sum >/dev/null 2>&1; then
      MEASURED_BIN_SHA256="$(sha256sum "$HERE/selfware-bullseye" | awk '{print tolower($1)}')"
    elif command -v shasum >/dev/null 2>&1; then
      MEASURED_BIN_SHA256="$(shasum -a 256 "$HERE/selfware-bullseye" | awk '{print tolower($1)}')"
    else
      echo "error: neither sha256sum nor shasum found to compute SELFWARE_BIN_SHA256" >&2
      exit 1
    fi
    if [[ ! "$MEASURED_BIN_SHA256" =~ ^[0-9a-f]{64}$ ]]; then
      echo "error: failed to compute 64-hex SHA-256 for '$HERE/selfware-bullseye'" >&2
      exit 1
    fi
    if [ -n "${SELFWARE_BIN_SHA256:-}" ]; then
      EXPECTED_BIN_SHA256="$(printf '%s' "$SELFWARE_BIN_SHA256" | tr '[:upper:]' '[:lower:]')"
      if [[ ! "$EXPECTED_BIN_SHA256" =~ ^[0-9a-f]{64}$ ]]; then
        echo "error: SELFWARE_BIN_SHA256 must be a 64-character hex SHA-256 digest" >&2
        exit 1
      fi
      if [ "$EXPECTED_BIN_SHA256" != "$MEASURED_BIN_SHA256" ]; then
        echo "error: staged binary SHA-256 ($MEASURED_BIN_SHA256) does not match SELFWARE_BIN_SHA256 ($EXPECTED_BIN_SHA256)" >&2
        exit 1
      fi
      BIN_SHA256="$EXPECTED_BIN_SHA256"
    else
      BIN_SHA256="$MEASURED_BIN_SHA256"
    fi
    FORMAT_ARGS=()
    if container_is_podman "$CONTAINER_RUNTIME"; then
      FORMAT_ARGS=("--format" "docker")
    fi
    "$CONTAINER_RUNTIME" build "${FORMAT_ARGS[@]+"${FORMAT_ARGS[@]}"}" \
      --build-arg "SELFWARE_BIN_SHA256=${BIN_SHA256}" \
      -t "$IMAGE" "$HERE"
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
    if ! ipv4_cidr_bits "$NET_SUBNET" 1 >/dev/null 2>&1; then
      unset SUDO_PW
      echo "error: invalid IPv4 CIDR NET_SUBNET '$NET_SUBNET'" >&2
      exit 1
    fi
    if ! resolve_allowed_target; then
      unset SUDO_PW
      exit 1
    fi
    if ! "$CONTAINER_RUNTIME" network inspect "$NET_NAME" >/dev/null 2>&1; then
      "$CONTAINER_RUNTIME" network create --subnet "$NET_SUBNET" "$NET_NAME" >/dev/null
    fi
    if ! inspect_containment_network "$CONTAINER_RUNTIME"; then
      unset SUDO_PW
      exit 1
    fi
    LOCKDOWN_IPV4_SUBNET="${ACTUAL_IPV4_SUBNET:-$NET_SUBNET}"

    # Purge any pre-existing $COMMENT_TAG rules from iptables and ip6tables DOCKER-USER
    # first so endpoint IP rotation or subnet updates do not leave stale ACCEPT/DROP rules.
    if prev_v4_rules="$(run_sudo iptables -S DOCKER-USER 2>/dev/null)"; then
      PREV_V4_TAGGED=()
      while IFS= read -r v4_line; do
        [ -n "$v4_line" ] || continue
        match_rc=0
        docker_user_rule_matches_tag "$v4_line" || match_rc=$?
        if [ "$match_rc" -eq 2 ]; then
          unset SUDO_PW
          exit 1
        elif [ "$match_rc" -eq 0 ]; then
          PREV_V4_TAGGED+=("$v4_line")
        fi
      done <<< "$prev_v4_rules"
      for v4_line in "${PREV_V4_TAGGED[@]+"${PREV_V4_TAGGED[@]}"}"; do
        if ! tokenize_iptables_rule "$v4_line"; then
          unset SUDO_PW
          echo "error: malformed DOCKER-USER rule during lockdown refresh: $v4_line" >&2
          exit 1
        fi
        rule_tokens=("${RULE_TOKENS[@]}")
        run_iptables -D DOCKER-USER "${rule_tokens[@]:2}"
      done
    fi

    if prev_v6_rules="$(run_sudo ip6tables -S DOCKER-USER 2>/dev/null)"; then
      PREV_V6_TAGGED=()
      while IFS= read -r v6_line; do
        [ -n "$v6_line" ] || continue
        match_rc=0
        docker_user_rule_matches_tag "$v6_line" || match_rc=$?
        if [ "$match_rc" -eq 2 ]; then
          unset SUDO_PW
          exit 1
        elif [ "$match_rc" -eq 0 ]; then
          PREV_V6_TAGGED+=("$v6_line")
        fi
      done <<< "$prev_v6_rules"
      for v6_line in "${PREV_V6_TAGGED[@]+"${PREV_V6_TAGGED[@]}"}"; do
        if ! tokenize_iptables_rule "$v6_line"; then
          unset SUDO_PW
          echo "error: malformed ip6tables DOCKER-USER rule during lockdown refresh: $v6_line" >&2
          exit 1
        fi
        rule_tokens=("${RULE_TOKENS[@]}")
        run_ip6tables -D DOCKER-USER "${rule_tokens[@]:2}"
      done
    elif [ "$NET_IPV6_ENABLED" = "true" ]; then
      unset SUDO_PW
      echo "error: network '$NET_NAME' has IPv6 enabled and ip6tables DOCKER-USER could not be inspected during lockdown" >&2
      exit 1
    fi

    echo "allowing TCP/$TARGET_PORT egress to: ${TARGET_IPS[*]}"
    # Insert subnet DROP ahead of Docker's default trailing RETURN rule first, then
    # insert port-scoped target ACCEPT rules at the top of DOCKER-USER ahead of DROP.
    run_sudo iptables -I DOCKER-USER -s "$LOCKDOWN_IPV4_SUBNET" -m comment --comment "$COMMENT_TAG" -j DROP
    for ip in "${TARGET_IPS[@]}"; do
      run_sudo iptables -I DOCKER-USER -s "$LOCKDOWN_IPV4_SUBNET" -d "${ip}/32" -p tcp --dport "$TARGET_PORT" -m comment --comment "$COMMENT_TAG" -j ACCEPT
    done
    if [ "$NET_IPV6_ENABLED" = "true" ]; then
      run_sudo ip6tables -I DOCKER-USER -s "$ACTUAL_IPV6_SUBNET" -m comment --comment "$COMMENT_TAG" -j DROP
    fi
    if ! verify_lockdown_active "$CONTAINER_RUNTIME"; then
      unset SUDO_PW
      exit 1
    fi
    unset SUDO_PW
    echo "egress locked to $TARGET_HOST:$TARGET_PORT (tcp) for $LOCKDOWN_IPV4_SUBNET [$COMMENT_TAG]"
    ;;
  unlock)
    rules="$(run_sudo iptables-save)"
    RULES=()
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      match_rc=0
      docker_user_rule_matches_tag "$line" || match_rc=$?
      if [ "$match_rc" -eq 2 ]; then
        unset SUDO_PW
        exit 1
      elif [ "$match_rc" -eq 0 ]; then
        RULES+=("$line")
      fi
    done <<< "$rules"
    for line in "${RULES[@]+"${RULES[@]}"}"; do
      if ! tokenize_iptables_rule "$line"; then
        unset SUDO_PW
        echo "error: malformed DOCKER-USER rule during unlock delete: $line" >&2
        exit 1
      fi
      rule_tokens=("${RULE_TOKENS[@]}")
      run_iptables -D DOCKER-USER "${rule_tokens[@]:2}"
    done
    after_rules="$(run_sudo iptables-save)"
    REMAINING_LINES=()
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      match_rc=0
      docker_user_rule_matches_tag "$line" || match_rc=$?
      if [ "$match_rc" -eq 2 ]; then
        unset SUDO_PW
        exit 1
      elif [ "$match_rc" -eq 0 ]; then
        REMAINING_LINES+=("$line")
      fi
    done <<< "$after_rules"
    if [ "${#REMAINING_LINES[@]}" -gt 0 ]; then
      unset SUDO_PW
      echo "error: failed to remove all DOCKER-USER rules for $COMMENT_TAG ($NET_SUBNET):" >&2
      printf '%s\n' "${REMAINING_LINES[@]}" >&2
      exit 1
    fi

    CONTAINER_RUNTIME="$(detect_container_runtime)"
    unlock_requires_ip6=0
    if "$CONTAINER_RUNTIME" network inspect "$NET_NAME" >/dev/null 2>&1; then
      u_ipv6_flag="$("$CONTAINER_RUNTIME" network inspect --format '{{.EnableIPv6}}' "$NET_NAME" 2>/dev/null || true)"
      u_ipv6_flag="${u_ipv6_flag//$'\r'/}"
      u_ipv6_flag="${u_ipv6_flag//$'\n'/}"
      if [ "$u_ipv6_flag" = "true" ]; then
        unlock_requires_ip6=1
      elif [ "$u_ipv6_flag" != "false" ]; then
        u_json="$("$CONTAINER_RUNTIME" network inspect "$NET_NAME" 2>/dev/null || true)"
        if printf '%s\n' "$u_json" | grep -Eq '"EnableIPv6"[[:space:]]*:[[:space:]]*true'; then
          unlock_requires_ip6=1
        fi
      fi
    fi

    if ip6_rules="$(run_sudo ip6tables-save 2>/dev/null)"; then
      IP6_RULES=()
      while IFS= read -r ip6_line; do
        [ -n "$ip6_line" ] || continue
        match_rc=0
        docker_user_rule_matches_tag "$ip6_line" || match_rc=$?
        if [ "$match_rc" -eq 2 ]; then
          unset SUDO_PW
          exit 1
        elif [ "$match_rc" -eq 0 ]; then
          IP6_RULES+=("$ip6_line")
        fi
      done <<< "$ip6_rules"
      for ip6_line in "${IP6_RULES[@]+"${IP6_RULES[@]}"}"; do
        if ! tokenize_iptables_rule "$ip6_line"; then
          unset SUDO_PW
          echo "error: malformed ip6tables DOCKER-USER rule during unlock delete: $ip6_line" >&2
          exit 1
        fi
        rule_tokens=("${RULE_TOKENS[@]}")
        run_ip6tables -D DOCKER-USER "${rule_tokens[@]:2}"
      done
      after_ip6_rules="$(run_sudo ip6tables-save)"
      REMAINING_IP6_LINES=()
      while IFS= read -r ip6_line; do
        [ -n "$ip6_line" ] || continue
        match_rc=0
        docker_user_rule_matches_tag "$ip6_line" || match_rc=$?
        if [ "$match_rc" -eq 2 ]; then
          unset SUDO_PW
          exit 1
        elif [ "$match_rc" -eq 0 ]; then
          REMAINING_IP6_LINES+=("$ip6_line")
        fi
      done <<< "$after_ip6_rules"
      if [ "${#REMAINING_IP6_LINES[@]}" -gt 0 ]; then
        unset SUDO_PW
        echo "error: failed to remove all ip6tables DOCKER-USER rules for $COMMENT_TAG:" >&2
        printf '%s\n' "${REMAINING_IP6_LINES[@]}" >&2
        exit 1
      fi
    elif [ "$unlock_requires_ip6" -eq 1 ]; then
      unset SUDO_PW
      echo "error: network '$NET_NAME' has IPv6 enabled and ip6tables-save failed during unlock" >&2
      exit 1
    fi

    unset SUDO_PW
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
    TARGET_IP=""
    TARGET_IPS=()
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
      export SELFWARE_API_KEY
      ENV_ARGS+=(-e SELFWARE_API_KEY)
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
