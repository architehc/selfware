import json
import os
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
DISK_GUARD = REPO_ROOT / "scripts" / "disk_guard.sh"


class DiskGuardScriptTests(unittest.TestCase):
    def _run_guard(self, *args: str, check: bool = True) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["bash", str(DISK_GUARD), *args],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            check=check,
        )

    def test_sweep_prunes_rcgu_old_hashes_test_bins_and_dead_temp_dirs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "target"
            deps = target / "debug" / "deps"
            deps.mkdir(parents=True)
            (target / "doc").mkdir()
            (target / "doc" / "index.html").write_bytes(b"x" * 4096)
            (target / "package").mkdir()
            (target / "package" / "pkg.crate").write_bytes(b"y" * 4096)

            # 1. Unpacked .rcgu.o object file -> must be removed
            rcgu = deps / "selfware-a218a2f94ecc34cf.cgu.00.rcgu.o"
            rcgu.write_bytes(b"o" * 8192)

            # 2. Three hashes of libfoo -> keep 2 newest, remove oldest
            now = time.time()
            hashes = [
                ("0000000000000001", now - 300),
                ("0000000000000002", now - 200),
                ("0000000000000003", now - 100),
            ]
            for h, mtime in hashes:
                for ext in ("rlib", "rmeta", "d"):
                    p = deps / f"libfoo-{h}.{ext}"
                    p.write_bytes(b"L" * 2048)
                    os.utime(p, (mtime, mtime))

            # 3. Removed dependency untouched for >7 days -> must be removed even if single hash
            stale_dep = deps / "libllmfit_core-593202317fed5793.rlib"
            stale_dep.write_bytes(b"S" * 4096)
            old_ts = now - (10 * 86400)
            os.utime(stale_dep, (old_ts, old_ts))

            # 4. Two linked test executables -> keep 0 when --drop-test-bins is passed
            for idx, h in enumerate(("1111111111111111", "2222222222222222")):
                bpath = deps / f"selfware-{h}"
                bpath.write_bytes(b"\x7fELF" + b"B" * 4096)
                bpath.chmod(0o755)
                ts = now - (50 - idx * 10)
                os.utime(bpath, (ts, ts))

            # 5. Stale dead-PID test temp dir vs live current-PID temp dir
            fake_tmp = root / "tmp"
            fake_tmp.mkdir()
            dead_dir = fake_tmp / "selfware-test-session-logs-99999999"
            dead_dir.mkdir()
            (dead_dir / "s.jsonl").write_bytes(b"{}\n" * 256)
            stale_tmp_ts = now - 600
            os.utime(dead_dir, (stale_tmp_ts, stale_tmp_ts))

            live_dir = fake_tmp / f"selfware-test-session-logs-{os.getpid()}"
            live_dir.mkdir()
            (live_dir / "live.jsonl").write_bytes(b"{}\n")
            os.utime(live_dir, (stale_tmp_ts, stale_tmp_ts))

            res = self._run_guard(
                "sweep",
                str(target),
                "--keep-hashes",
                "2",
                "--max-age-days",
                "7",
                "--drop-test-bins",
                "--temp-root",
                str(fake_tmp),
                "--json",
            )
            payload = json.loads(res.stdout)
            self.assertGreater(payload["reclaimed_bytes"], 20_000)

            self.assertFalse((target / "doc").exists())
            self.assertFalse((target / "package").exists())
            self.assertFalse(rcgu.exists())
            self.assertFalse(stale_dep.exists())
            self.assertFalse((deps / "libfoo-0000000000000001.rlib").exists())
            self.assertTrue((deps / "libfoo-0000000000000002.rlib").exists())
            self.assertTrue((deps / "libfoo-0000000000000003.rlib").exists())
            self.assertFalse((deps / "selfware-1111111111111111").exists())
            self.assertFalse((deps / "selfware-2222222222222222").exists())
            self.assertFalse(dead_dir.exists())
            self.assertTrue(live_dir.exists())

    def test_check_fails_closed_when_min_free_exceeds_filesystem(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            res = self._run_guard(
                "check",
                tmp,
                "--min-free-mb",
                "999999999",
                "--proactive-sweep-mb",
                "0",
                "--temp-root",
                tmp,
                check=False,
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("STOP-THE-LINE (disk_guard)", res.stderr)

    def test_sweep_never_follows_symlinks_out_of_target(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            outside = root / "outside_precious"
            outside.mkdir()
            outside_rcgu = outside / "precious-0123456789abcdef.rcgu.o"
            outside_rcgu.write_bytes(b"KEEP" * 1024)
            outside_dsym = outside / "precious.dSYM"
            outside_dsym.mkdir()
            (outside_dsym / "Contents").write_bytes(b"KEEP_DSYM" * 512)
            outside_doc = root / "outside_docs"
            outside_doc.mkdir()
            outside_doc_file = outside_doc / "important.html"
            outside_doc_file.write_bytes(b"DOC" * 1024)

            # Case 1: `target/debug/deps`, `target/release`, `target/doc`, and `target/debug/incremental`
            # are symlinks to directories outside `target/`.
            target = root / "target"
            (target / "debug").mkdir(parents=True)
            (target / "debug" / "deps").symlink_to(outside)
            (target / "debug" / "incremental").symlink_to(outside)
            (target / "release").symlink_to(outside)
            (target / "doc").symlink_to(outside_doc)

            res = self._run_guard(
                "sweep",
                str(target),
                "--drop-test-bins",
                "--temp-root",
                str(root / "empty_tmp"),
                "--json",
            )
            payload = json.loads(res.stdout)
            self.assertTrue(payload["ok"], payload)
            # Symlinks inside target/ are unlinked in place, while every outside file stays intact!
            self.assertFalse((target / "debug" / "deps").is_symlink())
            self.assertFalse((target / "debug" / "incremental").is_symlink())
            self.assertFalse((target / "release").is_symlink())
            self.assertFalse((target / "doc").is_symlink())
            self.assertTrue(outside_rcgu.is_file())
            self.assertTrue((outside_dsym / "Contents").is_file())
            self.assertTrue(outside_doc_file.is_file())

            # Case 2: `target` itself is a symlink -> sweep refuses and exits non-zero.
            target_link = root / "target_link"
            target_link.symlink_to(outside)
            bad = self._run_guard(
                "sweep",
                str(target_link),
                "--temp-root",
                str(root / "empty_tmp"),
                "--json",
                check=False,
            )
            self.assertNotEqual(bad.returncode, 0)
            bad_payload = json.loads(bad.stdout)
            self.assertFalse(bad_payload["ok"])
            self.assertTrue(outside_rcgu.is_file())

    def test_partial_rmtree_failure_reports_actual_freed_bytes_and_exits_nonzero(self) -> None:
        if hasattr(os, "geteuid") and os.geteuid() == 0:
            self.skipTest("chmod 0o500 does not block deletion as root")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "target"
            doc_dir = target / "doc"
            locked_sub = doc_dir / "locked_sub"
            unlocked_sub = doc_dir / "unlocked_sub"
            locked_sub.mkdir(parents=True)
            unlocked_sub.mkdir(parents=True)

            deletable = unlocked_sub / "deletable.html"
            deletable.write_bytes(b"A" * 16_384)
            protected = locked_sub / "protected.html"
            protected.write_bytes(b"B" * 32_768)

            # Removing write permission on `locked_sub` blocks unlinking `protected` while
            # allowing `unlocked_sub/deletable.html` to be deleted (partial rmtree!).
            locked_sub.chmod(0o500)
            try:
                res = self._run_guard(
                    "sweep",
                    str(target),
                    "--temp-root",
                    str(root / "empty_tmp"),
                    "--json",
                    check=False,
                )
                self.assertNotEqual(res.returncode, 0, res.stdout + res.stderr)
                payload = json.loads(res.stdout)
                self.assertFalse(payload["ok"])
                self.assertGreater(len(payload["errors"]), 0)
                # Must report ONLY bytes actually freed (~16 KiB), NEVER pre-delete ~49 KiB!
                self.assertGreaterEqual(payload["reclaimed_bytes"], 16_384)
                self.assertLess(payload["reclaimed_bytes"], 24_000)
                self.assertTrue(protected.is_file())
                self.assertFalse(deletable.exists())

                # `check` triggering proactive sweep must also fail closed when deletion errors occur.
                chk = self._run_guard(
                    "check",
                    str(target),
                    "--min-free-mb",
                    "1",
                    "--proactive-sweep-mb",
                    "999999999",
                    "--temp-root",
                    str(root / "empty_tmp"),
                    check=False,
                )
                self.assertNotEqual(chk.returncode, 0, chk.stdout + chk.stderr)
            finally:
                locked_sub.chmod(0o700)


if __name__ == "__main__":
    unittest.main()
