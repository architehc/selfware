#!/usr/bin/env bash
# Pinned Rule 1 stop-the-line check (AGENTS.md Rule 1)
# Delegates directly to the single canonical Rule 1 gate in `scripts/install-hooks.sh --run`
# inside an isolated worktree at a specific commit SHA with a dedicated CARGO_TARGET_DIR
# (or in-place when `--in-place` is passed).
# Prevents dirty working-tree contamination, stale gate drift, and target/ lock contention.

set -euo pipefail

if [[ "${1:-}" == "--in-place" ]]; then
    exec "$(dirname "$0")/install-hooks.sh" --run
fi

THIS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${THIS_DIR}/.." && pwd)"
CANONICAL_HOOKS="${THIS_DIR}/install-hooks.sh"

REV="${1:-HEAD}"
SHA="$(cd "${REPO_ROOT}" && git rev-parse --verify "${REV}")"

echo "============================================================"
echo " Rule 1 Stop-the-Line Verification"
echo " Revision: ${REV} (${SHA})"
echo "============================================================"

# Create isolated scratch directory
SCRATCH_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-gate-XXXXXX")"
WORKTREE_DIR="${SCRATCH_DIR}/worktree"
TARGET_DIR="${SCRATCH_DIR}/target"

cleanup() {
    local exit_code=$?
    echo "Cleaning up isolated worktree..."
    if [[ -d "${WORKTREE_DIR}" ]]; then
        (cd "${REPO_ROOT}" && git worktree remove --force "${WORKTREE_DIR}" 2>/dev/null || true)
    fi
    rm -rf "${SCRATCH_DIR}" 2>/dev/null || true
    exit "${exit_code}"
}
trap cleanup EXIT INT TERM

echo "Creating isolated worktree at ${WORKTREE_DIR}..."
(cd "${REPO_ROOT}" && git worktree add --detach "${WORKTREE_DIR}" "${SHA}" -q)

export CARGO_TARGET_DIR="${TARGET_DIR}"

WORKTREE_HOOKS="${WORKTREE_DIR}/scripts/install-hooks.sh"
if [[ ! -f "${WORKTREE_HOOKS}" ]] || ! grep -q -- '--run' "${WORKTREE_HOOKS}"; then
    WORKTREE_HOOKS="${CANONICAL_HOOKS}"
fi

echo "Delegating to canonical Rule 1 gate (install-hooks.sh --run)..."
(cd "${WORKTREE_DIR}" && sh "${WORKTREE_HOOKS}" --run </dev/null)

echo ""
echo "============================================================"
echo " PASS: Revision ${SHA} satisfies AGENTS.md Rule 1"
echo "============================================================"
