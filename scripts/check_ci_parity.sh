#!/usr/bin/env bash
# Local CI-parity check for the GitHub jobs the Rule 1 gate does not cover
# (AGENTS.md Rule 1: recommended before every push).
#
# Runs, in an isolated worktree at a pinned SHA with its own CARGO_TARGET_DIR:
#   1. Lint job, "Test release and evaluation integrity" step: the python
#      scripts/tests suite in a bare venv (no numpy/playwright, like the
#      ubuntu runner) plus the `bash -n` syntax checks.
#   2. Optional-feature lint: `cargo clippy --all-targets --all-features`
#      compiles every gated target without running live endpoint tests.
#   3. Documentation job: `cargo doc --no-deps --features extras` with
#      RUSTDOCFLAGS=-D warnings (catches private/broken intra-doc links).
#   4. Test (no default features) job: `cargo test --no-default-features`
#      (catches tests/items that forget their feature cfg), skipping the
#      red-team corpus gate exactly as that CI job does.
#   5. Red-team corpus gate job: `cargo test --test redteam_gate_test`
#      (CI runs it only in its dedicated `redteam-gate` job; here it reuses
#      the step-3 build).
#   6. Formal Lean models & exported tables check (`scripts/check_formal.sh`).
#   7. Minimal feature matrix check (`cargo check --no-default-features --features tui`).
#   8. Zed extension unit tests (`cargo test --manifest-path zed-extension/Cargo.toml`).
#   9. Editor graph-export CLI smoke test (`selfware --quiet --no-color --ascii graph ... --format mermaid --max-nodes 40`).
#
# Git runs with init.defaultBranch=master, the stock default on CI runners
# (a local Apple/Homebrew git may default to `main` and hide branch-name
# assumptions in test fixtures).
#
# Usage:
#   scripts/check_ci_parity.sh          # Verifies WORKING_TREE (HEAD + uncommitted/untracked candidate changes)
#   scripts/check_ci_parity.sh <REV>    # Verifies an explicit committed git revision <REV>
#   SW_PARITY_TARGET_DIR=<dir>          # Reuse a target dir across runs (faster)

set -euo pipefail

THIS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${THIS_DIR}/.." && pwd)"

