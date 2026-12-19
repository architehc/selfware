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
# shellcheck source=../scripts/container_runtime.sh
source "$REPO_ROOT/scripts/container_runtime.sh"
DOCKERFILE="tests/Dockerfile.os-matrix"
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
            [[ $# -ge 2 && -n "$2" ]] || { echo "error: --receipt-dir requires a non-empty value" >&2; exit 2; }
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

validate_or_prepare_receipt_dir_no_symlink() {
    local mode="$1"
    local target="$2"
    if [[ -z "$target" || "$target" == "/" ]]; then
        echo "error: refusing invalid receipt directory: '$target'" >&2
        return 1
    fi
    if [[ -L "$target" ]]; then
        echo "error: refusing symlinked receipt directory: $target" >&2
        return 1
    fi
    python3 - "$mode" "$target" <<'PYEOF'
from pathlib import Path
import os, stat, sys

mode = sys.argv[1]
raw_arg = sys.argv[2]
target_dir = Path(raw_arg)
if str(target_dir) in ("", "/"):
    print(f"error: refusing invalid receipt directory: {raw_arg!r}", file=sys.stderr)
    sys.exit(1)

def is_allowed_system_firmlink(candidate: Path, is_leaf: bool) -> bool:
    if sys.platform != "darwin" or is_leaf:
        return False
    allowed = {
        "/var": ("private/var", "/private/var"),
        "/tmp": ("private/tmp", "/private/tmp"),
        "/etc": ("private/etc", "/private/etc"),
    }
    exp = allowed.get(str(candidate))
    if exp is None:
        return False
    try:
        return os.readlink(candidate) in exp
    except OSError:
        return False

def lstat_validate_private_firmlink_chain(full_parts) -> Path:
    priv_parts = ("private", *full_parts)
    priv_cur = Path("/")
    for idx, part in enumerate(priv_parts):
        priv_cur = priv_cur / part
        try:
            pst = os.lstat(priv_cur)
        except FileNotFoundError:
            if idx <= 1:
                print(
                    f"error: refusing macOS firmlink with missing /private root: {priv_cur}",
                    file=sys.stderr,
                )
                sys.exit(1)
            continue
        if stat.S_ISLNK(pst.st_mode):
            print(f"error: refusing symlinked /private directory or ancestor: {priv_cur}", file=sys.stderr)
            sys.exit(1)
        if not stat.S_ISDIR(pst.st_mode):
            print(f"error: refusing non-directory /private path or ancestor: {priv_cur}", file=sys.stderr)
            sys.exit(1)
    return priv_cur

raw_parts = target_dir.parts[1:] if target_dir.is_absolute() else target_dir.parts
for part in raw_parts:
    if part in ("", "."):
        continue
    if part == "..":
        print(f"error: refusing parent traversal '..' in receipt directory: {raw_arg!r}", file=sys.stderr)
        sys.exit(1)

if not target_dir.is_absolute():
    rel_cur = Path(".")
    for part in raw_parts:
        if part in ("", "."):
            continue
        rel_cur = rel_cur / part
        try:
            st = os.lstat(rel_cur)
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(st.st_mode):
            print(f"error: refusing symlinked receipt directory or ancestor: {rel_cur}", file=sys.stderr)
            sys.exit(1)
        if not stat.S_ISDIR(st.st_mode):
            print(f"error: refusing non-directory receipt path or ancestor: {rel_cur}", file=sys.stderr)
            sys.exit(1)

full_dir = Path(os.path.abspath(target_dir))
full_cur = Path(full_dir.anchor)
full_parts = full_dir.parts[1:]
if not full_parts:
    print(f"error: refusing root receipt directory: {full_dir}", file=sys.stderr)
    sys.exit(1)

canonical_dir = full_dir
for idx, part in enumerate(full_parts):
    full_cur = full_cur / part
    is_leaf = idx == len(full_parts) - 1
    try:
        st = os.lstat(full_cur)
    except FileNotFoundError:
        continue
    if stat.S_ISLNK(st.st_mode):
        if not is_allowed_system_firmlink(full_cur, is_leaf) or idx != 0:
            print(f"error: refusing symlinked receipt directory or ancestor: {full_cur}", file=sys.stderr)
            sys.exit(1)
        canonical_dir = lstat_validate_private_firmlink_chain(full_parts)
        break
    elif not stat.S_ISDIR(st.st_mode):
        print(f"error: refusing non-directory receipt path or ancestor: {full_cur}", file=sys.stderr)
        sys.exit(1)

if mode == "validate":
    sys.exit(0)

create_missing = mode == "prepare_chmod"
dir_flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0) | getattr(os, "O_NOFOLLOW", 0)
cur_fd = os.open(canonical_dir.anchor or "/", dir_flags)
walked = Path(canonical_dir.anchor or "/")
try:
    root_fst = os.fstat(cur_fd)
    if stat.S_ISLNK(root_fst.st_mode) or not stat.S_ISDIR(root_fst.st_mode):
        raise OSError(f"invalid root directory fd for {canonical_dir}")
    for part in canonical_dir.parts[1:]:
        if part in ("", "."):
            continue
        if part == "..":
            raise OSError(f"unsafe '..' component in {canonical_dir}")
        walked = walked / part
        try:
            child_st = os.stat(part, dir_fd=cur_fd, follow_symlinks=False)
        except FileNotFoundError:
            if not create_missing:
                raise
            try:
                os.mkdir(part, 0o755, dir_fd=cur_fd)
            except FileExistsError:
                pass
            child_st = os.stat(part, dir_fd=cur_fd, follow_symlinks=False)
        if stat.S_ISLNK(child_st.st_mode) or not stat.S_ISDIR(child_st.st_mode):
            raise OSError(f"refusing symlink or non-directory component: {walked}")
        next_fd = os.open(part, dir_flags, dir_fd=cur_fd)
        try:
            next_fst = os.fstat(next_fd)
            if stat.S_ISLNK(next_fst.st_mode) or not stat.S_ISDIR(next_fst.st_mode):
                raise OSError(f"opened component is not a real directory: {walked}")
            if (next_fst.st_dev, next_fst.st_ino) != (child_st.st_dev, child_st.st_ino):
                raise OSError(f"directory component changed during walk (TOCTOU): {walked}")
        except Exception:
            os.close(next_fd)
            raise
        os.close(cur_fd)
        cur_fd = next_fd
    os.fchmod(cur_fd, 0o777)
    print(str(canonical_dir))
finally:
    os.close(cur_fd)
PYEOF
}

validate_receipt_dir_no_symlink() {
    validate_or_prepare_receipt_dir_no_symlink validate "$1" >/dev/null
}

chmod_receipt_dir_nofollow() {
    validate_or_prepare_receipt_dir_no_symlink chmod_only "$1" >/dev/null
}

unlink_receipt_file_nofollow() {
    local dir_path="$1"
    local file_name="$2"
    python3 - "$dir_path" "$file_name" <<'PYEOF'
import os, stat, sys
dir_flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0) | getattr(os, "O_NOFOLLOW", 0)
dfd = os.open(sys.argv[1], dir_flags)
try:
    try:
        st = os.stat(sys.argv[2], dir_fd=dfd, follow_symlinks=False)
    except FileNotFoundError:
        sys.exit(0)
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode) or st.st_nlink != 1:
        raise OSError(f"refusing to unlink non-regular or hardlinked receipt file: {sys.argv[1]}/{sys.argv[2]}")
    os.unlink(sys.argv[2], dir_fd=dfd)
