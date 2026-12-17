#!/usr/bin/env bash
# =============================================================================
# Run Selfware Docker Validation
# =============================================================================
# Builds the validation image from the repo root and runs the full test suite.
#
# Usage:
#   ./tests/run_docker_validation.sh          # build + run
#   ./tests/run_docker_validation.sh --no-cache  # force full rebuild
# =============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
# shellcheck source=../scripts/container_runtime.sh
source "$REPO_ROOT/scripts/container_runtime.sh"

IMAGE_NAME="selfware-validation"
DOCKERFILE="tests/Dockerfile.validation"
SELFWARE_GIT_SHA="${SELFWARE_GIT_SHA:-$(git -C "$REPO_ROOT" rev-parse --short=12 HEAD 2>/dev/null || printf 'unknown')}"

# Collect extra build args (e.g., --no-cache) and --keep-image before probing runtime
KEEP_IMAGE="${SELFWARE_KEEP_VALIDATION_IMAGE:-0}"
BUILD_ARGS=()
for arg in "$@"; do
    case "$arg" in
        --keep-image)
            KEEP_IMAGE=1
            ;;
        -h|--help)
            sed -n '2,10p' "$0"
            exit 0
            ;;
        *)
            BUILD_ARGS+=("$arg")
            ;;
    esac
done

CONTAINER_RUNTIME="$(detect_container_runtime)"

echo "=== Selfware Container Validation ==="
echo "  Repo root:  $REPO_ROOT"
echo "  Runtime:    $CONTAINER_RUNTIME"
echo "  Dockerfile: $DOCKERFILE"
echo "  Image:      $IMAGE_NAME"
echo ""

if [[ -x "$REPO_ROOT/scripts/disk_guard.sh" ]]; then
    bash "$REPO_ROOT/scripts/disk_guard.sh" check "$REPO_ROOT/target"
fi

cleanup_image() {
    if [[ "$KEEP_IMAGE" -eq 0 ]]; then
        "$CONTAINER_RUNTIME" image rm -f "$IMAGE_NAME" >/dev/null 2>&1 || true
    fi
}
trap cleanup_image EXIT

FORMAT_ARGS=()
if container_is_podman "$CONTAINER_RUNTIME"; then
    FORMAT_ARGS=("--format" "docker")
fi

# Build
echo "--- Building validation image ---"
"$CONTAINER_RUNTIME" build \
    "${FORMAT_ARGS[@]+"${FORMAT_ARGS[@]}"}" \
    -f "$REPO_ROOT/$DOCKERFILE" \
    -t "$IMAGE_NAME" \
    --build-arg "SELFWARE_GIT_SHA=$SELFWARE_GIT_SHA" \
    "${BUILD_ARGS[@]+"${BUILD_ARGS[@]}"}" \
    "$REPO_ROOT"

echo ""
echo "--- Running validation suite ---"
echo ""

# Run and propagate exit code
"$CONTAINER_RUNTIME" run --rm \
    -e "SELFWARE_EXPECTED_GIT_SHA=$SELFWARE_GIT_SHA" \
    "$IMAGE_NAME"
