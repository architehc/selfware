#!/usr/bin/env bash
# Selfware deterministic disk-space guard & build/temp artifact garbage collector.
#
# Prevents unbounded growth in:
#   1. `target/{debug,release}/deps/*.rcgu.o` & `*.dSYM` (unpacked split-debuginfo)
#   2. `target/debug/deps/lib*-<hash>.{rlib,rmeta}` multi-feature hash accumulation
#      and removed-crate orphans
#   3. `target/debug/deps/<test>-<hash>` linked test executables (`200-500 MiB` each)
#   4. `target/{package,doc}` ephemeral packaging/rustdoc trees
#   5. `$TMPDIR/selfware-test-*` and `$TMPDIR/selfware-ci-parity-*` dead-PID temp dirs
#
# Subcommands:
#   scripts/disk_guard.sh status [TARGET_DIR] [--json]
#   scripts/disk_guard.sh sweep  [TARGET_DIR] [--keep-hashes N] [--max-age-days D] [--drop-test-bins] [--dry-run]
#   scripts/disk_guard.sh check  [TARGET_DIR] [--min-free-mb M] [--proactive-sweep-mb P]

set -euo pipefail

THIS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${THIS_DIR}/.." && pwd)"

exec python3 - "${REPO_ROOT}" "$@" <<'PY'
from __future__ import annotations

import errno
import json
import os
import re
import shutil
import stat
import sys
import tempfile
import time
from collections import defaultdict
from pathlib import Path

HASHED_LIB_RE = re.compile(r"^(lib[A-Za-z0-9_]+)-([0-9a-f]{16})\.(rlib|rmeta|d)$")
HASHED_BIN_RE = re.compile(r"^([A-Za-z0-9_]+)-([0-9a-f]{16})$")
TEST_TEMP_PREFIXES = (
    "selfware-test-session-logs-",
    "selfware-test-state-",
    "selfware-test-learning-",
    "selfware-unit-checkpoints-",
    "selfware-ci-parity-",
)


def measure_free_mb(path: Path) -> int:
    probe = path
    while not probe.exists() and probe.parent != probe:
        probe = probe.parent
    st = os.statvfs(str(probe))
    return (st.f_bavail * st.f_frsize) // (1024 * 1024)


def pid_is_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
        return True
    except OSError as exc:
        return exc.errno == errno.EPERM


def is_within_resolved_root(candidate_real: Path, root_real: Path) -> bool:
    return candidate_real == root_real or root_real in candidate_real.parents


def dir_size_bytes(path: Path) -> int:
    if not os.path.lexists(str(path)):
        return 0
    try:
        st = path.lstat()
    except OSError:
        return 0
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
        return st.st_size
    total = 0
    for root, dirs, files in os.walk(path, followlinks=False):
        # Also count symlink entries stored inside `dirs` without descending into them.
        for dname in list(dirs):
            dpath = os.path.join(root, dname)
            try:
                dst = os.lstat(dpath)
                if stat.S_ISLNK(dst.st_mode):
                    total += dst.st_size
            except OSError:
                pass
        for fname in files:
            fpath = os.path.join(root, fname)
            try:
                total += os.lstat(fpath).st_size
            except OSError:
                pass
    return total


def remove_entry(
    path: Path,
    dry_run: bool,
    errors: list[str] | None = None,
    allowed_root_real: Path | None = None,
) -> int:
    err_sink = errors if errors is not None else []
    if not os.path.lexists(str(path)):
        return 0
    try:
        st = path.lstat()
    except OSError as exc:
        err_sink.append(f"{path}: {exc}")
        return 0

    is_link = stat.S_ISLNK(st.st_mode)
    if allowed_root_real is not None:
        parent_real = Path(os.path.realpath(str(path.parent)))
        if not is_within_resolved_root(parent_real, allowed_root_real):
            err_sink.append(
                f"{path}: refusing deletion outside target root ({parent_real} not under {allowed_root_real})"
            )
            return 0
        if not is_link:
            entry_real = Path(os.path.realpath(str(path)))
            if not is_within_resolved_root(entry_real, allowed_root_real):
                err_sink.append(
                    f"{path}: refusing deletion resolving outside target root ({entry_real} not under {allowed_root_real})"
                )
                return 0

    before = dir_size_bytes(path)
    if dry_run:
        return before

    pre_err_count = len(err_sink)
    if is_link or not stat.S_ISDIR(st.st_mode):
        try:
            path.unlink()
        except FileNotFoundError:
            pass
        except OSError as exc:
            err_sink.append(f"{path}: {exc}")
    else:
        def _on_rm_error(_func, failed_path, exc_info):
            err_val = exc_info[1]
            if isinstance(err_val, FileNotFoundError):
                return
            err_sink.append(f"{failed_path}: {err_val}")

        shutil.rmtree(path, ignore_errors=False, onerror=_on_rm_error)

    still_exists = os.path.lexists(str(path))
    if still_exists:
        if len(err_sink) == pre_err_count:
            err_sink.append(f"{path}: entry still exists after removal")
        after = dir_size_bytes(path)
        return max(0, before - after)
    return before