finally:
    os.close(dfd)
PYEOF
}

read_receipt_row_nofollow() {
    local status_prefix="$1"
    local dir_path="$2"
    local file_name="$3"
    python3 - "$status_prefix" "$dir_path" "$file_name" <<'PYEOF'
import json, os, stat, sys
prefix, dir_path, file_name = sys.argv[1:4]
dir_flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0) | getattr(os, "O_NOFOLLOW", 0)
dfd = os.open(dir_path, dir_flags)
try:
    st = os.stat(file_name, dir_fd=dfd, follow_symlinks=False)
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode) or st.st_nlink != 1:
        raise OSError(f"refusing symlink or hardlinked receipt file: {dir_path}/{file_name}")
    ffd = os.open(file_name, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0), dir_fd=dfd)
    try:
        with os.fdopen(ffd, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except Exception:
        try:
            os.close(ffd)
        except OSError:
            pass
        raise
finally:
    os.close(dfd)
libc = data["binary_linkage"]["libc_family"]
s = data["summary"]
print(f"{prefix}|{libc}|{s['passed']}/{s['total']}|{s['duration_ms']}ms")
PYEOF
}

if [[ -n "$RECEIPT_DIR" ]]; then
    while [[ "$RECEIPT_DIR" != "/" && "$RECEIPT_DIR" == */ ]]; do
        RECEIPT_DIR="${RECEIPT_DIR%/}"
    done
    validate_receipt_dir_no_symlink "$RECEIPT_DIR"
