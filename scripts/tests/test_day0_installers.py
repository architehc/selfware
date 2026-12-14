"""Stdlib-only unit and hermetic integration tests for M3_INSTALL Day-0 installers."""

from __future__ import annotations

import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import threading
import unittest
import zipfile


REPO_ROOT = Path(__file__).resolve().parents[2]
INSTALL_SH = REPO_ROOT / "scripts" / "install.sh"
INSTALL_PS1 = REPO_ROOT / "scripts" / "install.ps1"
GETTING_STARTED_MD = REPO_ROOT / "docs" / "getting-started.md"
MODEL_FILENAME = "functiongemma-270m-it-UD-Q6_K_XL.gguf"


def _write_exec(path: Path, body: str) -> None:
    path.write_text(body, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def _make_uname_stub_dir(tmp_dir: Path, sysname: str, machine: str) -> Path:
    stub_dir = tmp_dir / "stubs"
    stub_dir.mkdir(parents=True, exist_ok=True)
    _write_exec(
        stub_dir / "uname",
        (
            "#!/usr/bin/env bash\n"
            'case "${1:-}" in\n'
            f'  -s) printf "%s\\n" "{sysname}" ;;\n'
            f'  -m) printf "%s\\n" "{machine}" ;;\n'
            f'  *) printf "%s\\n" "{sysname}" ;;\n'
            "esac\n"
        ),
    )
    return stub_dir


def _make_no_python_path(tmp_dir: Path, extra_dirs: list[Path]) -> str:
    """Build a PATH containing system POSIX utilities without any python/python3 binary."""
    no_py_dir = tmp_dir / "no_py_bin"
    no_py_dir.mkdir(parents=True, exist_ok=True)
    for path_entry in os.environ.get("PATH", "").split(os.pathsep):
        if not path_entry:
            continue
        src_dir = Path(path_entry)
        if not src_dir.is_dir():
            continue
        try:
            children = list(src_dir.iterdir())
        except OSError:
            continue
        for child in children:
            if child.name == "python" or child.name.startswith("python3"):
                continue
            dest = no_py_dir / child.name
            if not dest.exists():
                try:
                    dest.symlink_to(child)
                except OSError:
                    pass
    return os.pathsep.join([*(str(d) for d in extra_dirs), str(no_py_dir)])


def _build_mock_tar_gz(marker: str = "linux-mock", readme_text: bytes = b"# Selfware\n") -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        files = {
            "selfware": (
                f"#!/bin/sh\necho \"selfware {marker}:$0:$*\"\n".encode("utf-8"),
                0o755,
            ),
            "bin/llama-server": (b"#!/bin/sh\necho llama-server\n", 0o755),
            f"models/{MODEL_FILENAME}": (b"GGUF-MOCK-WEIGHTS", 0o644),
            "README.md": (readme_text, 0o644),
            "selfware.example.toml": (b'endpoint = "http://localhost:8787/v1"\n', 0o644),
        }
        for name, (data, mode) in files.items():
            info = tarfile.TarInfo(name=name)
            info.size = len(data)
            info.mode = mode
            tf.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def _build_mock_zip(marker: str = "macos-mock") -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        files = {
            "selfware": (
                f"#!/bin/sh\necho \"selfware {marker}:$0:$*\"\n".encode("utf-8"),
                0o755,
            ),
            "bin/llama-server": (b"#!/bin/sh\necho llama-server\n", 0o755),
            f"models/{MODEL_FILENAME}": (b"GGUF-MOCK-WEIGHTS", 0o644),
            "README.md": (b"# Selfware\n", 0o644),
            "selfware.example.toml": (b'endpoint = "http://localhost:8787/v1"\n', 0o644),
        }
        for name, (data, mode) in files.items():
            info = zipfile.ZipInfo(name)
            info.external_attr = (mode & 0xFFFF) << 16
            zf.writestr(info, data)
    return buf.getvalue()


class _MockReleaseServer:
    def __init__(self, routes: dict[str, tuple[int, bytes, str]]) -> None:
        self.routes = routes
        self._server: ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None

    @property
    def base_url(self) -> str:
        assert self._server is not None
        host, port = self._server.server_address
        return f"http://{host}:{port}"

    def __enter__(self) -> "_MockReleaseServer":
        routes = self.routes

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                entry = routes.get(self.path)
                if entry is None:
                    self.send_response(404)
                    self.end_headers()
                    return
                status, body, content_type = entry
                self.send_response(status)
                self.send_header("Content-Type", content_type)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format: str, *args: object) -> None:  # noqa: A002
                return

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, exc_type, exc_val, exc_tb) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
        if self._thread is not None:
            self._thread.join(timeout=2)