def iter_stale_temp_dirs(temp_root: Path, min_age_secs: float = 3600.0):
    if temp_root.is_symlink() or not temp_root.is_dir():
        return
    temp_root_real = Path(os.path.realpath(str(temp_root)))
    now = time.time()
    my_pid = os.getpid()
    try:
        entries = list(temp_root.iterdir())
    except OSError:
        return
    for entry in entries:
        name = entry.name
        matched_prefix = next((p for p in TEST_TEMP_PREFIXES if name.startswith(p)), None)
        if matched_prefix is None:
            continue
        suffix = name[len(matched_prefix):]
        m_pid = re.match(r"^(\d+)(?:$|[-_])", suffix)
        if m_pid:
            pid = int(m_pid.group(1))
            if pid == my_pid or pid_is_alive(pid):
                continue
        try:
            st = entry.lstat()
        except OSError:
            continue
        if not stat.S_ISLNK(st.st_mode):
            entry_real = Path(os.path.realpath(str(entry)))
            if not is_within_resolved_root(entry_real, temp_root_real):
                continue
        mtime = st.st_mtime
        # Dead-PID test dirs can be swept after 5 minutes; non-PID dirs require min_age_secs.
        required_age = 300.0 if m_pid else min_age_secs
        if (now - mtime) >= required_age:
            yield entry


def _safe_target_subdir(target_dir: Path, target_real: Path, *parts: str) -> Path | None:
    cur = target_dir
    for part in parts:
        cur = cur / part
        if not os.path.lexists(str(cur)):
            return None
        try:
            st = cur.lstat()
        except OSError:
            return None
        if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
            return None
        cur_real = Path(os.path.realpath(str(cur)))
        if not is_within_resolved_root(cur_real, target_real):
            return None
    return cur


def inspect_target(target_dir: Path, temp_root: Path) -> dict:
    rcgu_files = 0
    rcgu_bytes = 0
    rlib_files = 0
    rlib_bytes = 0
    rmeta_files = 0
    rmeta_bytes = 0
    test_bins = 0
    test_bin_bytes = 0

    target_is_link = target_dir.is_symlink()
    target_real = Path(os.path.realpath(str(target_dir))) if not target_is_link else None

    if target_real is not None:
        for profile in ("debug", "release"):
            deps = _safe_target_subdir(target_dir, target_real, profile, "deps")
            if deps is None:
                continue
            try:
                entries = list(deps.iterdir())
            except OSError:
                continue
            for entry in entries:
                name = entry.name
                try:
                    st = entry.lstat()
                except OSError:
                    continue
                if stat.S_ISLNK(st.st_mode):
                    continue
                if stat.S_ISREG(st.st_mode):
                    if name.endswith(".rcgu.o"):
                        rcgu_files += 1
                        rcgu_bytes += st.st_size
                    elif name.endswith(".rlib"):
                        rlib_files += 1
                        rlib_bytes += st.st_size
                    elif name.endswith(".rmeta"):
                        rmeta_files += 1
                        rmeta_bytes += st.st_size
                    elif HASHED_BIN_RE.match(name) and (st.st_mode & 0o111):
                        test_bins += 1
                        test_bin_bytes += st.st_size

    stale_temps = list(iter_stale_temp_dirs(temp_root))
    stale_temp_bytes = sum(dir_size_bytes(p) for p in stale_temps)

    ephemeral_bytes = 0
    if target_real is not None:
        for sub in ("doc", "package"):
            sub_path = target_dir / sub
            if os.path.lexists(str(sub_path)) and not sub_path.is_symlink():
                ephemeral_bytes += dir_size_bytes(sub_path)

    return {
        "target_dir": str(target_dir),
        "free_disk_mb": measure_free_mb(target_dir),
        "target_total_bytes": 0 if target_is_link else dir_size_bytes(target_dir),
        "rcgu_files": rcgu_files,
        "rcgu_bytes": rcgu_bytes,
        "rlib_files": rlib_files,
        "rlib_bytes": rlib_bytes,
        "rmeta_files": rmeta_files,
        "rmeta_bytes": rmeta_bytes,
        "linked_test_bins": test_bins,
        "linked_test_bin_bytes": test_bin_bytes,
        "ephemeral_doc_package_bytes": ephemeral_bytes,
        "stale_temp_dirs": len(stale_temps),
        "stale_temp_bytes": stale_temp_bytes,
    }


