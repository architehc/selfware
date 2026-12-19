"""Shared opaque-box test harness for tests/e2e_suite/.

Strictly Python 3.9+ stdlib-only (`from __future__ import annotations`, zero
3.10+ runtime syntax, zero third-party or ML imports, zero imports of
selfware internal Rust/Python modules).
"""

from __future__ import annotations

import ast
import functools
import gzip
import hashlib
import http.server
import json
import math
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Set, Tuple, TypeVar, Union


REPO_ROOT: Path = Path(__file__).resolve().parents[2]

FROZEN_BOOT_FG_DIGESTS: Dict[str, Tuple[str, int]] = {
    "eval_heldout.jsonl": (
        "4b5670650af332c4c0b1bacc579ce208bdab16e55d2e51ceba940b8b3029fe49",
        207,
    ),
    "eval_hammer_ood.jsonl": (
        "1e01bc0c0ef3fa6a84bfc84339b8575cf35bacc1e3c3544aab5fefece97316ad",
        61,
    ),
}

BOOT_CATALOG_SPECS: Dict[str, Dict[str, Any]] = {
    "boot-assistant": {
        "slug": "gemma",
        "file_name": "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        "sha256": "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        "size_bytes": 286162144,
    },
    "lfm3-1.7b-gsq-1gb": {
        "slug": "lfm3",
        "file_name": "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        "sha256": "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        "size_bytes": 999984736,
    },
    "lfm3-1.7b-gsq-slq": {
        "slug": "slq",
        "file_name": "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        "sha256": "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        "size_bytes": 1587721664,
    },
    "ternary-bonsai-2.5-27b-ptq1": {
        "slug": "bonsai",
        "file_name": "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        "sha256": "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
        "size_bytes": 5993834848,
    },
    "inkling-2-mini-gsq-rco-q2k-xl": {
        "slug": "inkling",
        "file_name": "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
        "sha256": "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
        "size_bytes": 9792516224,
    },
    "lfm3-omni-2b-looped-latent": {
        "slug": "lfm3-looped",
        "file_name": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
        "sha256": "3ec338fe68a59ff8254a77b82facb586896b678ce35ece295a060fa4c4257f35",
        "size_bytes": 1521887520,
    },
}

FORBIDDEN_TOP_LEVEL_IMPORTS: Set[str] = {
    "mlx",
    "mlx_lm",
    "torch",
    "transformers",
    "datasets",
    "numpy",
    "scipy",
    "pandas",
    "pytest",
    "yaml",
    "jsonschema",
    "requests",
    "httpx",
    "huggingface_hub",
    "playwright",
    "selenium",
}

CANONICAL_27_UI_WIDGETS: Tuple[str, ...] = (
    "VStack",
    "HStack",
    "Card",
    "Text",
    "Markdown",
    "Metric",
    "LineChart",
    "List",
    "Table",
    "Form",
    "TextInput",
    "Toggle",
    "Button",
    "Timer",
    "VoicePromptButton",
    "TabGroup",
    "Slider",
    "ProgressBar",
    "BarChart",
    "Checklist",
    "NumberInput",
    "SegmentedControl",
    "DatePicker",
    "SearchBar",
    "SuggestionChips",
    "KanbanBoard",
    "FlashcardDeck",
)

# Backwards-compatible alias excluding removed "Grid" widget.
CANONICAL_24_UI_WIDGETS: Tuple[str, ...] = CANONICAL_27_UI_WIDGETS[:24]

_STRIPPED_ENV_KEYS: Set[str] = {
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
    "ANTHROPIC_API_KEY",
    "HF_TOKEN",
    "HUGGING_FACE_HUB_TOKEN",
}

_BINARY_PROBE_CACHE: Dict[str, Path] = {}

F = TypeVar("F", bound=Callable[..., Any])


def reset_binary_cache() -> None:
    """Clear cached binary resolution results (used after --bin override)."""
    _BINARY_PROBE_CACHE.clear()


def _default_timeout(default_s: float) -> float:
    raw = os.environ.get("SELFWARE_E2E_TIMEOUT_S", "").strip()
    if raw:
        try:
            val = float(raw)
            if val > 0.0:
                return val
        except ValueError:
            pass
    return default_s