class Day0InstallersTests(unittest.TestCase):
    def test_install_sh_syntax_bash32_compat_and_help(self) -> None:
        self.assertTrue(INSTALL_SH.is_file(), f"Missing {INSTALL_SH}")
        self.assertTrue(os.access(INSTALL_SH, os.X_OK), f"{INSTALL_SH} must be executable")

        syntax = subprocess.run(
            ["bash", "-n", str(INSTALL_SH)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(syntax.returncode, 0, syntax.stderr)

        sh_text = INSTALL_SH.read_text(encoding="utf-8")
        # Ensure strict Bash 3.2 compatibility (macOS default /bin/bash)
        for forbidden in ("declare -A", "mapfile", "readarray", "|&"):
            self.assertNotIn(forbidden, sh_text)
        self.assertIsNone(re.search(r"\$\{[^}]+,,\}", sh_text))
        self.assertIsNone(re.search(r"\$\{[^}]+\^\^\}", sh_text))

        shellcheck = shutil.which("shellcheck")
        if shellcheck:
            sc = subprocess.run(
                [shellcheck, str(INSTALL_SH)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(sc.returncode, 0, sc.stdout + sc.stderr)

        help_res = subprocess.run(
            ["bash", str(INSTALL_SH), "--help"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(help_res.returncode, 0, help_res.stderr)
        for flag in (
            "--version",
            "--install-dir",
            "--bin-dir",
            "--checksums-url",
            "--checksum-url",
            "--sha256",
            "--base-url",
            "--api-url",
            "--dry-run",
            "--no-modify-path",
            "--allow-unverified",
        ):
            self.assertIn(flag, help_res.stdout)

    def test_install_sh_platform_mapping_dry_run(self) -> None:
        cases = [
            ("Linux", "x86_64", "selfware-linux-x86_64.tar.gz"),
            ("Linux", "amd64", "selfware-linux-x86_64.tar.gz"),
            ("Linux", "aarch64", "selfware-linux-aarch64.tar.gz"),
            ("Darwin", "arm64", "selfware-macos-aarch64.zip"),
            ("Darwin", "x86_64", "selfware-macos-x86_64.zip"),
        ]
        for sysname, machine, expected_asset in cases:
            with self.subTest(sysname=sysname, machine=machine):
                with tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                    install_dir = tmp_path / "never_created_install"
                    bin_dir = tmp_path / "never_created_bin"
                    env = os.environ.copy()
                    env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--dry-run",
                            "--version",
                            "v0.9.18",
                            "--install-dir",
                            str(install_dir),
                            "--bin-dir",
                            str(bin_dir),
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(res.returncode, 0, res.stderr)
                    self.assertIn(expected_asset, res.stdout)
                    self.assertIn(
                        f"https://github.com/architehc/selfware/releases/download/v0.9.18/{expected_asset}",
                        res.stdout,
                    )
                    self.assertFalse(install_dir.exists())
                    self.assertFalse(bin_dir.exists())

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            stub_dir = _make_uname_stub_dir(tmp_path, "FreeBSD", "riscv64")
            env = os.environ.copy()
            env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
            res = subprocess.run(
                ["bash", str(INSTALL_SH), "--dry-run"],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("Unsupported OS/architecture", res.stderr)

    def test_install_sh_linux_targz_and_macos_zip_e2e_with_sha256(self) -> None:
        linux_bytes = _build_mock_tar_gz("linux-ok")
        linux_sha = hashlib.sha256(linux_bytes).hexdigest()

        macos_bytes = _build_mock_zip("macos-ok")
        macos_sha = hashlib.sha256(macos_bytes).hexdigest()

        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, linux_bytes, "application/gzip"),
            "/selfware-macos-aarch64.zip": (200, macos_bytes, "application/zip"),
        }

        with _MockReleaseServer(routes) as srv:
            matrix = [
                ("Linux", "x86_64", linux_sha, "linux-ok"),
                ("Darwin", "arm64", macos_sha, "macos-ok"),
            ]
            for sysname, machine, expected_sha, marker in matrix:
                with self.subTest(sysname=sysname, machine=machine):
                    with tempfile.TemporaryDirectory() as tmp:
                        tmp_path = Path(tmp)
                        stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                        install_dir = tmp_path / "install"
                        bin_dir = tmp_path / "bin"
                        env = os.environ.copy()
                        env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

                        res = subprocess.run(
                            [
                                "bash",
                                str(INSTALL_SH),
                                "--base-url",
                                srv.base_url,
                                "--sha256",
                                expected_sha,
                                "--install-dir",
                                str(install_dir),
                                "--bin-dir",
                                str(bin_dir),
                                "--no-modify-path",
                            ],
                            env=env,
                            capture_output=True,
                            text=True,
                            check=False,
                        )
                        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                        self.assertTrue((install_dir / "selfware").is_file())
                        self.assertTrue(os.access(install_dir / "selfware", os.X_OK))
                        self.assertTrue((install_dir / "bin" / "llama-server").is_file())
                        self.assertTrue(
                            os.access(install_dir / "bin" / "llama-server", os.X_OK)
                        )
                        self.assertTrue((install_dir / "models" / MODEL_FILENAME).is_file())

                        wrapper = bin_dir / "selfware"
                        self.assertTrue(wrapper.is_file())
                        self.assertFalse(wrapper.is_symlink())
                        self.assertTrue(os.access(wrapper, os.X_OK))

                        run_wrapper = subprocess.run(
                            [str(wrapper), "--version"],
                            capture_output=True,
                            text=True,
                            check=False,
                        )
                        self.assertEqual(run_wrapper.returncode, 0)
                        self.assertIn(
                            f"selfware {marker}:{install_dir.resolve() / 'selfware'}:--version",
                            run_wrapper.stdout,
                        )
                        self.assertIn("export PATH=", res.stdout)
                        self.assertIn("selfware boot --auto --guide", res.stdout)

    def test_install_sh_checksums_manifest_sidecar_and_github_api_digest(self) -> None:
        tar_bytes = _build_mock_tar_gz("manifest-ok")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        asset = "selfware-linux-x86_64.tar.gz"

        # 1. SHA256SUMS manifest, sidecar .sha256, and explicit --checksums-url
        routes = {
            f"/{asset}": (200, tar_bytes, "application/gzip"),
            "/SHA256SUMS": (200, f"{tar_sha}  {asset}\n".encode("utf-8"), "text/plain"),
            "/custom/my-sums.txt": (200, f"{tar_sha} *{asset}\n".encode("utf-8"), "text/plain"),
            "/sidecar/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
            "/sidecar/selfware-linux-x86_64.tar.gz.sha256": (
                200,
                f"{tar_sha}\n".encode("utf-8"),
                "text/plain",
            ),
        }

        with _MockReleaseServer(routes) as srv:
            for base_suffix, extra_args in (
                ("", []),
                ("/sidecar", []),
                ("", ["--checksums-url", f"{srv.base_url}/custom/my-sums.txt"]),
            ):
                with tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    env = os.environ.copy()
                    env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--base-url",
                            f"{srv.base_url}{base_suffix}",
                            "--install-dir",
                            str(install_dir),
                            "--bin-dir",
                            str(bin_dir),
                            *extra_args,
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                    self.assertTrue((install_dir / "selfware").is_file())

        # 2. GitHub Releases API mock (--api-url + --version latest)
        api_routes: dict[str, tuple[int, bytes, str]] = {}
        with _MockReleaseServer(api_routes) as api_srv:
            api_payload = json.dumps(
                {
                    "tag_name": "v0.9.18",
                    "assets": [
                        {
                            "name": asset,
                            "browser_download_url": f"{api_srv.base_url}/releases/download/v0.9.18/{asset}",
                            "digest": f"sha256:{tar_sha}",
                        }
                    ],
                }
            ).encode("utf-8")
            api_routes["/repos/architehc/selfware/releases/latest"] = (
                200,
                api_payload,
                "application/json",
            )
            api_routes[f"/releases/download/v0.9.18/{asset}"] = (
                200,
                tar_bytes,
                "application/gzip",
            )

            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--api-url",
                        api_srv.base_url,
                        "--version",
                        "latest",
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                self.assertTrue((install_dir / "selfware").is_file())
                self.assertTrue((install_dir / "models" / MODEL_FILENAME).is_file())

    def test_install_sh_fails_closed_on_tampered_or_missing_checksum(self) -> None:
        tar_bytes = _build_mock_tar_gz("tampered")
        wrong_sha = "0" * 64

        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv:
            # 1. Tampered archive + --sha256 (even with --allow-unverified!) must fail closed
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--sha256",
                        wrong_sha,
                        "--allow-unverified",
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res.returncode, 0)
                self.assertIn("SHA-256 checksum mismatch", res.stderr)
                self.assertFalse((install_dir / "selfware").exists())
                self.assertFalse((bin_dir / "selfware").exists())

            # 2. Missing checksum without --allow-unverified must fail closed
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res.returncode, 0)
                self.assertIn("No SHA-256 checksum found", res.stderr)
                self.assertFalse((install_dir / "selfware").exists())
                self.assertFalse((bin_dir / "selfware").exists())

            # 3. Missing checksum WITH --allow-unverified succeeds with warning
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--allow-unverified",
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                self.assertIn("--allow-unverified", res.stderr)
                self.assertTrue((install_dir / "selfware").is_file())

    def test_install_ps1_contract_and_optional_pwsh_parse(self) -> None:
        self.assertTrue(INSTALL_PS1.is_file(), f"Missing {INSTALL_PS1}")
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")

        required_tokens = [
            "architehc/selfware",
            "selfware-windows-x86_64.zip",
            "selfware-windows-x86_64-hotpatch.zip",
            "Get-FileHash",
            "SHA256",
            "Expand-Archive",
            "LOCALAPPDATA",
            "ARM64",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
            "msvcp140.dll",
            "llama-server.exe",
            "models",
            "-Version",
            "-InstallDir",
            "-ChecksumsUrl",
            "-Sha256",
            "-BaseUrl",
            "-ApiUrl",
            "-Hotpatch",
            "-DryRun",
            "-NoModifyPath",
            "-AllowUnverified",
            "SetEnvironmentVariable",
            "[Net.SecurityProtocolType]::Tls12",
            "[byte[]]",
            "[System.Text.Encoding]::UTF8.GetString",
            "Get-WebText",
        ]
        for token in required_tokens:
            self.assertIn(token, ps1_text, f"Missing token {token!r} in {INSTALL_PS1}")

        # Fix 4 regression: Invoke-ReleaseApiLookup must return a hashtable/object
        # and must not mutate $script: state.
        self.assertNotIn("$script:", ps1_text)
        lookup_match = re.search(
            r"function\s+Invoke-ReleaseApiLookup\s*\{(.*?)\n {4}\}",
            ps1_text,
            re.DOTALL,
        )
        self.assertIsNotNone(lookup_match, "Missing Invoke-ReleaseApiLookup function")
        lookup_body = lookup_match.group(1)
        self.assertNotIn("$script:", lookup_body)
        self.assertIn("return $result", lookup_body)
        for field in ("Tag", "AssetUrl", "ReleaseBase", "ApiDigest"):
            self.assertIn(field, lookup_body)

        pwsh = shutil.which("pwsh")
        if pwsh:
            cmd = (
                "$errors = $null; "
                f"[void][System.Management.Automation.Language.Parser]::ParseFile('{INSTALL_PS1}', [ref]$null, [ref]$errors); "
                "if ($errors -and $errors.Count -gt 0) { $errors | ForEach-Object { Write-Error $_.Message }; exit 1 }"
            )
            res = subprocess.run(
                [pwsh, "-NoProfile", "-Command", cmd],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)

    def test_install_ps1_atomic_backup_rollback_hotpatch_and_reparse_safety(self) -> None:
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")

        # Never run Remove-Item -Recurse (or Directory::Delete(..., $true)) anywhere in install.ps1:
        # recursive deletion before copy or across a junction/reparse point destroys live weights.
        self.assertIsNone(
            re.search(r"Remove-Item\b[^\r\n]*-Recurse", ps1_text, re.IGNORECASE),
            "install.ps1 must never invoke Remove-Item -Recurse",
        )
        self.assertIsNone(
            re.search(r"\[System\.IO\.Directory\]::Delete\([^)]*,\s*\$true\s*\)", ps1_text),
            "install.ps1 must never invoke recursive [System.IO.Directory]::Delete(..., $true)",
        )

        # Reparse-point / junction guard must inspect ReparsePoint and unlink via non-recursive Delete(..., $false)
        # ONLY in Remove-InstallEntrySafe — Move-InstallEntrySafe must NEVER unlink an unmovable reparse point (G10-3).
        self.assertIn("[System.IO.FileAttributes]::ReparsePoint", ps1_text)
        self.assertIn("function Test-IsReparsePoint", ps1_text)
        self.assertIn("function Remove-ReparsePointLink", ps1_text)
        self.assertIn("[System.IO.Directory]::Delete($item.FullName, $false)", ps1_text)
        self.assertNotIn("AllowUnlinkReparseFallback", ps1_text)
        move_match = re.search(
            r"function\s+Move-InstallEntrySafe\s*\{(.*?)\n\}",
            ps1_text,
            re.DOTALL,
        )
        self.assertIsNotNone(move_match, "Missing Move-InstallEntrySafe function")
        move_body = move_match.group(1)
        self.assertNotIn(
            "Remove-ReparsePointLink",
            move_body,
            "Move-InstallEntrySafe must fail closed rather than unlinking an unbacked-up reparse point",
        )
        self.assertNotIn("Remove-InstallEntrySafe", move_body)

        # -Hotpatch or a staged archive without a models directory must leave %InstallDir%\models untouched.
        self.assertIn(
            '$hasStagedModels = (-not $Hotpatch) -and (Test-Path -LiteralPath $stagedModels -PathType Container)',
            ps1_text,
        )
        self.assertIn(
            '$_.Name.ToLowerInvariant() -ne "models" -or $hasStagedModels',
            ps1_text,
        )

        # Strict atomic transaction ordering:
        # 1. $installCommitted = $false initialized before staging/backup
        # 2. Expand-Archive into $stageDir + selfware.exe existence check
        # 3. $backupDir = Join-Path $InstallDir ".selfware-install-backup-$PID"
        # 4. Existing entries moved into $backupDir via Move-InstallEntrySafe
        # 5. Copy-Item from $stageDir into $InstallDir
        # 6. Post-install verification checks
        # 7. $installCommitted = $true, then $backupDir removed
        # 8. "Installed Selfware bundle" printed ONLY inside `if ($installCommitted)`
        # 9. `finally` restores backed-up entries when `-not $installCommitted` before cleaning $tmpDir
        ordered_anchors = [
            "$installCommitted = $false",
            "Expand-Archive -Path $archivePath -DestinationPath $stageDir -Force",
            '$backupDir = Join-Path $InstallDir ".selfware-install-backup-$PID"',
            "Move-InstallEntrySafe -SourcePath $existingEntry -DestinationPath $backupTarget",
            "Copy-Item -LiteralPath $stagedEntry.FullName -Destination $InstallDir -Recurse -Force",
            "Post-install verification failed: missing '$installedExe'.",
            "$installCommitted = $true",
            "Remove-InstallEntrySafe -LiteralPath $backupDir",
            "if ($installCommitted) {",
            'Write-Host "Installed Selfware bundle to: $resolvedInstallDir"',
            "} finally {",
            "if ((-not $installCommitted) -and (-not [string]::IsNullOrWhiteSpace($backupDir)) -and (Test-Path -LiteralPath $backupDir))",
            "Move-InstallEntrySafe -SourcePath $backedUpItem.FullName -DestinationPath $restoreTarget",
            "Remove-InstallEntrySafe -LiteralPath $tmpDir",
        ]
        last_idx = -1
        for anchor in ordered_anchors:
            idx = ps1_text.find(anchor, last_idx + 1)
            self.assertNotEqual(
                idx,
                -1,
                f"Expected ordered transaction anchor {anchor!r} after byte offset {last_idx}",
            )
            last_idx = idx

        # Balanced delimiter sanity check on non-comment/string structure when pwsh is absent.
        pwsh = shutil.which("pwsh")
        if pwsh:
            def _build_win_zip(exe_body: bytes, include_models: bool) -> bytes:
                buf = io.BytesIO()
                with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                    zf.writestr("selfware.exe", exe_body)
                    zf.writestr("vcruntime140.dll", b"MZ-VCRUNTIME")
                    zf.writestr("bin/llama-server.exe", b"MZ-LLAMA-NEW")
                    if include_models:
                        zf.writestr(f"models/{MODEL_FILENAME}", b"GGUF-NEW-WEIGHTS")
                return buf.getvalue()

            hotpatch_zip = _build_win_zip(b"MZ-SELFWARE-HOTPATCH", include_models=False)
            hotpatch_sha = hashlib.sha256(hotpatch_zip).hexdigest()
            full_zip = _build_win_zip(b"MZ-SELFWARE-FULL", include_models=True)
            full_sha = hashlib.sha256(full_zip).hexdigest()

            routes = {
                "/selfware-windows-x86_64-hotpatch.zip": (200, hotpatch_zip, "application/zip"),
                "/selfware-windows-x86_64.zip": (200, full_zip, "application/zip"),
            }
            with _MockReleaseServer(routes) as srv, tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                install_dir = tmp_path / "win_install"
                ext_models = tmp_path / "external_models_target"
                (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                ext_models.mkdir(parents=True, exist_ok=True)
                (install_dir / "selfware.exe").write_bytes(b"MZ-OLD")
                (install_dir / "bin" / "llama-server.exe").write_bytes(b"MZ-LLAMA-OLD")
                (ext_models / MODEL_FILENAME).write_bytes(b"GGUF-PRESERVED-WEIGHTS")
                (install_dir / "models").symlink_to(ext_models, target_is_directory=True)

                env = os.environ.copy()
                env["PROCESSOR_ARCHITECTURE"] = "AMD64"

                # 1. -Hotpatch preserves models (and symlink target) completely untouched
                res_hp = subprocess.run(
                    [
                        pwsh,
                        "-NoProfile",
                        "-File",
                        str(INSTALL_PS1),
                        "-Hotpatch",
                        "-BaseUrl",
                        srv.base_url,
                        "-Sha256",
                        hotpatch_sha,
                        "-InstallDir",
                        str(install_dir),
                        "-NoModifyPath",
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if "Unsupported Windows architecture" not in (res_hp.stdout + res_hp.stderr):
                    self.assertEqual(res_hp.returncode, 0, res_hp.stdout + res_hp.stderr)
                    self.assertEqual((install_dir / "selfware.exe").read_bytes(), b"MZ-SELFWARE-HOTPATCH")
                    self.assertTrue((install_dir / "models").is_symlink())
                    self.assertEqual((ext_models / MODEL_FILENAME).read_bytes(), b"GGUF-PRESERVED-WEIGHTS")

                    # 2. Full install unlinks the models reparse link without deleting external target weights
                    res_full = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-File",
                            str(INSTALL_PS1),
                            "-BaseUrl",
                            srv.base_url,
                            "-Sha256",
                            full_sha,
                            "-InstallDir",
                            str(install_dir),
                            "-NoModifyPath",
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(res_full.returncode, 0, res_full.stdout + res_full.stderr)
                    self.assertFalse((install_dir / "models").is_symlink())
                    self.assertEqual(
                        (install_dir / "models" / MODEL_FILENAME).read_bytes(),
                        b"GGUF-NEW-WEIGHTS",
                    )
                    self.assertEqual(
                        (ext_models / MODEL_FILENAME).read_bytes(),
                        b"GGUF-PRESERVED-WEIGHTS",
                    )

    def test_install_sh_unlinks_existing_bin_symlink_without_corrupting_binary(self) -> None:
        tar_bytes = _build_mock_tar_gz("symlink-fixed")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv:
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                install_dir.mkdir(parents=True, exist_ok=True)
                bin_dir.mkdir(parents=True, exist_ok=True)

                # Pre-create an installed binary and a symlink <bin-dir>/selfware -> <install-dir>/selfware
                _write_exec(install_dir / "selfware", "#!/bin/sh\necho old\n")
                wrapper_path = bin_dir / "selfware"
                wrapper_path.symlink_to(install_dir / "selfware")

                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--sha256",
                        tar_sha,
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(res.returncode, 0, res.stdout + res.stderr)

                # Symlink must be replaced by a regular wrapper file; binary must remain real executable
                self.assertFalse(wrapper_path.is_symlink())
                self.assertTrue(wrapper_path.is_file())
                installed_bin = install_dir / "selfware"
                self.assertFalse(installed_bin.is_symlink())
                self.assertTrue(installed_bin.is_file())
                bin_text = installed_bin.read_text(encoding="utf-8")
                self.assertIn("symlink-fixed", bin_text)
                self.assertNotIn("exec ", bin_text)

                run_wrapper = subprocess.run(
                    [str(wrapper_path), "--version"],
                    capture_output=True,
                    text=True,
                    timeout=5,
                    check=False,
                )
                self.assertEqual(run_wrapper.returncode, 0, run_wrapper.stderr)
                self.assertIn(
                    f"selfware symlink-fixed:{installed_bin.resolve()}:--version",
                    run_wrapper.stdout,
                )

    def test_install_sh_awk_fallback_without_python3_handles_nested_uploader_json(self) -> None:
        tar_bytes = _build_mock_tar_gz("awk-nested-ok")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        asset = "selfware-linux-x86_64.tar.gz"
        wrong_sha = "f" * 64

        api_routes: dict[str, tuple[int, bytes, str]] = {}
        with _MockReleaseServer(api_routes) as api_srv:
            # Realistic GitHub Releases API payload with nested "uploader" objects and braces in "body"
            api_payload = json.dumps(
                {
                    "tag_name": "v0.9.18",
                    "body": 'Release notes with {braces} and "quoted" text',
                    "author": {"login": "release-bot", "tag_name": "wrong-tag"},
                    "assets": [
                        {
                            "name": "selfware-macos-aarch64.zip",
                            "uploader": {"login": "github-actions[bot]", "id": 41898282},
                            "digest": f"sha256:{wrong_sha}",
                            "browser_download_url": f"{api_srv.base_url}/releases/download/v0.9.18/selfware-macos-aarch64.zip",
                        },
                        {
                            "name": asset,
                            "uploader": {
                                "login": "github-actions[bot]",
                                "id": 41898282,
                                "name": "nested-trap",
                                "nested": {"digest": f"sha256:{wrong_sha}"},
                            },
                            "digest": f"sha256:{tar_sha}",
                            "browser_download_url": f"{api_srv.base_url}/releases/download/v0.9.18/{asset}",
                        },
                    ],
                },
                indent=2,
            ).encode("utf-8")
            api_routes["/repos/architehc/selfware/releases/latest"] = (
                200,
                api_payload,
                "application/json",
            )
            api_routes[f"/releases/download/v0.9.18/{asset}"] = (
                200,
                tar_bytes,
                "application/gzip",
            )

            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = _make_no_python_path(tmp_path, [stub_dir])
                self.assertIsNone(shutil.which("python3", path=env["PATH"]))

                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--api-url",
                        api_srv.base_url,
                        "--version",
                        "latest",
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                self.assertIn("Verified SHA-256 (GitHub Releases API", res.stdout)
                self.assertTrue((install_dir / "selfware").is_file())
                self.assertIn("awk-nested-ok", (install_dir / "selfware").read_text(encoding="utf-8"))

    def test_install_sh_upgrades_cleanly_over_readonly_0444_files(self) -> None:
        tar_bytes = _build_mock_tar_gz("readonly-upgrade-ok", readme_text=b"# Updated Selfware\n")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv:
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                (install_dir / "models").mkdir(parents=True, exist_ok=True)
                _write_exec(install_dir / "selfware", "#!/bin/sh\necho old\n")
                _write_exec(install_dir / "bin" / "stale-tool", "#!/bin/sh\necho stale\n")
                readme = install_dir / "README.md"
                readme.write_text("# Old ReadOnly README\n", encoding="utf-8")
                readme.chmod(0o444)

                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--sha256",
                        tar_sha,
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                self.assertEqual(readme.read_text(encoding="utf-8"), "# Updated Selfware\n")
                self.assertFalse((install_dir / "bin" / "stale-tool").exists())
                self.assertTrue((install_dir / "bin" / "llama-server").is_file())
                self.assertTrue((install_dir / "models" / MODEL_FILENAME).is_file())
                self.assertEqual(list(install_dir.glob(".selfware-install-backup.*")), [])
                self.assertIn(
                    "readonly-upgrade-ok",
                    (install_dir / "selfware").read_text(encoding="utf-8"),
                )

    def test_install_sh_hotpatch_preserves_existing_models_and_bin(self) -> None:
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:gz") as tf:
            data = b'#!/bin/sh\necho "selfware hotpatch-only:$0:$*"\n'
            info = tarfile.TarInfo(name="selfware")
            info.size = len(data)
            info.mode = 0o755
            tf.addfile(info, io.BytesIO(data))
        hotpatch_bytes = buf.getvalue()
        hotpatch_sha = hashlib.sha256(hotpatch_bytes).hexdigest()

        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, hotpatch_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv, tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
            install_dir = tmp_path / "install"
            bin_dir = tmp_path / "bin"
            (install_dir / "bin").mkdir(parents=True, exist_ok=True)
            (install_dir / "models").mkdir(parents=True, exist_ok=True)
            _write_exec(install_dir / "selfware", "#!/bin/sh\necho old-selfware\n")
            _write_exec(
                install_dir / "bin" / "llama-server",
                "#!/bin/sh\necho preserved-llama-server\n",
            )
            (install_dir / "models" / MODEL_FILENAME).write_bytes(b"PRESERVED-GGUF-WEIGHTS")

            env = os.environ.copy()
            env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
            res = subprocess.run(
                [
                    "bash",
                    str(INSTALL_SH),
                    "--base-url",
                    srv.base_url,
                    "--sha256",
                    hotpatch_sha,
                    "--install-dir",
                    str(install_dir),
                    "--bin-dir",
                    str(bin_dir),
                ],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
            self.assertIn("Installed Selfware bundle to:", res.stdout)
            self.assertIn(
                "hotpatch-only",
                (install_dir / "selfware").read_text(encoding="utf-8"),
            )
            self.assertEqual(
                (install_dir / "bin" / "llama-server").read_text(encoding="utf-8"),
                "#!/bin/sh\necho preserved-llama-server\n",
            )
            self.assertEqual(
                (install_dir / "models" / MODEL_FILENAME).read_bytes(),
                b"PRESERVED-GGUF-WEIGHTS",
            )
            self.assertEqual(list(install_dir.glob(".selfware-install-backup.*")), [])

    def test_install_sh_rollback_restores_on_copy_failure_and_preserves_backup_when_restore_fails(
        self,
    ) -> None:
        tar_bytes = _build_mock_tar_gz("should-not-commit")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv:
            # 1. Stage copy fails while install_dir stays writable -> rollback restores original bundle
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                real_cp = shutil.which("cp")
                self.assertIsNotNone(real_cp)
                _write_exec(
                    stub_dir / "cp",
                    (
                        "#!/usr/bin/env bash\n"
                        'for arg in "$@"; do\n'
                        '  case "$arg" in\n'
                        '    */stage/.) exit 1 ;;\n'
                        '  esac\n'
                        'done\n'
                        f'exec "{real_cp}" "$@"\n'
                    ),
                )
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                (install_dir / "models").mkdir(parents=True, exist_ok=True)
                _write_exec(install_dir / "selfware", "#!/bin/sh\necho original-selfware\n")
                _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho original-llama\n")
                (install_dir / "models" / MODEL_FILENAME).write_bytes(b"ORIGINAL-GGUF")

                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--sha256",
                        tar_sha,
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res.returncode, 0)
                self.assertNotIn("Installed Selfware bundle to:", res.stdout)
                self.assertIn(
                    "original-selfware",
                    (install_dir / "selfware").read_text(encoding="utf-8"),
                )
                self.assertIn(
                    "original-llama",
                    (install_dir / "bin" / "llama-server").read_text(encoding="utf-8"),
                )
                self.assertEqual(
                    (install_dir / "models" / MODEL_FILENAME).read_bytes(),
                    b"ORIGINAL-GGUF",
                )
                self.assertEqual(list(install_dir.glob(".selfware-install-backup.*")), [])

            # 2. Both stage copy AND rollback restore fail -> backup directory MUST be preserved!
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                (install_dir / "models").mkdir(parents=True, exist_ok=True)
                _write_exec(install_dir / "selfware", "#!/bin/sh\necho precious-selfware\n")
                _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho precious-llama\n")
                (install_dir / "models" / MODEL_FILENAME).write_bytes(b"PRECIOUS-GGUF-WEIGHTS")

                # Simulate disk-full / unwritable destination during stage copy AND rollback restore
                real_mv = shutil.which("mv")
                self.assertIsNotNone(real_mv)
                _write_exec(
                    stub_dir / "cp",
                    "#!/usr/bin/env bash\nexit 1\n",
                )
                _write_exec(
                    stub_dir / "mv",
                    (
                        "#!/usr/bin/env bash\n"
                        'case "${1:-}" in\n'
                        '  */.selfware-install-backup.*/*) exit 1 ;;\n'
                        'esac\n'
                        f'exec "{real_mv}" "$@"\n'
                    ),
                )

                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res_fail = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--sha256",
                        tar_sha,
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res_fail.returncode, 0)
                self.assertNotIn("Installed Selfware bundle to:", res_fail.stdout)
                self.assertIn("Rollback failed", res_fail.stderr)
                self.assertIn(".selfware-install-backup.", res_fail.stderr)

                backups = list(install_dir.glob(".selfware-install-backup.*"))
                self.assertEqual(
                    len(backups),
                    1,
                    f"Expected backup directory to be preserved on failed rollback, got {backups}",
                )
                bdir = backups[0]
                self.assertIn(
                    "precious-selfware",
                    (bdir / "selfware").read_text(encoding="utf-8"),
                )
                self.assertIn(
                    "precious-llama",
                    (bdir / "bin" / "llama-server").read_text(encoding="utf-8"),
                )
                self.assertEqual(
                    (bdir / "models" / MODEL_FILENAME).read_bytes(),
                    b"PRECIOUS-GGUF-WEIGHTS",
                )

    def test_getting_started_doc_preserves_wax_seal_and_documents_day0(self) -> None:
        doc_text = GETTING_STARTED_MD.read_text(encoding="utf-8")
        self.assertIn('<img src="../assets/logo/selfware-seal.png"', doc_text)
        self.assertIn("cargo install --git https://github.com/architehc/selfware", doc_text)
        self.assertIn("cargo install --path .", doc_text)
        self.assertIn("scripts/install.sh", doc_text)
        self.assertIn("scripts/install.ps1", doc_text)
        self.assertIn("selfware boot", doc_text)
        self.assertIn("selfware guide", doc_text)

    def test_install_sh_refuses_archive_symlink_without_chmodding_target_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
            victim_file = tmp_path / "victim_secret_0600"
            victim_file.write_text("SECRET_CONTENT\n", encoding="utf-8")
            victim_file.chmod(0o600)
            self.assertEqual(stat.S_IMODE(os.lstat(victim_file).st_mode), 0o600)

            def _build_symlink_archive(link_member: str) -> tuple[bytes, str]:
                buf = io.BytesIO()
                with tarfile.open(fileobj=buf, mode="w:gz") as tf:
                    if link_member != "selfware":
                        exe_bytes = b"#!/bin/sh\necho ok\n"
                        exe_info = tarfile.TarInfo(name="selfware")
                        exe_info.size = len(exe_bytes)
                        exe_info.mode = 0o755
                        tf.addfile(exe_info, io.BytesIO(exe_bytes))
                    sym_info = tarfile.TarInfo(name=link_member)
                    sym_info.type = tarfile.SYMTYPE
                    sym_info.linkname = str(victim_file)
                    tf.addfile(sym_info)
                raw = buf.getvalue()
                return raw, hashlib.sha256(raw).hexdigest()

            for member_name in ("selfware", "bin/llama-server"):
                tar_bytes, tar_sha = _build_symlink_archive(member_name)
                routes = {
                    "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
                }
                with _MockReleaseServer(routes) as srv:
                    install_dir = tmp_path / f"install_{member_name.replace('/', '_')}"
                    bin_dir = tmp_path / f"bin_{member_name.replace('/', '_')}"
                    env = os.environ.copy()
                    env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--base-url",
                            srv.base_url,
                            "--sha256",
                            tar_sha,
                            "--install-dir",
                            str(install_dir),
                            "--bin-dir",
                            str(bin_dir),
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(res.returncode, 0, f"member={member_name}: {res.stdout}\n{res.stderr}")
                    self.assertNotIn("Installed Selfware", res.stdout)
                    self.assertEqual(
                        stat.S_IMODE(os.lstat(victim_file).st_mode),
                        0o600,
                        f"Symlink archive member {member_name!r} must never chmod victim target!",
                    )

    def test_install_sh_wrapper_failure_restores_previous_bundle_and_suppresses_banner(self) -> None:
        tar_bytes = _build_mock_tar_gz("new-uncommitted-version")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv:
            # Test both: (1) --bin-dir blocked by a regular file (mkdir -p fails even as root),
            # and (2) read-only 0555 --bin-dir where wrapper creation fails after mkdir -p.
            for mode_case in ("file_collision", "readonly_bin_dir"):
                if mode_case == "readonly_bin_dir" and hasattr(os, "geteuid") and os.geteuid() == 0:
                    continue
                with tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    install_dir = tmp_path / "install"
                    (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                    (install_dir / "models").mkdir(parents=True, exist_ok=True)
                    _write_exec(install_dir / "selfware", "#!/bin/sh\necho previous-selfware\n")
                    _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho previous-llama\n")
                    (install_dir / "models" / MODEL_FILENAME).write_bytes(b"PREVIOUS-GGUF-WEIGHTS")

                    if mode_case == "file_collision":
                        blocker = tmp_path / "not_a_dir"
                        blocker.write_text("regular-file\n", encoding="utf-8")
                        bad_bin_dir = blocker / "bin"
                    else:
                        bad_bin_dir = tmp_path / "ro_bin"
                        bad_bin_dir.mkdir(parents=True, exist_ok=True)
                        _write_exec(bad_bin_dir / "selfware", "#!/bin/sh\necho previous-wrapper\n")
                        bad_bin_dir.chmod(0o555)

                    try:
                        env = os.environ.copy()
                        env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                        res = subprocess.run(
                            [
                                "bash",
                                str(INSTALL_SH),
                                "--base-url",
                                srv.base_url,
                                "--sha256",
                                tar_sha,
                                "--install-dir",
                                str(install_dir),
                                "--bin-dir",
                                str(bad_bin_dir),
                            ],
                            env=env,
                            capture_output=True,
                            text=True,
                            check=False,
                        )
                    finally:
                        if mode_case == "readonly_bin_dir":
                            bad_bin_dir.chmod(0o755)

                    self.assertNotEqual(res.returncode, 0, f"case={mode_case}: {res.stdout}\n{res.stderr}")
                    self.assertNotIn("Installed Selfware", res.stdout)
                    self.assertIn(
                        "previous-selfware",
                        (install_dir / "selfware").read_text(encoding="utf-8"),
                    )
                    self.assertIn(
                        "previous-llama",
                        (install_dir / "bin" / "llama-server").read_text(encoding="utf-8"),
                    )
                    self.assertEqual(
                        (install_dir / "models" / MODEL_FILENAME).read_bytes(),
                        b"PREVIOUS-GGUF-WEIGHTS",
                    )
                    self.assertEqual(list(install_dir.glob(".selfware-install-backup.*")), [])
                    if mode_case == "readonly_bin_dir":
                        self.assertIn(
                            "previous-wrapper",
                            (bad_bin_dir / "selfware").read_text(encoding="utf-8"),
                        )

    def test_install_ps1_commits_and_deletes_backup_only_after_path_update(self) -> None:
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")
        copy_idx = ps1_text.find(
            "Copy-Item -LiteralPath $stagedEntry.FullName -Destination $InstallDir -Recurse -Force"
        )
        set_env_idx = ps1_text.find('[Environment]::SetEnvironmentVariable("Path"', copy_idx)
        commit_idx = ps1_text.find("$installCommitted = $true", copy_idx)
        remove_backup_idx = ps1_text.find("Remove-InstallEntrySafe -LiteralPath $backupDir", copy_idx)
        clear_backup_idx = ps1_text.find("$backupDir = $null", copy_idx)
        finally_idx = ps1_text.find("} finally {", copy_idx)

        self.assertNotEqual(copy_idx, -1)
        self.assertNotEqual(set_env_idx, -1)
        self.assertNotEqual(commit_idx, -1)
        self.assertNotEqual(remove_backup_idx, -1)
        self.assertNotEqual(clear_backup_idx, -1)
        self.assertNotEqual(finally_idx, -1)
        self.assertLess(
            set_env_idx,
            commit_idx,
            "$installCommitted = $true must occur AFTER SetEnvironmentVariable so PATH update failure triggers rollback",
        )
        self.assertLess(
            commit_idx,
            remove_backup_idx,
            "Post-copy backup removal must occur after $installCommitted = $true (and after SetEnvironmentVariable)",
        )
        self.assertLess(remove_backup_idx, clear_backup_idx)
        self.assertLess(clear_backup_idx, finally_idx)


if __name__ == "__main__":
    unittest.main()
