#!/usr/bin/env bash
# Local CI-parity check for the GitHub jobs the Rule 1 gate does not cover
# (AGENTS.md Rule 1: recommended before every push).
#
# Runs, in an isolated worktree at a pinned SHA with its own CARGO_TARGET_DIR:
#   1. Lint job, "Test release and evaluation integrity" step: the python
#      scripts/tests suite in a bare venv (no numpy/playwright, like the
#      ubuntu runner) plus the `bash -n` syntax checks.
#   2. Optional-feature & workspace crate lint/tests:
#      `cargo clippy --all-targets --all-features`, `selfware-web`
#      (`cargo fmt -p selfware-web -- --check`, `cargo clippy -p selfware-web`,
#      `cargo test -p selfware-web`), and `selfware-mobile`
#      (`cargo clippy -p selfware-mobile`, `cargo test -p selfware-mobile --tests`;
#      uses `python3` `Pillow` / `PIL` for `e2e_substrate_suite` store-asset PNG
#      verification tests, mirroring `.github/workflows/mobile-ci.yml`, shimming an
#      existing host interpreter or an isolated `${SCRATCH_DIR}/pil-venv` during
#      Step 2 without ever mutating host Python packages).
#   3. Documentation job: `cargo doc --no-deps --features extras` with
#      RUSTDOCFLAGS=-D warnings (catches private/broken intra-doc links).
#   4. Test (no default features) job: `cargo test --no-default-features`
#      (catches tests/items that forget their feature cfg), skipping the
#      red-team corpus gate exactly as that CI job does.
#   5. Red-team corpus gate job: `cargo test --test redteam_gate_test`
#      (CI runs it with default features in its dedicated `redteam-gate` job).
#   6. Formal Lean models & exported tables check (`scripts/check_formal.sh`).
#   7. Minimal feature matrix check (`cargo check --no-default-features --features tui`).
#   8. Zed extension clippy + unit tests (`cargo clippy` + `wasm32-wasip1` when installed + `cargo test --manifest-path zed-extension/Cargo.toml`)
#      and VS Code extension TypeScript build + unit tests (`vscode-selfware`: `npm test`).
#   9. Editor graph-export CLI smoke test (`--format mermaid`, `--format json`, and `--output-format json`).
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

SCRATCH_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-ci-parity-$$-XXXXXX")"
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

staged_paths = set(git_z("diff", "--name-only", "-z", "--cached", "HEAD"))
candidate_paths = set()
candidate_paths.update(git_z("diff", "--name-only", "-z", "HEAD"))
candidate_paths.update(staged_paths)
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

valid_staged = [p for p in sorted(staged_paths) if p and p != ".git" and not p.startswith(".git/")]
if valid_staged:
    subprocess.run(["git", "-C", str(wt_root), "add", "-A", "--", *valid_staged], check=True)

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
    && bash -n scripts/check_ci_parity.sh \
    && bash -n scripts/check_rule1_gate.sh \
    && bash -n scripts/disk_guard.sh \
    && bash -n scripts/container_runtime.sh \
    && bash -n scripts/redteam_wave_pipeline.sh \
    && bash -n benchmarks/harbor/harness-search.sh \
    && bash -n tests/run_docker_validation.sh \
    && bash -n tests/run_docker_os_matrix.sh \
    && bash -n deploy/contained/run-contained.sh \
    && bash -n deploy/contained/test-containment.sh \
    && bash -n scripts/sealed_dev_sandbox.sh \
    && bash -n scripts/release_device_validation.sh \
    && bash -n scripts/mobile_simulator_validation.sh \
    && sh -n scripts/install-hooks.sh)
echo "   python suite OK"

SKIPPED_CHECKS=()
ALLOW_INCOMPLETE_PARITY=0
if [[ "${SW_ALLOW_INCOMPLETE_PARITY:-0}" == "1" && "${CI:-}" != "true" && "${CI:-}" != "1" ]]; then
    ALLOW_INCOMPLETE_PARITY=1