def _select_tmp_root() -> Path:
    explicit = os.environ.get("SELFWARE_E2E_TMP_ROOT", "").strip()
    if explicit:
        cand = Path(explicit).expanduser().resolve()
        repo_resolved = REPO_ROOT.resolve()
        if cand == repo_resolved or repo_resolved in cand.parents:
            raise RuntimeError(
                f"SELFWARE_E2E_TMP_ROOT must not reside inside repository root ({repo_resolved}): {cand}"
            )
        cand.mkdir(parents=True, exist_ok=True)
        return cand
    return Path(tempfile.gettempdir())


class IsolatedEnv:
    """Context manager providing hermetic HOME, XDG_*, TMPDIR, workdir, and SELFWARE_BOOT_DIR."""

    def __init__(self, name: str = "e2e", *, keep_tmp: Optional[bool] = None) -> None:
        self.name = re.sub(r"[^A-Za-z0-9_.-]+", "_", name).strip("_") or "e2e"
        self._keep_tmp = (
            keep_tmp
            if keep_tmp is not None
            else (os.environ.get("SELFWARE_E2E_KEEP_TMP", "") == "1")
        )
        self.root: Optional[Path] = None
        self.home: Path = Path()
        self.workdir: Path = Path()
        self.boot_dir: Path = Path()
        self.xdg_config: Path = Path()
        self.xdg_data: Path = Path()
        self.xdg_cache: Path = Path()
        self.xdg_state: Path = Path()
        self.tmp_dir: Path = Path()

    def __enter__(self) -> "IsolatedEnv":
        base = _select_tmp_root()
        prefix = f"e2e_{self.name}_{os.getpid()}_"
        self.root = Path(tempfile.mkdtemp(prefix=prefix, dir=str(base)))
        self.home = self.root / "home"
        self.workdir = self.root / "workdir"
        self.boot_dir = self.root / "boot_dir"
        self.xdg_config = self.root / "xdg_config"
        self.xdg_data = self.root / "xdg_data"
        self.xdg_cache = self.root / "xdg_cache"
        self.xdg_state = self.root / "xdg_state"
        self.tmp_dir = self.root / "tmp"
        for d in (
            self.home,
            self.workdir,
            self.boot_dir,
            self.xdg_config,
            self.xdg_data,
            self.xdg_cache,
            self.xdg_state,
            self.tmp_dir,
        ):
            d.mkdir(parents=True, exist_ok=True)
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        if self.root is not None and self.root.exists() and not self._keep_tmp:
            shutil.rmtree(str(self.root), ignore_errors=False)

    def env_dict(
        self,
        *,
        extra_env: Optional[Dict[str, Optional[str]]] = None,
        isolate_boot_dir: bool = True,
    ) -> Dict[str, str]:
        if self.root is None:
            raise RuntimeError("IsolatedEnv must be entered before calling env_dict()")
        env: Dict[str, str] = {}
        for k, v in os.environ.items():
            if k.startswith("SELFWARE_") or k in _STRIPPED_ENV_KEYS:
                continue
            env[k] = v

        env["HOME"] = str(self.home)
        env["TMPDIR"] = str(self.tmp_dir)
        env["XDG_CONFIG_HOME"] = str(self.xdg_config)
        env["XDG_DATA_HOME"] = str(self.xdg_data)
        env["XDG_CACHE_HOME"] = str(self.xdg_cache)
        env["XDG_STATE_HOME"] = str(self.xdg_state)
        env["NO_COLOR"] = "1"
        env["CLICOLOR"] = "0"
        env["HF_HUB_OFFLINE"] = "1"
        env["TRANSFORMERS_OFFLINE"] = "1"
        if isolate_boot_dir:
            env["SELFWARE_BOOT_DIR"] = str(self.boot_dir)

        if extra_env:
            for k, v in extra_env.items():
                if v is None:
                    env.pop(k, None)
                else:
                    env[k] = v
        return env


def _probe_binary(candidate: Path) -> Path:
    if not candidate.exists():
        raise RuntimeError(f"selfware binary does not exist: {candidate}")
    if not candidate.is_file():
        raise RuntimeError(f"selfware binary is not a regular file: {candidate}")
    if not os.access(str(candidate), os.X_OK):
        raise RuntimeError(f"selfware binary is not executable: {candidate}")

    resolved = candidate.resolve()
    with IsolatedEnv("probe_bin") as sandbox:
        env = sandbox.env_dict()
        for subcmd in (["--version"], ["tools", "--help"]):
            proc = subprocess.run(
                [str(resolved)] + subcmd,
                cwd=str(sandbox.workdir),
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=15.0,
                check=False,
            )
            if proc.returncode != 0:
                raise RuntimeError(
                    f"selfware binary probe {subcmd} failed (rc={proc.returncode}): "
                    f"{proc.stderr.strip() or proc.stdout.strip()}"
                )
    return resolved


