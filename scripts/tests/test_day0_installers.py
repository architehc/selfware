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
import sys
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


def _make_cosign_sig_and_pem(
    blob_bytes: bytes,
    repo: str = "architehc/selfware",
    tag: str = "v0.9.20",
    issuer: str = "https://token.actions.githubusercontent.com",
    ref: str | None = None,
) -> tuple[bytes, bytes]:
    digest = hashlib.sha256(blob_bytes).hexdigest()
    sig = f"MOCK-COSIGN-SIG:{digest}\n".encode("utf-8")
    git_ref = ref if ref is not None else f"refs/tags/{tag}"
    identity = f"https://github.com/{repo}/.github/workflows/release.yml@{git_ref}"
    pem = (
        "-----BEGIN CERTIFICATE-----\n"
        f"ISSUER={issuer}\n"
        f"IDENTITY={identity}\n"
        "-----END CERTIFICATE-----\n"
    ).encode("utf-8")
    return sig, pem


def _install_mock_cosign(stub_dir: Path) -> Path:
    """Install a POSIX-bash mock `cosign` verifying sig digest, cert PEM, OIDC issuer, and identity regexp."""
    cosign_path = stub_dir / "cosign"
    _write_exec(
        cosign_path,
        (
            "#!/usr/bin/env bash\n"
            "set -euo pipefail\n"
            'if [ "${1:-}" != "verify-blob" ]; then\n'
            '  echo "unexpected cosign subcommand: ${1:-}" >&2\n'
            "  exit 2\n"
            "fi\n"
            "shift\n"
            'sig=""\n'
            'cert=""\n'
            'issuer=""\n'
            'id_re=""\n'
            'blob=""\n'
            'while [ "$#" -gt 0 ]; do\n'
            '  case "$1" in\n'
            '    --signature) sig="$2"; shift 2 ;;\n'
            '    --certificate) cert="$2"; shift 2 ;;\n'
            '    --certificate-oidc-issuer) issuer="$2"; shift 2 ;;\n'
            '    --certificate-identity-regexp) id_re="$2"; shift 2 ;;\n'
            '    --*) echo "unknown flag: $1" >&2; exit 2 ;;\n'
            '    *) blob="$1"; shift ;;\n'
            "  esac\n"
            "done\n"
            '[ -n "$sig" ] && [ -f "$sig" ] || { echo "missing sig" >&2; exit 1; }\n'
            '[ -n "$cert" ] && [ -f "$cert" ] || { echo "missing cert" >&2; exit 1; }\n'
            '[ -n "$blob" ] && [ -f "$blob" ] || { echo "missing blob" >&2; exit 1; }\n'
            '[ -n "$issuer" ] && [ -n "$id_re" ] || { echo "missing oidc flags" >&2; exit 1; }\n'
            'grep -Fq -- "-----BEGIN CERTIFICATE-----" "$cert" || { echo "bad pem header" >&2; exit 1; }\n'
            'cert_issuer="$(sed -n "s/^ISSUER=//p" "$cert" | head -n 1)"\n'
            'cert_id="$(sed -n "s/^IDENTITY=//p" "$cert" | head -n 1)"\n'
            'if [ "$cert_issuer" != "$issuer" ]; then\n'
            '  echo "issuer mismatch: $cert_issuer vs $issuer" >&2\n'
            "  exit 1\n"
            "fi\n"
            'if ! printf "%s\\n" "$cert_id" | grep -Eq -- "$id_re"; then\n'
            '  echo "identity $cert_id did not match $id_re" >&2\n'
            "  exit 1\n"
            "fi\n"
            "if command -v sha256sum >/dev/null 2>&1; then\n"
            '  actual="$(sha256sum "$blob" | awk \'{print $1}\' | tr \'[:upper:]\' \'[:lower:]\')"\n'
            "else\n"
            '  actual="$(shasum -a 256 "$blob" | awk \'{print $1}\' | tr \'[:upper:]\' \'[:lower:]\')"\n'
            "fi\n"
            'expected_sig="MOCK-COSIGN-SIG:${actual}"\n'
            'actual_sig="$(tr -d \'\\r\\n\' < "$sig")"\n'
            'if [ "$actual_sig" != "$expected_sig" ]; then\n'
            '  echo "signature mismatch: $actual_sig vs $expected_sig" >&2\n'
            "  exit 1\n"
            "fi\n"
            'echo "Verified OK" >&2\n'
        ),
    )
    # Also install a cross-platform Python + Windows `.cmd` shim so `pwsh` on `windows-latest`
    # resolves `Get-Command cosign` via `PATHEXT` (`cosign.cmd`) without requiring bash.exe.
    cosign_py = stub_dir / "cosign_mock.py"
    cosign_py.write_text(
        (
            "import hashlib, pathlib, re, sys\n"
            "args = sys.argv[1:]\n"
            "if not args or args[0] != 'verify-blob':\n"
            "    sys.stderr.write(f'unexpected cosign subcommand: {args}\\n')\n"
            "    sys.exit(2)\n"
            "sig = cert = issuer = id_re = blob = ''\n"
            "i = 1\n"
            "while i < len(args):\n"
            "    a = args[i]\n"
            "    if a == '--signature': sig = args[i + 1]; i += 2\n"
            "    elif a == '--certificate': cert = args[i + 1]; i += 2\n"
            "    elif a == '--certificate-oidc-issuer': issuer = args[i + 1]; i += 2\n"
            "    elif a == '--certificate-identity-regexp': id_re = args[i + 1]; i += 2\n"
            "    elif a.startswith('--'): sys.stderr.write(f'unknown flag: {a}\\n'); sys.exit(2)\n"
            "    else: blob = a; i += 1\n"
            "if not (sig and cert and blob and issuer and id_re):\n"
            "    sys.stderr.write('missing args\\n'); sys.exit(1)\n"
            "sig_p, cert_p, blob_p = pathlib.Path(sig), pathlib.Path(cert), pathlib.Path(blob)\n"
            "if not (sig_p.is_file() and cert_p.is_file() and blob_p.is_file()):\n"
            "    sys.stderr.write('missing file\\n'); sys.exit(1)\n"
            "cert_txt = cert_p.read_text(encoding='utf-8')\n"
            "if '-----BEGIN CERTIFICATE-----' not in cert_txt:\n"
            "    sys.stderr.write('bad pem header\\n'); sys.exit(1)\n"
            "cert_issuer = next((l[7:] for l in cert_txt.splitlines() if l.startswith('ISSUER=')), '')\n"
            "cert_id = next((l[9:] for l in cert_txt.splitlines() if l.startswith('IDENTITY=')), '')\n"
            "if cert_issuer != issuer:\n"
            "    sys.stderr.write(f'issuer mismatch: {cert_issuer} vs {issuer}\\n'); sys.exit(1)\n"
            "if not re.search(id_re, cert_id):\n"
            "    sys.stderr.write(f'identity {cert_id} did not match {id_re}\\n'); sys.exit(1)\n"
            "actual = hashlib.sha256(blob_p.read_bytes()).hexdigest().lower()\n"
            "expected_sig = f'MOCK-COSIGN-SIG:{actual}'\n"
            "actual_sig = sig_p.read_text(encoding='utf-8').strip()\n"
            "if actual_sig != expected_sig:\n"
            "    sys.stderr.write(f'signature mismatch: {actual_sig} vs {expected_sig}\\n'); sys.exit(1)\n"
            "sys.stderr.write('Verified OK\\n')\n"
        ),
        encoding="utf-8",
    )
    if os.name == "nt":
        exe_bytes = _build_windows_mock_cosign_exe()
        if exe_bytes is not None:
            (stub_dir / "cosign.exe").write_bytes(exe_bytes)
        else:
            (stub_dir / "cosign.ps1").write_text(
                f'& "{sys.executable}" (Join-Path $PSScriptRoot "cosign_mock.py") @args\r\nexit $LASTEXITCODE\r\n',
                encoding="utf-8",
            )
    return cosign_path


_ANSI_ESCAPE_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
_WINDOWS_MOCK_COSIGN_EXE_CACHE: bytes | None = None


def _unwrap_pwsh_error_output(raw: str) -> str:
    """Normalize PowerShell 7 80-column ErrorRecord `     | ` line-wraps and ANSI escapes."""
    clean = _ANSI_ESCAPE_RE.sub("", raw)
    clean = re.sub(r"\r?\n[ \t]*\|[ \t]*", " ", clean)
    return re.sub(r"[ \t]+", " ", clean)