def sweep_target(
    target_dir: Path,
    temp_root: Path,
    keep_hashes: int = 2,
    max_age_days: float = 7.0,
    drop_test_bins: bool = False,
    dry_run: bool = False,
) -> dict:
    now = time.time()
    max_age_secs = max_age_days * 86400.0
    reclaimed = 0
    counts = defaultdict(int)
    errors: list[str] = []

    if target_dir.is_symlink():
        errors.append(f"{target_dir}: refusing to sweep symlinked target directory")
        return {
            "ok": False,
            "target_dir": str(target_dir),
            "dry_run": dry_run,
            "reclaimed_bytes": 0,
            "reclaimed_mb": 0.0,
            "free_disk_mb": measure_free_mb(target_dir.parent),
            "counts": dict(counts),
            "errors": errors,
        }

    target_real = Path(os.path.realpath(str(target_dir)))

    # 1. Ephemeral target/package and target/doc (if symlink, unlink symlink in place only)
    for sub in ("package", "doc"):
        p = target_dir / sub
        if os.path.lexists(str(p)):
            reclaimed += remove_entry(p, dry_run, errors, target_real)
            counts["ephemeral_dirs"] += 1

    # 2. Sweep debug & release deps without following symlinks out of target_dir
    for profile in ("debug", "release"):
        prof_dir = target_dir / profile
        if not os.path.lexists(str(prof_dir)):
            continue
        if prof_dir.is_symlink():
            reclaimed += remove_entry(prof_dir, dry_run, errors, target_real)
            counts["unlinked_symlinks"] += 1
            continue
        if not prof_dir.is_dir():
            continue
        prof_real = Path(os.path.realpath(str(prof_dir)))
        if not is_within_resolved_root(prof_real, target_real):
            errors.append(f"{prof_dir}: resolves outside target directory ({prof_real})")
            continue

        # Unlink any symlinked cargo subtrees (`deps`, `incremental`, `build`) in place
        # rather than traversing into outside directories.
        for guarded_sub in ("incremental", "build"):
            gsub = prof_dir / guarded_sub
            if gsub.is_symlink():
                reclaimed += remove_entry(gsub, dry_run, errors, target_real)
                counts["unlinked_symlinks"] += 1

        deps = prof_dir / "deps"
        if not os.path.lexists(str(deps)):
            continue
        if deps.is_symlink():
            reclaimed += remove_entry(deps, dry_run, errors, target_real)
            counts["unlinked_symlinks"] += 1
            continue
        if not deps.is_dir():
            continue
        deps_real = Path(os.path.realpath(str(deps)))
        if not is_within_resolved_root(deps_real, target_real):
            errors.append(f"{deps}: resolves outside target directory ({deps_real})")
            continue

        lib_hashes = defaultdict(dict)  # crate_name -> {hash -> newest_mtime}
        lib_files = defaultdict(list)   # (crate_name, hash) -> [Path]
        bin_groups = defaultdict(list)  # bin_prefix -> [(mtime, hash, Path)]

        try:
            entries = list(deps.iterdir())
        except OSError as exc:
            errors.append(f"{deps}: {exc}")
            continue

        for entry in entries:
            name = entry.name
            try:
                st = entry.lstat()
            except OSError as exc:
                errors.append(f"{entry}: {exc}")
                continue

            if stat.S_ISLNK(st.st_mode):
                reclaimed += remove_entry(entry, dry_run, errors, target_real)
                counts["unlinked_symlinks"] += 1
                continue

            if name.endswith(".rcgu.o") or name.endswith(".dSYM"):
                reclaimed += remove_entry(entry, dry_run, errors, target_real)
                counts["rcgu_or_dsym"] += 1
                continue

            m_lib = HASHED_LIB_RE.match(name)
            if m_lib and profile == "debug":
                crate_name, h, _ext = m_lib.groups()
                prev = lib_hashes[crate_name].get(h, 0.0)
                if st.st_mtime > prev:
                    lib_hashes[crate_name][h] = st.st_mtime
                lib_files[(crate_name, h)].append(entry)
                continue

            m_bin = HASHED_BIN_RE.match(name)
            if m_bin and profile == "debug" and stat.S_ISREG(st.st_mode) and (st.st_mode & 0o111):
                prefix, h = m_bin.groups()
                bin_groups[prefix].append((st.st_mtime, h, entry))

        # Keep `keep_hashes` newest hashes per crate; evict older hashes & stale removed crates.
        for crate_name, hmap in lib_hashes.items():
            ranked = sorted(hmap.items(), key=lambda kv: kv[1], reverse=True)
            for idx, (h, mtime) in enumerate(ranked):
                too_many = idx >= max(keep_hashes, 1)
                too_old = (now - mtime) > max_age_secs
                if too_many or too_old:
                    for fpath in lib_files[(crate_name, h)]:
                        reclaimed += remove_entry(fpath, dry_run, errors, target_real)
                        counts["stale_libs"] += 1

        # Keep at most 1 newest linked test binary per target (or 0 with --drop-test-bins).
        keep_bins = 0 if drop_test_bins else 1
        for prefix, items in bin_groups.items():
            items.sort(key=lambda t: t[0], reverse=True)
            for _mtime, h, bpath in items[keep_bins:]:
                reclaimed += remove_entry(bpath, dry_run, errors, target_real)
                counts["stale_test_bins"] += 1
                companion_d = deps / f"{prefix}-{h}.d"
                if os.path.lexists(str(companion_d)):
                    reclaimed += remove_entry(companion_d, dry_run, errors, target_real)

    # 3. Sweep dead-PID / stale selfware temp directories in temp_root
    if not temp_root.is_symlink() and temp_root.is_dir():
        temp_root_real = Path(os.path.realpath(str(temp_root)))
        for tdir in iter_stale_temp_dirs(temp_root):
            reclaimed += remove_entry(tdir, dry_run, errors, temp_root_real)
            counts["stale_temp_dirs"] += 1

    return {
        "ok": len(errors) == 0,
        "target_dir": str(target_dir),
        "dry_run": dry_run,
        "reclaimed_bytes": reclaimed,
        "reclaimed_mb": round(reclaimed / (1024 * 1024), 2),
        "free_disk_mb": measure_free_mb(target_dir),
        "counts": dict(counts),
        "errors": errors,
    }