def _ordered_target_bins(target_dir: Path) -> List[Path]:
    pair = [target_dir / "debug" / "selfware", target_dir / "release" / "selfware"]
    existing: List[Tuple[float, int, Path]] = []
    missing: List[Path] = []
    for idx, p in enumerate(pair):
        try:
            st = p.stat()
        except OSError:
            missing.append(p)
            continue
        existing.append((st.st_mtime, -idx, p))
    existing.sort(reverse=True)
    return [p for _, _, p in existing] + missing


def resolve_selfware_bin(explicit_bin: Optional[str] = None) -> Path:
    """Resolve and probe the selfware binary.

    Resolution order:
    1. explicit_bin or SELFWARE_BIN (strict fail if set and invalid/unexecutable)
    2. CARGO_TARGET_DIR/{debug,release}/selfware (newer mtime preferred)
    3. REPO_ROOT/target/{debug,release}/selfware (newer mtime preferred)
    4. shutil.which("selfware")
    """
    override = explicit_bin if explicit_bin is not None else os.environ.get("SELFWARE_BIN")
    if override is not None and override.strip():
        key = f"override:{override.strip()}"
        if key in _BINARY_PROBE_CACHE:
            return _BINARY_PROBE_CACHE[key]
        cand = Path(override.strip()).expanduser()
        probed = _probe_binary(cand)
        _BINARY_PROBE_CACHE[key] = probed
        return probed

    if "auto" in _BINARY_PROBE_CACHE:
        return _BINARY_PROBE_CACHE["auto"]

    candidates: List[Path] = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if cargo_target:
        ct_path = Path(cargo_target).expanduser()
        candidates.extend(_ordered_target_bins(ct_path))

    candidates.extend(_ordered_target_bins(REPO_ROOT / "target"))

    which_bin = shutil.which("selfware")
    if which_bin:
        candidates.append(Path(which_bin))

    errors: List[str] = []
    for cand in candidates:
        if not cand.exists():
            continue
        try:
            probed = _probe_binary(cand)
            _BINARY_PROBE_CACHE["auto"] = probed
            return probed
        except RuntimeError as exc:
            errors.append(f"{cand}: {exc}")

    raise RuntimeError(
        "Unable to locate a valid selfware binary. Checked: "
        + ", ".join(str(c) for c in candidates)
        + (f". Errors: {'; '.join(errors)}" if errors else "")
    )


@dataclass
class CliResult:
    returncode: int
    stdout: str
    stderr: str
    duration_s: float
    cmd: List[str]
    cwd: Path

    def _diag(self) -> str:
        cmd_str = " ".join(self.cmd)
        out_tail = self.stdout[-1200:] if len(self.stdout) > 1200 else self.stdout
        err_tail = self.stderr[-1200:] if len(self.stderr) > 1200 else self.stderr
        return (
            f"cmd={cmd_str!r} rc={self.returncode} cwd={self.cwd}\n"
            f"--- stdout ---\n{out_tail}\n--- stderr ---\n{err_tail}"
        )

    def assert_ok(self, msg: str = "") -> "CliResult":
        if self.returncode != 0:
            prefix = f"{msg}: " if msg else ""
            raise AssertionError(f"{prefix}expected exit code 0, got {self.returncode}\n{self._diag()}")
        return self

    def assert_exit(self, code: int, msg: str = "") -> "CliResult":
        if self.returncode != code:
            prefix = f"{msg}: " if msg else ""
            raise AssertionError(f"{prefix}expected exit code {code}, got {self.returncode}\n{self._diag()}")
        return self

    def json(self) -> Any:
        return parse_json_stdout(self)

    def jsonl(self) -> List[Dict[str, Any]]:
        return parse_jsonl_stdout(self)


def parse_json_stdout(res: CliResult) -> Any:
    raw = res.stdout.strip()
    if not raw:
        raise AssertionError(f"Expected JSON on stdout, got empty stdout.\n{res._diag()}")
    try:
        return json.loads(raw)
    except json.JSONDecodeError as exc:
        raise AssertionError(f"Invalid JSON on stdout: {exc}\n{res._diag()}") from exc