fi

if [[ -x "$REPO_ROOT/scripts/disk_guard.sh" ]]; then
    bash "$REPO_ROOT/scripts/disk_guard.sh" check "$REPO_ROOT/target"
fi

resolve_host_build_context_provenance
CONTAINER_RUNTIME="$(detect_container_runtime)"

CLEANUP_RECEIPTS=0
if [[ -z "$RECEIPT_DIR" ]]; then
    RECEIPT_DIR="$(mktemp -d "${TMPDIR:-/tmp}/selfware-os-matrix.XXXXXX")"
    CLEANUP_RECEIPTS=1
    RECEIPT_DIR="$(validate_or_prepare_receipt_dir_no_symlink chmod_only "$RECEIPT_DIR")"
else
    RECEIPT_DIR="$(validate_or_prepare_receipt_dir_no_symlink prepare_chmod "$RECEIPT_DIR")"
fi
if [[ -L "$RECEIPT_DIR" || ! -d "$RECEIPT_DIR" ]]; then
    echo "error: receipt directory is a symlink or not a real directory: $RECEIPT_DIR" >&2
    exit 1
fi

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

FORMAT_ARGS=()
if container_is_podman "$CONTAINER_RUNTIME"; then
    FORMAT_ARGS=("--format" "docker")
fi

RUN_ARGS=()
if container_is_rootless_podman "$CONTAINER_RUNTIME"; then
    RUN_ARGS+=("--userns=keep-id")
fi

MOUNT_OPT=""
if container_selinux_enforcing; then
    MOUNT_OPT=":Z"
fi

echo "==========================================================="
echo "  Selfware Multi-OS Container CLI & PTY Chat Matrix"
echo "==========================================================="
echo "  Repo root:   $REPO_ROOT"
echo "  Runtime:     $CONTAINER_RUNTIME"
echo "  Dockerfile:  $DOCKERFILE"
echo "  Git SHA:     $SELFWARE_GIT_SHA"
if [[ -n "$SELFWARE_BUILD_CONTEXT_SHA256" ]]; then
    echo "  Context:     ${SELFWARE_BUILD_CONTEXT_SHA256:0:12} (dirty=$SELFWARE_BUILD_CONTEXT_DIRTY)"
fi
echo "  OS targets:  ${SELECTED_TARGETS[*]}"
if [[ -n "$DOCKER_PLATFORM" ]]; then
    echo "  Platform:    $DOCKER_PLATFORM"
fi
echo ""

MATRIX_FAILURES=0
SUMMARY_ROWS=()

