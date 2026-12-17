#!/usr/bin/env bash
# =============================================================================
# Shared Docker / Podman container runtime detection & compatibility helpers.
# Honors SELFWARE_CONTAINER_RUNTIME=auto|docker|podman (fail-closed on others).
# =============================================================================

_selfware_rt_probe() {
    local rt="$1"
    command -v "$rt" >/dev/null 2>&1 || return 1
    if command -v timeout >/dev/null 2>&1; then
        timeout 5 "$rt" info >/dev/null 2>&1
    elif command -v gtimeout >/dev/null 2>&1; then
        gtimeout 5 "$rt" info >/dev/null 2>&1
    elif command -v perl >/dev/null 2>&1; then
        perl -e 'alarm shift; exec @ARGV' 5 "$rt" info >/dev/null 2>&1
    elif command -v python3 >/dev/null 2>&1; then
        python3 -c 'import subprocess, sys
try:
    sys.exit(subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5).returncode)
except (OSError, subprocess.SubprocessError):
    sys.exit(124)' "$rt" info >/dev/null 2>&1
    else
        local rc=0 pid watcher
        "$rt" info >/dev/null 2>&1 &
        pid=$!
        (
            sleep 5
            kill -TERM "$pid" 2>/dev/null || true
            sleep 1
            kill -KILL "$pid" 2>/dev/null || true
        ) >/dev/null 2>&1 </dev/null &
        watcher=$!
        wait "$pid" 2>/dev/null || rc=$?
        kill "$watcher" 2>/dev/null || true
        wait "$watcher" 2>/dev/null || true
        return "$rc"
    fi
}

detect_container_runtime() {
    local requested="${SELFWARE_CONTAINER_RUNTIME:-auto}"
    # Trim leading and trailing whitespace only and lowercase (portable Bash 3.2+ for macOS /bin/bash)
    requested="${requested#"${requested%%[![:space:]]*}"}"
    requested="${requested%"${requested##*[![:space:]]}"}"
    requested="$(printf '%s' "$requested" | tr '[:upper:]' '[:lower:]')"
    [[ -n "$requested" ]] || requested="auto"

    case "$requested" in
        auto)
            if _selfware_rt_probe docker; then
                printf 'docker\n'
                return 0
            fi
            if _selfware_rt_probe podman; then
                printf 'podman\n'
                return 0
            fi
            echo "error: no responsive container runtime found (checked docker info, podman info); start Docker or Podman, or set SELFWARE_CONTAINER_RUNTIME=docker|podman" >&2
            return 1
            ;;
        docker|podman)
            if _selfware_rt_probe "$requested"; then
                printf '%s\n' "$requested"
                return 0
            fi
            echo "error: SELFWARE_CONTAINER_RUNTIME='$requested' requested, but '$requested' is missing or its daemon/machine is not responsive ('$requested info' failed)" >&2
            return 1
            ;;
        *)
            echo "error: unsupported SELFWARE_CONTAINER_RUNTIME='$requested' (expected auto, docker, or podman)" >&2
            return 2
            ;;
    esac
}

container_is_podman() {
    [[ "$(basename "${1:-}")" == "podman" ]]
}

container_is_rootless_podman() {
    local rt="${1:-}"
    container_is_podman "$rt" || return 1
    local rootless
    rootless="$("$rt" info --format '{{.Host.Security.Rootless}}' 2>/dev/null || true)"
    if [[ "$rootless" == "true" ]]; then
        return 0
    fi
    if [[ "$rootless" == "false" ]]; then
        return 1
    fi
    [[ "$(id -u)" -ne 0 ]]
}

container_selinux_enforcing() {
    [[ "$(uname -s)" == "Linux" ]] || return 1
    if command -v getenforce >/dev/null 2>&1; then
        [[ "$(getenforce 2>/dev/null || true)" == "Enforcing" ]] && return 0
    fi
    [[ -r /sys/fs/selinux/enforce ]] && [[ "$(cat /sys/fs/selinux/enforce 2>/dev/null || true)" == "1" ]]
}

container_supports_memory_swap() {
    local rt="${1:-}"
    if ! container_is_podman "$rt"; then
        return 0
    fi
    if container_is_rootless_podman "$rt"; then
        return 1
    fi
    local swap_limit
    swap_limit="$("$rt" info --format '{{.Host.SwapFree}}' 2>/dev/null || true)"
    if [[ "$swap_limit" =~ ^[1-9][0-9]*$ ]]; then
        return 0
    fi
    if [[ -z "$swap_limit" || "$swap_limit" == "<no value>" ]]; then
        swap_limit="$("$rt" info --format '{{.Host.SwapTotal}}' 2>/dev/null || true)"
        [[ "$swap_limit" =~ ^[1-9][0-9]*$ ]]
        return $?
    fi
    return 1
}

container_prune_build_cache() {
    local rt="${1:-}"
    local cap="${2:-6GB}"
    if container_is_podman "$rt"; then
        "$rt" builder prune -f >/dev/null 2>&1 \
            || "$rt" image prune -f >/dev/null 2>&1 \
            || true
    else
        "$rt" builder prune -f --reserved-space "$cap" >/dev/null 2>&1 \
            || "$rt" builder prune -f --keep-storage "$cap" >/dev/null 2>&1 \
            || true
    fi
}

container_host_gateway() {
    local rt="${1:-}"
    if container_is_podman "$rt"; then
        printf 'host.containers.internal\n'
    else
        printf 'host.docker.internal\n'
    fi
}