def parse_jsonl_stdout(res: CliResult) -> List[Dict[str, Any]]:
    lines = [ln for ln in res.stdout.splitlines() if ln.strip()]
    if not lines:
        raise AssertionError(f"Expected JSONL on stdout, got empty stdout.\n{res._diag()}")
    rows: List[Dict[str, Any]] = []
    for idx, ln in enumerate(lines):
        try:
            obj = json.loads(ln)
        except json.JSONDecodeError as exc:
            raise AssertionError(f"Invalid JSONL line {idx + 1}: {exc}\nline={ln!r}\n{res._diag()}") from exc
        if not isinstance(obj, dict):
            raise AssertionError(f"Expected JSON object on line {idx + 1}, got {type(obj).__name__}")
        rows.append(obj)
    return rows


def run_cli(
    args: Sequence[str],
    *,
    bin_path: Optional[Union[str, Path]] = None,
    env: Optional[IsolatedEnv] = None,
    cwd: Optional[Path] = None,
    stdin_text: Optional[str] = None,
    timeout_s: float = 20.0,
    isolate_boot_dir: bool = True,
    extra_env: Optional[Dict[str, Optional[str]]] = None,
) -> CliResult:
    resolved_bin = Path(bin_path) if bin_path is not None else resolve_selfware_bin()
    eff_timeout = _default_timeout(timeout_s)

    def _exec(sandbox: IsolatedEnv) -> CliResult:
        run_cwd = cwd if cwd is not None else sandbox.workdir
        run_env = sandbox.env_dict(extra_env=extra_env, isolate_boot_dir=isolate_boot_dir)
        cmd = [str(resolved_bin)] + [str(a) for a in args]
        t0 = time.monotonic()
        if stdin_text is None:
            proc = subprocess.run(
                cmd,
                cwd=str(run_cwd),
                env=run_env,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=eff_timeout,
                check=False,
            )
        else:
            proc = subprocess.run(
                cmd,
                cwd=str(run_cwd),
                env=run_env,
                input=stdin_text,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=eff_timeout,
                check=False,
            )
        dt = time.monotonic() - t0
        return CliResult(
            returncode=proc.returncode,
            stdout=proc.stdout,
            stderr=proc.stderr,
            duration_s=dt,
            cmd=cmd,
            cwd=run_cwd,
        )

    if env is not None:
        return _exec(env)
    with IsolatedEnv("cli") as sandbox:
        return _exec(sandbox)


def run_python_script(
    script_path: Union[str, Path],
    args: Sequence[str],
    *,
    env: Optional[IsolatedEnv] = None,
    cwd: Optional[Path] = None,
    stdin_text: Optional[str] = None,
    timeout_s: float = 90.0,
    isolate_boot_dir: bool = True,
    extra_env: Optional[Dict[str, Optional[str]]] = None,
    isolated_python: bool = True,
) -> CliResult:
    script = Path(script_path)
    if not script.is_absolute():
        script = REPO_ROOT / script
    eff_timeout = _default_timeout(timeout_s)

    def _exec(sandbox: IsolatedEnv) -> CliResult:
        run_cwd = cwd if cwd is not None else REPO_ROOT
        run_env = sandbox.env_dict(extra_env=extra_env, isolate_boot_dir=isolate_boot_dir)
        cmd: List[str] = [sys.executable]
        if isolated_python:
            cmd.append("-I")
        cmd.append(str(script))
        cmd.extend(str(a) for a in args)
        t0 = time.monotonic()
        if stdin_text is None:
            proc = subprocess.run(
                cmd,
                cwd=str(run_cwd),
                env=run_env,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=eff_timeout,
                check=False,
            )
        else:
            proc = subprocess.run(
                cmd,
                cwd=str(run_cwd),
                env=run_env,
                input=stdin_text,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=eff_timeout,
                check=False,
            )
        dt = time.monotonic() - t0
        return CliResult(
            returncode=proc.returncode,
            stdout=proc.stdout,
            stderr=proc.stderr,
            duration_s=dt,
            cmd=cmd,
            cwd=run_cwd,
        )

    if env is not None:
        return _exec(env)
    with IsolatedEnv("py_script") as sandbox:
        return _exec(sandbox)


