#!/usr/bin/env bash
# =============================================================================
# Run Selfware Multi-OS Docker CLI, MCP & PTY Chat Matrix
# =============================================================================
# Builds and executes the full CLI + interactive PTY `selfware chat` E2E suite
# across multiple Linux OS distributions and C runtimes:
#   - debian-12    (Debian Bookworm, glibc 2.36)
#   - ubuntu-24.04 (Ubuntu Noble LTS, glibc 2.39)
#   - fedora-41    (Fedora / RHEL family, glibc 2.40)
#   - alpine-3.21  (Alpine Linux, musl libc, BusyBox /bin/sh)
#
# Usage:
#   ./tests/run_docker_os_matrix.sh
#   ./tests/run_docker_os_matrix.sh --os ubuntu-24.04 --os alpine-3.21
#   ./tests/run_docker_os_matrix.sh --receipt-dir /tmp/selfware-os-receipts
#   ./tests/run_docker_os_matrix.sh --platform linux/amd64
# =============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
DOCKERFILE="tests/Dockerfile.os-matrix"
SELFWARE_GIT_SHA="${SELFWARE_GIT_SHA:-$(git -C "$REPO_ROOT" rev-parse --short=12 HEAD 2>/dev/null || printf 'unknown')}"

ALL_TARGETS=("debian-12" "ubuntu-24.04" "fedora-41" "alpine-3.21")
SELECTED_TARGETS=()
DOCKER_PLATFORM=""
RECEIPT_DIR=""
KEEP_IMAGES=0
DOCKER_CACHE_CAP="${SELFWARE_DOCKER_CACHE_CAP:-6GB}"
EXTRA_BUILD_ARGS=()

