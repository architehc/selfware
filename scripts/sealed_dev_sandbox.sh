#!/usr/bin/env bash
# sealed_dev_sandbox.sh — run a dev container that can WRITE, reach the
# INTERNET (allowlisted), and use a GPU, while the blast radius of a malicious
# npm/pip package is contained.
set -euo pipefail

OWNER_KEY="io.selfware.sealed-dev.owner"
OWNER="sealed-dev-v1"
DOMAINS_KEY="io.selfware.sealed-dev.domains"

IMAGE="node:22-alpine"
WORKSPACE="$PWD"
GPU="none"
EGRESS="sealed"
MEMORY="2g"
CPUS="2"
PIDS="512"
INTERACTIVE=""
ALLOW_DEFAULT_DOMAINS=(
  npmjs.org npmjs.com nodejs.org pypi.org pythonhosted.org
  files.pythonhosted.org ghcr.io github.com githubusercontent.com
  pytorch.org download.pytorch.org huggingface.co
)
ALLOW_EXTRA_ARGS=()
SELFTEST=""
TEARDOWN=""

PROXY_IMG="rtlab/egress-proxy:latest"
NET_INT="sds_internal"
NET_EG="sds_egress"
PROXY="sds_proxy"

usage(){ sed -n '2,20p' "$0"; exit 0; }

while [ $# -gt 0 ]; do
  case "$1" in
    --image)
      [ $# -ge 2 ] || { echo "missing argument for --image" >&2; exit 2; }
      [[ "$2" =~ ^- ]] && { echo "invalid --image" >&2; exit 2; }
      IMAGE="$2"; shift 2 ;;
    --workspace)
      [ $# -ge 2 ] || { echo "missing argument for --workspace" >&2; exit 2; }
      WORKSPACE="$2"; shift 2 ;;
    --gpu)
      [ $# -ge 2 ] || { echo "missing argument for --gpu" >&2; exit 2; }
      [[ "$2" =~ ^- ]] && { echo "invalid --gpu" >&2; exit 2; }
      GPU="$2"; shift 2 ;;
    --egress)
      [ $# -ge 2 ] || { echo "missing argument for --egress" >&2; exit 2; }
      [[ "$2" =~ ^- ]] && { echo "invalid --egress" >&2; exit 2; }
      EGRESS="$2"; shift 2 ;;
    --allow)
      [ $# -ge 2 ] || { echo "missing argument for --allow" >&2; exit 2; }
      ALLOW_EXTRA_ARGS+=("$2"); shift 2 ;;
    --memory)
      [ $# -ge 2 ] || { echo "missing argument for --memory" >&2; exit 2; }
      MEMORY="$2"; shift 2 ;;
    --cpus)
      [ $# -ge 2 ] || { echo "missing argument for --cpus" >&2; exit 2; }
      CPUS="$2"; shift 2 ;;
    --pids)
      [ $# -ge 2 ] || { echo "missing argument for --pids" >&2; exit 2; }
      PIDS="$2"; shift 2 ;;
    --it) INTERACTIVE="-it"; shift ;;
    --self-test) SELFTEST=1; shift ;;
    --teardown) TEARDOWN=1; shift ;;
    -h|--help) usage ;;
    --) shift; break ;;
    *) echo "unknown: $1" >&2; exit 2 ;;
  esac
done

# Validate basic options before calling any external command
case "$GPU" in
  none|nvidia|amd) ;;
  *) echo "invalid --gpu: $GPU" >&2; exit 2 ;;
esac

case "$EGRESS" in
  none|open|sealed) ;;
  *) echo "invalid --egress: $EGRESS" >&2; exit 2 ;;
esac

check_no_symlink_components() {
  local check_path="$1"
  local uname_s="$2"
  local cur="$check_path"
  while [ -n "$cur" ] && [ "$cur" != "/" ]; do
    if [ -L "$cur" ]; then
      if [ "$uname_s" = "Darwin" ] && { [ "$cur" = "/tmp" ] || [ "$cur" = "/var" ]; }; then
        :
      else
        echo "refusing symlinked workspace or ancestor component '$cur' (workspace: '$WORKSPACE')" >&2
        exit 2
      fi
    fi
    cur="${cur%/*}"
  done
}

