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

resolve_host_build_context_provenance() {
    local dirty="${SELFWARE_BUILD_CONTEXT_DIRTY:-}"
    if [[ -z "$dirty" ]]; then
        dirty="0"
        if [[ -n "$(git -C "$REPO_ROOT" --no-optional-locks status --porcelain --untracked-files=no 2>/dev/null || git -C "$REPO_ROOT" status --porcelain --untracked-files=no 2>/dev/null || true)" ]] || \
           [[ -n "$(git -C "$REPO_ROOT" --no-optional-locks status --porcelain --untracked-files=normal -- Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js 2>/dev/null || git -C "$REPO_ROOT" status --porcelain --untracked-files=normal -- Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js 2>/dev/null || true)" ]]; then
            dirty="1"
        fi
    fi
    SELFWARE_BUILD_CONTEXT_DIRTY="$dirty"

    if [[ -z "${SELFWARE_BUILD_CONTEXT_SHA256:-}" ]]; then
        local manifest=""
        manifest="$(
            cd "$REPO_ROOT" && \
            git ls-files --cached --others --exclude-standard -- \
                Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js 2>/dev/null | \
            LC_ALL=C sort -u | \
            while IFS= read -r rel; do
                [[ -f "$rel" && ! -L "$rel" ]] || continue
                blob="$(git hash-object -- "$rel" 2>/dev/null || true)"
                printf '%s %s\n' "$blob" "$rel"
            done
        )" || manifest=""
        if [[ -n "$manifest" ]]; then
            if command -v sha256sum >/dev/null 2>&1; then
                SELFWARE_BUILD_CONTEXT_SHA256="$(printf '%s' "$manifest" | sha256sum | awk '{print $1}')"
            elif command -v shasum >/dev/null 2>&1; then
                SELFWARE_BUILD_CONTEXT_SHA256="$(printf '%s' "$manifest" | shasum -a 256 | awk '{print $1}')"
            fi
        fi
    fi
    SELFWARE_BUILD_CONTEXT_SHA256="${SELFWARE_BUILD_CONTEXT_SHA256:-}"

    case "$(printf '%s' "$SELFWARE_BUILD_CONTEXT_DIRTY" | tr '[:upper:]' '[:lower:]')" in
        1|true|yes|dirty)
            if [[ "$SELFWARE_GIT_SHA" != "unknown" && "$SELFWARE_GIT_SHA" != *.dirty && "$SELFWARE_GIT_SHA" != *-dirty ]]; then
                SELFWARE_GIT_SHA="${SELFWARE_GIT_SHA}.dirty"
            fi
            ;;
    esac
}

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

resolve_host_build_context_provenance
CONTAINER_RUNTIME="$(detect_container_runtime)"

echo "=== Selfware Container Validation ==="
echo "  Repo root:  $REPO_ROOT"
echo "  Runtime:    $CONTAINER_RUNTIME"
echo "  Dockerfile: $DOCKERFILE"
echo "  Image:      $IMAGE_NAME"
echo "  Git SHA:    $SELFWARE_GIT_SHA"
if [[ -n "$SELFWARE_BUILD_CONTEXT_SHA256" ]]; then
    echo "  Context:    ${SELFWARE_BUILD_CONTEXT_SHA256:0:12} (dirty=$SELFWARE_BUILD_CONTEXT_DIRTY)"
fi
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

PROVENANCE_BUILD_ARGS=(--build-arg "SELFWARE_GIT_SHA=$SELFWARE_GIT_SHA")
if grep -q "SELFWARE_BUILD_CONTEXT_DIRTY" "$REPO_ROOT/$DOCKERFILE" 2>/dev/null; then
    PROVENANCE_BUILD_ARGS+=(
        --build-arg "SELFWARE_BUILD_CONTEXT_DIRTY=$SELFWARE_BUILD_CONTEXT_DIRTY"
        --build-arg "SELFWARE_BUILD_CONTEXT_SHA256=$SELFWARE_BUILD_CONTEXT_SHA256"
    )
fi

# Build
echo "--- Building validation image ---"
"$CONTAINER_RUNTIME" build \
    "${FORMAT_ARGS[@]+"${FORMAT_ARGS[@]}"}" \
    -f "$REPO_ROOT/$DOCKERFILE" \
    -t "$IMAGE_NAME" \
    "${PROVENANCE_BUILD_ARGS[@]}" \
    "${BUILD_ARGS[@]+"${BUILD_ARGS[@]}"}" \
    "$REPO_ROOT"

echo ""
echo "--- Running validation suite ---"
echo ""

# Run and propagate exit code
"$CONTAINER_RUNTIME" run --rm \
    -e "SELFWARE_EXPECTED_GIT_SHA=$SELFWARE_GIT_SHA" \
    "$IMAGE_NAME"