fi

echo "2. cargo clippy --all-targets --all-features -- -D warnings + selfware-web + selfware-mobile..."
STEP2_PATH="${PATH}"
STEP2_HAS_PIL=0
PIL_SHIM_DIR="${SCRATCH_DIR}/pil-python-bin"
PIL_VENV_DIR="${SCRATCH_DIR}/pil-venv"
install_pil_shim() {
    local target_py="$1"
    mkdir -p "${PIL_SHIM_DIR}"
    cat > "${PIL_SHIM_DIR}/python3" <<EOF
#!/usr/bin/env bash
exec "${target_py}" "\$@"
EOF
    chmod +x "${PIL_SHIM_DIR}/python3"
    STEP2_PATH="${PIL_SHIM_DIR}:${PATH}"
    STEP2_HAS_PIL=1
}

if python3 -c "import PIL; from PIL import Image" >/dev/null 2>&1; then
    STEP2_HAS_PIL=1
else
    for cand_py in /usr/bin/python3 /opt/homebrew/bin/python3 /usr/local/bin/python3 "${VENV_DIR}/bin/python"; do
        if [[ -x "${cand_py}" ]] && "${cand_py}" -c "import PIL; from PIL import Image" >/dev/null 2>&1; then
            install_pil_shim "${cand_py}"
            echo "   using ${cand_py} shim for selfware-mobile Pillow (PIL) PNG verification"
            break
        fi
    done
    if [[ "${STEP2_HAS_PIL}" -eq 0 && "${SELFWARE_OFFLINE:-0}" != "1" && "${SW_SKIP_PIL_VENV_BOOTSTRAP:-0}" != "1" && ( "${CI:-}" == "true" || "${CI:-}" == "1" || -d "${VENV_DIR}" ) ]]; then
        python3 -m venv "${PIL_VENV_DIR}"
        if [[ "${CI:-}" == "true" || "${CI:-}" == "1" ]]; then
            "${PIL_VENV_DIR}/bin/python" -m pip install --no-input --disable-pip-version-check pillow || true
        else
            "${PIL_VENV_DIR}/bin/python" -m pip install --quiet --no-input --disable-pip-version-check pillow >/dev/null 2>&1 || true
        fi
        if "${PIL_VENV_DIR}/bin/python" -c "import PIL; from PIL import Image" >/dev/null 2>&1; then
            install_pil_shim "${PIL_VENV_DIR}/bin/python"
            echo "   installed Pillow into isolated scratch venv (${PIL_VENV_DIR}) for selfware-mobile PNG verification"
        fi
    fi
fi
if [[ "${STEP2_HAS_PIL}" -eq 1 ]]; then
    (cd "${WORKTREE_DIR}" \
        && cargo clippy --all-targets --all-features -- -D warnings \
        && cargo fmt -p selfware-web -- --check \
        && cargo clippy -p selfware-web --all-targets -- -D warnings \
        && cargo test -p selfware-web </dev/null \
        && cargo clippy -p selfware-mobile --all-targets -- -D warnings \
        && PATH="${STEP2_PATH}" cargo test -p selfware-mobile --tests </dev/null)
    echo "   all-feature clippy + selfware-web + selfware-mobile OK"