PROVENANCE_BUILD_ARGS=(--build-arg "SELFWARE_GIT_SHA=$SELFWARE_GIT_SHA")
if grep -q "SELFWARE_BUILD_CONTEXT_DIRTY" "$REPO_ROOT/$DOCKERFILE" 2>/dev/null; then
    PROVENANCE_BUILD_ARGS+=(
        --build-arg "SELFWARE_BUILD_CONTEXT_DIRTY=$SELFWARE_BUILD_CONTEXT_DIRTY"
        --build-arg "SELFWARE_BUILD_CONTEXT_SHA256=$SELFWARE_BUILD_CONTEXT_SHA256"
    )
fi

for target in "${SELECTED_TARGETS[@]}"; do
    image_tag="selfware-os-matrix:${target}"
    receipt_file="${RECEIPT_DIR}/${target}.json"

    echo "-----------------------------------------------------------"
    echo ">>> [${target}] Building image (${image_tag})..."
    echo "-----------------------------------------------------------"
    if ! "$CONTAINER_RUNTIME" build \
        "${FORMAT_ARGS[@]+"${FORMAT_ARGS[@]}"}" \
        "${PLATFORM_ARGS[@]+"${PLATFORM_ARGS[@]}"}" \
        -f "$REPO_ROOT/$DOCKERFILE" \
        --target "$target" \
        -t "$image_tag" \
        "${PROVENANCE_BUILD_ARGS[@]}" \
        "${EXTRA_BUILD_ARGS[@]+"${EXTRA_BUILD_ARGS[@]}"}" \
        "$REPO_ROOT"; then
        echo "  [FAIL] ${target}: ${CONTAINER_RUNTIME} build failed"
        SUMMARY_ROWS+=("FAIL|${target}|build-failed|-|-")
        MATRIX_FAILURES=$((MATRIX_FAILURES + 1))
        continue
    fi

    echo ""
    echo ">>> [${target}] Running CLI, MCP, Headless & PTY Chat E2E..."
    unlink_receipt_file_nofollow "$RECEIPT_DIR" "${target}.json"
    if "$CONTAINER_RUNTIME" run --rm \
        "${RUN_ARGS[@]+"${RUN_ARGS[@]}"}" \
        "${PLATFORM_ARGS[@]+"${PLATFORM_ARGS[@]}"}" \
        -e "SELFWARE_EXPECTED_GIT_SHA=$SELFWARE_GIT_SHA" \
        -v "${RECEIPT_DIR}:/receipts${MOUNT_OPT}" \
        "$image_tag" \
        --json-out "/receipts/${target}.json"; then
        row_info="$(read_receipt_row_nofollow "PASS" "$RECEIPT_DIR" "${target}.json")"
        SUMMARY_ROWS+=("${target}|${row_info}")
    else
        if [[ -s "$receipt_file" && ! -L "$receipt_file" ]]; then
            row_info="$(read_receipt_row_nofollow "FAIL" "$RECEIPT_DIR" "${target}.json")"
            SUMMARY_ROWS+=("${target}|${row_info}")
        else
            SUMMARY_ROWS+=("${target}|FAIL|unknown|0/0|-")
        fi
        MATRIX_FAILURES=$((MATRIX_FAILURES + 1))
    fi

    # Remove the ephemeral OS runtime image immediately after container exit so
    # multi-distro runs do not accumulate ~1.6 GB of tagged images on disk.
    if [[ "$KEEP_IMAGES" -eq 0 ]]; then
        "$CONTAINER_RUNTIME" image rm -f "$image_tag" >/dev/null 2>&1 || true
    fi
    echo ""
done

if [[ "$KEEP_IMAGES" -eq 0 ]]; then
    echo ">>> Capping ${CONTAINER_RUNTIME} build cache to ${DOCKER_CACHE_CAP}..."
    container_prune_build_cache "$CONTAINER_RUNTIME" "$DOCKER_CACHE_CAP"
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