def run_shell_script(
    script_path: Union[str, Path],
    args: Sequence[str],
    *,
    env: Optional[IsolatedEnv] = None,
    cwd: Optional[Path] = None,
    timeout_s: float = 30.0,
    extra_env: Optional[Dict[str, Optional[str]]] = None,
) -> CliResult:
    script = Path(script_path)
    if not script.is_absolute():
        script = REPO_ROOT / script
    eff_timeout = _default_timeout(timeout_s)

    def _exec(sandbox: IsolatedEnv) -> CliResult:
        run_cwd = cwd if cwd is not None else REPO_ROOT
        run_env = sandbox.env_dict(extra_env=extra_env)
        cmd = ["bash", str(script)] + [str(a) for a in args]
        t0 = time.monotonic()
        proc = subprocess.run(
            cmd,
            cwd=str(run_cwd),
            env=run_env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=eff_timeout,
            check=False,
        )
        dt = time.monotonic() - t0
        return CliResult(
            returncode=proc.returncode,
            stdout=proc.stdout,
            stderr=proc.stderr,
            duration_s=dt,
            cmd=cmd,
            cwd=run_cwd,
        )

    if env is not None:
        return _exec(env)
    with IsolatedEnv("sh_script") as sandbox:
        return _exec(sandbox)


def run_verify_batch(
    records: Sequence[Dict[str, Any]],
    *,
    execute: bool = False,
    platform: Optional[str] = None,
    bin_path: Optional[Union[str, Path]] = None,
    env: Optional[IsolatedEnv] = None,
    timeout_s: float = 60.0,
) -> CliResult:
    payload = "\n".join(json.dumps(r, separators=(",", ":")) for r in records) + "\n"
    args: List[str] = ["tools", "--verify-batch", "-"]
    if execute:
        args.append("--execute")
    if platform is not None:
        args.extend(["--platform", platform])
    return run_cli(
        args,
        bin_path=bin_path,
        env=env,
        stdin_text=payload,
        timeout_s=timeout_s,
    )


def run_eval_sim(
    trajectories: Sequence[Dict[str, Any]],
    *,
    bin_path: Optional[Union[str, Path]] = None,
    env: Optional[IsolatedEnv] = None,
    timeout_s: float = 60.0,
) -> CliResult:
    payload = "\n".join(json.dumps(t, separators=(",", ":")) for t in trajectories) + "\n"
    return run_cli(
        ["boot", "--eval-sim"],
        bin_path=bin_path,
        env=env,
        stdin_text=payload,
        timeout_s=timeout_s,
    )


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def _gemma_e2e_cache_path() -> Path:
    spec = BOOT_CATALOG_SPECS["boot-assistant"]
    return _select_tmp_root() / "selfware_e2e_verified_gemma_cache" / str(spec["file_name"])


def find_verified_host_gemma() -> Optional[Path]:
    spec = BOOT_CATALOG_SPECS["boot-assistant"]
    candidates = [
        Path(os.path.expanduser("~")) / "Library" / "Application Support" / "selfware" / "boot" / str(spec["file_name"]),
        Path(os.path.expanduser("~")) / ".local" / "share" / "selfware" / "boot" / str(spec["file_name"]),
        _gemma_e2e_cache_path(),
    ]
    for cand in candidates:
        try:
            if (
                cand.is_file()
                and not cand.is_symlink()
                and cand.stat().st_size == int(spec["size_bytes"])
                and sha256_file(cand) == str(spec["sha256"])
            ):
                return cand
        except OSError:
            continue
    return None


def seed_or_allow_verified_gemma_download(dl_dir: Path) -> Dict[str, Optional[str]]:
    """Copy a verified cached host/session gemma GGUF into `dl_dir` if present;
    otherwise return `extra_env` unsetting `HF_HUB_OFFLINE`/`TRANSFORMERS_OFFLINE`
    so `selfware models download gemma` can perform one real SHA-256-verified fetch on cold CI runners."""
    spec = BOOT_CATALOG_SPECS["boot-assistant"]
    host_gemma = find_verified_host_gemma()
    if host_gemma is not None:
        shutil.copyfile(str(host_gemma), str(dl_dir / str(spec["file_name"])))
        return {}
    return {"HF_HUB_OFFLINE": None, "TRANSFORMERS_OFFLINE": None}