def parse_args(repo_root: str, argv: list[str]):
    cmd = argv[0] if argv else "status"
    rest = argv[1:]
    default_target = Path(os.environ.get("CARGO_TARGET_DIR", os.path.join(repo_root, "target")))
    target_dir = default_target
    if rest and not rest[0].startswith("--"):
        target_dir = Path(rest[0])
        rest = rest[1:]

    opts = {
        "json": False,
        "dry_run": False,
        "drop_test_bins": False,
        "keep_hashes": int(os.environ.get("SELFWARE_KEEP_TARGET_HASHES", "2")),
        "max_age_days": float(os.environ.get("SELFWARE_MAX_ARTIFACT_AGE_DAYS", "7")),
        "min_free_mb": int(os.environ.get("SELFWARE_MIN_FREE_DISK_MB", "10240")),
        "proactive_sweep_mb": int(os.environ.get("SELFWARE_PROACTIVE_SWEEP_MB", "30720")),
        "temp_root": Path(os.environ.get("SELFWARE_DISK_GUARD_TMPDIR", tempfile.gettempdir())),
    }
    i = 0
    while i < len(rest):
        arg = rest[i]
        if arg == "--json":
            opts["json"] = True
        elif arg == "--dry-run":
            opts["dry_run"] = True
        elif arg == "--drop-test-bins":
            opts["drop_test_bins"] = True
        elif arg == "--keep-hashes":
            i += 1
            opts["keep_hashes"] = int(rest[i])
        elif arg == "--max-age-days":
            i += 1
            opts["max_age_days"] = float(rest[i])
        elif arg == "--min-free-mb":
            i += 1
            opts["min_free_mb"] = int(rest[i])
        elif arg == "--proactive-sweep-mb":
            i += 1
            opts["proactive_sweep_mb"] = int(rest[i])
        elif arg == "--temp-root":
            i += 1
            opts["temp_root"] = Path(rest[i])
        else:
            raise SystemExit(f"disk_guard.sh: unknown option: {arg}")
        i += 1
    return cmd, target_dir, opts