def _build_windows_mock_cosign_exe() -> bytes | None:
    """Compile a native Windows PE `cosign.exe` shim once per process so PowerShell never invokes `cmd.exe` `%*`."""
    global _WINDOWS_MOCK_COSIGN_EXE_CACHE
    if _WINDOWS_MOCK_COSIGN_EXE_CACHE is not None:
        return _WINDOWS_MOCK_COSIGN_EXE_CACHE
    rustc = shutil.which("rustc")
    if not rustc:
        return None
    py_exe = sys.executable.replace("\\", "\\\\").replace('"', '\\"')
    src = (
        "use std::path::PathBuf;\n"
        "use std::process::Command;\n"
        "fn main() {\n"
        "    let exe = std::env::current_exe().expect(\"current_exe\");\n"
        "    let script: PathBuf = exe.parent().expect(\"parent\").join(\"cosign_mock.py\");\n"
        f'    let status = Command::new("{py_exe}")\n'
        "        .arg(script)\n"
        "        .args(std::env::args_os().skip(1))\n"
        "        .status()\n"
        "        .expect(\"spawn python cosign_mock.py\");\n"
        "    std::process::exit(status.code().unwrap_or(1));\n"
        "}\n"
    )
    with tempfile.TemporaryDirectory() as td:
        rs_path = Path(td) / "cosign_shim.rs"
        exe_path = Path(td) / "cosign.exe"
        rs_path.write_text(src, encoding="utf-8")
        res = subprocess.run(
            [rustc, "-O", "-C", "target-feature=+crt-static", str(rs_path), "-o", str(exe_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        if res.returncode == 0 and exe_path.is_file():
            _WINDOWS_MOCK_COSIGN_EXE_CACHE = exe_path.read_bytes()
            return _WINDOWS_MOCK_COSIGN_EXE_CACHE
    return None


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


def _make_scrubbed_path(
    tmp_dir: Path,
    omit_names: set[str],
    extra_dirs: list[Path],
    scrub_package_managers: bool = True,
) -> str:
    """Build a hermetic PATH excluding specific tools (and optionally host package managers)."""
    pm_names = {"brew", "apt-get", "dnf", "yum", "pacman", "apk", "zypper", "pkg"}
    blocked = set(omit_names) | (pm_names if scrub_package_managers else set())
    scrub_dir = tmp_dir / "scrubbed_bin"
    scrub_dir.mkdir(parents=True, exist_ok=True)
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
            if child.name in blocked:
                continue
            dest = scrub_dir / child.name
            if not dest.exists():
                try:
                    dest.symlink_to(child)
                except OSError:
                    pass
    return os.pathsep.join([*(str(d) for d in extra_dirs), str(scrub_dir)])


class _MockReleaseServer:
    def __init__(self, routes: dict[str, tuple[int, bytes, str]]) -> None:
        self.routes = routes
        self.hits: dict[str, int] = {}
        self._hits_lock = threading.Lock()
        self._server: ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None

    @property
    def base_url(self) -> str:
        assert self._server is not None
        host, port = self._server.server_address
        return f"http://{host}:{port}"

    def hit_count(self, path: str) -> int:
        with self._hits_lock:
            return self.hits.get(path, 0)

    def total_hits(self) -> int:
        with self._hits_lock:
            return sum(self.hits.values())

    def reset_hits(self) -> None:
        with self._hits_lock:
            self.hits.clear()

    def __enter__(self) -> "_MockReleaseServer":
        routes = self.routes
        hits = self.hits
        hits_lock = self._hits_lock

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                with hits_lock:
                    hits[self.path] = hits.get(self.path, 0) + 1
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
    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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
            "--allow-unverified-cosign",
            "--from-archive",
        ):
            self.assertIn(flag, help_res.stdout)

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_checksums_manifest_sidecar_and_github_api_digest(self) -> None:
        tar_bytes = _build_mock_tar_gz("manifest-ok")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        tar_sig, tar_pem = _make_cosign_sig_and_pem(tar_bytes)
        asset = "selfware-linux-x86_64.tar.gz"

        # 1. SHA256SUMS manifest, sidecar .sha256, and explicit --checksums-url (with cosign verification)
        routes = {
            f"/{asset}": (200, tar_bytes, "application/gzip"),
            f"/{asset}.sig": (200, tar_sig, "text/plain"),
            f"/{asset}.pem": (200, tar_pem, "application/x-pem-file"),
            "/SHA256SUMS": (200, f"{tar_sha}  {asset}\n".encode("utf-8"), "text/plain"),
            "/custom/my-sums.txt": (200, f"{tar_sha} *{asset}\n".encode("utf-8"), "text/plain"),
            "/sidecar/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
            "/sidecar/selfware-linux-x86_64.tar.gz.sig": (200, tar_sig, "text/plain"),
            "/sidecar/selfware-linux-x86_64.tar.gz.pem": (200, tar_pem, "application/x-pem-file"),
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
                    _install_mock_cosign(stub_dir)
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
            api_routes[f"/releases/download/v0.9.18/{asset}.sig"] = (
                200,
                tar_sig,
                "text/plain",
            )
            api_routes[f"/releases/download/v0.9.18/{asset}.pem"] = (
                200,
                tar_pem,
                "application/x-pem-file",
            )

            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_fails_closed_on_tampered_or_missing_checksum(self) -> None:
        tar_bytes = _build_mock_tar_gz("tampered")
        tar_sig, tar_pem = _make_cosign_sig_and_pem(tar_bytes)
        wrong_sha = "0" * 64

        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
            "/selfware-linux-x86_64.tar.gz.sig": (200, tar_sig, "text/plain"),
            "/selfware-linux-x86_64.tar.gz.pem": (200, tar_pem, "application/x-pem-file"),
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

            # 3. Missing checksum WITH --allow-unverified AND valid cosign signature succeeds with warning
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)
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
            "-AllowUnverifiedCosign",
            "-FromArchive",
            "verify-blob",
            "--certificate-oidc-issuer",
            "--certificate-identity-regexp",
            "SELFWARE_GITHUB_REPO",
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
            "MOVEFILE_REPLACE_EXISTING",
            "MOVEFILE_WRITE_THROUGH",
            "MoveFileExW",
            "function Replace-FileAtomicDurable",
            "[System.IO.File]::Replace($SourcePath, $DestinationPath, $null, $true)",
            "function Assert-CompatibleInstallTree",
            "function Install-StagedDirectoryInPlace",
            "function Restore-BackupEntryInPlace",
            "$installCommitted = $false",
            "Expand-Archive -Path $archivePath -DestinationPath $stageDir -Force",
            '$destStageDir = Join-Path $InstallDir ".selfware-install-stage.$PID"',
            "Copy-Item -LiteralPath $stagedEntry.FullName -Destination (Join-Path $destStageDir $stagedEntry.Name) -Recurse -Force",
            "Sync-TreeDurable -LiteralPath $destStageDir",
            '$backupDir = Join-Path $InstallDir ".selfware-install-backup-$PID"',
            "Assert-CompatibleInstallTree -StagedItem $stagedEntry -DestinationPath (Join-Path $InstallDir $stagedEntry.Name)",
            "Copy-BackupTreeDurable -SourcePath $existingEntry -DestinationPath $backupTarget",
            "Replace-FileAtomicDurable -SourcePath $destStagedPath -DestinationPath $destPath",
            "Install-StagedDirectoryInPlace -StagedDir $destStagedPath -LiveDir $destPath",
            "Post-install verification failed: missing '$installedExe'.",
            "Remove-InstallEntrySafe -LiteralPath $destStageDir",
            "$installCommitted = $true",
            "Remove-InstallEntrySafe -LiteralPath $backupDir",
            "if ($installCommitted) {",
            'Write-Host "Installed Selfware bundle to: $resolvedInstallDir"',
            "} finally {",
            "if ((-not $installCommitted) -and (-not [string]::IsNullOrWhiteSpace($backupDir)) -and (Test-Path -LiteralPath $backupDir))",
            "Restore-BackupEntryInPlace -BackupPath $backedUpItem.FullName -RestoreTarget $restoreTarget",
            "Remove-InstallEntrySafe -LiteralPath $destStageDir",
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

        # Slice 10 Issue 2 regression: install.ps1 must NEVER pre-move live files, directories,
        # or reparse points to .old-* / displaced_* / $backupTarget before replacement, and its
        # finally rollback must NEVER call Remove-InstallEntrySafe on $restoreTarget before restoring!
        self.assertNotIn('".old-"', ps1_text)
        self.assertNotIn('"displaced_"', ps1_text)
        self.assertNotIn("DisplacedHoldRoot", ps1_text)
        self.assertNotIn("Move-InstallEntrySafe -SourcePath $destPath", ps1_text)
        self.assertNotIn("Move-InstallEntrySafe -SourcePath $liveChildPath", ps1_text)
        self.assertNotIn("Remove-InstallEntrySafe -LiteralPath $restoreTarget", ps1_text)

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
                env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"

                # 1. -Hotpatch preserves models (and symlink target) completely untouched
                res_hp = subprocess.run(
                    [
                        pwsh,
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        str(INSTALL_PS1),
                        "-Hotpatch",
                        "-BaseUrl",
                        srv.base_url,
                        "-Sha256",
                        hotpatch_sha,
                        "-AllowUnverifiedCosign",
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

                    # 2. Full install over a reparse-point models entry fails closed without vacating models
                    res_reparse_fail = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-BaseUrl",
                            srv.base_url,
                            "-Sha256",
                            full_sha,
                            "-AllowUnverifiedCosign",
                            "-InstallDir",
                            str(install_dir),
                            "-NoModifyPath",
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(res_reparse_fail.returncode, 0)
                    self.assertTrue((install_dir / "models").is_symlink())
                    self.assertEqual((install_dir / "selfware.exe").read_bytes(), b"MZ-SELFWARE-HOTPATCH")
                    self.assertEqual(
                        (ext_models / MODEL_FILENAME).read_bytes(),
                        b"GGUF-PRESERVED-WEIGHTS",
                    )

                    # 3. Once the symlink is explicitly removed by the operator, full install populates models in-place
                    (install_dir / "models").unlink()
                    res_full = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-BaseUrl",
                            srv.base_url,
                            "-Sha256",
                            full_sha,
                            "-AllowUnverifiedCosign",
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_awk_fallback_without_python3_handles_nested_uploader_json(self) -> None:
        tar_bytes = _build_mock_tar_gz("awk-nested-ok")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        tar_sig, tar_pem = _make_cosign_sig_and_pem(tar_bytes)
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
            api_routes[f"/releases/download/v0.9.18/{asset}.sig"] = (
                200,
                tar_sig,
                "text/plain",
            )
            api_routes[f"/releases/download/v0.9.18/{asset}.pem"] = (
                200,
                tar_pem,
                "application/x-pem-file",
            )

            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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
                        'for arg in "$@"; do\n'
                        '  case "$arg" in\n'
                        '    */.selfware-install-backup.*/*) exit 1 ;;\n'
                        '  esac\n'
                        'done\n'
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
        self.assertIn("https://github.com/architehc/selfware/releases/latest/download/install.sh", doc_text)
        self.assertIn("https://github.com/architehc/selfware/releases/latest/download/install.ps1", doc_text)
        self.assertNotIn("raw.githubusercontent.com", doc_text)
        self.assertIn("SHA-256", doc_text)
        self.assertIn("cosign", doc_text)
        self.assertIn("--sha256", doc_text)
        self.assertIn("-Sha256", doc_text)
        self.assertIn("--allow-unverified-cosign", doc_text)
        self.assertIn("-AllowUnverifiedCosign", doc_text)
        self.assertIn("selfware boot", doc_text)
        self.assertIn("selfware guide", doc_text)

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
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
            "Copy-Item -LiteralPath $stagedEntry.FullName -Destination (Join-Path $destStageDir $stagedEntry.Name) -Recurse -Force"
        )
        set_env_idx = ps1_text.find('[Environment]::SetEnvironmentVariable("Path"', copy_idx)
        commit_idx = ps1_text.find("$installCommitted = $true", copy_idx)
        remove_backup_idx = ps1_text.find("Remove-InstallEntrySafe -LiteralPath $backupDir", commit_idx)
        clear_backup_idx = ps1_text.find("$backupDir = $null", commit_idx)
        finally_idx = ps1_text.find("} finally {", commit_idx)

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

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_preserves_extra_archive_directory_payload_and_restores_displaced_entry(self) -> None:
        buf = io.BytesIO()
        doc_payload = b"Selfware offline manual v2\n"
        man_payload = b".TH SELFWARE 1\n"
        with tarfile.open(fileobj=buf, mode="w:gz") as tf:
            files = {
                "selfware": (b'#!/bin/sh\necho "selfware extra-dir-v2:$0:$*"\n', 0o755),
                "bin/llama-server": (b"#!/bin/sh\necho llama-server-v2\n", 0o755),
                f"models/{MODEL_FILENAME}": (b"GGUF-WEIGHTS-V2", 0o644),
                "share/doc.txt": (doc_payload, 0o644),
                "share/man/selfware.1": (man_payload, 0o644),
            }
            for name, (data, mode) in files.items():
                info = tarfile.TarInfo(name=name)
                info.size = len(data)
                info.mode = mode
                tf.addfile(info, io.BytesIO(data))
        tar_bytes = buf.getvalue()
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()

        routes = {
            "/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip"),
        }
        with _MockReleaseServer(routes) as srv:
            for existing_mode in ("existing_dir", "displaced_regular_file", "rollback_displaced_file"):
                with tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                    (install_dir / "models").mkdir(parents=True, exist_ok=True)
                    _write_exec(install_dir / "selfware", "#!/bin/sh\necho old-v1\n")
                    _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho old-llama\n")
                    (install_dir / "models" / MODEL_FILENAME).write_bytes(b"GGUF-WEIGHTS-V1")

                    if existing_mode == "existing_dir":
                        (install_dir / "share").mkdir(parents=True, exist_ok=True)
                        (install_dir / "share" / "doc.txt").write_bytes(b"old-doc-v1\n")
                        (install_dir / "share" / "stale.txt").write_bytes(b"obsolete\n")
                    else:
                        (install_dir / "share").write_bytes(b"legacy-regular-file-at-share\n")

                    if existing_mode == "rollback_displaced_file":
                        blocker = tmp_path / "blocker_file"
                        blocker.write_text("not-a-dir\n", encoding="utf-8")
                        target_bin_dir = blocker / "bin"
                    else:
                        target_bin_dir = bin_dir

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
                            str(target_bin_dir),
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )

                    if existing_mode == "rollback_displaced_file":
                        self.assertNotEqual(res.returncode, 0)
                        self.assertTrue((install_dir / "share").is_file())
                        self.assertEqual(
                            (install_dir / "share").read_bytes(),
                            b"legacy-regular-file-at-share\n",
                        )
                    else:
                        self.assertEqual(res.returncode, 0, f"mode={existing_mode}: {res.stdout}\n{res.stderr}")
                        self.assertTrue((install_dir / "share").is_dir())
                        self.assertTrue((install_dir / "share" / "doc.txt").is_file())
                        self.assertEqual((install_dir / "share" / "doc.txt").read_bytes(), doc_payload)
                        self.assertEqual((install_dir / "share" / "man" / "selfware.1").read_bytes(), man_payload)
                        self.assertFalse((install_dir / "share" / "stale.txt").exists())
                        self.assertEqual(list(install_dir.glob(".selfware-install-*")), [])

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_atomic_dir_exchange_fullfsync_backup_and_post_check_stage_cleanup(self) -> None:
        sh_text = INSTALL_SH.read_text(encoding="utf-8")
        for required_token in (
            "F_FULLFSYNC",
            "os.O_RDWR",
            "renamex_np",
            "renameat2",
            'fsync_tree "$BACKUP_DIR"',
            "merge_staged_dir_in_place",
        ):
            self.assertIn(required_token, sh_text, f"Missing {required_token!r} in {INSTALL_SH}")

        # Verify DEST_STAGE_DIR cleanup occurs ONLY after INSTALL_OK=1 on normal commit
        # and ONLY after BACKUP_DIR rollback inside cleanup().
        cleanup_start = sh_text.find("cleanup() {")
        cleanup_end = sh_text.find('\n  exit "$exit_code"\n}', cleanup_start)
        self.assertNotEqual(cleanup_start, -1)
        self.assertNotEqual(cleanup_end, -1)
        cleanup_body = sh_text[cleanup_start:cleanup_end]
        rollback_idx = cleanup_body.find('if [ "$INSTALL_OK" -eq 0 ] && [ -n "$BACKUP_DIR" ]')
        stage_rm_cleanup_idx = cleanup_body.find('rm -rf "$DEST_STAGE_DIR"')
        self.assertNotEqual(rollback_idx, -1)
        self.assertNotEqual(stage_rm_cleanup_idx, -1)
        self.assertLess(
            rollback_idx,
            stage_rm_cleanup_idx,
            "cleanup() must restore from BACKUP_DIR before removing DEST_STAGE_DIR (.old_*)",
        )

        commit_idx = sh_text.find("INSTALL_OK=1", cleanup_end)
        stage_rm_commit_idx = sh_text.find('rm -rf "$DEST_STAGE_DIR"', cleanup_end)
        self.assertNotEqual(commit_idx, -1)
        self.assertNotEqual(stage_rm_commit_idx, -1)
        self.assertLess(
            commit_idx,
            stage_rm_commit_idx,
            "Normal commit path must delete DEST_STAGE_DIR only after verification + wrapper commit (INSTALL_OK=1)",
        )

        # Build bundle with bin/, models/, and extra share/ directory.
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:gz") as tf:
            entries = {
                "selfware": (b'#!/bin/sh\necho "selfware atomic-swap-v2:$0:$*"\n', 0o755),
                "bin/llama-server": (b"#!/bin/sh\necho llama-v2\n", 0o755),
                f"models/{MODEL_FILENAME}": (b"GGUF-ATOMIC-V2", 0o644),
                "share/info.txt": (b"info-v2\n", 0o644),
            }
            for name, (data, mode) in entries.items():
                info = tarfile.TarInfo(name=name)
                info.size = len(data)
                info.mode = mode
                tf.addfile(info, io.BytesIO(data))
        tar_bytes = buf.getvalue()
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()

        routes = {"/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip")}
        with _MockReleaseServer(routes) as srv:
            # Exercise BOTH: (1) python3 ctypes atomic directory exchange + cp -p backup fallback (ln fails),
            # and (2) no-python3 in-place directory merge fallback.
            for mode in ("ctypes_exchange_and_cp_backup", "no_python_in_place_merge"):
                with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    if mode == "ctypes_exchange_and_cp_backup":
                        real_ln = shutil.which("ln")
                        self.assertIsNotNone(real_ln)
                        # Force hardlink backup `ln src dst` (without `-s`) to fail so `cp -p` + `fsync_path` runs!
                        _write_exec(
                            stub_dir / "ln",
                            (
                                "#!/usr/bin/env bash\n"
                                'if [ "${1:-}" = "-s" ]; then\n'
                                f'  exec "{real_ln}" "$@"\n'
                                "fi\n"
                                "exit 1\n"
                            ),
                        )

                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    for sub in ("bin", "models", "share"):
                        (install_dir / sub).mkdir(parents=True, exist_ok=True)
                    _write_exec(install_dir / "selfware", "#!/bin/sh\necho old-v1\n")
                    _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho llama-v1\n")
                    _write_exec(install_dir / "bin" / "obsolete-helper", "#!/bin/sh\necho stale\n")
                    (install_dir / "models" / MODEL_FILENAME).write_bytes(b"GGUF-ATOMIC-V1")
                    (install_dir / "share" / "info.txt").write_bytes(b"info-v1\n")

                    missing_observed: list[str] = []
                    stop_flag = threading.Event()

                    def _watch_live_paths() -> None:
                        watched = [
                            install_dir / "selfware",
                            install_dir / "bin",
                            install_dir / "bin" / "llama-server",
                            install_dir / "models",
                            install_dir / "models" / MODEL_FILENAME,
                            install_dir / "share",
                            install_dir / "share" / "info.txt",
                        ]
                        while not stop_flag.is_set():
                            for p in watched:
                                if not p.exists():
                                    missing_observed.append(str(p))

                    watcher = threading.Thread(target=_watch_live_paths, daemon=True)
                    watcher.start()
                    try:
                        env = os.environ.copy()
                        if mode == "no_python_in_place_merge":
                            env["PATH"] = _make_no_python_path(tmp_path, [stub_dir])
                        else:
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
                    finally:
                        stop_flag.set()
                        watcher.join(timeout=2)

                    self.assertEqual(res.returncode, 0, f"mode={mode}: {res.stdout}\n{res.stderr}")
                    self.assertEqual(
                        missing_observed,
                        [],
                        f"Live paths disappeared during {mode} upgrade: {missing_observed[:5]}",
                    )
                    self.assertEqual((install_dir / "models" / MODEL_FILENAME).read_bytes(), b"GGUF-ATOMIC-V2")
                    self.assertEqual((install_dir / "share" / "info.txt").read_bytes(), b"info-v2\n")
                    self.assertFalse((install_dir / "bin" / "obsolete-helper").exists())
                    self.assertEqual(list(install_dir.glob(".selfware-install-*")), [])

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_fails_closed_without_vacating_live_entry_when_exchange_unavailable(self) -> None:
        sh_text = INSTALL_SH.read_text(encoding="utf-8")
        # Slice 10 Issue 1: never mv a live file or directory aside before the replacement occupies that path.
        self.assertNotIn('mv "$INSTALL_DIR/selfware" "${DEST_STAGE_DIR}/.old_selfware"', sh_text)
        self.assertNotIn('mv "$live_dir" "$swap_old"', sh_text)
        self.assertNotIn('mv "$target_entry" "${DEST_STAGE_DIR}/.old_extra_', sh_text)

        tar_bytes = _build_mock_tar_gz("no-exchange-fail-closed")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        routes = {"/selfware-linux-x86_64.tar.gz": (200, tar_bytes, "application/gzip")}

        with _MockReleaseServer(routes) as srv:
            for conflict_case in ("selfware_is_dir", "bin_child_is_dir", "models_is_file", "extra_file_is_dir"):
                with self.subTest(conflict=conflict_case), tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    install_dir.mkdir(parents=True, exist_ok=True)

                    watched: list[Path] = []
                    if conflict_case == "selfware_is_dir":
                        (install_dir / "selfware").mkdir(parents=True, exist_ok=True)
                        (install_dir / "selfware" / "keep.txt").write_bytes(b"KEEP-DIR")
                        watched.extend([install_dir / "selfware", install_dir / "selfware" / "keep.txt"])
                    elif conflict_case == "bin_child_is_dir":
                        _write_exec(install_dir / "selfware", "#!/bin/sh\necho old-v1\n")
                        (install_dir / "bin" / "llama-server").mkdir(parents=True, exist_ok=True)
                        (install_dir / "bin" / "llama-server" / "keep.txt").write_bytes(b"KEEP-LLAMA-DIR")
                        watched.extend(
                            [
                                install_dir / "selfware",
                                install_dir / "bin" / "llama-server",
                                install_dir / "bin" / "llama-server" / "keep.txt",
                            ]
                        )
                    elif conflict_case == "models_is_file":
                        _write_exec(install_dir / "selfware", "#!/bin/sh\necho old-v1\n")
                        (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                        _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho old-llama\n")
                        (install_dir / "models").write_bytes(b"KEEP-MODELS-FILE")
                        watched.extend([install_dir / "selfware", install_dir / "models"])
                    else:
                        _write_exec(install_dir / "selfware", "#!/bin/sh\necho old-v1\n")
                        (install_dir / "bin").mkdir(parents=True, exist_ok=True)
                        _write_exec(install_dir / "bin" / "llama-server", "#!/bin/sh\necho old-llama\n")
                        (install_dir / "models").mkdir(parents=True, exist_ok=True)
                        (install_dir / "models" / MODEL_FILENAME).write_bytes(b"KEEP-GGUF")
                        (install_dir / "README.md").mkdir(parents=True, exist_ok=True)
                        (install_dir / "README.md" / "keep.txt").write_bytes(b"KEEP-README-DIR")
                        watched.extend([install_dir / "README.md", install_dir / "README.md" / "keep.txt"])

                    missing_observed: list[str] = []
                    stop_flag = threading.Event()

                    def _watch() -> None:
                        while not stop_flag.is_set():
                            for p in watched:
                                if not p.exists():
                                    missing_observed.append(str(p))

                    watcher = threading.Thread(target=_watch, daemon=True)
                    watcher.start()
                    try:
                        env = os.environ.copy()
                        env["PATH"] = _make_no_python_path(tmp_path, [stub_dir])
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
                    finally:
                        stop_flag.set()
                        watcher.join(timeout=2)

                    self.assertNotEqual(res.returncode, 0, f"conflict={conflict_case}: {res.stdout}\n{res.stderr}")
                    self.assertIn("atomic exchange", res.stderr)
                    self.assertEqual(
                        missing_observed,
                        [],
                        f"Live entry disappeared during fail-closed {conflict_case}: {missing_observed[:5]}",
                    )
                    for p in watched:
                        self.assertTrue(p.exists(), f"Expected {p} to remain untouched")
                    self.assertEqual(list(install_dir.glob(".selfware-install-*")), [])

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_cosign_verify_blob_pass_tamper_missing_and_pinned_fallback(self) -> None:
        asset = "selfware-linux-x86_64.tar.gz"
        good_bytes = _build_mock_tar_gz("cosign-verified")
        good_sha = hashlib.sha256(good_bytes).hexdigest()
        good_sig, good_pem = _make_cosign_sig_and_pem(good_bytes, repo="architehc/selfware")
        forged_sig, _ = _make_cosign_sig_and_pem(b"tampered-payload")
        _, wrong_repo_pem = _make_cosign_sig_and_pem(good_bytes, repo="attacker-org/selfware")
        custom_sig, custom_pem = _make_cosign_sig_and_pem(good_bytes, repo="enterprise-org/selfware")

        routes: dict[str, tuple[int, bytes, str]] = {
            f"/good/{asset}": (200, good_bytes, "application/gzip"),
            f"/good/{asset}.sig": (200, good_sig, "text/plain"),
            f"/good/{asset}.pem": (200, good_pem, "application/x-pem-file"),
            "/good/SHA256SUMS": (200, f"{good_sha}  {asset}\n".encode("utf-8"), "text/plain"),
            f"/badsig/{asset}": (200, good_bytes, "application/gzip"),
            f"/badsig/{asset}.sig": (200, forged_sig, "text/plain"),
            f"/badsig/{asset}.pem": (200, good_pem, "application/x-pem-file"),
            "/badsig/SHA256SUMS": (200, f"{good_sha}  {asset}\n".encode("utf-8"), "text/plain"),
            f"/wrongid/{asset}": (200, good_bytes, "application/gzip"),
            f"/wrongid/{asset}.sig": (200, good_sig, "text/plain"),
            f"/wrongid/{asset}.pem": (200, wrong_repo_pem, "application/x-pem-file"),
            "/wrongid/SHA256SUMS": (200, f"{good_sha}  {asset}\n".encode("utf-8"), "text/plain"),
            f"/nosig/{asset}": (200, good_bytes, "application/gzip"),
            "/nosig/SHA256SUMS": (200, f"{good_sha}  {asset}\n".encode("utf-8"), "text/plain"),
            f"/custom/{asset}": (200, good_bytes, "application/gzip"),
            f"/custom/{asset}.sig": (200, custom_sig, "text/plain"),
            f"/custom/{asset}.pem": (200, custom_pem, "application/x-pem-file"),
            "/custom/SHA256SUMS": (200, f"{good_sha}  {asset}\n".encode("utf-8"), "text/plain"),
        }

        with _MockReleaseServer(routes) as srv:
            # 1. Mock cosign pass (default architehc/selfware OIDC identity)
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res_ok = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        f"{srv.base_url}/good",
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
                self.assertEqual(res_ok.returncode, 0, res_ok.stdout + res_ok.stderr)
                self.assertIn("Verified cosign keyless signature (architehc/selfware)", res_ok.stdout)
                self.assertTrue((install_dir / "selfware").is_file())

            # 2. Custom SELFWARE_GITHUB_REPO override succeeds for matching cert and refuses default cert
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                env["SELFWARE_GITHUB_REPO"] = "enterprise-org/selfware"
                res_custom = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        f"{srv.base_url}/custom",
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
                self.assertEqual(res_custom.returncode, 0, res_custom.stdout + res_custom.stderr)
                self.assertIn("Verified cosign keyless signature (enterprise-org/selfware)", res_custom.stdout)

            # 3. Bad signature, forged OIDC cert identity, and missing .sig/.pem ALL fail closed
            for sub_route, expected_err in (
                ("/badsig", "Cosign cryptographic signature verification failed"),
                ("/wrongid", "Cosign cryptographic signature verification failed"),
                ("/nosig", "Missing or empty cosign signature bundle"),
            ):
                with self.subTest(route=sub_route), tempfile.TemporaryDirectory() as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    _install_mock_cosign(stub_dir)
                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    env = os.environ.copy()
                    env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                    res_fail = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--base-url",
                            f"{srv.base_url}{sub_route}",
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
                    self.assertIn(expected_err, res_fail.stderr)
                    self.assertFalse((install_dir / "selfware").exists())

            # 4. Missing cosign WITHOUT explicit --sha256 fails closed with remediation instructions
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"
                res_nocosign = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        f"{srv.base_url}/good",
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
                self.assertNotEqual(res_nocosign.returncode, 0)
                self.assertIn("is not installed and no explicit --sha256", res_nocosign.stderr)
                self.assertFalse((install_dir / "selfware").exists())

            # 5. --allow-unverified-cosign WITHOUT --sha256 fails closed; WITH explicit --sha256 succeeds
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

                res_unpaired = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        f"{srv.base_url}/nosig",
                        "--allow-unverified-cosign",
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
                self.assertNotEqual(res_unpaired.returncode, 0)
                self.assertIn("requires an explicit caller-pinned --sha256", res_unpaired.stderr)
                self.assertFalse((install_dir / "selfware").exists())

                res_pinned = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        f"{srv.base_url}/nosig",
                        "--sha256",
                        good_sha,
                        "--allow-unverified-cosign",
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
                self.assertEqual(res_pinned.returncode, 0, res_pinned.stdout + res_pinned.stderr)
                self.assertIn("--allow-unverified-cosign", res_pinned.stderr)
                self.assertTrue((install_dir / "selfware").is_file())

            # 6. Local offline --from-archive works without cosign/network and still enforces --sha256
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                local_archive = tmp_path / asset
                local_archive.write_bytes(good_bytes)
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"

                res_bad_offline = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--from-archive",
                        str(local_archive),
                        "--sha256",
                        "0" * 64,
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
                self.assertNotEqual(res_bad_offline.returncode, 0)
                self.assertIn("SHA-256 checksum mismatch", res_bad_offline.stderr)
                self.assertFalse((install_dir / "selfware").exists())

                res_ok_offline = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--from-archive",
                        str(local_archive),
                        "--sha256",
                        good_sha,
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
                self.assertEqual(res_ok_offline.returncode, 0, res_ok_offline.stdout + res_ok_offline.stderr)
                self.assertTrue((install_dir / "selfware").is_file())

    def test_release_workflow_and_ps1_cosign_verification_contract(self) -> None:
        release_yml = (REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        self.assertRegex(release_yml, r"sigstore/cosign-installer@[0-9a-f]{40}\b")
        self.assertIn("cosign verify-blob", release_yml)
        self.assertIn('--certificate-oidc-issuer "https://token.actions.githubusercontent.com"', release_yml)
        # Rule-2 tightening (P1/P2 #9a): pin tag prefix `refs/tags/v.+` and permit trusted
        # manual `workflow_dispatch` runs from `refs/heads/main` (enforced in `resolve`).
        self.assertIn(
            r'--certificate-identity-regexp "^https://github\.com/${GITHUB_REPOSITORY}/\.github/workflows/release\.yml@refs/(tags/v.+|heads/main)$"',
            release_yml,
        )
        self.assertIn('"refs/tags/${RELEASE_TAG}"|"refs/heads/main"', release_yml)
        self.assertIn("SHA256SUMS", release_yml)

        sh_text = INSTALL_SH.read_text(encoding="utf-8")
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")
        self.assertIn(r"@refs/(tags/v.+|heads/main)$", sh_text)
        self.assertIn(r"@refs/(tags/v.+|heads/main)$", ps1_text)

        verify_idx = ps1_text.find("verify-blob")
        expand_idx = ps1_text.find("Expand-Archive -Path $archivePath")
        self.assertNotEqual(verify_idx, -1)
        self.assertNotEqual(expand_idx, -1)
        self.assertLess(
            verify_idx,
            expand_idx,
            "install.ps1 must verify cosign signature before Expand-Archive",
        )

        # Windows PowerShell 5.1 guard: both cosign `2>&1` calls must temporarily set
        # `$ErrorActionPreference = "Continue"` so `cosign.exe` writing `"Verified OK"` to stderr
        # with `$LASTEXITCODE -eq 0` never triggers a terminating NativeCommandError.
        self.assertEqual(
            ps1_text.count("$cosignOutput = & $cosignCmd.Source @cosignArgs 2>&1"),
            2,
            "Both local and remote cosign verify-blob calls must use @cosignArgs under $ErrorActionPreference = 'Continue'",
        )
        self.assertGreaterEqual(ps1_text.count('$ErrorActionPreference = "Continue"'), 2)
        self.assertGreaterEqual(ps1_text.count("$ErrorActionPreference = $prevEap"), 2)
        self.assertEqual(ps1_text.count("if ($cosignExit -ne 0)"), 2)

        pwsh = shutil.which("pwsh")
        if pwsh:
            win_buf = io.BytesIO()
            with zipfile.ZipFile(win_buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                zf.writestr("selfware.exe", b"MZ-SELFWARE-REMOTE-COSIGN")
                zf.writestr("vcruntime140.dll", b"MZ-VCRUNTIME")
                zf.writestr("bin/llama-server.exe", b"MZ-LLAMA")
                zf.writestr(f"models/{MODEL_FILENAME}", b"GGUF-WEIGHTS")
            win_bytes = win_buf.getvalue()
            win_sha = hashlib.sha256(win_bytes).hexdigest()
            win_sig, win_pem = _make_cosign_sig_and_pem(win_bytes, repo="architehc/selfware")
            win_asset = "selfware-windows-x86_64.zip"
            routes = {
                f"/{win_asset}": (200, win_bytes, "application/zip"),
                f"/{win_asset}.sig": (200, win_sig, "text/plain"),
                f"/{win_asset}.pem": (200, win_pem, "application/x-pem-file"),
                "/SHA256SUMS": (200, f"{win_sha}  {win_asset}\n".encode("utf-8"), "text/plain"),
            }
            with _MockReleaseServer(routes) as srv, tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = tmp_path / "stubs"
                stub_dir.mkdir()
                _install_mock_cosign(stub_dir)
                idir = tmp_path / "win_remote_install"
                env = os.environ.copy()
                env["PROCESSOR_ARCHITECTURE"] = "AMD64"
                env["PATH"] = f"{stub_dir}{os.pathsep}{env.get('PATH', '')}"
                env.pop("SELFWARE_COSIGN_BIN", None)
                env.pop("SELFWARE_SHA256", None)
                env.pop("SELFWARE_ALLOW_UNVERIFIED_COSIGN", None)
                proc = subprocess.run(
                    [
                        pwsh,
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        str(INSTALL_PS1),
                        "-BaseUrl",
                        srv.base_url,
                        "-InstallDir",
                        str(idir),
                        "-NoModifyPath",
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if "Unsupported Windows architecture" not in (proc.stdout + proc.stderr):
                    self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                    self.assertIn("Verified cosign keyless signature (architehc/selfware)", proc.stdout)
                    self.assertTrue((idir / "selfware.exe").is_file())

                    # Without cosign installed and without explicit -Sha256 / -AllowUnverifiedCosign,
                    # remote download MUST fail closed with the cryptographic verification error!
                    no_cosign_env = os.environ.copy()
                    no_cosign_env["PROCESSOR_ARCHITECTURE"] = "AMD64"
                    no_cosign_env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"
                    no_cosign_env.pop("SELFWARE_SHA256", None)
                    no_cosign_env.pop("SELFWARE_ALLOW_UNVERIFIED_COSIGN", None)
                    idir_fail = tmp_path / "win_remote_no_cosign_fail"
                    proc_fail = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-BaseUrl",
                            srv.base_url,
                            "-InstallDir",
                            str(idir_fail),
                            "-NoModifyPath",
                        ],
                        env=no_cosign_env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(proc_fail.returncode, 0)
                    self.assertIn(
                        "Cannot cryptographically verify remote release archive",
                        _unwrap_pwsh_error_output(proc_fail.stdout + proc_fail.stderr),
                    )
                    self.assertFalse((idir_fail / "selfware.exe").exists())

                    # With explicit -Sha256 <expected_sha> -AllowUnverifiedCosign when cosign is absent,
                    # remote download + install succeeds cleanly.
                    idir_pinned = tmp_path / "win_remote_pinned_no_cosign"
                    proc_pinned = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-BaseUrl",
                            srv.base_url,
                            "-Sha256",
                            win_sha,
                            "-AllowUnverifiedCosign",
                            "-InstallDir",
                            str(idir_pinned),
                            "-NoModifyPath",
                        ],
                        env=no_cosign_env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(proc_pinned.returncode, 0, proc_pinned.stdout + proc_pinned.stderr)
                    self.assertTrue((idir_pinned / "selfware.exe").is_file())

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_accepts_manual_dispatch_main_oid_and_rejects_untrusted_refs(self) -> None:
        asset_name = "selfware-linux-x86_64.tar.gz"
        archive_bytes = _build_mock_tar_gz()
        archive_sha = hashlib.sha256(archive_bytes).hexdigest()

        for git_ref, expect_ok in (
            ("refs/tags/v0.9.20", True),
            ("refs/heads/main", True),
            ("refs/heads/feature-branch", False),
            ("refs/tags/unprefixed-tag", False),
            ("refs/pull/42/merge", False),
        ):
            with self.subTest(git_ref=git_ref), tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                _install_mock_cosign(stub_dir)

                sig_bytes, pem_bytes = _make_cosign_sig_and_pem(archive_bytes, ref=git_ref)
                sums_bytes = f"{archive_sha}  {asset_name}\n".encode("utf-8")
                sums_sig, sums_pem = _make_cosign_sig_and_pem(sums_bytes, ref=git_ref)

                routes = {
                    f"/releases/{asset_name}": (200, archive_bytes, "application/gzip"),
                    f"/releases/{asset_name}.sig": (200, sig_bytes, "text/plain"),
                    f"/releases/{asset_name}.pem": (200, pem_bytes, "application/x-pem-file"),
                    "/releases/SHA256SUMS": (200, sums_bytes, "text/plain"),
                    "/releases/SHA256SUMS.sig": (200, sums_sig, "text/plain"),
                    "/releases/SHA256SUMS.pem": (200, sums_pem, "application/x-pem-file"),
                }

                with _MockReleaseServer(routes) as srv:
                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    env = os.environ.copy()
                    env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--base-url",
                            f"{srv.base_url}/releases",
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
                    if expect_ok:
                        self.assertEqual(res.returncode, 0, f"{git_ref}: {res.stdout}\n{res.stderr}")
                        self.assertTrue((install_dir / "selfware").is_file())
                    else:
                        self.assertNotEqual(res.returncode, 0, f"expected {git_ref} to fail closed")
                        self.assertFalse((install_dir / "selfware").exists())

    def test_from_archive_requires_trust_pin_cosign_or_allow_unverified_in_sh_and_ps1(self) -> None:
        asset = "selfware-linux-x86_64.tar.gz"
        good_bytes = _build_mock_tar_gz("offline-trust-pin")
        good_sha = hashlib.sha256(good_bytes).hexdigest()
        good_sig, good_pem = _make_cosign_sig_and_pem(good_bytes, repo="architehc/selfware")
        forged_sig, _ = _make_cosign_sig_and_pem(b"tampered-offline-payload")

        def _run_sh_offline(
            tmp_root: Path,
            tag: str,
            extra_args: list[str],
            *,
            with_cosign: bool = False,
            sidecar_sha: str | None = None,
            sig_pem: tuple[bytes, bytes] | None = None,
            extra_env: dict[str, str] | None = None,
        ) -> tuple[subprocess.CompletedProcess[str], Path]:
            case_dir = tmp_root / tag
            case_dir.mkdir(parents=True, exist_ok=True)
            stub_dir = _make_uname_stub_dir(case_dir, "Linux", "x86_64")
            if with_cosign:
                _install_mock_cosign(stub_dir)
            archive_file = case_dir / asset
            archive_file.write_bytes(good_bytes)
            if sidecar_sha is not None:
                (case_dir / f"{asset}.sha256").write_text(f"{sidecar_sha}  {asset}\n", encoding="utf-8")
            if sig_pem is not None:
                (case_dir / f"{asset}.sig").write_bytes(sig_pem[0])
                (case_dir / f"{asset}.pem").write_bytes(sig_pem[1])

            install_dir = case_dir / "install"
            bin_dir = case_dir / "bin"
            env = os.environ.copy()
            env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
            env.pop("SELFWARE_SHA256", None)
            env.pop("SELFWARE_CHECKSUMS_URL", None)
            env.pop("SELFWARE_ALLOW_UNVERIFIED", None)
            env.pop("SELFWARE_ALLOW_UNVERIFIED_COSIGN", None)
            if not with_cosign:
                env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"
            if extra_env:
                env.update(extra_env)

            proc = subprocess.run(
                [
                    "bash",
                    str(INSTALL_SH),
                    "--from-archive",
                    str(archive_file),
                    "--install-dir",
                    str(install_dir),
                    "--bin-dir",
                    str(bin_dir),
                    "--no-modify-path",
                    *extra_args,
                ],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            return proc, install_dir

        if os.name != "nt":
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)

                # 1. --from-archive with NO --sha256 and NO --allow-unverified -> fails closed
                res_no_pin, dir_no_pin = _run_sh_offline(tmp_path, "sh_no_pin", [])
                self.assertNotEqual(res_no_pin.returncode, 0)
                self.assertIn("Refusing to install unverified local archive", res_no_pin.stderr)
                self.assertIn("--sha256", res_no_pin.stderr)
                self.assertIn("--allow-unverified", res_no_pin.stderr)
                self.assertFalse((dir_no_pin / "selfware").exists())

                # 2. --from-archive with ONLY an unauthenticated local .sha256 sidecar (no cosign, no --sha256, no --allow-unverified) -> fails closed
                res_sidecar_only, dir_sidecar_only = _run_sh_offline(
                    tmp_path,
                    "sh_sidecar_only",
                    [],
                    sidecar_sha=good_sha,
                )
                self.assertNotEqual(res_sidecar_only.returncode, 0)
                self.assertIn("not an independent trust root", res_sidecar_only.stderr)
                self.assertIn("--sha256", res_sidecar_only.stderr)
                self.assertIn("--allow-unverified", res_sidecar_only.stderr)
                self.assertFalse((dir_sidecar_only / "selfware").exists())

                # 2b. --from-archive with --allow-unverified-cosign and NO --sha256 -> fails closed
                res_bad_cosign_flag, dir_bad_cosign_flag = _run_sh_offline(
                    tmp_path,
                    "sh_bad_cosign_flag",
                    ["--allow-unverified-cosign"],
                    sidecar_sha=good_sha,
                )
                self.assertNotEqual(res_bad_cosign_flag.returncode, 0)
                self.assertIn("requires an explicit caller-pinned --sha256", res_bad_cosign_flag.stderr)
                self.assertFalse((dir_bad_cosign_flag / "selfware").exists())

                # 3. --from-archive with explicit --sha256 <good> -> succeeds
                res_pinned, dir_pinned = _run_sh_offline(
                    tmp_path,
                    "sh_pinned",
                    ["--sha256", good_sha],
                )
                self.assertEqual(res_pinned.returncode, 0, res_pinned.stdout + res_pinned.stderr)
                self.assertIn("Verified SHA-256 (explicit --sha256)", res_pinned.stdout)
                self.assertTrue((dir_pinned / "selfware").is_file())

                # 3b. --from-archive with explicit --checksums-url <good> -> succeeds
                sums_routes = {"/SHA256SUMS": (200, f"{good_sha}  {asset}\n".encode("utf-8"), "text/plain")}
                with _MockReleaseServer(sums_routes) as sums_srv:
                    res_url_pin, dir_url_pin = _run_sh_offline(
                        tmp_path,
                        "sh_url_pin",
                        ["--checksums-url", f"{sums_srv.base_url}/SHA256SUMS"],
                    )
                    self.assertEqual(res_url_pin.returncode, 0, res_url_pin.stdout + res_url_pin.stderr)
                    self.assertIn("Verified SHA-256 (explicit --checksums-url", res_url_pin.stdout)
                    self.assertTrue((dir_url_pin / "selfware").is_file())

                # 3c. --from-archive with verified local cosign .sig + .pem -> succeeds (and verifies local .sha256 if present)
                res_cosign_ok, dir_cosign_ok = _run_sh_offline(
                    tmp_path,
                    "sh_cosign_ok",
                    [],
                    with_cosign=True,
                    sidecar_sha=good_sha,
                    sig_pem=(good_sig, good_pem),
                )
                self.assertEqual(res_cosign_ok.returncode, 0, res_cosign_ok.stdout + res_cosign_ok.stderr)
                self.assertIn("Verified SHA-256 (local sidecar", res_cosign_ok.stdout)
                self.assertIn("Verified cosign keyless signature (architehc/selfware)", res_cosign_ok.stdout)
                self.assertTrue((dir_cosign_ok / "selfware").is_file())

                # Forged local cosign .sig fails closed (even with matching .sha256 or --allow-unverified!)
                res_cosign_forged, dir_cosign_forged = _run_sh_offline(
                    tmp_path,
                    "sh_cosign_forged",
                    ["--allow-unverified"],
                    with_cosign=True,
                    sidecar_sha=good_sha,
                    sig_pem=(forged_sig, good_pem),
                )
                self.assertNotEqual(res_cosign_forged.returncode, 0)
                self.assertIn("Cosign cryptographic signature verification failed", res_cosign_forged.stderr)
                self.assertFalse((dir_cosign_forged / "selfware").exists())

                # 4. --from-archive with --allow-unverified (and SELFWARE_ALLOW_UNVERIFIED=1) -> succeeds with unmistakable warning
                res_unverified, dir_unverified = _run_sh_offline(
                    tmp_path,
                    "sh_allow_unverified",
                    ["--allow-unverified"],
                )
                self.assertEqual(res_unverified.returncode, 0, res_unverified.stdout + res_unverified.stderr)
                self.assertIn("Warning:", res_unverified.stderr)
                self.assertIn("--from-archive", res_unverified.stderr)
                self.assertIn("--allow-unverified", res_unverified.stderr)
                self.assertTrue((dir_unverified / "selfware").is_file())

                res_env_unverified, dir_env_unverified = _run_sh_offline(
                    tmp_path,
                    "sh_env_allow_unverified",
                    [],
                    sidecar_sha=good_sha,
                    extra_env={"SELFWARE_ALLOW_UNVERIFIED": "1"},
                )
                self.assertEqual(
                    res_env_unverified.returncode,
                    0,
                    res_env_unverified.stdout + res_env_unverified.stderr,
                )
                self.assertIn("Warning:", res_env_unverified.stderr)
                self.assertIn("--allow-unverified", res_env_unverified.stderr)
                self.assertTrue((dir_env_unverified / "selfware").is_file())

                # Mismatched local .sha256 sidecar STILL fails closed even when --allow-unverified is passed!
                res_bad_sidecar_unverified, dir_bad_sidecar_unverified = _run_sh_offline(
                    tmp_path,
                    "sh_bad_sidecar_unverified",
                    ["--allow-unverified"],
                    sidecar_sha="0" * 64,
                )
                self.assertNotEqual(res_bad_sidecar_unverified.returncode, 0)
                self.assertIn("SHA-256 checksum mismatch", res_bad_sidecar_unverified.stderr)
                self.assertFalse((dir_bad_sidecar_unverified / "selfware").exists())


        # Verify install.ps1 -FromArchive trust-pin contract statically (always) AND via pwsh when available
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")
        self.assertIn('$allowUnverifiedFlag = $AllowUnverified.IsPresent -or ($env:SELFWARE_ALLOW_UNVERIFIED -eq "1")', ps1_text)
        self.assertIn("if ($allowUnverifiedCosignFlag -and (-not $callerPinnedSha256))", ps1_text)
        self.assertIn("if ((-not $callerTrustPin) -and (-not $cosignVerified))", ps1_text)
        self.assertIn(
            "unauthenticated local sidecar '$FromArchive.sha256' is not an independent trust root",
            ps1_text,
        )
        self.assertIn(
            "Refusing to install unverified local archive '$FromArchive' (-FromArchive)",
            ps1_text,
        )
        self.assertIn("proceeding unverified only because -AllowUnverified was passed.", ps1_text)

        # Ensure `$callerTrustPin = $true` is set ONLY in explicit -Sha256 and -ChecksumsUrl branches (2 occurrences),
        # NEVER in the local `$FromArchive.sha256` sidecar branch, and gate runs before Expand-Archive.
        self.assertEqual(ps1_text.count("$callerTrustPin = $true"), 2)
        gate_idx = ps1_text.find("if ((-not $callerTrustPin) -and (-not $cosignVerified))")
        expand_idx = ps1_text.find("Expand-Archive -Path $archivePath")
        self.assertNotEqual(gate_idx, -1)
        self.assertLess(gate_idx, expand_idx)

        pwsh = shutil.which("pwsh")
        if pwsh:
            win_buf = io.BytesIO()
            with zipfile.ZipFile(win_buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                zf.writestr("selfware.exe", b"MZ-SELFWARE-OFFLINE")
                zf.writestr("vcruntime140.dll", b"MZ-VCRUNTIME")
                zf.writestr("bin/llama-server.exe", b"MZ-LLAMA")
                zf.writestr(f"models/{MODEL_FILENAME}", b"GGUF-WEIGHTS")
            win_zip_bytes = win_buf.getvalue()
            win_sha = hashlib.sha256(win_zip_bytes).hexdigest()
            win_sig, win_pem = _make_cosign_sig_and_pem(win_zip_bytes, repo="architehc/selfware")

            with tempfile.TemporaryDirectory() as tmp_ps:
                ps_root = Path(tmp_ps)
                stub_dir = ps_root / "stubs"
                stub_dir.mkdir()
                _install_mock_cosign(stub_dir)

                def _run_ps1_offline(
                    tag: str,
                    extra_args: list[str],
                    *,
                    with_cosign: bool = False,
                    sidecar_sha: str | None = None,
                    with_sig_pem: bool = False,
                ) -> tuple[subprocess.CompletedProcess[str], Path]:
                    cdir = ps_root / tag
                    cdir.mkdir(parents=True, exist_ok=True)
                    zpath = cdir / "selfware-windows-x86_64.zip"
                    zpath.write_bytes(win_zip_bytes)
                    if sidecar_sha is not None:
                        (cdir / "selfware-windows-x86_64.zip.sha256").write_text(
                            f"{sidecar_sha}  selfware-windows-x86_64.zip\n",
                            encoding="utf-8",
                        )
                    if with_sig_pem:
                        (cdir / "selfware-windows-x86_64.zip.sig").write_bytes(win_sig)
                        (cdir / "selfware-windows-x86_64.zip.pem").write_bytes(win_pem)
                    idir = cdir / "win_install"
                    env = os.environ.copy()
                    env["PROCESSOR_ARCHITECTURE"] = "AMD64"
                    env.pop("SELFWARE_SHA256", None)
                    env.pop("SELFWARE_CHECKSUMS_URL", None)
                    env.pop("SELFWARE_ALLOW_UNVERIFIED", None)
                    if with_cosign:
                        env["PATH"] = f"{stub_dir}{os.pathsep}{env.get('PATH', '')}"
                        env.pop("SELFWARE_COSIGN_BIN", None)
                    else:
                        env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"
                    proc = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-FromArchive",
                            str(zpath),
                            "-InstallDir",
                            str(idir),
                            "-NoModifyPath",
                            *extra_args,
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    return proc, idir

                # Probe if host OSArchitecture is X64/AMD64 before running runtime assertions
                probe_res, _ = _run_ps1_offline("ps_probe", ["-DryRun"])
                if "Unsupported Windows architecture" not in (probe_res.stdout + probe_res.stderr):
                    # 1. No -Sha256 and no -AllowUnverified -> fails closed
                    p_nopin, d_nopin = _run_ps1_offline("ps_no_pin", [])
                    self.assertNotEqual(p_nopin.returncode, 0)
                    self.assertIn(
                        "Refusing to install unverified local archive",
                        _unwrap_pwsh_error_output(p_nopin.stdout + p_nopin.stderr),
                    )
                    self.assertFalse((d_nopin / "selfware.exe").exists())

                    # 2. Only local .sha256 sidecar without cosign / -Sha256 / -AllowUnverified -> fails closed
                    p_side, d_side = _run_ps1_offline("ps_sidecar_only", [], sidecar_sha=win_sha)
                    self.assertNotEqual(p_side.returncode, 0)
                    self.assertIn(
                        "not an independent trust root",
                        _unwrap_pwsh_error_output(p_side.stdout + p_side.stderr),
                    )
                    self.assertFalse((d_side / "selfware.exe").exists())

                    # 3. Explicit -Sha256 <good> -> succeeds
                    p_pin, d_pin = _run_ps1_offline("ps_pinned", ["-Sha256", win_sha])
                    self.assertEqual(p_pin.returncode, 0, p_pin.stdout + p_pin.stderr)
                    self.assertTrue((d_pin / "selfware.exe").is_file())

                    # 4. Verified local cosign .sig + .pem -> succeeds
                    p_cos, d_cos = _run_ps1_offline(
                        "ps_cosign",
                        [],
                        with_cosign=True,
                        sidecar_sha=win_sha,
                        with_sig_pem=True,
                    )
                    self.assertEqual(p_cos.returncode, 0, p_cos.stdout + p_cos.stderr)
                    self.assertTrue((d_cos / "selfware.exe").is_file())

                    # 5. -AllowUnverified -> succeeds with warning (and still fails on mismatched .sha256!)
                    p_unv, d_unv = _run_ps1_offline("ps_unverified", ["-AllowUnverified"])
                    self.assertEqual(p_unv.returncode, 0, p_unv.stdout + p_unv.stderr)
                    self.assertIn("-AllowUnverified", _unwrap_pwsh_error_output(p_unv.stdout + p_unv.stderr))
                    self.assertTrue((d_unv / "selfware.exe").is_file())

                    p_bad_unv, d_bad_unv = _run_ps1_offline(
                        "ps_bad_sidecar_unv",
                        ["-AllowUnverified"],
                        sidecar_sha="0" * 64,
                    )
                    self.assertNotEqual(p_bad_unv.returncode, 0)
                    self.assertIn(
                        "SHA-256 checksum mismatch",
                        _unwrap_pwsh_error_output(p_bad_unv.stdout + p_bad_unv.stderr),
                    )
                    self.assertFalse((d_bad_unv / "selfware.exe").exists())

    def test_archive_extraction_bounds_reject_bombs_and_excess_entries_in_sh_and_ps1(self) -> None:
        sh_text = INSTALL_SH.read_text(encoding="utf-8")
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")
        self.assertIn("HARD_MAX_ARCHIVE_BYTES=536870912", sh_text)
        self.assertIn("HARD_MAX_UNCOMPRESSED_BYTES=1610612736", sh_text)
        self.assertIn("HARD_MAX_ARCHIVE_ENTRIES=256", sh_text)
        self.assertIn("536870912L", ps1_text)
        self.assertIn("1610612736L", ps1_text)
        self.assertIn("256L", ps1_text)

        # Build a >256-entry tar.gz (260 entries) and a >256-entry zip (260 entries)
        many_tar_buf = io.BytesIO()
        with tarfile.open(fileobj=many_tar_buf, mode="w:gz") as tf:
            sw_data = b"#!/bin/sh\necho ok\n"
            sw_info = tarfile.TarInfo(name="selfware")
            sw_info.size = len(sw_data)
            sw_info.mode = 0o755
            tf.addfile(sw_info, io.BytesIO(sw_data))
            for idx in range(260):
                b = b"x"
                ti = tarfile.TarInfo(name=f"extra/f_{idx}.txt")
                ti.size = 1
                ti.mode = 0o644
                tf.addfile(ti, io.BytesIO(b))
        many_tar_bytes = many_tar_buf.getvalue()
        many_tar_sha = hashlib.sha256(many_tar_bytes).hexdigest()

        # Build a compressible tar-bomb / zip-bomb (~1.2 MiB uncompressed zeros -> ~2 KiB compressed)
        bomb_payload = b"\0" * (1200 * 1024)
        bomb_tar_buf = io.BytesIO()
        with tarfile.open(fileobj=bomb_tar_buf, mode="w:gz") as tf:
            sw_data = b"#!/bin/sh\necho ok\n"
            sw_info = tarfile.TarInfo(name="selfware")
            sw_info.size = len(sw_data)
            sw_info.mode = 0o755
            tf.addfile(sw_info, io.BytesIO(sw_data))
            bi = tarfile.TarInfo(name="models/bomb.bin")
            bi.size = len(bomb_payload)
            bi.mode = 0o644
            tf.addfile(bi, io.BytesIO(bomb_payload))
        bomb_tar_bytes = bomb_tar_buf.getvalue()
        bomb_tar_sha = hashlib.sha256(bomb_tar_bytes).hexdigest()

        many_zip_buf = io.BytesIO()
        with zipfile.ZipFile(many_zip_buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("selfware", b"#!/bin/sh\necho ok\n")
            zf.writestr("selfware.exe", b"MZ-OK")
            for idx in range(260):
                zf.writestr(f"extra/f_{idx}.txt", b"x")
        many_zip_bytes = many_zip_buf.getvalue()
        many_zip_sha = hashlib.sha256(many_zip_bytes).hexdigest()

        bomb_zip_buf = io.BytesIO()
        with zipfile.ZipFile(bomb_zip_buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("selfware", b"#!/bin/sh\necho ok\n")
            zf.writestr("selfware.exe", b"MZ-OK")
            zf.writestr("models/bomb.bin", bomb_payload)
        bomb_zip_bytes = bomb_zip_buf.getvalue()
        bomb_zip_sha = hashlib.sha256(bomb_zip_bytes).hexdigest()

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)

            if os.name != "nt":
                for use_python in (True, False):
                    mode_tag = "py" if use_python else "nopy"
                    stub_linux = _make_uname_stub_dir(tmp_path / f"lnx_{mode_tag}", "Linux", "x86_64")
                    stub_mac = _make_uname_stub_dir(tmp_path / f"mac_{mode_tag}", "Darwin", "arm64")
                    path_linux = (
                        f"{stub_linux}{os.pathsep}{os.environ.get('PATH', '')}"
                        if use_python
                        else _make_no_python_path(tmp_path / f"nopy_lnx_{mode_tag}", [stub_linux])
                    )
                    path_mac = (
                        f"{stub_mac}{os.pathsep}{os.environ.get('PATH', '')}"
                        if use_python
                        else _make_no_python_path(tmp_path / f"nopy_mac_{mode_tag}", [stub_mac])
                    )

                    # 1. >256 entries rejected even if SELFWARE_MAX_ARCHIVE_ENTRIES=99999 is set (hard ceiling clamp!)
                    tar_many_file = tmp_path / f"many_{mode_tag}.tar.gz"
                    tar_many_file.write_bytes(many_tar_bytes)
                    idir1 = tmp_path / f"idir_many_{mode_tag}"
                    env1 = os.environ.copy()
                    env1["PATH"] = path_linux
                    env1["SELFWARE_MAX_ARCHIVE_ENTRIES"] = "99999"
                    r1 = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--from-archive",
                            str(tar_many_file),
                            "--sha256",
                            many_tar_sha,
                            "--allow-unverified-cosign",
                            "--install-dir",
                            str(idir1),
                            "--bin-dir",
                            str(tmp_path / f"b1_{mode_tag}"),
                            "--no-modify-path",
                        ],
                        env=env1,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(r1.returncode, 0, f"{mode_tag}: expected >256 entries to fail")
                    self.assertIn("entry count", r1.stderr)
                    self.assertFalse((idir1 / "selfware").exists())

                    # 2. Uncompressed tar-bomb rejected before install
                    tar_bomb_file = tmp_path / f"bomb_{mode_tag}.tar.gz"
                    tar_bomb_file.write_bytes(bomb_tar_bytes)
                    idir2 = tmp_path / f"idir_tarbomb_{mode_tag}"
                    env2 = os.environ.copy()
                    env2["PATH"] = path_linux
                    env2["SELFWARE_MAX_UNCOMPRESSED_BYTES"] = "524288"
                    r2 = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--from-archive",
                            str(tar_bomb_file),
                            "--sha256",
                            bomb_tar_sha,
                            "--allow-unverified-cosign",
                            "--install-dir",
                            str(idir2),
                            "--bin-dir",
                            str(tmp_path / f"b2_{mode_tag}"),
                            "--no-modify-path",
                        ],
                        env=env2,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(r2.returncode, 0, f"{mode_tag}: expected tar-bomb to fail")
                    self.assertIn("safety limit", r2.stderr)
                    self.assertFalse((idir2 / "selfware").exists())

                    # 3. Compressed archive size bound rejected
                    idir3 = tmp_path / f"idir_compsize_{mode_tag}"
                    env3 = os.environ.copy()
                    env3["PATH"] = path_linux
                    env3["SELFWARE_MAX_ARCHIVE_BYTES"] = "128"
                    r3 = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--from-archive",
                            str(tar_bomb_file),
                            "--sha256",
                            bomb_tar_sha,
                            "--allow-unverified-cosign",
                            "--install-dir",
                            str(idir3),
                            "--bin-dir",
                            str(tmp_path / f"b3_{mode_tag}"),
                            "--no-modify-path",
                        ],
                        env=env3,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(r3.returncode, 0, f"{mode_tag}: expected oversized compressed archive to fail")
                    self.assertIn("compressed archive size", r3.stderr)
                    self.assertFalse((idir3 / "selfware").exists())

                    # 4. Zip-bomb on macOS (.zip) rejected before install
                    zip_bomb_file = tmp_path / f"bomb_{mode_tag}.zip"
                    zip_bomb_file.write_bytes(bomb_zip_bytes)
                    idir4 = tmp_path / f"idir_zipbomb_{mode_tag}"
                    env4 = os.environ.copy()
                    env4["PATH"] = path_mac
                    env4["SELFWARE_MAX_UNCOMPRESSED_BYTES"] = "524288"
                    r4 = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--from-archive",
                            str(zip_bomb_file),
                            "--sha256",
                            bomb_zip_sha,
                            "--allow-unverified-cosign",
                            "--install-dir",
                            str(idir4),
                            "--bin-dir",
                            str(tmp_path / f"b4_{mode_tag}"),
                            "--no-modify-path",
                        ],
                        env=env4,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(r4.returncode, 0, f"{mode_tag}: expected zip-bomb to fail")
                    self.assertIn("safety limit", r4.stderr)
                    self.assertFalse((idir4 / "selfware").exists())


            pwsh = shutil.which("pwsh")
            if pwsh:
                ps_many = tmp_path / "ps_many.zip"
                ps_many.write_bytes(many_zip_bytes)
                ps_bomb = tmp_path / "ps_bomb.zip"
                ps_bomb.write_bytes(bomb_zip_bytes)
                ps_env_base = os.environ.copy()
                ps_env_base["PROCESSOR_ARCHITECTURE"] = "AMD64"
                ps_env_base["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"

                probe_ps = subprocess.run(
                    [
                        pwsh,
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        str(INSTALL_PS1),
                        "-FromArchive",
                        str(ps_bomb),
                        "-Sha256",
                        bomb_zip_sha,
                        "-InstallDir",
                        str(tmp_path / "ps_probe_dir"),
                        "-NoModifyPath",
                        "-DryRun",
                    ],
                    env=ps_env_base,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if "Unsupported Windows architecture" not in (probe_ps.stdout + probe_ps.stderr):
                    env_ps_many = ps_env_base.copy()
                    env_ps_many["SELFWARE_MAX_ARCHIVE_ENTRIES"] = "99999"
                    res_ps_many = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-FromArchive",
                            str(ps_many),
                            "-Sha256",
                            many_zip_sha,
                            "-InstallDir",
                            str(tmp_path / "ps_many_dir"),
                            "-NoModifyPath",
                        ],
                        env=env_ps_many,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(res_ps_many.returncode, 0)
                    self.assertIn("entry count", _unwrap_pwsh_error_output(res_ps_many.stdout + res_ps_many.stderr))

                    env_ps_bomb = ps_env_base.copy()
                    env_ps_bomb["SELFWARE_MAX_UNCOMPRESSED_BYTES"] = "524288"
                    res_ps_bomb = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-FromArchive",
                            str(ps_bomb),
                            "-Sha256",
                            bomb_zip_sha,
                            "-InstallDir",
                            str(tmp_path / "ps_bomb_dir"),
                            "-NoModifyPath",
                        ],
                        env=env_ps_bomb,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(res_ps_bomb.returncode, 0)
                    self.assertIn("safety limit", _unwrap_pwsh_error_output(res_ps_bomb.stdout + res_ps_bomb.stderr))

                    env_ps_comp = ps_env_base.copy()
                    env_ps_comp["SELFWARE_MAX_ARCHIVE_BYTES"] = "128"
                    res_ps_comp = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-FromArchive",
                            str(ps_bomb),
                            "-Sha256",
                            bomb_zip_sha,
                            "-InstallDir",
                            str(tmp_path / "ps_comp_dir"),
                            "-NoModifyPath",
                        ],
                        env=env_ps_comp,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(res_ps_comp.returncode, 0)
                    self.assertIn(
                        "compressed archive size",
                        _unwrap_pwsh_error_output(res_ps_comp.stdout + res_ps_comp.stderr),
                    )

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_missing_cosign_fails_before_archive_download_with_copyable_recovery(self) -> None:
        linux_asset = "selfware-linux-x86_64.tar.gz"
        linux_bytes = _build_mock_tar_gz("pre-download-cosign-gate")
        linux_sha = hashlib.sha256(linux_bytes).hexdigest()
        linux_sig, linux_pem = _make_cosign_sig_and_pem(linux_bytes)

        mac_asset = "selfware-macos-aarch64.zip"
        mac_bytes = _build_mock_zip("pre-download-cosign-mac")
        mac_sha = hashlib.sha256(mac_bytes).hexdigest()
        mac_sig, mac_pem = _make_cosign_sig_and_pem(mac_bytes)

        manifest = f"{linux_sha}  {linux_asset}\n{mac_sha}  {mac_asset}\n".encode("utf-8")
        routes = {
            f"/{linux_asset}": (200, linux_bytes, "application/gzip"),
            f"/{linux_asset}.sig": (200, linux_sig, "text/plain"),
            f"/{linux_asset}.pem": (200, linux_pem, "application/x-pem-file"),
            f"/{mac_asset}": (200, mac_bytes, "application/zip"),
            f"/{mac_asset}.sig": (200, mac_sig, "text/plain"),
            f"/{mac_asset}.pem": (200, mac_pem, "application/x-pem-file"),
            "/SHA256SUMS": (200, manifest, "text/plain"),
        }

        cases = [
            ("Darwin", "arm64", mac_asset, mac_sha, None, "brew install cosign"),
            ("Linux", "x86_64", linux_asset, linux_sha, "pacman", "pacman -Sy --needed cosign"),
            ("Linux", "x86_64", linux_asset, linux_sha, "apk", "apk add --no-cache cosign"),
            ("Linux", "x86_64", linux_asset, linux_sha, "go", "go install github.com/sigstore/cosign/v2/cmd/cosign@latest"),
            ("Linux", "x86_64", linux_asset, linux_sha, "apt-get", "cosign-linux-amd64"),
        ]

        with _MockReleaseServer(routes) as srv:
            for sysname, machine, asset, expected_sha, tool_stub, expected_install_hint in cases:
                with self.subTest(sysname=sysname, tool_stub=tool_stub), tempfile.TemporaryDirectory() as tmp:
                    srv.reset_hits()
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                    if tool_stub is not None:
                        _write_exec(stub_dir / tool_stub, "#!/usr/bin/env bash\nexit 0\n")

                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    env = os.environ.copy()
                    env["PATH"] = _make_scrubbed_path(
                        tmp_path,
                        omit_names={"cosign", "go"} if tool_stub != "go" else {"cosign"},
                        extra_dirs=[stub_dir],
                    )
                    env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"
                    env.pop("SELFWARE_SHA256", None)
                    env.pop("SELFWARE_ALLOW_UNVERIFIED", None)
                    env.pop("SELFWARE_ALLOW_UNVERIFIED_COSIGN", None)

                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--version",
                            "v0.9.23",
                            "--base-url",
                            srv.base_url,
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
                    self.assertNotEqual(res.returncode, 0)
                    # CRITICAL: 0 requests to the multi-MB release archive when cosign is missing!
                    self.assertEqual(
                        srv.hit_count(f"/{asset}"),
                        0,
                        f"Expected 0 archive download hits before failing on missing cosign; hits={srv.hits}",
                    )
                    self.assertIn("0 archive bytes transferred", res.stderr)
                    self.assertIn(expected_install_hint, res.stderr)
                    self.assertIn("--sha256 <64-hex> --allow-unverified-cosign", res.stderr)
                    self.assertIn("--version v0.9.23", res.stderr)
                    self.assertIn("unauthenticated remote digest", res.stderr)
                    self.assertIn(expected_sha, res.stderr)
                    self.assertFalse((install_dir / "selfware").exists())

                    # Prove the printed `--sha256 <64-hex> --allow-unverified-cosign` recovery command is copy-pasteable!
                    pinned_lines = [
                        line.strip()
                        for line in res.stderr.splitlines()
                        if "--sha256 <64-hex> --allow-unverified-cosign" in line
                    ]
                    self.assertEqual(len(pinned_lines), 1, f"Expected 1 copyable pinned recovery line in:\n{res.stderr}")
                    runnable_cmd = pinned_lines[0].replace("<64-hex>", expected_sha)
                    recover_res = subprocess.run(
                        ["bash", "-c", runnable_cmd],
                        env=env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(
                        recover_res.returncode,
                        0,
                        f"Copyable recovery command failed ({runnable_cmd}):\n{recover_res.stdout}\n{recover_res.stderr}",
                    )
                    self.assertEqual(srv.hit_count(f"/{asset}"), 1)
                    self.assertTrue((install_dir / "selfware").is_file())

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_missing_required_tools_fail_before_network_with_package_manager_recovery(self) -> None:
        asset = "selfware-linux-x86_64.tar.gz"
        tar_bytes = _build_mock_tar_gz("tool-check-ok")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        routes = {
            f"/{asset}": (200, tar_bytes, "application/gzip"),
            "/SHA256SUMS": (200, f"{tar_sha}  {asset}\n".encode("utf-8"), "text/plain"),
        }

        matrix = [
            ("Linux", "x86_64", {"curl"}, "apt-get", "apt-get update", "apt-get install -y curl"),
            ("Linux", "x86_64", {"tar", "gzip"}, "dnf", "dnf install -y", "tar gzip"),
            ("Darwin", "arm64", {"unzip"}, "brew", "brew install", "unzip"),
            ("Linux", "x86_64", {"sha256sum", "shasum", "openssl"}, "apk", "apk add --no-cache", "coreutils"),
        ]

        with _MockReleaseServer(routes) as srv:
            for sysname, machine, omitted, pm_stub, expected_pm_cmd, expected_pkgs in matrix:
                with self.subTest(sysname=sysname, omitted=sorted(omitted), pm=pm_stub), tempfile.TemporaryDirectory() as tmp:
                    srv.reset_hits()
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                    _write_exec(stub_dir / pm_stub, "#!/usr/bin/env bash\nexit 0\n")

                    install_dir = tmp_path / "install"
                    bin_dir = tmp_path / "bin"
                    env = os.environ.copy()
                    env["PATH"] = _make_scrubbed_path(
                        tmp_path,
                        omit_names=omitted,
                        extra_dirs=[stub_dir],
                    )

                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--version",
                            "v0.9.23",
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
                    # Must fail BEFORE any HTTP call (0 total hits across API, SHA256SUMS, and archive)!
                    self.assertEqual(
                        srv.total_hits(),
                        0,
                        f"Expected 0 network requests when {omitted} missing; got {srv.hits}",
                    )
                    self.assertIn("Missing required installer prerequisite tool(s):", res.stderr)
                    self.assertIn(expected_pm_cmd, res.stderr)
                    self.assertIn(expected_pkgs, res.stderr)
                    self.assertFalse((install_dir / "selfware").exists())

            # Verify openssl SHA-256 fallback succeeds end-to-end when sha256sum and shasum are absent!
            if shutil.which("openssl"):
                with tempfile.TemporaryDirectory() as tmp:
                    srv.reset_hits()
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                    install_dir = tmp_path / "install_openssl"
                    bin_dir = tmp_path / "bin_openssl"
                    env = os.environ.copy()
                    env["PATH"] = _make_scrubbed_path(
                        tmp_path,
                        omit_names={"sha256sum", "shasum"},
                        extra_dirs=[stub_dir],
                    )
                    res_openssl = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--base-url",
                            srv.base_url,
                            "--sha256",
                            tar_sha,
                            "--allow-unverified-cosign",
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
                    self.assertEqual(res_openssl.returncode, 0, res_openssl.stdout + res_openssl.stderr)
                    self.assertTrue((install_dir / "selfware").is_file())

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_non_writable_install_dir_fails_before_download_with_copyable_recovery(self) -> None:
        asset = "selfware-linux-x86_64.tar.gz"
        tar_bytes = _build_mock_tar_gz("writable-recovery-ok")
        tar_sha = hashlib.sha256(tar_bytes).hexdigest()
        tar_sig, tar_pem = _make_cosign_sig_and_pem(tar_bytes)
        routes = {
            f"/{asset}": (200, tar_bytes, "application/gzip"),
            f"/{asset}.sig": (200, tar_sig, "text/plain"),
            f"/{asset}.pem": (200, tar_pem, "application/x-pem-file"),
            "/SHA256SUMS": (200, f"{tar_sha}  {asset}\n".encode("utf-8"), "text/plain"),
        }

        with _MockReleaseServer(routes) as srv, tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
            _install_mock_cosign(stub_dir)
            bin_dir = tmp_path / "user_bin"
            env = os.environ.copy()
            env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"

            is_root = hasattr(os, "geteuid") and os.geteuid() == 0
            ro_parent = tmp_path / "ro_parent"
            if is_root:
                # Root bypasses 0555 directory bits; use a regular file ancestor so pre-check fails deterministically even as root.
                ro_parent.write_text("regular-file-blocking-mkdir\n", encoding="utf-8")
            else:
                ro_parent.mkdir(parents=True, exist_ok=True)
                ro_parent.chmod(0o555)
            unwritable_install_dir = ro_parent / "selfware"

            try:
                # 1. --dry-run MUST skip the writability failure and succeed with 0 network hits.
                dry_res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--dry-run",
                        "--version",
                        "v0.9.23",
                        "--base-url",
                        srv.base_url,
                        "--install-dir",
                        str(unwritable_install_dir),
                        "--bin-dir",
                        str(bin_dir),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(dry_res.returncode, 0, dry_res.stderr)
                self.assertEqual(srv.total_hits(), 0)

                # 2. Live install MUST fail BEFORE downloading the archive (0 network hits!) and emit copyable recovery commands.
                res = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--version",
                        "v0.9.23",
                        "--base-url",
                        srv.base_url,
                        "--install-dir",
                        str(unwritable_install_dir),
                        "--bin-dir",
                        str(bin_dir),
                        "--no-modify-path",
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res.returncode, 0)
                self.assertEqual(
                    srv.hit_count(f"/{asset}"),
                    0,
                    f"Expected 0 archive download hits when --install-dir is unwritable; hits={srv.hits}",
                )
                self.assertEqual(srv.total_hits(), 0)
                self.assertIn("is not writable", res.stderr)
                self.assertIn('--install-dir "$HOME/.local/bin"', res.stderr)
                self.assertIn('export PATH="$HOME/.local/bin:$PATH"', res.stderr)
                self.assertIn("sudo ", res.stderr)

                # 3. Execute the printed `--install-dir "$HOME/.local/bin"` recovery command in an isolated HOME!
                user_local_lines = [
                    line.strip()
                    for line in res.stderr.splitlines()
                    if '--install-dir "$HOME/.local/bin"' in line
                ]
                self.assertEqual(len(user_local_lines), 1, f"Expected 1 user-local recovery command in:\n{res.stderr}")
                fake_home = tmp_path / "fake_home"
                fake_home.mkdir(parents=True, exist_ok=True)
                recover_env = env.copy()
                recover_env["HOME"] = str(fake_home)
                recover_res = subprocess.run(
                    ["bash", "-c", user_local_lines[0]],
                    env=recover_env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(
                    recover_res.returncode,
                    0,
                    f"User-local recovery command failed ({user_local_lines[0]}):\n{recover_res.stdout}\n{recover_res.stderr}",
                )
                self.assertTrue((fake_home / ".local" / "bin" / "selfware").is_file())
            finally:
                if not is_root and ro_parent.is_dir():
                    ro_parent.chmod(0o755)

    def test_install_ps1_pre_download_prerequisites_writability_and_cosign_recovery(self) -> None:
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")

        # Static & ordering contract checks (always executed even when pwsh is not installed):
        dry_run_idx = ps1_text.find("if ($DryRun)")
        prereq_call_idx = ps1_text.find("Assert-InstallerPrerequisites ")
        writable_call_idx = ps1_text.find("Assert-InstallDirWritable ")
        api_lookup_call_idx = ps1_text.find("$apiInfo = Invoke-ReleaseApiLookup")
        pre_cosign_idx = ps1_text.find("$preDownloadCosignCmd = Get-Command $cosignBin")
        download_idx = ps1_text.find("Invoke-WebRequest -Uri $assetUrl -OutFile $archivePath")

        self.assertNotEqual(dry_run_idx, -1)
        self.assertNotEqual(prereq_call_idx, -1)
        self.assertNotEqual(writable_call_idx, -1)
        self.assertNotEqual(api_lookup_call_idx, -1)
        self.assertNotEqual(pre_cosign_idx, -1)
        self.assertNotEqual(download_idx, -1)

        self.assertLess(dry_run_idx, prereq_call_idx, "Pre-flight checks must run after -DryRun early return")
        self.assertLess(prereq_call_idx, api_lookup_call_idx, "Cmdlet/ZipFile check must run before network API lookup")
        self.assertLess(writable_call_idx, api_lookup_call_idx, "-InstallDir writability check must run before network API lookup")
        self.assertLess(pre_cosign_idx, download_idx, "$cosignBin check must run BEFORE downloading $assetUrl")

        for required_snippet in (
            '-InstallDir "$env:LOCALAPPDATA\\selfware\\bin"',
            "[System.IO.FileOptions]::DeleteOnClose",
            "Get-Command Get-FileHash",
            "Get-Command Expand-Archive",
            "System.IO.Compression.ZipFile",
            "winget install --exact --id Sigstore.Cosign",
            "scoop install cosign",
            "-Sha256 <64-hex> -AllowUnverifiedCosign",
            "unauthenticated remote digest",
            "0 archive bytes transferred",
        ):
            self.assertIn(required_snippet, ps1_text, f"Missing {required_snippet!r} in {INSTALL_PS1}")

        pwsh = shutil.which("pwsh")
        if pwsh:
            win_buf = io.BytesIO()
            with zipfile.ZipFile(win_buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                zf.writestr("selfware.exe", b"MZ-SELFWARE-PRECHECK")
                zf.writestr("vcruntime140.dll", b"MZ-VCRUNTIME")
                zf.writestr("bin/llama-server.exe", b"MZ-LLAMA")
                zf.writestr(f"models/{MODEL_FILENAME}", b"GGUF-WEIGHTS")
            win_bytes = win_buf.getvalue()
            win_sha = hashlib.sha256(win_bytes).hexdigest()
            win_sig, win_pem = _make_cosign_sig_and_pem(win_bytes)
            win_asset = "selfware-windows-x86_64.zip"
            routes = {
                f"/{win_asset}": (200, win_bytes, "application/zip"),
                f"/{win_asset}.sig": (200, win_sig, "text/plain"),
                f"/{win_asset}.pem": (200, win_pem, "application/x-pem-file"),
                "/SHA256SUMS": (200, f"{win_sha}  {win_asset}\n".encode("utf-8"), "text/plain"),
            }

            with _MockReleaseServer(routes) as srv, tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                base_env = os.environ.copy()
                base_env["PROCESSOR_ARCHITECTURE"] = "AMD64"
                base_env["SELFWARE_COSIGN_BIN"] = "cosign-definitely-missing"
                base_env.pop("SELFWARE_SHA256", None)
                base_env.pop("SELFWARE_ALLOW_UNVERIFIED", None)
                base_env.pop("SELFWARE_ALLOW_UNVERIFIED_COSIGN", None)

                probe = subprocess.run(
                    [pwsh, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(INSTALL_PS1), "-DryRun"],
                    env=base_env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if "Unsupported Windows architecture" not in (probe.stdout + probe.stderr):
                    # 1. Missing cosign without -Sha256 MUST fail with 0 requests to $assetUrl!
                    srv.reset_hits()
                    idir_nocosign = tmp_path / "ps_nocosign_precheck"
                    res_nocosign = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-Version",
                            "v0.9.23",
                            "-BaseUrl",
                            srv.base_url,
                            "-InstallDir",
                            str(idir_nocosign),
                            "-NoModifyPath",
                        ],
                        env=base_env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    out_nocosign = _unwrap_pwsh_error_output(res_nocosign.stdout + res_nocosign.stderr)
                    self.assertNotEqual(res_nocosign.returncode, 0)
                    self.assertEqual(
                        srv.hit_count(f"/{win_asset}"),
                        0,
                        f"install.ps1 downloaded {win_asset} before checking cosign! hits={srv.hits}",
                    )
                    self.assertIn("winget install --exact --id Sigstore.Cosign", out_nocosign)
                    self.assertIn("scoop install cosign", out_nocosign)
                    self.assertIn("-Sha256 <64-hex> -AllowUnverifiedCosign", out_nocosign)
                    self.assertIn("unauthenticated remote digest", out_nocosign)

                    # 2. Unwritable / file-blocked -InstallDir MUST fail before any network traffic!
                    srv.reset_hits()
                    blocker_file = tmp_path / "not_a_directory_file"
                    blocker_file.write_text("file-blocking-install-dir\n", encoding="utf-8")
                    res_unwritable = subprocess.run(
                        [
                            pwsh,
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            str(INSTALL_PS1),
                            "-BaseUrl",
                            srv.base_url,
                            "-InstallDir",
                            str(blocker_file / "selfware"),
                            "-NoModifyPath",
                        ],
                        env=base_env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    out_unwritable = _unwrap_pwsh_error_output(res_unwritable.stdout + res_unwritable.stderr)
                    self.assertNotEqual(res_unwritable.returncode, 0)
                    self.assertEqual(srv.total_hits(), 0)
                    self.assertIn('-InstallDir "$env:LOCALAPPDATA\\selfware\\bin"', out_unwritable)

    @unittest.skipIf(os.name == "nt", "POSIX install.sh requires Unix userland; tested on Linux/macOS CI")
    def test_install_sh_rejects_symlink_and_hardlink_archive_members_pre_extraction(self) -> None:
        def build_symlink_tar() -> bytes:
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w:gz") as tf:
                reg = tarfile.TarInfo("selfware")
                body = b"#!/bin/sh\necho ok\n"
                reg.size = len(body)
                reg.mode = 0o755
                tf.addfile(reg, io.BytesIO(body))

                sym = tarfile.TarInfo("evil_symlink")
                sym.type = tarfile.SYMTYPE
                sym.linkname = "/etc/passwd"
                sym.mode = 0o777
                tf.addfile(sym)
            return buf.getvalue()

        def build_hardlink_tar() -> bytes:
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w:gz") as tf:
                reg = tarfile.TarInfo("selfware")
                body = b"#!/bin/sh\necho ok\n"
                reg.size = len(body)
                reg.mode = 0o755
                tf.addfile(reg, io.BytesIO(body))

                hlnk = tarfile.TarInfo("evil_hardlink")
                hlnk.type = tarfile.LNKTYPE
                hlnk.linkname = "selfware"
                hlnk.mode = 0o755
                tf.addfile(hlnk)
            return buf.getvalue()

        def build_symlink_zip() -> bytes:
            buf = io.BytesIO()
            with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                reg = zipfile.ZipInfo("selfware")
                reg.create_system = 3
                reg.external_attr = (0o100755 & 0xFFFF) << 16
                zf.writestr(reg, b"#!/bin/sh\necho ok\n")

                sym = zipfile.ZipInfo("evil_zip_symlink")
                sym.create_system = 3
                sym.external_attr = (0o120777 & 0xFFFF) << 16
                zf.writestr(sym, b"/etc/passwd")
            return buf.getvalue()

        cases = [
            ("Linux", "x86_64", "symlink.tar.gz", build_symlink_tar(), "symbolic link"),
            ("Linux", "x86_64", "hardlink.tar.gz", build_hardlink_tar(), "hard link"),
            ("Darwin", "arm64", "symlink.zip", build_symlink_zip(), "symbolic link"),
        ]

        for use_python in (True, False):
            for sysname, machine, fname, archive_bytes, expected_err in cases:
                with self.subTest(use_python=use_python, fname=fname):
                    with tempfile.TemporaryDirectory() as tmp:
                        tmp_path = Path(tmp)
                        stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                        archive_path = tmp_path / fname
                        archive_path.write_bytes(archive_bytes)
                        archive_sha = hashlib.sha256(archive_bytes).hexdigest()
                        install_dir = tmp_path / "install"
                        bin_dir = tmp_path / "bin"

                        env = os.environ.copy()
                        if use_python:
                            env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                        else:
                            env["PATH"] = _make_no_python_path(tmp_path, [stub_dir])

                        res = subprocess.run(
                            [
                                "bash",
                                str(INSTALL_SH),
                                "--from-archive",
                                str(archive_path),
                                "--sha256",
                                archive_sha,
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
                        self.assertNotEqual(
                            res.returncode,
                            0,
                            f"expected {fname} (use_python={use_python}) to be refused: {res.stdout}\n{res.stderr}",
                        )
                        self.assertIn(expected_err, res.stderr.lower())
                        self.assertFalse((install_dir / "selfware").exists())
                        self.assertFalse((bin_dir / "selfware").exists())


if __name__ == "__main__":
    unittest.main()