def cache_verified_gemma_download(dl_dir: Path) -> None:
    """Atomically populate the session temp cache from a newly downloaded & SHA-256-verified gemma GGUF."""
    spec = BOOT_CATALOG_SPECS["boot-assistant"]
    src = dl_dir / str(spec["file_name"])
    cache_dest = _gemma_e2e_cache_path()
    try:
        if cache_dest.is_file() and not cache_dest.is_symlink() and cache_dest.stat().st_size == int(spec["size_bytes"]):
            return
        if not src.is_file() or src.is_symlink() or src.stat().st_size != int(spec["size_bytes"]):
            return
        if sha256_file(src) != str(spec["sha256"]):
            return
        cache_dir = cache_dest.parent
        if cache_dir.is_symlink():
            return
        cache_dir.mkdir(parents=True, exist_ok=True)
        tmp_dest = cache_dir / f".{cache_dest.name}.tmp.{os.getpid()}"
        shutil.copyfile(str(src), str(tmp_dest))
        os.replace(str(tmp_dest), str(cache_dest))
    except OSError:
        pass


def assert_no_repo_teamwork_dir() -> None:
    tw = REPO_ROOT / ".agents" / "teamwork"
    if tw.exists() or tw.is_symlink():
        raise AssertionError(f"Repository must not contain .agents/teamwork: {tw}")


def assert_frozen_boot_fg_intact() -> None:
    boot_fg = REPO_ROOT / "data" / "boot_fg"
    frozen_archives = REPO_ROOT / "benchmarks" / "frozen_boot_fg"
    for fname, (expected_sha, expected_rows) in FROZEN_BOOT_FG_DIGESTS.items():
        fp = boot_fg / fname
        if not fp.exists() and not fp.is_symlink():
            gz_path = frozen_archives / f"{fname}.gz"
            if gz_path.is_file() and not gz_path.is_symlink() and not boot_fg.is_symlink():
                boot_fg.mkdir(parents=True, exist_ok=True)
                raw = gzip.decompress(gz_path.read_bytes())
                tmp_fp = boot_fg / f".{fname}.tmp.{os.getpid()}"
                tmp_fp.write_bytes(raw)
                os.replace(tmp_fp, fp)
        if not fp.is_file() or fp.is_symlink():
            raise AssertionError(f"Frozen boot_fg file missing or symlinked: {fp}")
        actual_sha = sha256_file(fp)
        if actual_sha != expected_sha:
            raise AssertionError(
                f"Frozen wax seal mismatch for {fp}: expected {expected_sha}, got {actual_sha}"
            )
        rows = [ln for ln in fp.read_text(encoding="utf-8").splitlines() if ln.strip()]
        if len(rows) != expected_rows:
            raise AssertionError(
                f"Frozen row count mismatch for {fp}: expected {expected_rows}, got {len(rows)}"
            )


def _gguf_str(s: str) -> bytes:
    raw = s.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def _gguf_kv_str(k: str, v: str) -> bytes:
    return _gguf_str(k) + struct.pack("<I", 8) + _gguf_str(v)


def _gguf_kv_u32(k: str, v: int) -> bytes:
    return _gguf_str(k) + struct.pack("<II", 4, v)


def make_minimal_gguf_v3(
    path: Path,
    *,
    architecture: str = "llama",
    name: str = "synthetic-e2e-gguf",
    context_length: int = 8192,
    embedding_length: int = 256,
    block_count: int = 2,
    head_count: int = 4,
    head_count_kv: int = 2,
    file_type: int = 1,
) -> Path:
    """Write a minimal valid GGUF v3 file readable by `selfware models inspect`."""
    kvs = [
        _gguf_kv_str("general.architecture", architecture),
        _gguf_kv_str("general.name", name),
        _gguf_kv_u32("general.file_type", file_type),
        _gguf_kv_u32(f"{architecture}.context_length", context_length),
        _gguf_kv_u32(f"{architecture}.embedding_length", embedding_length),
        _gguf_kv_u32(f"{architecture}.feed_forward_length", embedding_length * 4),
        _gguf_kv_u32(f"{architecture}.block_count", block_count),
        _gguf_kv_u32(f"{architecture}.attention.head_count", head_count),
        _gguf_kv_u32(f"{architecture}.attention.head_count_kv", head_count_kv),
        _gguf_kv_u32(f"{architecture}.attention.sliding_window", 512),
    ]
    # 1 tiny F32 tensor [4, 4] -> 64 bytes
    tensor_desc = (
        _gguf_str("blk.0.attn_norm.weight")
        + struct.pack("<I", 2)
        + struct.pack("<QQ", 4, 4)
        + struct.pack("<I", 0)  # GGML_TYPE_F32
        + struct.pack("<Q", 0)
    )
    header = (
        b"GGUF"
        + struct.pack("<I", 3)
        + struct.pack("<Q", 1)  # tensor_count
        + struct.pack("<Q", len(kvs))
        + b"".join(kvs)
        + tensor_desc
    )
    # 32-byte alignment + 64-byte payload
    pad = (32 - (len(header) % 32)) % 32
    payload = b"\x00" * (pad + 64)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(header + payload)
    return path


