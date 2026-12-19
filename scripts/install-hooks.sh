#!/bin/sh
# Install and run the unified stop-the-line pre-commit gate (AGENTS.md Rule 1).
# The git hook (.git/hooks/pre-commit) and .pre-commit-config.yaml both delegate
# directly to this script so every workspace crate (root, selfware-mobile,
# selfware-web, and zed-extension) is gated from a single canonical flow.
#
# Usage:
#   sh scripts/install-hooks.sh                  # Install .git/hooks/pre-commit
#   sh scripts/install-hooks.sh --install        # Install .git/hooks/pre-commit
#   sh scripts/install-hooks.sh --run            # Run full pre-commit gate
#   sh scripts/install-hooks.sh --step <step>    # Run one gate step (disk-guard-check|fmt|clippy|doc|test|check|disk-guard-sweep)
set -eu

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH='' cd -- "${SCRIPT_DIR}/.." && pwd)"

run_step() {
    step_name="$1"
    cd "$REPO_ROOT"
    case "$step_name" in
        disk-guard-check)
            if [ -x scripts/disk_guard.sh ]; then
                echo "pre-commit: scripts/disk_guard.sh check..."
                if ! bash scripts/disk_guard.sh check; then
                    exit 1
                fi
            fi
            ;;
        fmt)
            echo "pre-commit: cargo fmt --all -- --check (+ zed-extension)..."
            if ! cargo fmt --all -- --check >/dev/null 2>&1; then
                echo "STOP-THE-LINE: cargo fmt --all -- --check failed. Run 'cargo fmt --all' and re-stage."
                exit 1
            fi
            if ! cargo fmt --manifest-path zed-extension/Cargo.toml -- --check >/dev/null 2>&1; then
                echo "STOP-THE-LINE: zed-extension cargo fmt --check failed. Run 'cargo fmt --manifest-path zed-extension/Cargo.toml' and re-stage."
                exit 1
            fi
            ;;
        clippy)
            echo "pre-commit: cargo clippy (root + selfware-mobile + selfware-web + zed-extension)..."
            if ! cargo clippy --all-targets -- -D warnings >/dev/null 2>&1; then
                echo "STOP-THE-LINE: root cargo clippy failed. Fix warnings before committing."
                exit 1
            fi
            if ! cargo clippy -p selfware-mobile --all-targets -- -D warnings >/dev/null 2>&1; then
                echo "STOP-THE-LINE: selfware-mobile clippy failed. Fix warnings before committing."
                exit 1
            fi
            if ! cargo clippy -p selfware-web --all-targets -- -D warnings >/dev/null 2>&1; then
                echo "STOP-THE-LINE: selfware-web clippy failed. Fix warnings before committing."
                exit 1
            fi
            zed_target_dir="${CARGO_TARGET_DIR:-${REPO_ROOT}/zed-extension/target}"
            case "$zed_target_dir" in
                */zed-extension|*/zed-extension/target) ;;
                *) zed_target_dir="${zed_target_dir}/zed-extension" ;;
            esac
            if ! CARGO_TARGET_DIR="$zed_target_dir" cargo clippy --manifest-path zed-extension/Cargo.toml --all-targets -- -D warnings >/dev/null 2>&1; then
                echo "STOP-THE-LINE: zed-extension clippy failed. Fix warnings before committing."
                exit 1
            fi
            ;;
        doc)
            # Same command as the CI Documentation job. Private/broken intra-doc links
            # otherwise surface only in CI or check_ci_parity.sh.
            echo "pre-commit: cargo doc (-D warnings)..."
            if ! RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --features extras >/dev/null 2>&1; then
                echo "STOP-THE-LINE: cargo doc failed (often a private intra-doc link: use a code span)."
                echo "Rerun: RUSTDOCFLAGS=\"-D warnings\" cargo doc --no-deps --features extras"
                exit 1
            fi
            ;;
        test)
            unset GIT_INDEX_FILE GIT_DIR GIT_WORK_TREE
            echo "pre-commit: cargo test --lib..."
            if ! cargo test --lib; then
                echo "STOP-THE-LINE: cargo test --lib failed. Fix tests before committing."
                exit 1
            fi
            ;;
        check)
            echo "pre-commit: cargo check --workspace --all-targets..."
            if ! cargo check --workspace --all-targets; then
                echo "STOP-THE-LINE: cargo check --workspace --all-targets failed."
                exit 1
            fi
            ;;
        disk-guard-sweep)
            if [ -x scripts/disk_guard.sh ]; then
                echo "pre-commit: sweeping ephemeral doc/test/hash bloat..."
                bash scripts/disk_guard.sh sweep --drop-test-bins || true
            fi
            ;;
        *)
            echo "Unknown pre-commit step: $step_name" >&2
            exit 2
            ;;
    esac
}

run_all_gates() {
    # Unset git hook environment variables so child tests and git commands don't
    # inherit them.
    unset GIT_INDEX_FILE GIT_DIR GIT_WORK_TREE
    run_step disk-guard-check
    run_step fmt
    run_step clippy
    run_step doc
    run_step test
    run_step disk-guard-sweep
}

install_hook() {
    cd "$REPO_ROOT"
    git_common_dir="$(git rev-parse --git-common-dir)"
    mkdir -p "${git_common_dir}/hooks"
    hook_path="${git_common_dir}/hooks/pre-commit"
    cat > "$hook_path" <<'HOOK_EOF'
#!/bin/sh
# selfware stop-the-line gate (AGENTS.md Rule 1).
# Delegates to scripts/install-hooks.sh --run so .git/hooks/pre-commit and
# .pre-commit-config.yaml always execute the single unified workspace gate.
set -eu

REPO_TOP="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
unset GIT_INDEX_FILE GIT_DIR GIT_WORK_TREE
exec sh "${REPO_TOP}/scripts/install-hooks.sh" --run
HOOK_EOF
    chmod +x "$hook_path"
    echo "installed stop-the-line gate at $hook_path"
}

mode="${1:---install}"
case "$mode" in
    --install)
        install_hook
        ;;
    --run)
        run_all_gates
        ;;
    --step)
        if [ $# -lt 2 ] || [ -z "${2:-}" ]; then
            echo "Usage: $0 --step <disk-guard-check|fmt|clippy|doc|test|check|disk-guard-sweep>" >&2
            exit 2
        fi
        run_step "$2"
        ;;
    *)
        echo "Usage: $0 [--install | --run | --step <name>]" >&2
        exit 2
        ;;
esac