if [[ $# -ge 1 && -n "${1}" ]]; then
    EXPLICIT_REV=1
    REV="${1}"
    SHA="$(cd "${REPO_ROOT}" && git rev-parse --verify "${REV}")"
    TARGET_DESC="REVISION ${REV} (${SHA})"
else
    EXPLICIT_REV=0
    REV="WORKING_TREE"
    SHA="$(cd "${REPO_ROOT}" && git rev-parse --verify HEAD)"
    TARGET_DESC="WORKING_TREE (base HEAD ${SHA} + live uncommitted candidate changes)"
fi

echo "============================================================"
echo " CI-parity check (python, all-feature lint, docs, no-default, redteam, E2E)"
echo " Target: ${TARGET_DESC}"
echo "============================================================"

SCRATCH_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-ci-parity-XXXXXX")"
WORKTREE_DIR="${SCRATCH_DIR}/worktree"
VENV_DIR="${SCRATCH_DIR}/venv"

cleanup() {
    local exit_code=$?
    echo "Cleaning up isolated worktree..."
    if [[ -d "${WORKTREE_DIR}" ]]; then
        (cd "${REPO_ROOT}" && git worktree remove --force "${WORKTREE_DIR}" 2>/dev/null || true)
    fi
    rm -rf "${SCRATCH_DIR}" 2>/dev/null || true
    if [[ -n "${SW_PARITY_TARGET_DIR:-}" && -d "${SW_PARITY_TARGET_DIR}" && -x "${THIS_DIR}/disk_guard.sh" ]]; then
        bash "${THIS_DIR}/disk_guard.sh" sweep "${SW_PARITY_TARGET_DIR}" --drop-test-bins || true
    fi
    exit "${exit_code}"
}
trap cleanup EXIT INT TERM

echo "Creating isolated worktree at ${WORKTREE_DIR}..."
(cd "${REPO_ROOT}" && git worktree add --detach "${WORKTREE_DIR}" "${SHA}" -q)

if [[ "${EXPLICIT_REV}" -eq 0 ]]; then
    OVERLAY_SUMMARY="$(python3 - "${REPO_ROOT}" "${WORKTREE_DIR}" <<'PY'
import os
from pathlib import Path
import shutil
import subprocess
import sys

repo_root = Path(sys.argv[1])
wt_root = Path(sys.argv[2])

def git_z(*args: str) -> list[str]:
    out = subprocess.check_output(["git", "-C", str(repo_root), *args])
    return [p.decode("utf-8", errors="surrogateescape") for p in out.split(b"\0") if p]

def remove_target(dst: Path) -> None:
    if os.path.islink(dst) or dst.is_file():
        dst.unlink()
    elif dst.is_dir():
        shutil.rmtree(dst)

candidate_paths = set()
candidate_paths.update(git_z("diff", "--name-only", "-z", "HEAD"))
candidate_paths.update(git_z("diff", "--name-only", "-z", "--cached", "HEAD"))
candidate_paths.update(git_z("ls-files", "-z", "--deleted"))
candidate_paths.update(git_z("ls-files", "-z", "--others", "--exclude-standard"))

copied = 0
deleted = 0
for rel in sorted(candidate_paths):
    if not rel or rel == ".git" or rel.startswith(".git/"):
        continue
    src = repo_root / rel
    dst = wt_root / rel
    if os.path.islink(src):
        remove_target(dst)
        dst.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(os.readlink(src), dst)
        copied += 1
    elif src.is_file():
        remove_target(dst)
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
        copied += 1
    elif src.is_dir():
        # Skip nested git repositories/worktrees; normal untracked files come as file entries.
        continue
    else:
        if os.path.lexists(dst):
            remove_target(dst)
            deleted += 1

print(f"overlayed {copied} modified/untracked file(s), removed {deleted} deleted file(s)")
PY
    )"
    echo "   WORKING_TREE snapshot synced: ${OVERLAY_SUMMARY}"
else
    echo "   Pinned explicit git revision ${REV} (${SHA}); working-tree edits ignored as requested."
fi

export CARGO_TARGET_DIR="${SW_PARITY_TARGET_DIR:-${SCRATCH_DIR}/target}"
if [[ -x "${THIS_DIR}/disk_guard.sh" ]]; then
    bash "${THIS_DIR}/disk_guard.sh" check "${CARGO_TARGET_DIR}"
fi
export CARGO_TERM_COLOR=never
# Mirror .github/workflows/ci.yml env defaults so compiling ~25 test targets
# never bloats SW_PARITY_TARGET_DIR or SCRATCH_DIR with full DWARF + incremental caches.
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"
# Emulate the CI runner's git default branch for every git the tests spawn.
export GIT_CONFIG_COUNT=1
export GIT_CONFIG_KEY_0=init.defaultBranch
export GIT_CONFIG_VALUE_0=master

echo "1. python scripts/tests suite (bare venv, no optional deps) + Day-0 installers..."
python3 -m venv "${VENV_DIR}"
(cd "${WORKTREE_DIR}" \
    && "${VENV_DIR}/bin/python" -B -m unittest discover -s scripts/tests -p test_day0_installers.py \
    && "${VENV_DIR}/bin/python" -m unittest discover -s scripts/tests \
    && bash -n scripts/install.sh \
    && bash -n scripts/sealed_dev_sandbox.sh \
    && bash -n deploy/contained/run-contained.sh \
    && bash -n deploy/contained/test-containment.sh \
    && bash -n scripts/check_ci_parity.sh \
    && bash -n scripts/disk_guard.sh \
    && bash -n scripts/redteam_wave_pipeline.sh \
    && bash -n benchmarks/harbor/harness-search.sh)
echo "   python suite OK"

echo "2. cargo clippy --all-targets --all-features -- -D warnings..."
(cd "${WORKTREE_DIR}" && cargo clippy --all-targets --all-features -- -D warnings)
echo "   all-feature clippy OK"

echo "3. cargo doc --no-deps --features extras (RUSTDOCFLAGS=-D warnings)..."
(cd "${WORKTREE_DIR}" && RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --features extras)
echo "   cargo doc OK"

echo "4. cargo test --no-default-features (corpus gate skipped, as in CI) </dev/null..."
(cd "${WORKTREE_DIR}" \
    && cargo test --no-default-features -- --skip redteam_corpus_respects_gate_expectations </dev/null)
echo "   cargo test --no-default-features OK"

echo "5. red-team corpus gate (cargo test --test redteam_gate_test) </dev/null..."
(cd "${WORKTREE_DIR}" && cargo test --no-default-features --test redteam_gate_test </dev/null)
echo "   red-team corpus gate OK"

echo "6. formal verification & escape-hatch check (CHECK_FORMAL_REQUIRE_LEAN=1 bash scripts/check_formal.sh)..."
if [[ -d "${HOME}/.elan/bin" ]]; then
    export PATH="${HOME}/.elan/bin:${PATH}"
fi
(cd "${WORKTREE_DIR}" && CHECK_FORMAL_REQUIRE_LEAN=1 bash scripts/check_formal.sh)
echo "   formal check OK"

echo "7. minimal feature matrix check (cargo check --no-default-features --features tui)..."
(cd "${WORKTREE_DIR}" && cargo check --no-default-features --features tui)
echo "   minimal feature matrix check OK"

echo "8. Zed extension unit tests (cargo test --manifest-path zed-extension/Cargo.toml)..."
(cd "${WORKTREE_DIR}" \
    && CARGO_TARGET_DIR="${CARGO_TARGET_DIR}/zed-extension" \
       cargo test --manifest-path zed-extension/Cargo.toml </dev/null)
echo "   Zed extension unit tests OK"

echo "9. editor graph-export CLI smoke test (Zed /selfware-graph flags)..."
GRAPH_SMOKE_DIR="${SCRATCH_DIR}/graph-smoke"
mkdir -p "${GRAPH_SMOKE_DIR}/src"
cat > "${GRAPH_SMOKE_DIR}/src/lib.rs" <<'EOF'
mod helper;
pub fn compute_total(x: i32) -> i32 {
    helper::double_val(x)
}
EOF
cat > "${GRAPH_SMOKE_DIR}/src/helper.rs" <<'EOF'
pub fn double_val(v: i32) -> i32 {
    v * 2
}
EOF
GRAPH_OUT="$(cd "${WORKTREE_DIR}" \
    && RUST_LOG=error NO_COLOR=1 cargo run -q --no-default-features --bin selfware -- \
       --quiet --no-color --ascii graph "${GRAPH_SMOKE_DIR}" --format mermaid --max-nodes 40 --focus double_val </dev/null)"
printf '%s\n' "${GRAPH_OUT}" | grep -Fq "Workspace Graph:"
printf '%s\n' "${GRAPH_OUT}" | grep -Fq "Focus: double_val"
printf '%s\n' "${GRAPH_OUT}" | grep -Fq '```mermaid'
GRAPH_JSON_RAW="$(cd "${WORKTREE_DIR}" \
    && RUST_LOG=error NO_COLOR=1 cargo run -q --no-default-features --bin selfware -- \
       --quiet --no-color --ascii graph "${GRAPH_SMOKE_DIR}" --output-format json --max-nodes 40 </dev/null)"
printf '%s\n' "${GRAPH_JSON_RAW}" | "${VENV_DIR}/bin/python" -c 'import json, sys; d = json.load(sys.stdin); assert d["schema_version"] == 2 and isinstance(d["nodes"], list) and isinstance(d["edges"], list)'
echo "   editor graph-export CLI smoke test OK"

echo "10. opaque-box E2E (run_e2e.py) + R1-R4 offline acceptance (run_r1_r4_e2e.py)..."
(cd "${WORKTREE_DIR}" \
    && cargo build --bin selfware \
    && SELFWARE_BIN="${CARGO_TARGET_DIR}/debug/selfware" "${VENV_DIR}/bin/python" -B tests/e2e_suite/run_e2e.py \
    && SELFWARE_BIN="${CARGO_TARGET_DIR}/debug/selfware" "${VENV_DIR}/bin/python" -B tests/e2e_suite/run_r1_r4_e2e.py --self-test \
    && SELFWARE_BIN="${CARGO_TARGET_DIR}/debug/selfware" "${VENV_DIR}/bin/python" -B tests/e2e_suite/run_r1_r4_e2e.py)
echo "   E2E acceptance suites OK"

echo "11. mobile substrate crate clippy, unit tests & repo ABI contracts..."
(cd "${WORKTREE_DIR}" \
    && bash -n scripts/mobile_simulator_validation.sh \
    && "${VENV_DIR}/bin/python" -B scripts/verify_mobile_artifact_bound_evidence.py --check-repo-contracts --require-package-swift-ios17 \
    && cargo clippy -p selfware-mobile --all-targets -- -D warnings \
    && cargo test -p selfware-mobile --lib </dev/null)
echo "   mobile substrate parity OK"

echo ""
echo "============================================================"
echo " PASS: ${TARGET_DESC} passes the CI-parity checks"
echo "============================================================"