def unused_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


class LocalHttpServer:
    """Context manager running an ephemeral local HTTP server on 127.0.0.1."""

    def __init__(self, handler_cls: type) -> None:
        self.handler_cls = handler_cls
        self.server: Optional[http.server.ThreadingHTTPServer] = None
        self.thread: Optional[threading.Thread] = None
        self.port: int = 0

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def __enter__(self) -> "LocalHttpServer":
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), self.handler_cls)
        self.port = int(self.server.server_address[1])
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()
        if self.thread is not None:
            self.thread.join(timeout=5.0)


# ---------------------------------------------------------------------------
# Independent Black-Box Specification Validators (no scripts/ imports)
# ---------------------------------------------------------------------------


def check_python_stdlib_only_ast(path: Path) -> List[str]:
    """Verify `from __future__ import annotations` first and zero forbidden top-level imports."""
    src = path.read_text(encoding="utf-8")
    tree = ast.parse(src, filename=str(path))
    violations: List[str] = []

    body = list(tree.body)
    if (
        body
        and isinstance(body[0], ast.Expr)
        and isinstance(body[0].value, ast.Constant)
        and isinstance(body[0].value.value, str)
    ):
        body = body[1:]

    if not body or not (
        isinstance(body[0], ast.ImportFrom)
        and body[0].module == "__future__"
        and any(a.name == "annotations" for a in body[0].names)
    ):
        violations.append(f"{path}: first code statement must be `from __future__ import annotations`")

    for node in tree.body:
        if isinstance(node, ast.Import):
            for alias in node.names:
                top = alias.name.split(".")[0]
                if top in FORBIDDEN_TOP_LEVEL_IMPORTS:
                    violations.append(f"{path}: forbidden top-level import `{alias.name}`")
        elif isinstance(node, ast.ImportFrom):
            if node.module:
                top = node.module.split(".")[0]
                if top in FORBIDDEN_TOP_LEVEL_IMPORTS:
                    violations.append(f"{path}: forbidden top-level from-import `{node.module}`")
    return violations


def validate_fg_wire_format(completion: str) -> List[str]:
    """Validate FunctionGemma tool-call wire format strictly from spec."""
    errors: List[str] = []
    if "</escape>" in completion:
        errors.append("forbidden closing </escape> tag present")
    if "<start_function_call>" in completion or "<end_function_call>" in completion:
        starts = completion.count("<start_function_call>")
        ends = completion.count("<end_function_call>")
        if starts != ends or starts == 0:
            errors.append(f"unbalanced function call tags: starts={starts}, ends={ends}")
        if completion.count("<escape>") % 2 != 0:
            errors.append("unclosed <escape> delimiter")
        pat = re.compile(r"<start_function_call>call:([A-Za-z0-9_]+)\{(.*?)\}<end_function_call>", re.DOTALL)
        matches = list(pat.finditer(completion))
        if len(matches) != starts:
            errors.append("malformed <start_function_call>call:NAME{...}<end_function_call> block")
    elif re.search(r"(?:^|\s)call:[A-Za-z0-9_]+\{", completion):
        errors.append("bare call:NAME{...} without <start_function_call> wrapper")
    return errors


_WRAPPER_PREFIX_RE = re.compile(
    r"^(?:onboarding\s+check|boot\s+check|setup\s+assistant|user\s+request|task)\s*:\s*",
    re.IGNORECASE,
)
_URL_RE = re.compile(r"https?://[^\s`'\"<>]+", re.IGNORECASE)
_HOSTPORT_RE = re.compile(r"\b(?:\d{1,3}\.){3}\d{1,3}(?::\d+)?\b|\blocalhost:\d+\b", re.IGNORECASE)
_WIN_PATH_RE = re.compile(r"[A-Za-z]:\\[^\s`'\"<>]+")
_UNIX_PATH_RE = re.compile(r"(?:~|\.{1,2})?/[A-Za-z0-9_./*-]+")
_NUM_RE = re.compile(r"\b\d+(?:\.\d+)?\b")