validate_workspace_mount() {
  local raw_ws="$1"
  local uid_num="$2"

  if [ -z "$raw_ws" ]; then
    echo "workspace directory does not exist: $raw_ws" >&2
    exit 2
  fi

  local trimmed="$raw_ws"
  while [ "$trimmed" != "/" ] && [ "${trimmed%/}" != "$trimmed" ]; do
    trimmed="${trimmed%/}"
  done

  local abs_input
  if [[ "$trimmed" == /* ]]; then
    abs_input="$trimmed"
  else
    abs_input="$PWD/$trimmed"
  fi

  case "/${abs_input}/" in
    *"/../"*)
      echo "refusing '..' traversal segment in --workspace: $raw_ws" >&2
      exit 2
      ;;
  esac

  if [ -L "$trimmed" ]; then
    echo "refusing symlinked workspace directory: $raw_ws" >&2
    exit 2
  fi
  [ -d "$trimmed" ] || { echo "workspace directory does not exist: $raw_ws" >&2; exit 2; }

  local uname_s
  uname_s="$(uname -s 2>/dev/null || printf 'Linux')"
  check_no_symlink_components "$abs_input" "$uname_s"

  local real_ws
  real_ws="$(cd "$trimmed" && pwd -P)" || { echo "cannot canonicalize workspace: $raw_ws" >&2; exit 2; }
  check_no_symlink_components "$real_ws" "$uname_s"

  # Reject broad top-level or sensitive host system mounts.
  case "$real_ws" in
    /|/root|/root/*|/home|/Users|/etc|/etc/*|/private|/private/etc|/private/etc/*|/var|/private/var|/tmp|/private/tmp|/proc|/proc/*|/sys|/sys/*|/dev|/dev/*|/bin|/sbin|/usr|/lib|/lib64|/opt|/run|/srv|/boot|/boot/*|/System|/System/*|/Library|/Applications|/Volumes)
      echo "refusing broad or sensitive system bind mount for --workspace: $real_ws" >&2
      exit 2
      ;;
  esac

  # Reject direct mounts of sensitive credential dot-directories or raw .git metadata directories.
  case "/${real_ws}/" in
    *"/.ssh/"*|*"/.aws/"*|*"/.gnupg/"*|*"/.kube/"*|*"/.docker/"*|*"/.git/"*)
      echo "refusing sensitive dot-directory or .git bind mount for --workspace: $real_ws" >&2
      exit 2
      ;;
  esac

  # Reject any directory that directly contains sensitive host credential dot-directories.
  local sens_name
  for sens_name in .ssh .aws .gnupg; do
    if [ -e "${real_ws}/${sens_name}" ] || [ -L "${real_ws}/${sens_name}" ]; then
      echo "refusing workspace containing sensitive credential directory '${sens_name}': $real_ws" >&2
      exit 2
    fi
  done

  # Resolve candidate HOME paths (both $HOME and OS passwd entry for UID) to reject
  # $HOME itself, any ancestor directory containing $HOME, and $HOME/.* dot-directories.
  local passwd_home=""
  if command -v getent >/dev/null 2>&1; then
    passwd_home="$(getent passwd "$uid_num" 2>/dev/null | awk -F: '{print $6; exit}' || true)"
  elif [ -r /etc/passwd ]; then
    passwd_home="$(awk -F: -v u="$uid_num" '$3 == u {print $6; exit}' /etc/passwd 2>/dev/null || true)"
  fi

  local h cand_home
  for h in "${HOME:-}" "$passwd_home"; do
    [ -n "$h" ] || continue
    cand_home="$h"
    while [ "$cand_home" != "/" ] && [ "${cand_home%/}" != "$cand_home" ]; do
      cand_home="${cand_home%/}"
    done
    local real_h="$cand_home"
    if [ -d "$cand_home" ]; then
      real_h="$(cd "$cand_home" 2>/dev/null && pwd -P || printf '%s' "$cand_home")"
    fi
    local check_h
    for check_h in "$cand_home" "$real_h"; do
      [ -n "$check_h" ] || continue
      if [ "$real_ws" = "$check_h" ]; then
        echo "refusing broad HOME bind mount for --workspace: $real_ws (use a dedicated project subdirectory)" >&2
        exit 2
      fi
      if [ "$check_h" != "/" ]; then
        case "$check_h" in
          "${real_ws}/"*)
            echo "refusing ancestor bind mount '$real_ws' that contains HOME '$check_h'" >&2
            exit 2
            ;;
        esac
        case "$real_ws" in
          "${check_h}/."*)
            echo "refusing sensitive HOME dot-directory bind mount for --workspace: $real_ws" >&2
            exit 2
            ;;
        esac
      fi
    done
  done

  # Validate .git inside workspace: reject symlinked .git, symlinked .git internals,
  # or worktree/submodule .git files whose gitdir points outside the workspace.
  if [ -L "$real_ws/.git" ]; then
    echo "refusing workspace with symlinked .git: $real_ws/.git" >&2
    exit 2
  elif [ -f "$real_ws/.git" ]; then
    local gitdir_raw=""
    gitdir_raw="$(sed -n 's/^gitdir:[[:space:]]*//p' "$real_ws/.git" | head -n 1 | tr -d '\r')"
    if [ -z "$gitdir_raw" ]; then
      echo "refusing workspace with malformed .git file: $real_ws/.git" >&2
      exit 2
    fi
    local gitdir_candidate
    if [[ "$gitdir_raw" == /* ]]; then
      gitdir_candidate="$gitdir_raw"
    else
      gitdir_candidate="$real_ws/$gitdir_raw"
    fi
    if [ -L "$gitdir_candidate" ] || [ ! -d "$gitdir_candidate" ]; then
      echo "refusing workspace whose .git gitdir is missing or symlinked: $gitdir_raw" >&2
      exit 2
    fi
    local real_gitdir
    real_gitdir="$(cd "$gitdir_candidate" 2>/dev/null && pwd -P)" || {
      echo "refusing workspace whose .git gitdir cannot be canonicalized: $gitdir_raw" >&2
      exit 2
    }
    case "$real_gitdir" in
      "$real_ws"|"$real_ws/"*) ;;
      *)
        echo "refusing workspace whose .git resolves outside workspace ($real_gitdir)" >&2
        exit 2
        ;;
    esac
  elif [ -d "$real_ws/.git" ]; then
    local gitem
    for gitem in HEAD config objects refs hooks commondir; do
      if [ -L "$real_ws/.git/$gitem" ]; then
        echo "refusing workspace with symlinked .git/$gitem" >&2
        exit 2
      fi
    done
    if [ -f "$real_ws/.git/commondir" ]; then
      local commondir_raw=""
      commondir_raw="$(head -n 1 "$real_ws/.git/commondir" | tr -d '\r')"
      local commondir_cand
      if [[ "$commondir_raw" == /* ]]; then
        commondir_cand="$commondir_raw"
      else
        commondir_cand="$real_ws/.git/$commondir_raw"
      fi
      local real_commondir=""
      real_commondir="$(cd "$commondir_cand" 2>/dev/null && pwd -P || true)"
      case "$real_commondir" in
        "$real_ws"|"$real_ws/"*) ;;
        *)
          echo "refusing workspace whose .git/commondir resolves outside workspace" >&2
          exit 2
          ;;
      esac
    fi
  fi

  REAL_WORKSPACE="$real_ws"
}

if [ -z "$TEARDOWN" ]; then
  if [ -L "$WORKSPACE" ]; then
    echo "refusing symlinked workspace directory: $WORKSPACE" >&2
    exit 2
  fi
  [ -d "$WORKSPACE" ] || { echo "workspace directory does not exist: $WORKSPACE" >&2; exit 2; }
fi

# Validate CPUs (float or int > 0)
if ! [[ "$CPUS" =~ ^[0-9]*\.?[0-9]+$ ]] || [ "$(awk "BEGIN {print ($CPUS > 0)}")" != "1" ]; then
  echo "invalid --cpus: $CPUS" >&2; exit 2
fi

# Validate PIDs (int >= 1)
if ! [[ "$PIDS" =~ ^[0-9]+$ ]] || [ "$PIDS" -lt 1 ]; then
  echo "invalid --pids: $PIDS" >&2; exit 2
fi

# Validate Memory (e.g. 256m, 2g, but not 0g)
if ! [[ "$MEMORY" =~ ^([1-9][0-9]*)([bkmgBKMG])$ ]]; then
  echo "invalid --memory: $MEMORY" >&2; exit 2
fi

# Validate allow domain names without glob expansion against strict DNS label syntax.
DNS_DOMAIN_REGEX='^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?(\.[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?)*$'
ALLOW_EXTRA_DOMAINS=()
for raw_allow in ${ALLOW_EXTRA_ARGS[@]+"${ALLOW_EXTRA_ARGS[@]}"}; do
  if [[ "$raw_allow" == *$'\n'* ]] || [[ "$raw_allow" == *$'\r'* ]]; then
    echo "invalid domain in --allow: $raw_allow" >&2; exit 2
  fi
  set -f
  IFS=$' \t' read -r -a _allow_tokens <<< "$raw_allow"
  set +f
  if [ "${#_allow_tokens[@]}" -eq 0 ]; then
    echo "invalid domain in --allow: $raw_allow" >&2; exit 2
  fi
  for dom in "${_allow_tokens[@]}"; do
    if [ "${#dom}" -gt 253 ] || ! [[ "$dom" =~ $DNS_DOMAIN_REGEX ]]; then
      echo "invalid domain in --allow: $dom" >&2; exit 2
    fi
    ALLOW_EXTRA_DOMAINS+=("$dom")
  done
done

# Resolve UID and GID strictly
WORKLOAD_UID="$(id -u 2>&1)" || { echo "cannot resolve workload UID" >&2; exit 2; }
if ! [[ "$WORKLOAD_UID" =~ ^[0-9]+$ ]]; then
  echo "invalid workload UID: $WORKLOAD_UID" >&2; exit 2
fi

WORKLOAD_GID="$(id -g 2>&1)" || { echo "cannot resolve workload GID" >&2; exit 2; }
if ! [[ "$WORKLOAD_GID" =~ ^[0-9]+$ ]]; then
  echo "invalid workload GID: $WORKLOAD_GID" >&2; exit 2
fi

REAL_WORKSPACE=""
if [ -z "$TEARDOWN" ]; then
  validate_workspace_mount "$WORKSPACE" "$WORKLOAD_UID"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=container_runtime.sh
source "$SCRIPT_DIR/container_runtime.sh"
CONTAINER_RUNTIME="$(detect_container_runtime)"

image_present() {
  local list="$1" target="$2"
  printf '%s\n' "$list" | grep -qx "$target" || printf '%s\n' "$list" | grep -qx "localhost/$target"
}

name_present() {
  local list="$1" target="$2"
  printf '%s\n' "$list" | grep -qx "$target"
}

# Teardown handler
if [ -n "$TEARDOWN" ]; then
  EXISTING_IMAGES="$("$CONTAINER_RUNTIME" image ls --format '{{.Repository}}:{{.Tag}}')"
  if image_present "$EXISTING_IMAGES" "$PROXY_IMG"; then
    OWNER_VAL="$("$CONTAINER_RUNTIME" image inspect --format '{{index .Config.Labels "'"$OWNER_KEY"'"}}' "$PROXY_IMG")"
    [ "$OWNER_VAL" = "$OWNER" ] || { echo "unowned image $PROXY_IMG" >&2; exit 2; }
  fi

  EXISTING_CONTAINERS="$("$CONTAINER_RUNTIME" container ls -a --format '{{.Names}}')"
  if name_present "$EXISTING_CONTAINERS" "$PROXY"; then
    OWNER_VAL="$("$CONTAINER_RUNTIME" container inspect --format '{{index .Config.Labels "'"$OWNER_KEY"'"}}' "$PROXY")"
    [ "$OWNER_VAL" = "$OWNER" ] || { echo "unowned container $PROXY" >&2; exit 2; }
  fi

  EXISTING_NETWORKS="$("$CONTAINER_RUNTIME" network ls --format '{{.Name}}')"
  for net in "$NET_INT" "$NET_EG"; do
    if name_present "$EXISTING_NETWORKS" "$net"; then
      OWNER_VAL="$("$CONTAINER_RUNTIME" network inspect --format '{{index .Labels "'"$OWNER_KEY"'"}}' "$net")"
      [ "$OWNER_VAL" = "$OWNER" ] || { echo "unowned network $net" >&2; exit 2; }
    fi
  done

  # Ownership check passed, remove resources
  if name_present "$EXISTING_CONTAINERS" "$PROXY"; then
    "$CONTAINER_RUNTIME" rm -f "$PROXY"
  fi
  for net in "$NET_INT" "$NET_EG"; do
    if name_present "$EXISTING_NETWORKS" "$net"; then
      "$CONTAINER_RUNTIME" network rm "$net"
    fi
  done

  REMAINING_CONTAINERS="$("$CONTAINER_RUNTIME" container ls -a --format '{{.Names}}')"
  if name_present "$REMAINING_CONTAINERS" "$PROXY"; then
    echo "teardown failed: container $PROXY still exists" >&2
    exit 1
  fi
  REMAINING_NETWORKS="$("$CONTAINER_RUNTIME" network ls --format '{{.Name}}')"
  for net in "$NET_INT" "$NET_EG"; do
    if name_present "$REMAINING_NETWORKS" "$net"; then
      echo "teardown failed: network $net still exists" >&2
      exit 1
    fi
  done

  echo "torn down"
  exit 0
fi

NORMALIZED_DOMAIN_LIST=()
while IFS= read -r _norm_dom; do
  [ -n "$_norm_dom" ] && NORMALIZED_DOMAIN_LIST+=("$_norm_dom")
done < <(printf '%s\n' "${ALLOW_DEFAULT_DOMAINS[@]}" ${ALLOW_EXTRA_DOMAINS[@]+"${ALLOW_EXTRA_DOMAINS[@]}"} | sort -u)
NORMALIZED_DOMAINS="${NORMALIZED_DOMAIN_LIST[*]}"

ensure_proxy() {
  local existing_images
  existing_images="$("$CONTAINER_RUNTIME" image ls --format '{{.Repository}}:{{.Tag}}')"
  local existing_networks
  existing_networks="$("$CONTAINER_RUNTIME" network ls --format '{{.Name}}')"
  local existing_containers
  existing_containers="$("$CONTAINER_RUNTIME" container ls -a --format '{{.Names}}')"

  local need_build=0

  # Check image
  if image_present "$existing_images" "$PROXY_IMG"; then
    local img_owner
    img_owner="$("$CONTAINER_RUNTIME" image inspect --format '{{index .Config.Labels "'"$OWNER_KEY"'"}}' "$PROXY_IMG")"
    [ "$img_owner" = "$OWNER" ] || { echo "unowned image $PROXY_IMG" >&2; exit 2; }
    local img_domains
    img_domains="$("$CONTAINER_RUNTIME" image inspect --format '{{index .Config.Labels "'"$DOMAINS_KEY"'"}}' "$PROXY_IMG")"
    if [ "$img_domains" != "$NORMALIZED_DOMAINS" ]; then
      need_build=1
    fi
  else
    need_build=1
  fi

  # Check networks
  for net in "$NET_INT" "$NET_EG"; do
    if name_present "$existing_networks" "$net"; then
      local net_owner
      net_owner="$("$CONTAINER_RUNTIME" network inspect --format '{{index .Labels "'"$OWNER_KEY"'"}}' "$net")"
      [ "$net_owner" = "$OWNER" ] || { echo "unowned network $net" >&2; exit 2; }
      if [ "$net" = "$NET_INT" ]; then
        local net_drv_int
        net_drv_int="$("$CONTAINER_RUNTIME" network inspect --format '{{.Driver}}|{{.Internal}}' "$net")"
        [ "$net_drv_int" = "bridge|true" ] || { echo "invalid network configuration for $NET_INT" >&2; exit 2; }
      fi
    fi
  done

  # Check container
  if name_present "$existing_containers" "$PROXY"; then
    local c_owner
    c_owner="$("$CONTAINER_RUNTIME" container inspect --format '{{index .Config.Labels "'"$OWNER_KEY"'"}}' "$PROXY")"
    [ "$c_owner" = "$OWNER" ] || { echo "unowned container $PROXY" >&2; exit 2; }
    local c_domains
    c_domains="$("$CONTAINER_RUNTIME" container inspect --format '{{index .Config.Labels "'"$DOMAINS_KEY"'"}}' "$PROXY")"
    if [ "$c_domains" != "$NORMALIZED_DOMAINS" ]; then
      echo "policy change requires explicit teardown" >&2
      exit 2
    fi
  fi

  # Build image if needed
  if [ "$need_build" -eq 1 ]; then
    local d; d="$(mktemp -d)"
    {
      echo 'Port 8888'; echo 'Listen 0.0.0.0'; echo 'Timeout 30'; echo 'Allow 0.0.0.0/0';
      echo 'FilterDefaultDeny Yes'; echo 'FilterExtended On'; echo 'FilterCaseSensitive Off';
      echo 'Filter "/etc/tinyproxy/filter"'; echo 'ConnectPort 443'; echo 'ConnectPort 563';
    } > "$d/tinyproxy.conf"
    : > "$d/filter"
    for h in "${NORMALIZED_DOMAIN_LIST[@]}"; do
      escaped_h="$(printf '%s\n' "$h" | sed 's/\./\\./g')"
      printf '(^|\\.)%s$\n' "$escaped_h" >> "$d/filter"
    done
    printf 'FROM docker.io/library/alpine:latest\nRUN apk add --no-cache tinyproxy\nCOPY tinyproxy.conf /etc/tinyproxy/tinyproxy.conf\nCOPY filter /etc/tinyproxy/filter\nCMD ["tinyproxy","-d","-c","/etc/tinyproxy/tinyproxy.conf"]\n' > "$d/Dockerfile"
    local format_args=()
    if container_is_podman "$CONTAINER_RUNTIME"; then
      format_args=(--format docker)
    fi
    "$CONTAINER_RUNTIME" build "${format_args[@]+"${format_args[@]}"}" -q --label "$OWNER_KEY=$OWNER" --label "$DOMAINS_KEY=$NORMALIZED_DOMAINS" -t "$PROXY_IMG" "$d" >/dev/null
    rm -rf "$d"
  fi

  # Create networks if needed
  if ! name_present "$existing_networks" "$NET_INT"; then
    "$CONTAINER_RUNTIME" network create --driver bridge --internal --label "$OWNER_KEY=$OWNER" "$NET_INT" >/dev/null
  fi
  if ! name_present "$existing_networks" "$NET_EG"; then
    "$CONTAINER_RUNTIME" network create --driver bridge --label "$OWNER_KEY=$OWNER" "$NET_EG" >/dev/null
  fi

  # Start proxy container if needed
  if ! name_present "$existing_containers" "$PROXY"; then
    "$CONTAINER_RUNTIME" run -d --name "$PROXY" \
      --label "$OWNER_KEY=$OWNER" \
      --label "$DOMAINS_KEY=$NORMALIZED_DOMAINS" \
      --network "$NET_EG" "$PROXY_IMG" >/dev/null
    "$CONTAINER_RUNTIME" network connect "$NET_INT" "$PROXY" >/dev/null
    sleep 1
  fi

  local c_running
  c_running="$("$CONTAINER_RUNTIME" container inspect --format '{{.State.Running}}' "$PROXY")"
  [ "$c_running" = "true" ] || { echo "container $PROXY is not running" >&2; exit 2; }
}

seal_flags() {
  printf '%s\n' --rm
  [ -n "$INTERACTIVE" ] && printf '%s\n' "$INTERACTIVE"
  if container_is_rootless_podman "$CONTAINER_RUNTIME"; then
    printf '%s\n' --userns=keep-id
  fi
  local mount_opts="rw"
  if container_selinux_enforcing; then
    mount_opts="rw,Z"
  fi
  printf '%s\n' \
    --user "$WORKLOAD_UID:$WORKLOAD_GID" \
    --cap-drop ALL --security-opt no-new-privileges \
    --read-only \
    --tmpfs /tmp:rw,noexec,nosuid,size=256m \
    --tmpfs /home:rw,nosuid,size=64m \
    -e HOME=/workspace -e npm_config_cache=/workspace/.npm -e PIP_CACHE_DIR=/workspace/.pipcache \
    --pids-limit "$PIDS" --memory "$MEMORY" --cpus "$CPUS"
  if container_supports_memory_swap "$CONTAINER_RUNTIME"; then
    printf '%s\n' --memory-swap "$MEMORY"
  fi
  printf '%s\n' \
    -v "${REAL_WORKSPACE}:/workspace:${mount_opts}" -w /workspace

  case "$GPU" in
    nvidia) printf '%s\n' --gpus all ;;
    amd)    printf '%s\n' --device /dev/kfd --device /dev/dri --group-add video --group-add render ;;
    none)   ;;
  esac
}

net_flags() {
  case "$EGRESS" in
    none)   printf '%s\n' --network none ;;
    open)   printf '%s\n' --network bridge ;;
    sealed) printf '%s\n' --network "$NET_INT" \
              -e "http_proxy=http://$PROXY:8888" -e "https_proxy=http://$PROXY:8888" \
              -e "HTTP_PROXY=http://$PROXY:8888" -e "HTTPS_PROXY=http://$PROXY:8888" ;;
  esac
}

if [ "$EGRESS" = "sealed" ]; then
  ensure_proxy
fi

SEAL=(); while IFS= read -r _l; do SEAL+=("$_l"); done < <(seal_flags)
NET=(); while IFS= read -r _l; do NET+=("$_l"); done < <(net_flags)

if [ -n "$SELFTEST" ]; then
  IMAGE=docker.io/library/alpine:latest
  SEAL=(); while IFS= read -r _l; do SEAL+=("$_l"); done < <(seal_flags)
  HOST_GW="$(container_host_gateway "$CONTAINER_RUNTIME")"
  SELFTEST_FAILED=0
  run_probe() {
    local label="$1" expect="$2" cmd="$3"
    local out cleaned uid_val
    out="$("$CONTAINER_RUNTIME" run "${SEAL[@]}" "${NET[@]}" "$IMAGE" sh -c "$cmd" 2>&1)" || return $?
    printf '  %-30s %s\n' "$label" "$out"
    cleaned="$(printf '%s\n' "$out" | tr -d '\r')"
    case "$expect" in
      allow)
        if printf '%s\n' "$cleaned" | grep -Fq 'deny' || ! printf '%s\n' "$cleaned" | grep -qx 'ALLOW'; then
          echo "self-test probe failed ($label): expected ALLOW without deny, got: $out" >&2
          SELFTEST_FAILED=1
        fi
        ;;
      blocked_rootfs)
        if printf '%s\n' "$cleaned" | grep -Fq 'LEAK' || ! printf '%s\n' "$cleaned" | grep -qx 'blocked'; then
          echo "self-test probe failed ($label): expected blocked without LEAK, got: $out" >&2
          SELFTEST_FAILED=1
        fi
        ;;
      nonzero_uid)
        uid_val="$(printf '%s\n' "$cleaned" | awk 'NF {last=$0} END {print last}' | tr -d '[:space:]')"
        if ! [[ "$uid_val" =~ ^[1-9][0-9]*$ ]]; then
          echo "self-test probe failed ($label): expected non-zero numeric uid, got: $out" >&2
          SELFTEST_FAILED=1
        fi
        ;;
      blocked_net)
        if printf '%s\n' "$cleaned" | grep -Fq 'MISSING_WGET'; then
          echo "self-test probe failed ($label): wget missing in sandbox image ($IMAGE), got: $out" >&2
          SELFTEST_FAILED=1
        elif printf '%s\n' "$cleaned" | grep -Fq 'REACHED' || ! printf '%s\n' "$cleaned" | grep -qx 'blocked'; then
          echo "self-test probe failed ($label): expected blocked without REACHED, got: $out" >&2
          SELFTEST_FAILED=1
        fi
        ;;
      *)
        echo "self-test internal error: unknown expectation $expect" >&2
        return 2
        ;;
    esac
  }
  run_probe "write /workspace" allow "echo x>.st_test && rm -f .st_test && echo ALLOW||echo deny" || exit $?
  run_probe "write / (rootfs)" blocked_rootfs "touch /e 2>/dev/null&&echo LEAK||echo blocked" || exit $?
  run_probe "uid (non-root?)" nonzero_uid "id -u" || exit $?
  run_probe "off-list exfil" blocked_net "command -v wget >/dev/null 2>&1 || { echo MISSING_WGET; exit 0; }; wget -T6 -qO/dev/null https://example.com/&&echo REACHED||echo blocked" || exit $?
  run_probe "LAN/host pivot" blocked_net "command -v wget >/dev/null 2>&1 || { echo MISSING_WGET; exit 0; }; wget -T5 -qO/dev/null http://${HOST_GW}/&&echo REACHED||echo blocked" || exit $?
  run_probe "direct (proxy bypass)" blocked_net "command -v wget >/dev/null 2>&1 || { echo MISSING_WGET; exit 0; }; wget -T5 -qY off -O/dev/null https://1.1.1.1/&&echo REACHED||echo blocked" || exit $?
  exit "$SELFTEST_FAILED"
fi

[ $# -eq 0 ] && set -- sh
exec "$CONTAINER_RUNTIME" run "${SEAL[@]}" "${NET[@]}" "$IMAGE" "$@"