usage() {
    cat <<'EOF'
Usage: ./tests/run_docker_os_matrix.sh [options]

Options:
  --os <target>         Run a specific OS target (repeatable):
                        debian-12 | ubuntu-24.04 | fedora-41 | alpine-3.21
  --platform <plat>     Optional Docker target platform (e.g. linux/arm64, linux/amd64)
  --receipt-dir <dir>   Directory to save per-OS JSON verification receipts
  --keep-images         Retain built selfware-os-matrix:<target> images and skip BuildKit cache cap
  --cache-cap <size>    Max Docker BuildKit cache to retain after run (default: 6GB)
  --no-cache            Force full Docker rebuild without layer cache
  -h, --help            Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --os)
            [[ $# -ge 2 ]] || { echo "error: --os requires a value" >&2; exit 2; }
            SELECTED_TARGETS+=("$2")
            shift 2
            ;;
        --platform)
            [[ $# -ge 2 ]] || { echo "error: --platform requires a value" >&2; exit 2; }
            DOCKER_PLATFORM="$2"
            shift 2
            ;;
        --receipt-dir)
            [[ $# -ge 2 ]] || { echo "error: --receipt-dir requires a value" >&2; exit 2; }
            RECEIPT_DIR="$2"
            shift 2
            ;;
        --keep-images)
            KEEP_IMAGES=1
            shift
            ;;
        --cache-cap)
            [[ $# -ge 2 ]] || { echo "error: --cache-cap requires a value" >&2; exit 2; }
            DOCKER_CACHE_CAP="$2"
            shift 2
            ;;
        --no-cache)
            EXTRA_BUILD_ARGS+=("--no-cache")
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ ${#SELECTED_TARGETS[@]} -eq 0 ]]; then
    SELECTED_TARGETS=("${ALL_TARGETS[@]}")
fi

for target in "${SELECTED_TARGETS[@]}"; do
    case "$target" in
        debian-12|ubuntu-24.04|fedora-41|alpine-3.21) ;;
        *)
            echo "error: unsupported --os target '$target' (expected debian-12, ubuntu-24.04, fedora-41, or alpine-3.21)" >&2
            exit 2
            ;;
    esac
done

if [[ -x "$REPO_ROOT/scripts/disk_guard.sh" ]]; then
    bash "$REPO_ROOT/scripts/disk_guard.sh" check "$REPO_ROOT/target"
fi

CLEANUP_RECEIPTS=0
if [[ -z "$RECEIPT_DIR" ]]; then
    RECEIPT_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-os-matrix.XXXXXX")"
    CLEANUP_RECEIPTS=1
else
    mkdir -p "$RECEIPT_DIR"
fi
chmod 0777 "$RECEIPT_DIR"

cleanup() {
    if [[ "$CLEANUP_RECEIPTS" -eq 1 && -d "$RECEIPT_DIR" ]]; then
        rm -rf "$RECEIPT_DIR"
    fi
}
trap cleanup EXIT

PLATFORM_ARGS=()
if [[ -n "$DOCKER_PLATFORM" ]]; then
    PLATFORM_ARGS=("--platform" "$DOCKER_PLATFORM")
fi

echo "==========================================================="
echo "  Selfware Multi-OS Docker CLI & PTY Chat Matrix"
echo "==========================================================="
echo "  Repo root:   $REPO_ROOT"
echo "  Dockerfile:  $DOCKERFILE"
echo "  Git SHA:     $SELFWARE_GIT_SHA"
echo "  OS targets:  ${SELECTED_TARGETS[*]}"
if [[ -n "$DOCKER_PLATFORM" ]]; then
    echo "  Platform:    $DOCKER_PLATFORM"
fi
echo ""

MATRIX_FAILURES=0
SUMMARY_ROWS=()

for target in "${SELECTED_TARGETS[@]}"; do
    image_tag="selfware-os-matrix:${target}"
    receipt_file="${RECEIPT_DIR}/${target}.json"

    echo "-----------------------------------------------------------"
    echo ">>> [${target}] Building image (${image_tag})..."
    echo "-----------------------------------------------------------"
    if ! docker build \
        "${PLATFORM_ARGS[@]+"${PLATFORM_ARGS[@]}"}" \
        -f "$REPO_ROOT/$DOCKERFILE" \
        --target "$target" \
        -t "$image_tag" \
        --build-arg "SELFWARE_GIT_SHA=$SELFWARE_GIT_SHA" \
        "${EXTRA_BUILD_ARGS[@]+"${EXTRA_BUILD_ARGS[@]}"}" \
        "$REPO_ROOT"; then
        echo "  [FAIL] ${target}: docker build failed"
        SUMMARY_ROWS+=("FAIL|${target}|build-failed|-|-")
        MATRIX_FAILURES=$((MATRIX_FAILURES + 1))
        continue
    fi

    echo ""
    echo ">>> [${target}] Running CLI, MCP, Headless & PTY Chat E2E..."
    rm -f "$receipt_file"
    if docker run --rm \
        "${PLATFORM_ARGS[@]+"${PLATFORM_ARGS[@]}"}" \
        -e "SELFWARE_EXPECTED_GIT_SHA=$SELFWARE_GIT_SHA" \
        -v "${RECEIPT_DIR}:/receipts" \
        "$image_tag" \
        --json-out "/receipts/${target}.json"; then
        row_info="$(python3 - "$receipt_file" <<'PYEOF'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
libc = data["binary_linkage"]["libc_family"]
s = data["summary"]
print(f"PASS|{libc}|{s['passed']}/{s['total']}|{s['duration_ms']}ms")
PYEOF
)"
        SUMMARY_ROWS+=("${target}|${row_info}")
    else
        if [[ -s "$receipt_file" ]]; then
            row_info="$(python3 - "$receipt_file" <<'PYEOF'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
libc = data["binary_linkage"]["libc_family"]
s = data["summary"]
print(f"FAIL|{libc}|{s['passed']}/{s['total']}|{s['duration_ms']}ms")
PYEOF
)"
            SUMMARY_ROWS+=("${target}|${row_info}")
        else
            SUMMARY_ROWS+=("${target}|FAIL|unknown|0/0|-")
        fi
        MATRIX_FAILURES=$((MATRIX_FAILURES + 1))
    fi

    # Remove the ephemeral OS runtime image immediately after container exit so
    # multi-distro runs do not accumulate ~1.6 GB of tagged images on disk.
    if [[ "$KEEP_IMAGES" -eq 0 ]]; then
        docker image rm -f "$image_tag" >/dev/null 2>&1 || true
    fi
    echo ""
done

if [[ "$KEEP_IMAGES" -eq 0 ]]; then
    echo ">>> Capping Docker BuildKit cache to ${DOCKER_CACHE_CAP}..."
    docker builder prune -f --reserved-space "$DOCKER_CACHE_CAP" >/dev/null 2>&1 \
        || docker builder prune -f --keep-storage "$DOCKER_CACHE_CAP" >/dev/null 2>&1 \
        || true
fi

echo "==========================================================="
echo "  MULTI-OS DOCKER MATRIX SUMMARY (SHA: ${SELFWARE_GIT_SHA})"
echo "==========================================================="
printf "  %-14s %-8s %-10s %-10s %-10s\n" "OS TARGET" "STATUS" "LIBC" "CHECKS" "DURATION"
echo "  ---------------------------------------------------------"
for row in "${SUMMARY_ROWS[@]}"; do
    IFS='|' read -r t_name t_status t_libc t_checks t_dur <<< "$row"
    printf "  %-14s %-8s %-10s %-10s %-10s\n" "$t_name" "$t_status" "$t_libc" "$t_checks" "$t_dur"
done
echo "==========================================================="

if [[ "$CLEANUP_RECEIPTS" -eq 0 ]]; then
    echo "  Receipts written to: $RECEIPT_DIR"
fi

if [[ "$MATRIX_FAILURES" -gt 0 ]]; then
    echo "  OVERALL RESULT: FAIL (${MATRIX_FAILURES} OS target(s) failed)"
    exit 1
fi

echo "  OVERALL RESULT: PASS (${#SELECTED_TARGETS[@]}/${#SELECTED_TARGETS[@]} OS targets green)"
exit 0