def main() -> int:
    repo_root = sys.argv[1]
    cmd, target_dir, opts = parse_args(repo_root, sys.argv[2:])
    temp_root: Path = opts["temp_root"]

    if cmd == "status":
        info = inspect_target(target_dir, temp_root)
        if opts["json"]:
            print(json.dumps(info, indent=2))
        else:
            print(
                f"disk_guard status: free={info['free_disk_mb'] / 1024:.1f} GiB | "
                f"target={info['target_total_bytes'] / (1024 ** 3):.2f} GiB "
                f"(rcgu.o={info['rcgu_files']} [{info['rcgu_bytes'] / (1024 ** 2):.1f} MiB], "
                f"rlib={info['rlib_files']}, rmeta={info['rmeta_files']}, "
                f"test_bins={info['linked_test_bins']}, "
                f"stale_tmp={info['stale_temp_dirs']} [{info['stale_temp_bytes'] / (1024 ** 2):.1f} MiB])"
            )
        return 0

    if cmd == "sweep":
        res = sweep_target(
            target_dir,
            temp_root,
            keep_hashes=opts["keep_hashes"],
            max_age_days=opts["max_age_days"],
            drop_test_bins=opts["drop_test_bins"],
            dry_run=opts["dry_run"],
        )
        if opts["json"]:
            print(json.dumps(res, indent=2))
        else:
            mode = "dry-run" if res["dry_run"] else "reclaimed"
            print(
                f"disk_guard sweep: {mode} {res['reclaimed_mb']:.1f} MiB "
                f"(free={res['free_disk_mb'] / 1024:.1f} GiB, counts={res['counts']})"
            )
            for err in res["errors"]:
                print(f"disk_guard sweep error: {err}", file=sys.stderr)
        return 0 if res["ok"] else 1

    if cmd == "check":
        free_mb = measure_free_mb(target_dir)
        swept = None
        if free_mb < opts["proactive_sweep_mb"]:
            swept = sweep_target(
                target_dir,
                temp_root,
                keep_hashes=opts["keep_hashes"],
                max_age_days=opts["max_age_days"],
                drop_test_bins=True,
                dry_run=opts["dry_run"],
            )
            free_mb = swept["free_disk_mb"]
        sweep_ok = (swept is None) or bool(swept.get("ok", True))
        ok = (free_mb >= opts["min_free_mb"]) and sweep_ok
        payload = {
            "ok": ok,
            "free_disk_mb": free_mb,
            "min_free_mb": opts["min_free_mb"],
            "proactive_sweep_mb": opts["proactive_sweep_mb"],
            "swept": swept,
        }
        if opts["json"]:
            print(json.dumps(payload, indent=2))
        elif not sweep_ok:
            for err in (swept or {}).get("errors", []):
                print(f"STOP-THE-LINE (disk_guard sweep failed): {err}", file=sys.stderr)
        elif not ok:
            print(
                f"STOP-THE-LINE (disk_guard): only {free_mb} MiB ({free_mb / 1024:.1f} GiB) free on "
                f"{target_dir} (< required {opts['min_free_mb']} MiB). "
                f"Run 'scripts/disk_guard.sh sweep --drop-test-bins' or 'selfware guide --clean unused'.",
                file=sys.stderr,
            )
        else:
            extra = f" (auto-swept {swept['reclaimed_mb']:.1f} MiB)" if swept else ""
            print(f"disk_guard check: OK ({free_mb / 1024:.1f} GiB free >= {opts['min_free_mb'] / 1024:.1f} GiB){extra}")
        return 0 if ok else 1

    raise SystemExit(f"disk_guard.sh: unknown subcommand '{cmd}' (expected: status, sweep, check)")


if __name__ == "__main__":
    raise SystemExit(main())
PY