elif [[ "${ALLOW_INCOMPLETE_PARITY}" == "1" ]]; then
    SKIPPED_CHECKS+=("selfware-mobile:pillow-store-asset-tests")
    echo "   WARNING: Pillow (PIL) unavailable; running selfware-mobile --lib, all non-Pillow integration targets (formal_functiongemma_runtime, formal_grammar_mask_conformance, formal_substrate_honesty_conformance, formal_top4_mobile, etc.), and e2e_substrate_suite with --skip on store-asset PIL tests only (SW_ALLOW_INCOMPLETE_PARITY=1)" >&2
    MOBILE_NON_PIL_TEST_ARGS=()
    for mobile_test_rs in "${WORKTREE_DIR}"/crates/selfware-mobile/tests/*.rs; do
        [[ -f "${mobile_test_rs}" ]] || continue
        mobile_test_name="$(basename "${mobile_test_rs}" .rs)"
        if [[ "${mobile_test_name}" != "e2e_substrate_suite" ]]; then
            MOBILE_NON_PIL_TEST_ARGS+=(--test "${mobile_test_name}")
        fi
    done
    MOBILE_PIL_STORE_ASSET_SKIPS=(
        --skip t2_f11_01_02_store_composer_rejects_rgba_alpha_and_wrong_dimensions
        --skip t2_f11_03_store_composer_missing_inputs_exits_with_code_2
        --skip t2_f11_05_store_composer_feature_only_and_demo_all_produce_opaque_rgb_pngs
        --skip t1_f11_01_to_05_and_t4_07_live_store_submission_assets_complete_and_opaque_rgb
        --skip t2_f11_04_store_verifier_rejects_zero_byte_corrupted_truncated_and_trns_pngs
        --skip t5_verify_rendered_png_rejects_bad_crc_trns_missing_iend_trailing_16bit_and_sips_respects_light_theme
        --skip t3_14_and_t4_07_live_store_assets_less_phi_palette_light_dark_and_zero_chrome
    )
    (cd "${WORKTREE_DIR}" \
        && cargo clippy --all-targets --all-features -- -D warnings \
        && cargo fmt -p selfware-web -- --check \
        && cargo clippy -p selfware-web --all-targets -- -D warnings \
        && cargo test -p selfware-web </dev/null \
        && cargo clippy -p selfware-mobile --all-targets -- -D warnings \
        && cargo test -p selfware-mobile --lib "${MOBILE_NON_PIL_TEST_ARGS[@]}" </dev/null \
        && cargo test -p selfware-mobile --test e2e_substrate_suite </dev/null -- "${MOBILE_PIL_STORE_ASSET_SKIPS[@]}")
else
    echo "ERROR: Python Pillow (PIL) is required for 'cargo test -p selfware-mobile --tests' store-asset PNG verification (mirroring .github/workflows/mobile-ci.yml). Activate a virtualenv with Pillow ('python3 -m venv .venv && .venv/bin/pip install pillow') or set SW_ALLOW_INCOMPLETE_PARITY=1 for partial local dev" >&2
    exit 1
fi

echo "3. cargo doc --no-deps --features extras (RUSTDOCFLAGS=-D warnings)..."
(cd "${WORKTREE_DIR}" && RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --features extras)
echo "   cargo doc OK"

echo "4. cargo test --no-default-features (corpus gate skipped, as in CI) </dev/null..."
(cd "${WORKTREE_DIR}" \
    && cargo test --no-default-features -- --skip redteam_corpus_respects_gate_expectations </dev/null)
echo "   cargo test --no-default-features OK"

echo "5. red-team corpus gate (cargo test --test redteam_gate_test) </dev/null..."
(cd "${WORKTREE_DIR}" && cargo test --test redteam_gate_test </dev/null)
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

echo "8. Zed extension clippy + unit tests (zed-extension/Cargo.toml)..."
(cd "${WORKTREE_DIR}" \
    && CARGO_TARGET_DIR="${CARGO_TARGET_DIR}/zed-extension" \
       cargo clippy --manifest-path zed-extension/Cargo.toml --all-targets -- -D warnings </dev/null \
    && CARGO_TARGET_DIR="${CARGO_TARGET_DIR}/zed-extension" \
       cargo test --manifest-path zed-extension/Cargo.toml </dev/null)
if grep -qx wasm32-wasip1 < <(rustup target list --installed 2>/dev/null || true); then
    (cd "${WORKTREE_DIR}" \
        && CARGO_TARGET_DIR="${CARGO_TARGET_DIR}/zed-extension" \
           cargo clippy --manifest-path zed-extension/Cargo.toml --target wasm32-wasip1 -- -D warnings </dev/null)
    echo "   Zed extension clippy (host + wasm32-wasip1) + unit tests OK"
elif [[ "${ALLOW_INCOMPLETE_PARITY}" == "1" ]]; then
    SKIPPED_CHECKS+=("zed-extension:wasm32-wasip1")
    echo "   WARNING: Zed extension wasm32-wasip1 check skipped (SW_ALLOW_INCOMPLETE_PARITY=1; target wasm32-wasip1 not installed)" >&2
else
    echo "ERROR: rustup target wasm32-wasip1 is not installed (run 'rustup target add wasm32-wasip1', or set SW_ALLOW_INCOMPLETE_PARITY=1 for partial local dev)" >&2
    exit 1
fi

echo "8b. VS Code extension TypeScript build + unit tests (vscode-selfware)..."
if [[ ! -e "${WORKTREE_DIR}/vscode-selfware/node_modules" && -d "${REPO_ROOT}/vscode-selfware/node_modules" ]]; then
    ln -s "${REPO_ROOT}/vscode-selfware/node_modules" "${WORKTREE_DIR}/vscode-selfware/node_modules"
fi
if [[ "${CI:-}" == "true" || "${CI:-}" == "1" ]]; then
    (cd "${WORKTREE_DIR}/vscode-selfware" \
        && if [ -f package-lock.json ]; then npm ci; else npm install --no-package-lock --no-audit --no-fund; fi \
        && npm test)
    echo "   vscode-selfware (CI npm install + npm test) OK"
elif [[ -x "${WORKTREE_DIR}/vscode-selfware/node_modules/.bin/tsc" ]] || command -v tsc >/dev/null 2>&1; then
    (cd "${WORKTREE_DIR}/vscode-selfware" && npm test)
    echo "   vscode-selfware npm test OK"
elif [[ "${ALLOW_INCOMPLETE_PARITY}" == "1" ]]; then
    SKIPPED_CHECKS+=("vscode-selfware:npm-test")
    echo "   WARNING: vscode-selfware skipped (SW_ALLOW_INCOMPLETE_PARITY=1; tsc / vscode-selfware/node_modules not installed)" >&2
else
    echo "ERROR: vscode-selfware TypeScript dependencies are not installed (run 'cd vscode-selfware && npm ci' or set CI=true, or set SW_ALLOW_INCOMPLETE_PARITY=1 for partial local dev)" >&2
    exit 1
fi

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
grep -Fq "Workspace Graph:" <<< "${GRAPH_OUT}"
grep -Fq "Focus: double_val" <<< "${GRAPH_OUT}"
if grep -Fq "(no matching nodes found)" <<< "${GRAPH_OUT}"; then
    echo "Expected --focus double_val to match helper::double_val" >&2
    exit 1
fi
grep -Fq '```mermaid' <<< "${GRAPH_OUT}"
GRAPH_JSON_MD="$(cd "${WORKTREE_DIR}" \
    && RUST_LOG=error NO_COLOR=1 cargo run -q --no-default-features --bin selfware -- \
       --quiet --no-color --ascii graph "${GRAPH_SMOKE_DIR}" --format json --max-nodes 40 </dev/null)"
grep -Fq '```json' <<< "${GRAPH_JSON_MD}"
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

echo ""
echo "============================================================"
if [[ "${#SKIPPED_CHECKS[@]}" -gt 0 ]]; then
    echo " INCOMPLETE (SKIPPED: ${SKIPPED_CHECKS[*]}): ${TARGET_DESC} skipped required CI-parity checks"
    echo "============================================================"
    if [[ "${ALLOW_INCOMPLETE_PARITY}" != "1" ]]; then
        exit 1
    fi
else
    echo " PASS: ${TARGET_DESC} passes the CI-parity checks"
    echo "============================================================"
fi
