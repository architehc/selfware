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
IMAGE_NAME="selfware-validation"
DOCKERFILE="tests/Dockerfile.validation"
SELFWARE_GIT_SHA="${SELFWARE_GIT_SHA:-$(git -C "$REPO_ROOT" rev-parse --short=12 HEAD 2>/dev/null || printf 'unknown')}"

echo "=== Selfware Docker Validation ==="
echo "  Repo root:  $REPO_ROOT"
echo "  Dockerfile: $DOCKERFILE"
echo "  Image:      $IMAGE_NAME"
echo ""

if [[ -x "$REPO_ROOT/scripts/disk_guard.sh" ]]; then
    bash "$REPO_ROOT/scripts/disk_guard.sh" check "$REPO_ROOT/target"
fi

# Collect extra docker build args (e.g., --no-cache) and --keep-image
KEEP_IMAGE="${SELFWARE_KEEP_VALIDATION_IMAGE:-0}"
BUILD_ARGS=()
for arg in "$@"; do
    if [[ "$arg" == "--keep-image" ]]; then
        KEEP_IMAGE=1
    else
        BUILD_ARGS+=("$arg")
    fi
done

cleanup_image() {
    if [[ "$KEEP_IMAGE" -eq 0 ]]; then
        docker image rm -f "$IMAGE_NAME" >/dev/null 2>&1 || true
    fi
}
trap cleanup_image EXIT

# Build
echo "--- Building validation image ---"
docker build \
    -f "$REPO_ROOT/$DOCKERFILE" \
    -t "$IMAGE_NAME" \
    --build-arg "SELFWARE_GIT_SHA=$SELFWARE_GIT_SHA" \
    "${BUILD_ARGS[@]+"${BUILD_ARGS[@]}"}" \
    "$REPO_ROOT"

echo ""
echo "--- Running validation suite ---"
echo ""

# Run and propagate exit code
docker run --rm \
    -e "SELFWARE_EXPECTED_GIT_SHA=$SELFWARE_GIT_SHA" \
    "$IMAGE_NAME"