def normalize_prompt_for_leakage(text: str) -> str:
    return re.sub(r"\s+", " ", text.strip().lower())


def strip_wrapper_prefix(text: str) -> str:
    return _WRAPPER_PREFIX_RE.sub("", text.strip(), count=1)


def prompt_skeleton(text: str) -> str:
    s = _URL_RE.sub("<URL>", text)
    s = _HOSTPORT_RE.sub("<HOSTPORT>", s)
    s = _WIN_PATH_RE.sub("<PATH>", s)
    s = _UNIX_PATH_RE.sub("<PATH>", s)
    s = _NUM_RE.sub("<NUM>", s)
    return normalize_prompt_for_leakage(s)


def extract_user_prompt_from_row(row: Dict[str, Any]) -> str:
    msgs = row.get("messages")
    if isinstance(msgs, list):
        user_parts = [
            str(m.get("content", ""))
            for m in msgs
            if isinstance(m, dict) and m.get("role") == "user"
        ]
        if user_parts:
            return "\n".join(user_parts)
    if isinstance(row.get("prompt"), str):
        return str(row["prompt"])
    return ""


def assert_rss_and_tps_contract(obj: Any, path: str = "root", max_rss_mib: float = 550.0) -> None:
    if isinstance(obj, dict):
        for rss_key in ("peak_rss_mib", "rss_mib", "max_rss_mib"):
            if rss_key in obj and obj[rss_key] is not None:
                val = float(obj[rss_key])
                if not math.isfinite(val) or val <= 0.0 or val > max_rss_mib:
                    raise AssertionError(f"{path}.{rss_key}={val} violates finite (0, {max_rss_mib}]")
        for tps_key in ("avg_decode_tps", "decode_tps", "tokens_per_sec", "tok_s"):
            if tps_key in obj and obj[tps_key] is not None:
                val = float(obj[tps_key])
                if not math.isfinite(val) or val <= 0.0:
                    raise AssertionError(f"{path}.{tps_key}={val} violates finite > 0")
        for k, v in obj.items():
            if isinstance(v, (dict, list)):
                assert_rss_and_tps_contract(v, f"{path}.{k}", max_rss_mib=max_rss_mib)
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            if isinstance(item, (dict, list)):
                assert_rss_and_tps_contract(item, f"{path}[{idx}]", max_rss_mib=max_rss_mib)


# ---------------------------------------------------------------------------
# Test Metadata Decorator & Introspection
# ---------------------------------------------------------------------------


def e2e_meta(
    *,
    tier: int,
    feature: Union[str, Sequence[str]],
    area: str,
    milestone: str,
    test_id: str,
) -> Callable[[F], F]:
    """Attach tier, feature(s), area, milestone, and test ID metadata to a test method."""
    if isinstance(feature, str):
        features = tuple(f.strip() for f in feature.split(",") if f.strip())
    else:
        features = tuple(str(f).strip() for f in feature if str(f).strip())

    def decorator(func: F) -> F:
        @functools.wraps(func)
        def wrapper(*args: Any, **kwargs: Any) -> Any:
            return func(*args, **kwargs)

        setattr(wrapper, "_e2e_tier", int(tier))
        setattr(wrapper, "_e2e_features", features)
        setattr(wrapper, "_e2e_area", str(area))
        setattr(wrapper, "_e2e_milestone", str(milestone))
        setattr(wrapper, "_e2e_id", str(test_id))
        return wrapper  # type: ignore[return-value]

    return decorator


def get_e2e_meta(test_case: unittest.TestCase) -> Dict[str, Any]:
    method_name = getattr(test_case, "_testMethodName", "")
    method = getattr(test_case, method_name, None)
    tier = getattr(method, "_e2e_tier", getattr(test_case, "_e2e_tier", 0))
    features = getattr(method, "_e2e_features", getattr(test_case, "_e2e_features", ()))
    area = getattr(method, "_e2e_area", getattr(test_case, "_e2e_area", ""))
    milestone = getattr(method, "_e2e_milestone", getattr(test_case, "_e2e_milestone", ""))
    test_id = getattr(method, "_e2e_id", method_name)
    return {
        "test_id": str(test_id),
        "tier": int(tier),
        "features": tuple(features),
        "area": str(area),
        "milestone": str(milestone),
        "name": test_case.id(),
        "method": method_name,
    }
