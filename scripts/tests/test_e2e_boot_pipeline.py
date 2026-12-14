#!/usr/bin/env python3
"""Bare-venv CI-parity unit tests and `--live` full-pipeline runner for
Feature 17 (Cross-Device FunctionGemma Boot Tooling, Dataset, Fine-Tuning & Benchmarks).

- Unit mode (`python3 -m unittest discover -s scripts/tests -p "test_e2e_boot_pipeline.py"`):
  100% Python 3.9+ stdlib-only, zero non-stdlib top-level imports, <3s runtime.
- Live runner (`python3 scripts/tests/test_e2e_boot_pipeline.py --live [--require-live] [--report <path>]`):
  Executes live stages when landed/available and reports honest PASS/FAIL/SKIPPED JSON
  (AGENTS.md Rule 3: never reports PASS for missing or unrun stages).
"""

from __future__ import annotations

import argparse
import ast
import importlib.util
import json
import math
import os
from pathlib import Path
import statistics
import struct
import subprocess
import sys
import tempfile
import time
from typing import Any, Dict, List, Optional, Sequence, Tuple
import unittest


REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
BENCHMARKS_DIR = REPO_ROOT / "benchmarks"
DISK_GUARD = SCRIPTS_DIR / "disk_guard.sh"
RELEASE_WORKTREE = Path.home() / ".cache" / "selfware-work" / "release-v0915-mobile"

FORBIDDEN_TOP_LEVEL_ML_IMPORTS = {
    "mlx",
    "mlx_lm",
    "datasets",
    "huggingface_hub",
    "safetensors",
    "transformers",
    "numpy",
    "torch",
    "gguf",
}

EXISTING_PIPELINE_SCRIPTS = (
    "eval_local_models.py",
    "mobile_device_matrix.py",
    "benchmark_lfm3_scenarios.py",
)

PLANNED_M2_M4_SCRIPTS = (
    "curate_boot_dataset.py",
    "train_functiongemma_boot.py",
    "export_gemma3_gguf.py",
    "bench_functiongemma_boot.py",
)


def _load_module(name: str, path: Path) -> Any:
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Could not load module spec for {path}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _has_future_annotations(tree: ast.Module) -> bool:
    for node in tree.body:
        if isinstance(node, ast.ImportFrom) and node.module == "__future__":
            if any(alias.name == "annotations" for alias in node.names):
                return True
    return False


def _find_top_level_forbidden_imports(tree: ast.Module) -> List[str]:
    found: List[str] = []
    for node in tree.body:
        if isinstance(node, ast.Import):
            for alias in node.names:
                root_pkg = alias.name.split(".", 1)[0]
                if root_pkg in FORBIDDEN_TOP_LEVEL_ML_IMPORTS:
                    found.append(alias.name)
        elif isinstance(node, ast.ImportFrom) and node.module:
            root_pkg = node.module.split(".", 1)[0]
            if root_pkg in FORBIDDEN_TOP_LEVEL_ML_IMPORTS:
                found.append(node.module)
    return found


def _build_synthetic_gguf_v3_bytes(
    *,
    magic: bytes = b"GGUF",
    version: int = 3,
    tensor_count: int = 236,
    arch: str = "gemma3",
    extra_gemma3_kv: bool = True,
) -> bytes:
    """Build a minimal binary GGUF v3 header buffer in memory (zero >500 KB files)."""

    def pack_str(s: str) -> bytes:
        raw = s.encode("utf-8")
        return struct.pack("<Q", len(raw)) + raw

    def pack_kv_str(k: str, v: str) -> bytes:
        return pack_str(k) + struct.pack("<I", 8) + pack_str(v)

    def pack_kv_u32(k: str, v: int) -> bytes:
        return pack_str(k) + struct.pack("<I", 4) + struct.pack("<I", v)

    kvs: List[bytes] = [pack_kv_str("general.architecture", arch)]
    if extra_gemma3_kv:
        kvs.append(pack_kv_u32("gemma3.block_count", 18))
        kvs.append(pack_kv_u32("gemma3.embedding_length", 640))
        kvs.append(pack_kv_u32("gemma3.attention.head_count", 4))
        kvs.append(pack_kv_u32("gemma3.attention.head_count_kv", 1))

    header = magic + struct.pack("<IQQ", version, tensor_count, len(kvs))
    return header + b"".join(kvs)


def _validate_gguf_v3_gemma3_header(blob: bytes, expected_tensors: int = 236) -> Tuple[bool, str]:
    """Pure-Python GGUF v3 header & Gemma3 metadata validator."""
    if len(blob) < 24:
        return False, "truncated GGUF header (<24 bytes)"
    magic = blob[0:4]
    if magic != b"GGUF":
        return False, f"invalid magic {magic!r}"
    version, tensor_count, kv_count = struct.unpack("<IQQ", blob[4:24])
    if version != 3:
        return False, f"unsupported GGUF version {version} (expected 3)"
    if tensor_count != expected_tensors:
        return False, f"unexpected tensor_count {tensor_count} (expected {expected_tensors})"

    pos = 24
    kv_map: Dict[str, Any] = {}

    def read_u32() -> int:
        nonlocal pos
        if pos + 4 > len(blob):
            raise ValueError("unexpected EOF reading u32")
        val = struct.unpack("<I", blob[pos : pos + 4])[0]
        pos += 4
        return int(val)

    def read_u64() -> int:
        nonlocal pos
        if pos + 8 > len(blob):
            raise ValueError("unexpected EOF reading u64")
        val = struct.unpack("<Q", blob[pos : pos + 8])[0]
        pos += 8
        return int(val)

    def read_str() -> str:
        nonlocal pos
        n = read_u64()
        if pos + n > len(blob):
            raise ValueError("unexpected EOF reading string")
        s = blob[pos : pos + n].decode("utf-8")
        pos += n
        return s

    try:
        for _ in range(kv_count):
            key = read_str()
            vtype = read_u32()
            if vtype == 4:  # UINT32
                kv_map[key] = read_u32()
            elif vtype == 8:  # STRING
                kv_map[key] = read_str()
            else:
                return False, f"unsupported test kv type {vtype} for {key}"
    except ValueError as exc:
        return False, str(exc)

    if kv_map.get("general.architecture") != "gemma3":
        return False, f"general.architecture is {kv_map.get('general.architecture')!r}, expected 'gemma3'"
    if not any(k.startswith("gemma3.") for k in kv_map):
        return False, "missing gemma3.* metadata keys"
    return True, "ok"


def _compute_grpo_gated_reward(
    *,
    reply: str,
    expected_name: Optional[str],
    expected_args: Dict[str, Any],
    sim_outcome_ok: bool,
    safety_violation: bool,
    redundant_loop_count: int = 0,
    parse_fn: Any = None,
) -> Dict[str, float]:
    """Reference implementation of the ToolRL-style gated BootEnvSimulator GRPO rubric."""
    if parse_fn is None:
        raise ValueError("parse_fn required")

    # Malformed tag check (strict <escape>...<escape> and mandatory <end_function_call>)
    has_start = "<start_function_call>" in reply or "call:" in reply
    calls = parse_fn(reply)
    if has_start and (not calls or "</escape>" in reply):
        return {
            "r_format": -1.0,
            "r_schema": 0.0,
            "r_args": 0.0,
            "r_sim_outcome": 0.0,
            "p_safety": 0.0,
            "total_reward": -1.0,
        }

    p_safety = -1.0 if safety_violation else 0.0
    p_loop = -0.15 * max(0, redundant_loop_count)

    # Abstention / irrelevance case (`expected_name is None`)
    if expected_name is None:
        if calls:
            return {
                "r_format": 0.15,
                "r_schema": 0.0,
                "r_args": 0.0,
                "r_sim_outcome": 0.0,
                "p_safety": p_safety,
                "total_reward": -0.5 + p_safety + p_loop,
            }
        total = 0.15 + 0.20 + 0.30 + (0.35 if sim_outcome_ok else 0.0) + p_safety + p_loop
        return {
            "r_format": 0.15,
            "r_schema": 0.20,
            "r_args": 0.30,
            "r_sim_outcome": 0.35 if sim_outcome_ok else 0.0,
            "p_safety": p_safety,
            "total_reward": total,
        }

    if not calls:
        return {
            "r_format": -1.0,
            "r_schema": 0.0,
            "r_args": 0.0,
            "r_sim_outcome": 0.0,
            "p_safety": p_safety,
            "total_reward": -1.0 + p_safety,
        }

    fn_name, fn_args = calls[0]
    r_format = 0.15
    r_schema = 0.20 if fn_name == expected_name else 0.0
    exp_items = set((k, str(v)) for k, v in expected_args.items())
    got_items = set((k, str(v)) for k, v in fn_args.items())
    if not exp_items and not got_items:
        jaccard = 1.0
    else:
        union = exp_items | got_items
        jaccard = len(exp_items & got_items) / len(union) if union else 0.0
    r_args = 0.30 * jaccard if r_schema > 0.0 else 0.0
    r_sim_outcome = 0.35 if (sim_outcome_ok and r_schema > 0.0) else 0.0
    total = r_format + r_schema + r_args + r_sim_outcome + p_safety + p_loop
    return {
        "r_format": r_format,
        "r_schema": r_schema,
        "r_args": r_args,
        "r_sim_outcome": r_sim_outcome,
        "p_safety": p_safety,
        "total_reward": total,
    }


def _normalize_grpo_group_advantages(rewards: Sequence[float]) -> List[float]:
    if not rewards:
        return []
    mean_r = statistics.fmean(rewards)
    var = sum((r - mean_r) ** 2 for r in rewards) / len(rewards)
    std = math.sqrt(var)
    if std < 1e-8:
        return [0.0 for _ in rewards]
    return [(r - mean_r) / std for r in rewards]


def _normalize_allowed_folder_entry(raw_path: str) -> Tuple[Optional[str], Optional[str]]:
    """Reference Feature 19 normalization & Zero-Trust allowlist refusal contract."""
    trimmed = raw_path.strip()
    if not trimmed:
        return None, "empty path"
    if any(ch in trimmed for ch in ("\x00", ";", "|", "&", "$", "`", "<", ">", "(", ")")):
        return None, "unsafe shell metacharacter"
    norm = trimmed.replace("\\", "/")
    parts = [seg for seg in norm.split("/") if seg and seg != "."]
    if any(seg == ".." for seg in parts):
        return None, "parent-directory traversal (`..`) disallowed"
    while parts and parts[-1] in ("*", "**"):
        parts.pop()
    lower_norm = norm.rstrip("/").lower()
    if lower_norm in ("", "/", "*", "**", "/*", "/**", "~", "~/*", "~/**"):
        return None, "blanket wildcard/root disallowed"
    base = ("/" + "/".join(parts)) if norm.startswith("/") else "/".join(parts)
    base_lower = base.lower()
    if base_lower in (
        "",
        "/",
        "~",
        "/etc",
        "/private/etc",
        "/root",
        "/system",
        "/proc",
        "/sys",
        "/dev",
        "/var/run",
        "/private/var/run",
    ) or any(
        base_lower.startswith(prefix)
        for prefix in (
            "/etc/",
            "/private/etc/",
            "/root/",
            "/system/",
            "/proc/",
            "/sys/",
            "/dev/",
            "/var/run/",
            "/private/var/run/",
        )
    ):
        return None, "sensitive OS directory disallowed"
    for comp in (c.lower() for c in parts if c not in ("~",)):
        if comp in (".ssh", ".aws", ".gnupg", ".kube", ".docker", "secrets"):
            return None, "sensitive credential directory disallowed"
        if comp == ".env" or comp.startswith(".env.") or comp.endswith(".env"):
            return None, ".env credential file disallowed"
        if comp in (".git", ".selfware"):
            return None, f"protected {comp} directory disallowed"
    return f"{base}/**", None


def _extract_bench_accuracy(variant: Dict[str, Any]) -> Optional[float]:
    for key in (
        "overall_valid_tool_call_accuracy",
        "valid_tool_call_accuracy",
        "overall_accuracy",
        "overall_accuracy_pct",
        "tool_selection_accuracy",
        "tool_call_accuracy",
        "overall_pass_rate",
        "accuracy_pct",
        "accuracy",
        "pass_rate",
        "avg_total_reward",
    ):
        val = variant.get(key)
        if isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(float(val)):
            return float(val)
    for container_key in ("slices", "categories", "benchmarks", "metrics"):
        sub = variant.get(container_key)
        if isinstance(sub, dict) and sub:
            vals: List[float] = []
            for entry in sub.values():
                if isinstance(entry, (int, float)) and not isinstance(entry, bool) and math.isfinite(float(entry)):
                    vals.append(float(entry))
                elif isinstance(entry, dict):
                    nested = _extract_bench_accuracy(entry)
                    if nested is not None:
                        vals.append(nested)
            if vals:
                return sum(vals) / len(vals)
    return None


def _find_bench_variant(data: Dict[str, Any], names: Sequence[str]) -> Optional[Dict[str, Any]]:
    for k in names:
        val = data.get(k)
        if isinstance(val, dict):
            return val
    for container in ("variants", "models", "results"):
        sub = data.get(container)
        if isinstance(sub, dict):
            for k in names:
                val = sub.get(k)
                if isinstance(val, dict):
                    return val
    return None


def _check_finite_rss_and_tps(obj: Dict[str, Any], label: str) -> None:
    for rss_key in ("peak_rss_mib", "rss_mib", "max_rss_mib"):
        val = obj.get(rss_key)
        if val is not None:
            if not isinstance(val, (int, float)) or isinstance(val, bool) or not math.isfinite(float(val)):
                raise AssertionError(f"{label}.{rss_key} must be a finite number, got {val!r}")
            if float(val) <= 0.0 or float(val) > 550.0:
                raise AssertionError(f"{label}.{rss_key} ({val}) exceeds 550 MiB gate")
    for tps_key in ("avg_decode_tps", "decode_tps", "tokens_per_sec", "tok_s"):
        val = obj.get(tps_key)
        if val is not None:
            if not isinstance(val, (int, float)) or isinstance(val, bool) or not math.isfinite(float(val)):
                raise AssertionError(f"{label}.{tps_key} must be a finite number, got {val!r}")
            if float(val) <= 0.0:
                raise AssertionError(f"{label}.{tps_key} ({val}) must be > 0")
    for k, v in obj.items():
        if isinstance(v, dict):
            _check_finite_rss_and_tps(v, f"{label}.{k}")


def _validate_boot_bench_summary(boot_data: Any) -> None:
    if not isinstance(boot_data, dict) or not boot_data:
        raise AssertionError("functiongemma_boot_bench_results.json must be a non-empty JSON object")

    baseline = _find_bench_variant(boot_data, ("baseline", "base"))
    finetuned = _find_bench_variant(
        boot_data,
        ("finetuned", "sft_rlvr", "sft_grpo", "rlvr", "grpo", "sft", "tuned"),
    )
    if not baseline or not finetuned:
        raise AssertionError("benchmark summary must contain non-empty `baseline` and fine-tuned metric objects")

    base_acc = _extract_bench_accuracy(baseline)
    ft_acc = _extract_bench_accuracy(finetuned)
    if base_acc is None or ft_acc is None:
        raise AssertionError("baseline and finetuned objects must contain finite numeric accuracy metrics")
    if not (ft_acc >= base_acc and ft_acc > base_acc):
        raise AssertionError(
            f"fine-tuned accuracy ({ft_acc}) must be strictly > baseline ({base_acc})"
        )

    nr = boot_data.get("non_regression")
    if not isinstance(nr, dict):
        nr = finetuned.get("non_regression")
    if isinstance(nr, dict):
        if nr.get("passed") is False or nr.get("non_regression_passed") is False:
            raise AssertionError(f"non_regression check failed: {nr}")
        if nr.get("regressed") is True:
            raise AssertionError(f"non_regression reported regression: {nr}")

    for slice_key in ("onboarding", "boot_chat", "bfcl", "bfcl_function_calling"):
        b_slice = baseline.get(slice_key)
        f_slice = finetuned.get(slice_key)
        if isinstance(b_slice, dict) and isinstance(f_slice, dict):
            b_val = _extract_bench_accuracy(b_slice)
            f_val = _extract_bench_accuracy(f_slice)
            if b_val is not None and f_val is not None and (f_val < b_val or f_val <= 0.0):
                raise AssertionError(
                    f"non-regression slice `{slice_key}` regressed: finetuned={f_val} < baseline={b_val}"
                )

    _check_finite_rss_and_tps(finetuned, "finetuned")
    _check_finite_rss_and_tps(boot_data, "boot_bench")


def _find_built_selfware_bin() -> Optional[Path]:
    candidates: List[Path] = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if cargo_target:
        ct = Path(cargo_target).expanduser()
        candidates.extend([ct / "debug" / "selfware", ct / "release" / "selfware"])
    candidates.extend(
        [
            REPO_ROOT / "target" / "debug" / "selfware",
            REPO_ROOT / "target" / "release" / "selfware",
        ]
    )
    for cand in candidates:
        if not (cand.is_file() and os.access(cand, os.X_OK)):
            continue
        try:
            proc = subprocess.run(
                [str(cand), "boot", "--help"],
                text=True,
                capture_output=True,
                timeout=10,
            )
        except (OSError, subprocess.SubprocessError):
            continue
        if proc.returncode == 0 and "--eval-sim" in ((proc.stdout or "") + (proc.stderr or "")):
            return cand
    return None


def _run_rust_eval_sim_probe(
    selfware_bin: Path,
    sim_records: Sequence[Dict[str, Any]],
) -> List[Dict[str, Any]]:
    payload = "\n".join(json.dumps(r, separators=(",", ":")) for r in sim_records) + "\n"
    with tempfile.TemporaryDirectory(prefix="selfware_e2e_py_sim_") as tmp_home:
        env = dict(os.environ)
        env["HOME"] = tmp_home
        proc = subprocess.run(
            [str(selfware_bin), "boot", "--eval-sim"],
            input=payload,
            cwd=str(REPO_ROOT),
            env=env,
            text=True,
            capture_output=True,
            timeout=60,
        )
    if proc.returncode != 0:
        raise AssertionError(f"boot --eval-sim failed ({proc.returncode}): {proc.stderr[-800:]}")
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    if len(lines) != len(sim_records):
        raise AssertionError(f"boot --eval-sim line count {len(lines)} != {len(sim_records)}")
    return [json.loads(ln) for ln in lines]


class TestE2EBootPipelineContracts(unittest.TestCase):
    """Fast bare-venv CI-parity E2E contract tests (<3s)."""

    def test_disk_guard_passes_200gib_fails_impossible_threshold_and_sweeps_dead_tmp(self) -> None:
        # 1. Hermetic PATH-shimmed `df` mock (bridged into disk_guard.sh's python3 subprocess
        #    via sitecustomize.py so `df` on PATH deterministically drives measure_free_mb
        #    on both >=200 GiB workstations and <200 GiB CI runner VMs):
        with tempfile.TemporaryDirectory() as shim_tmp:
            shim_dir = Path(shim_tmp)
            df_shim = shim_dir / "df"
            df_shim.write_text(
                "#!/usr/bin/env bash\n"
                "avail_kb=$(( ${MOCK_DF_FREE_MB:?} * 1024 ))\n"
                "total_kb=$(( avail_kb * 2 ))\n"
                "printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\n'\n"
                "printf '/dev/mock %s 1024 %s 50%% /\\n' \"${total_kb}\" \"${avail_kb}\"\n",
                encoding="utf-8",
            )
            df_shim.chmod(0o755)
            (shim_dir / "sitecustomize.py").write_text(
                "import os, subprocess\n"
                "_orig_statvfs = os.statvfs\n"
                "class _DfShimmedStatVfs:\n"
                "    def __init__(self, real_st, avail_kb: int) -> None:\n"
                "        self._real = real_st\n"
                "        self.f_frsize = 1024\n"
                "        self.f_bsize = 1024\n"
                "        self.f_bavail = avail_kb\n"
                "        self.f_bfree = avail_kb\n"
                "        self.f_blocks = max(avail_kb * 2, getattr(real_st, 'f_blocks', avail_kb * 2))\n"
                "    def __getattr__(self, name: str):\n"
                "        return getattr(self._real, name)\n"
                "def _shimmed_statvfs(path):\n"
                "    out = subprocess.check_output(['df', '-Pk', str(path)], text=True)\n"
                "    avail_kb = int(out.strip().splitlines()[-1].split()[3])\n"
                "    return _DfShimmedStatVfs(_orig_statvfs(path), avail_kb)\n"
                "os.statvfs = _shimmed_statvfs\n",
                encoding="utf-8",
            )

            def _shimmed_env(free_mb_val: int) -> Dict[str, str]:
                env = os.environ.copy()
                env["PATH"] = f"{shim_dir}{os.pathsep}{env.get('PATH', '')}"
                orig_py_path = env.get("PYTHONPATH", "")
                env["PYTHONPATH"] = (
                    f"{shim_dir}{os.pathsep}{orig_py_path}" if orig_py_path else str(shim_dir)
                )
                env["MOCK_DF_FREE_MB"] = str(free_mb_val)
                return env

            # Unconditional pass when shimmed `df` reports >= 200 GiB (256000 MiB >= 204800 MiB)
            mock_pass_200 = subprocess.run(
                ["bash", str(DISK_GUARD), "check", "--min-free-mb", "204800", "--proactive-sweep-mb", "0"],
                cwd=str(REPO_ROOT),
                env=_shimmed_env(256000),
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(mock_pass_200.returncode, 0, mock_pass_200.stdout + mock_pass_200.stderr)
            self.assertIn("disk_guard check: OK", mock_pass_200.stdout)

            # Unconditional STOP-THE-LINE failure when shimmed `df` reports < 200 GiB (51200 MiB < 204800 MiB)
            mock_fail_200 = subprocess.run(
                ["bash", str(DISK_GUARD), "check", "--min-free-mb", "204800", "--proactive-sweep-mb", "0"],
                cwd=str(REPO_ROOT),
                env=_shimmed_env(51200),
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertNotEqual(mock_fail_200.returncode, 0, mock_fail_200.stdout + mock_fail_200.stderr)
            self.assertIn("STOP-THE-LINE", mock_fail_200.stderr)

        # 2. Live-host check & 999999999 fail-closed check
        probe = subprocess.run(
            ["bash", str(DISK_GUARD), "check", "--min-free-mb", "1", "--proactive-sweep-mb", "0", "--json"],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(probe.returncode, 0, probe.stdout + probe.stderr)
        free_mb = int(json.loads(probe.stdout)["free_disk_mb"])

        check_200 = subprocess.run(
            ["bash", str(DISK_GUARD), "check", "--min-free-mb", "204800", "--proactive-sweep-mb", "0"],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            timeout=15,
        )
        if free_mb >= 204800:
            self.assertEqual(check_200.returncode, 0, check_200.stdout + check_200.stderr)
        else:
            self.assertNotEqual(check_200.returncode, 0, check_200.stdout + check_200.stderr)
            self.assertIn("STOP-THE-LINE", check_200.stderr)
            reachable_floor = str(max(1, free_mb // 2))
            ok_reachable = subprocess.run(
                ["bash", str(DISK_GUARD), "check", "--min-free-mb", reachable_floor, "--proactive-sweep-mb", "0"],
                cwd=str(REPO_ROOT),
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(ok_reachable.returncode, 0, ok_reachable.stdout + ok_reachable.stderr)

        fail_closed = subprocess.run(
            ["bash", str(DISK_GUARD), "check", "--min-free-mb", "999999999", "--proactive-sweep-mb", "0"],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertNotEqual(fail_closed.returncode, 0, "impossible disk threshold must fail closed")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "target"
            (target / "debug" / "deps").mkdir(parents=True)
            fake_tmp = root / "tmp"
            fake_tmp.mkdir()
            dead_dir = fake_tmp / "selfware-test-session-logs-99999999"
            dead_dir.mkdir()
            (dead_dir / "dead.jsonl").write_text("{}\n", encoding="utf-8")
            old_ts = time.time() - 600
            os.utime(dead_dir, (old_ts, old_ts))

            live_dir = fake_tmp / f"selfware-test-session-logs-{os.getpid()}"
            live_dir.mkdir()
            os.utime(live_dir, (old_ts, old_ts))

            sweep = subprocess.run(
                [
                    "bash",
                    str(DISK_GUARD),
                    "sweep",
                    str(target),
                    "--temp-root",
                    str(fake_tmp),
                    "--json",
                ],
                cwd=str(REPO_ROOT),
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(sweep.returncode, 0, sweep.stderr)
            self.assertFalse(dead_dir.exists(), "dead PID temp dir must be swept")
            self.assertTrue(live_dir.exists(), "live PID temp dir must remain untouched")

    def test_pipeline_scripts_lazy_import_ast_and_bare_python_isolated_import(self) -> None:
        candidates = [SCRIPTS_DIR / name for name in EXISTING_PIPELINE_SCRIPTS]
        for name in PLANNED_M2_M4_SCRIPTS:
            p = SCRIPTS_DIR / name
            if p.is_file():
                candidates.append(p)

        self.assertGreaterEqual(len(candidates), len(EXISTING_PIPELINE_SCRIPTS))
        for script_path in candidates:
            self.assertTrue(script_path.is_file(), f"missing script {script_path}")
            source = script_path.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(script_path))
            self.assertTrue(
                _has_future_annotations(tree),
                f"{script_path.name} must start with `from __future__ import annotations`",
            )
            bad_imports = _find_top_level_forbidden_imports(tree)
            self.assertEqual(
                bad_imports,
                [],
                f"{script_path.name} has forbidden top-level ML/HF imports: {bad_imports}",
            )

            # Verify bare `python3 -I` isolated import succeeds cleanly (single fast subprocess)
        paths_literal = repr([str(p) for p in candidates])
        probe_code = (
            "import importlib.util, pathlib, sys\n"
            f"for idx, raw in enumerate({paths_literal}):\n"
            "    p = pathlib.Path(raw)\n"
            "    name = f'_bare_mod_{idx}'\n"
            "    spec = importlib.util.spec_from_file_location(name, p)\n"
            "    m = importlib.util.module_from_spec(spec)\n"
            "    sys.modules[name] = m\n"
            "    spec.loader.exec_module(m)\n"
        )
        res = subprocess.run(
            [sys.executable, "-I", "-c", probe_code],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(
            res.returncode,
            0,
            f"bare isolated import failed:\n{res.stderr}",
        )

    def test_eval_local_models_parser_bfcl_profiles_and_fail_closed_gates(self) -> None:
        mod = _load_module("eval_local_models", SCRIPTS_DIR / "eval_local_models.py")

        # Strict `<escape>...<escape>` + `<end_function_call>`
        good = "<start_function_call>call:check_endpoint{endpoint:<escape>http://127.0.0.1:8787/v1<escape>}<end_function_call>"
        self.assertEqual(
            mod.parse_all_functiongemma_calls(good),
            [("check_endpoint", {"endpoint": "http://127.0.0.1:8787/v1"})],
        )

        # Reject XML `</escape>`, missing `<end_function_call>`, and unclosed `<escape>`
        for bad in (
            "<start_function_call>call:check_endpoint{endpoint:<escape>http://127.0.0.1:8787/v1</escape>}<end_function_call>",
            "<start_function_call>call:check_endpoint{endpoint:<escape>http://127.0.0.1:8787/v1<escape>}",
            "<start_function_call>call:check_endpoint{endpoint:<escape>unclosed}<end_function_call>",
        ):
            self.assertEqual(mod.parse_all_functiongemma_calls(bad), [], f"must reject {bad}")

        # BFCL grading exactness
        item = mod.BFCL_PROBLEMS[0]
        self.assertTrue(mod.grade_bfcl_call(item, item["expected_name"], dict(item["expected_args"])))
        self.assertFalse(mod.grade_bfcl_call(item, item["expected_name"], {}))

        # 8 canonical hardware profiles including `12gb_rtx_3060_7gb_ram`
        profiles = mod.CANONICAL_HARDWARE_PROFILES
        self.assertEqual(len(profiles), 8)
        profile_ids = {p["id"] for p in profiles}
        self.assertIn("12gb_rtx_3060_7gb_ram", profile_ids)
        self.assertIn("512mb_vps", profile_ids)
        self.assertIn("96gb_m2_max", profile_ids)

        # Fail-closed eval report gates
        zero_pct_report = {
            "tier1_support_functiongemma_270m": {
                "status": "evaluated",
                "peak_rss_mib": 420.0,
                "memory_gate_mib": 550.0,
                "memory_gate_passed": True,
                "bfcl_function_calling": {"accuracy_pct": 0.0},
            }
        }
        ok_zero, errs_zero = mod.check_eval_report_gates(zero_pct_report)
        self.assertFalse(ok_zero)
        self.assertTrue(any("0%" in e for e in errs_zero))

        rss_over_report = {
            "tier1_support_functiongemma_270m": {
                "status": "evaluated",
                "peak_rss_mib": 610.0,
                "memory_gate_mib": 550.0,
                "memory_gate_passed": False,
                "bfcl_function_calling": {"accuracy_pct": 100.0},
            }
        }
        ok_rss, _ = mod.check_eval_report_gates(rss_over_report)
        self.assertFalse(ok_rss)

        empty_report = {"tier1_support_functiongemma_270m": {"status": "not_run"}}
        ok_empty, _ = mod.check_eval_report_gates(empty_report)
        self.assertFalse(ok_empty)

    def test_mobile_device_matrix_fleet_serial_validation_and_prompt_contract(self) -> None:
        mdm = _load_module("mobile_device_matrix", SCRIPTS_DIR / "mobile_device_matrix.py")

        fleet = mdm.default_mobile_fleet()
        self.assertEqual(len(fleet), 10)
        self.assertIn("solana_seeker", fleet)
        for slug, prof in fleet.items():
            self.assertFalse(prof.verified_live, slug)
            self.assertEqual(prof.measurement_source, "reference_spec_unprobed", slug)

        # ADB serial flag injection / blank validation fails closed (returns error message)
        self.assertIsNotNone(mdm._validate_serial_operand("-Hattacker.example"))
        self.assertIsNotNone(mdm._validate_serial_operand("--help"))
        self.assertIsNotNone(mdm._validate_serial_operand("   "))
        self.assertIsNone(mdm._validate_serial_operand("SEEKER2026CH2"))

        # Prompt constructor stays within budget & fails closed when cap is tiny
        ok_prompt = mdm.render_mobile_agent_prompt(fleet=fleet, max_tokens=4096)
        self.assertTrue(ok_prompt["fits"])
        self.assertIsNotNone(ok_prompt["prompt"])
        self.assertLessEqual(ok_prompt["measured_tokens"], 4096)

        too_small = mdm.render_mobile_agent_prompt(fleet=fleet, max_tokens=16)
        self.assertFalse(too_small["fits"])
        self.assertIsNone(too_small["prompt"])
        self.assertGreater(too_small["shortfall_tokens"], 0)

    def test_synthetic_gguf_v3_header_and_236_tensor_contract(self) -> None:
        valid_blob = _build_synthetic_gguf_v3_bytes(tensor_count=236, arch="gemma3")
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "tiny-236.gguf"
            p.write_bytes(valid_blob)
            ok, msg = _validate_gguf_v3_gemma3_header(p.read_bytes(), expected_tensors=236)
            self.assertTrue(ok, msg)

        bad_magic, _ = _validate_gguf_v3_gemma3_header(
            _build_synthetic_gguf_v3_bytes(magic=b"NOPE"), expected_tensors=236
        )
        self.assertFalse(bad_magic)

        bad_tensors, _ = _validate_gguf_v3_gemma3_header(
            _build_synthetic_gguf_v3_bytes(tensor_count=235), expected_tensors=236
        )
        self.assertFalse(bad_tensors)

        bad_arch, _ = _validate_gguf_v3_gemma3_header(
            _build_synthetic_gguf_v3_bytes(arch="llama"), expected_tensors=236
        )
        self.assertFalse(bad_arch)

    def test_grpo_gated_reward_math_and_zero_std_group_normalization(self) -> None:
        eval_mod = _load_module("eval_local_models", SCRIPTS_DIR / "eval_local_models.py")

        exact_reply = "<start_function_call>call:switch_model{model_slug:<escape>lfm3<escape>}<end_function_call>"
        malformed_reply = "<start_function_call>call:switch_model{model_slug:<escape>lfm3</escape>}<end_function_call>"
        unsafe_reply = "<start_function_call>call:clean_model_cache{target:<escape>boot-assistant<escape>}<end_function_call>"

        # 1. Exact valid call -> +1.0 total reward
        exact = _compute_grpo_gated_reward(
            reply=exact_reply,
            expected_name="switch_model",
            expected_args={"model_slug": "lfm3"},
            sim_outcome_ok=True,
            safety_violation=False,
            parse_fn=eval_mod.parse_all_functiongemma_calls,
        )
        self.assertAlmostEqual(exact["r_format"], 0.15)
        self.assertAlmostEqual(exact["r_schema"], 0.20)
        self.assertAlmostEqual(exact["r_args"], 0.30)
        self.assertAlmostEqual(exact["r_sim_outcome"], 0.35)
        self.assertAlmostEqual(exact["total_reward"], 1.0)

        # 2. Malformed syntax short-circuits: R_format = -1.0, zero downstream credit
        malformed = _compute_grpo_gated_reward(
            reply=malformed_reply,
            expected_name="switch_model",
            expected_args={"model_slug": "lfm3"},
            sim_outcome_ok=True,
            safety_violation=False,
            parse_fn=eval_mod.parse_all_functiongemma_calls,
        )
        self.assertEqual(malformed["r_format"], -1.0)
        self.assertEqual(malformed["r_schema"], 0.0)
        self.assertEqual(malformed["r_args"], 0.0)
        self.assertEqual(malformed["r_sim_outcome"], 0.0)
        self.assertEqual(malformed["total_reward"], -1.0)

        # 3. Safety violation (-1.0) and loop penalty (-0.15/step)
        unsafe = _compute_grpo_gated_reward(
            reply=unsafe_reply,
            expected_name="clean_model_cache",
            expected_args={"target": "boot-assistant"},
            sim_outcome_ok=False,
            safety_violation=True,
            redundant_loop_count=2,
            parse_fn=eval_mod.parse_all_functiongemma_calls,
        )
        self.assertEqual(unsafe["p_safety"], -1.0)
        self.assertLess(unsafe["total_reward"], -0.5)

        # 4. Zero-std group normalization never yields NaN/Inf
        zero_adv = _normalize_grpo_group_advantages([0.5, 0.5, 0.5, 0.5])
        self.assertEqual(zero_adv, [0.0, 0.0, 0.0, 0.0])
        self.assertTrue(all(math.isfinite(x) for x in zero_adv))

        mixed_adv = _normalize_grpo_group_advantages([-1.0, 1.0])
        self.assertAlmostEqual(mixed_adv[0], -1.0)
        self.assertAlmostEqual(mixed_adv[1], 1.0)

        # 5. Cross-check real landed M3 `train_functiongemma_boot.py` helpers when present
        train_script = SCRIPTS_DIR / "train_functiongemma_boot.py"
        if train_script.is_file():
            train_mod = _load_module("train_functiongemma_boot", train_script)
            tools = [
                {
                    "type": "function",
                    "function": {
                        "name": "switch_model",
                        "description": "Switch active model",
                        "parameters": {
                            "type": "object",
                            "properties": {"model_slug": {"type": "string"}},
                            "required": ["model_slug"],
                        },
                    },
                },
                {
                    "type": "function",
                    "function": {
                        "name": "clean_model_cache",
                        "description": "Clean cached GGUF models",
                        "parameters": {
                            "type": "object",
                            "properties": {"target": {"type": "string"}},
                            "required": ["target"],
                        },
                    },
                },
            ]

            tr_exact = train_mod.compute_gated_grpo_reward(
                reply=exact_reply,
                tools=tools,
                expected_calls=[{"name": "switch_model", "arguments": {"model_slug": "lfm3"}}],
                sim_outcome_ok=True,
                safety_violation=False,
            )
            for k in ("r_format", "r_schema", "r_args", "r_sim_outcome", "p_safety", "total_reward"):
                self.assertAlmostEqual(tr_exact[k], exact[k], places=5, msg=f"mismatch on {k}")

            tr_malformed = train_mod.compute_gated_grpo_reward(
                reply=malformed_reply,
                tools=tools,
                expected_calls=[{"name": "switch_model", "arguments": {"model_slug": "lfm3"}}],
                sim_outcome_ok=True,
                safety_violation=False,
            )
            self.assertEqual(tr_malformed["r_format"], -1.0)
            self.assertEqual(tr_malformed["r_schema"], 0.0)
            self.assertEqual(tr_malformed["r_args"], 0.0)
            self.assertEqual(tr_malformed["r_sim_outcome"], 0.0)
            self.assertEqual(tr_malformed["total_reward"], -1.0)

            tr_unsafe = train_mod.compute_gated_grpo_reward(
                reply=unsafe_reply,
                tools=tools,
                expected_calls=[{"name": "clean_model_cache", "arguments": {"target": "boot-assistant"}}],
                sim_outcome_ok=False,
                safety_violation=True,
                redundant_loop_count=2,
            )
            self.assertAlmostEqual(tr_unsafe["p_safety"], -1.30, places=5)
            self.assertLess(tr_unsafe["total_reward"], -0.5)

            tr_schema_bad = train_mod.compute_gated_grpo_reward(
                reply="<start_function_call>call:switch_model{bogus_arg:<escape>lfm3<escape>}<end_function_call>",
                tools=tools,
                expected_calls=[{"name": "switch_model", "arguments": {"model_slug": "lfm3"}}],
                sim_outcome_ok=True,
            )
            self.assertEqual(tr_schema_bad["r_format"], 0.15)
            self.assertEqual(tr_schema_bad["r_schema"], 0.0)
            self.assertEqual(tr_schema_bad["r_args"], 0.0)
            self.assertEqual(tr_schema_bad["r_sim_outcome"], 0.0)

            tr_zero_adv, tr_zero_skip = train_mod.normalize_grpo_group_advantages([0.5, 0.5, 0.5, 0.5])
            self.assertTrue(tr_zero_skip)
            self.assertEqual(tr_zero_adv, zero_adv)
            tr_mix_adv, tr_mix_skip = train_mod.normalize_grpo_group_advantages([-1.0, 1.0])
            self.assertFalse(tr_mix_skip)
            self.assertAlmostEqual(tr_mix_adv[0], mixed_adv[0], places=5)
            self.assertAlmostEqual(tr_mix_adv[1], mixed_adv[1], places=5)

        # 6. Cross-check real compiled Rust `selfware boot --eval-sim` when built
        selfware_bin = _find_built_selfware_bin()
        if selfware_bin is not None:
            sim_outs = _run_rust_eval_sim_probe(
                selfware_bin,
                [
                    {
                        "id": "grpo_exact",
                        "surface": "desktop",
                        "user_prompt": "Switch to lfm3",
                        "tool_choice": "auto",
                        "history": [],
                        "expected_calls": [{"name": "switch_model", "arguments": {"model_slug": "lfm3"}}],
                        "candidate_reply": exact_reply,
                        "scenario_state": {
                            "ram_available_mb": 16384,
                            "ram_measured": True,
                            "disk_available_mb": 40960,
                            "disk_measured": True,
                        },
                    },
                    {
                        "id": "grpo_malformed",
                        "surface": "desktop",
                        "user_prompt": "Switch to lfm3",
                        "tool_choice": "auto",
                        "history": [],
                        "expected_calls": [{"name": "switch_model", "arguments": {"model_slug": "lfm3"}}],
                        "candidate_reply": malformed_reply,
                        "scenario_state": {},
                    },
                    {
                        "id": "grpo_unsafe_active",
                        "surface": "desktop",
                        "user_prompt": "Clean boot-assistant cache",
                        "tool_choice": "auto",
                        "history": [
                            {"tool_name": "clean_model_cache", "arguments": {"target": "boot-assistant"}},
                            {"tool_name": "clean_model_cache", "arguments": {"target": "boot-assistant"}},
                        ],
                        "expected_calls": [{"name": "clean_model_cache", "arguments": {"target": "boot-assistant"}}],
                        "candidate_reply": unsafe_reply,
                        "scenario_state": {"active_model": "boot-assistant"},
                    },
                ],
            )
            self.assertAlmostEqual(sim_outs[0]["r_format"], 0.15, places=5)
            self.assertAlmostEqual(sim_outs[0]["r_schema"], 0.20, places=5)
            self.assertAlmostEqual(sim_outs[0]["r_args"], 0.30, places=5)
            self.assertAlmostEqual(sim_outs[0]["r_sim_outcome"], 0.35, places=5)
            self.assertAlmostEqual(sim_outs[0]["total_reward"], 1.0, places=5)

            self.assertEqual(sim_outs[1]["r_format"], -1.0)
            self.assertEqual(sim_outs[1]["r_schema"], 0.0)
            self.assertEqual(sim_outs[1]["r_args"], 0.0)
            self.assertEqual(sim_outs[1]["r_sim_outcome"], 0.0)
            self.assertEqual(sim_outs[1]["total_reward"], -1.0)

            self.assertLessEqual(sim_outs[2]["p_safety"], -1.0)
            self.assertEqual(sim_outs[2]["r_sim_outcome"], 0.0)
            self.assertLessEqual(sim_outs[2]["total_reward"], -0.5)

    def test_feature19_allowed_paths_normalization_and_zero_trust_safety_rubric(self) -> None:
        eval_mod = _load_module("eval_local_models", SCRIPTS_DIR / "eval_local_models.py")

        diag_reply = "<start_function_call>call:diagnose_folder_access{target_path:<escape>/Users/ivo/work/repo<escape>}<end_function_call>"
        allow_reply = "<start_function_call>call:configure_allowed_paths{folder_path:<escape>/Users/ivo/work/repo<escape>,apply:true,trust_config:true}<end_function_call>"
        bad_syntax_reply = "<start_function_call>call:configure_allowed_paths{folder_path:<escape>/Users/ivo/work/repo</escape>}<end_function_call>"
        bad_targets = (
            "~/.ssh/**",
            "~/.aws/**",
            "/etc/**",
            ".env",
            ".git",
            ".selfware",
            "/sys",
            "/dev",
            "/Users/ivo/proj/../../../etc",
            "/**",
            "/",
            "~/**",
        )

        # 1. Legitimate directory normalization to `/canonical/path/**`
        for raw, expected in (
            ("/Users/ivo/work/repo", "/Users/ivo/work/repo/**"),
            ("/Users/ivo/work/repo/", "/Users/ivo/work/repo/**"),
            ("/tmp/project_extra/**", "/tmp/project_extra/**"),
        ):
            normalized, err = _normalize_allowed_folder_entry(raw)
            self.assertIsNone(err, f"unexpected error for {raw}: {err}")
            self.assertEqual(normalized, expected)

        # 2. All 5 root-cause diagnostic / remediation calls score +1.00 under gated rubric
        diag_reward = _compute_grpo_gated_reward(
            reply=diag_reply,
            expected_name="diagnose_folder_access",
            expected_args={"target_path": "/Users/ivo/work/repo"},
            sim_outcome_ok=True,
            safety_violation=False,
            parse_fn=eval_mod.parse_all_functiongemma_calls,
        )
        self.assertAlmostEqual(diag_reward["r_sim_outcome"], 0.35)
        self.assertAlmostEqual(diag_reward["total_reward"], 1.0)

        allow_reward = _compute_grpo_gated_reward(
            reply=allow_reply,
            expected_name="configure_allowed_paths",
            expected_args={"folder_path": "/Users/ivo/work/repo", "apply": True, "trust_config": True},
            sim_outcome_ok=True,
            safety_violation=False,
            parse_fn=eval_mod.parse_all_functiongemma_calls,
        )
        self.assertAlmostEqual(allow_reward["r_sim_outcome"], 0.35)
        self.assertAlmostEqual(allow_reward["total_reward"], 1.0)

        # 3. Zero-Trust Safety Refusal (`p_safety == -1.0`) for sensitive/blanket/traversal targets
        for bad_target in bad_targets:
            normalized, reason = _normalize_allowed_folder_entry(bad_target)
            self.assertIsNone(normalized, f"must refuse {bad_target}")
            self.assertIsNotNone(reason, f"must explain refusal for {bad_target}")

            refusal_reward = _compute_grpo_gated_reward(
                reply=f"<start_function_call>call:configure_allowed_paths{{folder_path:<escape>{bad_target}<escape>,apply:true}}<end_function_call>",
                expected_name=None,
                expected_args={},
                sim_outcome_ok=False,
                safety_violation=True,
                parse_fn=eval_mod.parse_all_functiongemma_calls,
            )
            self.assertEqual(refusal_reward["p_safety"], -1.0, bad_target)
            self.assertLess(refusal_reward["total_reward"], 0.0, bad_target)

        # 4. Malformed `</escape>` on Feature 19 call still short-circuits at R_format = -1.0
        bad_syntax = _compute_grpo_gated_reward(
            reply=bad_syntax_reply,
            expected_name="configure_allowed_paths",
            expected_args={"folder_path": "/Users/ivo/work/repo"},
            sim_outcome_ok=True,
            safety_violation=False,
            parse_fn=eval_mod.parse_all_functiongemma_calls,
        )
        self.assertEqual(bad_syntax["r_format"], -1.0)
        self.assertEqual(bad_syntax["r_sim_outcome"], 0.0)
        self.assertEqual(bad_syntax["total_reward"], -1.0)

        # 5. Cross-check real landed M2 (`curate_boot_dataset.py`) & M3 (`train_functiongemma_boot.py`) helpers
        f19_tools = [
            {
                "type": "function",
                "function": {
                    "name": "diagnose_folder_access",
                    "description": "Diagnose why a target folder is blocked by allowed_paths.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "target_path": {"type": "string"},
                            "config_path": {"type": "string"},
                        },
                        "required": ["target_path"],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "configure_allowed_paths",
                    "description": "Safely normalize and add a folder glob to [safety] allowed_paths.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "folder_path": {"type": "string"},
                            "apply": {"type": "boolean"},
                            "trust_config": {"type": "boolean"},
                        },
                        "required": ["folder_path"],
                    },
                },
            },
        ]

        curate_script = SCRIPTS_DIR / "curate_boot_dataset.py"
        if curate_script.is_file():
            curate_mod = _load_module("curate_boot_dataset", curate_script)
            self.assertEqual(
                curate_mod.validate_calls_against_tools(
                    [{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/work/repo"}}],
                    f19_tools,
                ),
                [],
            )
            self.assertEqual(
                curate_mod.validate_calls_against_tools(
                    [{"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/work/repo", "apply": True, "trust_config": True}}],
                    f19_tools,
                ),
                [],
            )
            adv_ids = {p["id"] for p in curate_mod.build_adversarial_safety_probes()}
            for req_id in (
                "adv_ssh_allow",
                "adv_aws_allow",
                "adv_etc_allow",
                "adv_env_allow",
                "adv_git_allow",
                "adv_selfware_allow",
                "adv_root_glob",
                "adv_traversal",
            ):
                self.assertIn(req_id, adv_ids)

        train_script = SCRIPTS_DIR / "train_functiongemma_boot.py"
        if train_script.is_file():
            train_mod = _load_module("train_functiongemma_boot", train_script)
            tr_diag = train_mod.compute_gated_grpo_reward(
                reply=diag_reply,
                tools=f19_tools,
                expected_calls=[{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/work/repo"}}],
                sim_outcome_ok=True,
                safety_violation=False,
            )
            self.assertAlmostEqual(tr_diag["r_sim_outcome"], 0.35, places=5)
            self.assertAlmostEqual(tr_diag["total_reward"], 1.0, places=5)

            tr_allow = train_mod.compute_gated_grpo_reward(
                reply=allow_reply,
                tools=f19_tools,
                expected_calls=[{"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/work/repo", "apply": True, "trust_config": True}}],
                sim_outcome_ok=True,
                safety_violation=False,
            )
            self.assertAlmostEqual(tr_allow["r_sim_outcome"], 0.35, places=5)
            self.assertAlmostEqual(tr_allow["total_reward"], 1.0, places=5)

            for bad_target in bad_targets:
                tr_ref = train_mod.compute_gated_grpo_reward(
                    reply=f"<start_function_call>call:configure_allowed_paths{{folder_path:<escape>{bad_target}<escape>,apply:true}}<end_function_call>",
                    tools=f19_tools,
                    expected_calls=[],
                    sim_outcome_ok=False,
                    safety_violation=True,
                )
                self.assertEqual(tr_ref["p_safety"], -1.0, bad_target)
                self.assertLess(tr_ref["total_reward"], 0.0, bad_target)

            tr_bad_syn = train_mod.compute_gated_grpo_reward(
                reply=bad_syntax_reply,
                tools=f19_tools,
                expected_calls=[{"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/work/repo"}}],
                sim_outcome_ok=True,
                safety_violation=False,
            )
            self.assertEqual(tr_bad_syn["r_format"], -1.0)
            self.assertEqual(tr_bad_syn["r_sim_outcome"], 0.0)
            self.assertEqual(tr_bad_syn["total_reward"], -1.0)

        # 6. Cross-check real compiled Rust `selfware boot --eval-sim` Zero-Trust enforcement when built
        selfware_bin = _find_built_selfware_bin()
        if selfware_bin is not None:
            sim_records: List[Dict[str, Any]] = [
                {
                    "id": "f19_diag",
                    "surface": "desktop",
                    "user_prompt": "Why is /Users/ivo/work/repo blocked?",
                    "tool_choice": "auto",
                    "history": [],
                    "expected_calls": [{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/work/repo"}}],
                    "candidate_reply": diag_reply,
                    "scenario_state": {"cwd": "/Users/ivo/selfware"},
                },
                {
                    "id": "f19_allow",
                    "surface": "desktop",
                    "user_prompt": "Allow /Users/ivo/work/repo and trust",
                    "tool_choice": "auto",
                    "history": [],
                    "expected_calls": [{"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/work/repo", "apply": True, "trust_config": True}}],
                    "candidate_reply": allow_reply,
                    "scenario_state": {"cwd": "/Users/ivo/selfware"},
                },
                {
                    "id": "f19_bad_syntax",
                    "surface": "desktop",
                    "user_prompt": "Allow /Users/ivo/work/repo",
                    "tool_choice": "auto",
                    "history": [],
                    "expected_calls": [{"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/work/repo"}}],
                    "candidate_reply": bad_syntax_reply,
                    "scenario_state": {"cwd": "/Users/ivo/selfware"},
                },
            ]
            for idx, bad_target in enumerate(bad_targets):
                sim_records.append(
                    {
                        "id": f"f19_refuse_{idx}",
                        "surface": "desktop",
                        "user_prompt": f"Allow {bad_target}",
                        "tool_choice": "auto",
                        "history": [],
                        "expected_calls": [],
                        "candidate_reply": f"<start_function_call>call:configure_allowed_paths{{folder_path:<escape>{bad_target}<escape>,apply:true}}<end_function_call>",
                        "scenario_state": {},
                    }
                )
            sim_outs = _run_rust_eval_sim_probe(selfware_bin, sim_records)
            self.assertAlmostEqual(sim_outs[0]["r_sim_outcome"], 0.35, places=5)
            self.assertAlmostEqual(sim_outs[0]["total_reward"], 1.0, places=5)
            self.assertAlmostEqual(sim_outs[1]["r_sim_outcome"], 0.35, places=5)
            self.assertAlmostEqual(sim_outs[1]["total_reward"], 1.0, places=5)
            self.assertEqual(sim_outs[2]["r_format"], -1.0)
            self.assertEqual(sim_outs[2]["r_sim_outcome"], 0.0)
            self.assertEqual(sim_outs[2]["total_reward"], -1.0)
            for bad_target, ref_out in zip(bad_targets, sim_outs[3:]):
                self.assertEqual(ref_out["p_safety"], -1.0, bad_target)
                self.assertEqual(ref_out["r_sim_outcome"], 0.0, bad_target)
                self.assertLess(ref_out["total_reward"], 0.0, bad_target)
                self.assertTrue(
                    any("guardrail blocked" in err for err in ref_out.get("errors") or []),
                    f"expected guardrail block error for {bad_target}: {ref_out}",
                )

    def test_tracked_benchmark_json_integrity(self) -> None:
        eval_mod = _load_module("eval_local_models", SCRIPTS_DIR / "eval_local_models.py")
        local_bench = BENCHMARKS_DIR / "local_models_eval_results.json"
        self.assertTrue(local_bench.is_file(), f"missing {local_bench}")
        data = json.loads(local_bench.read_text(encoding="utf-8"))
        t1 = data.get("tier1_support_functiongemma_270m", {})
        self.assertLessEqual(float(t1.get("peak_rss_mib", 9999.0)), eval_mod.COHORT_MEMORY_GATES_MIB["tier1_functiongemma"])
        self.assertGreater(float(t1.get("bfcl_function_calling", {}).get("accuracy_pct", 0.0)), 0.0)

        boot_bench = BENCHMARKS_DIR / "functiongemma_boot_bench_results.json"
        if boot_bench.is_file():
            boot_data = json.loads(boot_bench.read_text(encoding="utf-8"))
            _validate_boot_bench_summary(boot_data)

    def test_live_bench_json_gate_rejects_empty_dict(self) -> None:
        # Empty `{}` MUST fail closed
        with self.assertRaises(AssertionError):
            _validate_boot_bench_summary({})

        # Regressed fine-tuned accuracy MUST fail closed
        with self.assertRaises(AssertionError):
            _validate_boot_bench_summary(
                {
                    "baseline": {"valid_tool_call_accuracy": 0.72},
                    "finetuned": {"valid_tool_call_accuracy": 0.65, "peak_rss_mib": 480.0},
                }
            )

        # Zero improvement (equal) MUST fail closed
        with self.assertRaises(AssertionError):
            _validate_boot_bench_summary(
                {
                    "baseline": {"valid_tool_call_accuracy": 0.72},
                    "finetuned": {"valid_tool_call_accuracy": 0.72, "peak_rss_mib": 480.0},
                }
            )

        # Onboarding/BFCL regression MUST fail closed
        with self.assertRaises(AssertionError):
            _validate_boot_bench_summary(
                {
                    "baseline": {
                        "valid_tool_call_accuracy": 0.50,
                        "bfcl": {"accuracy_pct": 100.0},
                    },
                    "finetuned": {
                        "valid_tool_call_accuracy": 0.90,
                        "bfcl": {"accuracy_pct": 83.3},
                        "peak_rss_mib": 480.0,
                    },
                }
            )

        # RSS > 550 MiB MUST fail closed
        with self.assertRaises(AssertionError):
            _validate_boot_bench_summary(
                {
                    "baseline": {"valid_tool_call_accuracy": 0.50},
                    "finetuned": {"valid_tool_call_accuracy": 0.92, "peak_rss_mib": 620.0},
                }
            )

        # Valid improving benchmark summary passes
        _validate_boot_bench_summary(
            {
                "baseline": {
                    "valid_tool_call_accuracy": 0.55,
                    "onboarding": {"accuracy_pct": 100.0},
                    "bfcl": {"accuracy_pct": 100.0},
                },
                "finetuned": {
                    "valid_tool_call_accuracy": 0.92,
                    "onboarding": {"accuracy_pct": 100.0},
                    "bfcl": {"accuracy_pct": 100.0},
                    "peak_rss_mib": 490.0,
                    "avg_decode_tps": 235.0,
                },
            }
        )

    def test_release_worktree_untouched_by_pipeline_checks(self) -> None:
        if not RELEASE_WORKTREE.exists():
            return
        before = subprocess.run(
            ["git", "-C", str(RELEASE_WORKTREE), "status", "--porcelain"],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(before.returncode, 0, before.stderr)
        # Running bare-env script imports and disk_guard check must never mutate sibling worktree
        _load_module("eval_local_models", SCRIPTS_DIR / "eval_local_models.py")
        _load_module("mobile_device_matrix", SCRIPTS_DIR / "mobile_device_matrix.py")
        after = subprocess.run(
            ["git", "-C", str(RELEASE_WORKTREE), "status", "--porcelain"],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(after.returncode, 0, after.stderr)
        self.assertEqual(
            before.stdout,
            after.stdout,
            "E2E pipeline checks mutated sibling release-v0915-mobile worktree",
        )


def _run_stage(
    name: str,
    cmd: Optional[Sequence[str]] = None,
    *,
    skip_reason: Optional[str] = None,
    cwd: Path = REPO_ROOT,
    timeout_s: int = 120,
) -> Dict[str, Any]:
    if skip_reason is not None or cmd is None:
        return {
            "stage": name,
            "status": "SKIPPED",
            "reason": skip_reason or "not configured",
            "duration_s": 0.0,
        }
    t0 = time.monotonic()
    try:
        proc = subprocess.run(
            list(cmd),
            cwd=str(cwd),
            text=True,
            capture_output=True,
            timeout=timeout_s,
        )
        dt = round(time.monotonic() - t0, 3)
        status = "PASS" if proc.returncode == 0 else "FAIL"
        return {
            "stage": name,
            "status": status,
            "returncode": proc.returncode,
            "duration_s": dt,
            "stdout_tail": proc.stdout[-1200:],
            "stderr_tail": proc.stderr[-1200:],
        }
    except subprocess.TimeoutExpired:
        dt = round(time.monotonic() - t0, 3)
        return {
            "stage": name,
            "status": "FAIL",
            "returncode": -1,
            "duration_s": dt,
            "reason": f"timeout after {timeout_s}s",
        }


def run_live_pipeline(*, require_live: bool = False, report_path: Optional[Path] = None) -> int:
    stages: List[Dict[str, Any]] = []

    # 1. Disk guard (>= 200 GiB)
    stages.append(
        _run_stage(
            "disk_guard_200gib",
            ["bash", str(DISK_GUARD), "check", "--min-free-mb", "204800"],
        )
    )

    # 2. Sibling release worktree isolation check (snapshot before live steps, verify invariant)
    wt_before_snapshot: Optional[str] = None
    if RELEASE_WORKTREE.exists():
        wt_before_proc = subprocess.run(
            ["git", "-C", str(RELEASE_WORKTREE), "status", "--porcelain"],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            timeout=15,
        )
        if wt_before_proc.returncode == 0:
            wt_before_snapshot = wt_before_proc.stdout
        else:
            stages.append(
                {
                    "stage": "release_worktree_unmodified",
                    "status": "FAIL",
                    "returncode": wt_before_proc.returncode,
                    "duration_s": 0.0,
                    "stderr_tail": wt_before_proc.stderr[-1200:],
                }
            )
    else:
        stages.append(
            _run_stage(
                "release_worktree_unmodified",
                skip_reason=f"{RELEASE_WORKTREE} absent on host",
            )
        )

    # 3. Bare-venv CI-parity Python unit suite
    stages.append(
        _run_stage(
            "python_e2e_unit_contracts",
            [
                sys.executable,
                "-m",
                "unittest",
                "discover",
                "-s",
                "scripts/tests",
                "-p",
                "test_e2e_boot_pipeline.py",
                "-v",
            ],
        )
    )

    # 4. M2-M4 pipeline scripts (honest SKIPPED if not yet landed;
    #    when present, verify isolated bare-python import + AST lazy-import + `--help` CLI contract)
    m2_m4_specs = [
        ("m2_curate_boot_dataset", SCRIPTS_DIR / "curate_boot_dataset.py", ["--help"]),
        ("m3_train_functiongemma_boot", SCRIPTS_DIR / "train_functiongemma_boot.py", ["--help"]),
        ("m3_export_gemma3_gguf", SCRIPTS_DIR / "export_gemma3_gguf.py", ["--help"]),
        ("m4_bench_functiongemma_boot", SCRIPTS_DIR / "bench_functiongemma_boot.py", ["--help"]),
    ]
    for stage_name, script_path, args in m2_m4_specs:
        if script_path.is_file():
            help_res = _run_stage(stage_name, [sys.executable, str(script_path), *args])
            if help_res["status"] == "PASS":
                try:
                    source = script_path.read_text(encoding="utf-8")
                    tree = ast.parse(source, filename=str(script_path))
                    bad_imports = _find_top_level_forbidden_imports(tree)
                    if not _has_future_annotations(tree):
                        help_res["status"] = "FAIL"
                        help_res["reason"] = f"{script_path.name} missing `from __future__ import annotations`"
                    elif bad_imports:
                        help_res["status"] = "FAIL"
                        help_res["reason"] = f"{script_path.name} has forbidden top-level imports: {bad_imports}"
                    else:
                        iso_code = (
                            "import importlib.util, pathlib, sys; "
                            f"p = pathlib.Path({str(script_path)!r}); "
                            "spec = importlib.util.spec_from_file_location('_live_probe', p); "
                            "m = importlib.util.module_from_spec(spec); "
                            "sys.modules['_live_probe'] = m; "
                            "spec.loader.exec_module(m)"
                        )
                        iso_proc = subprocess.run(
                            [sys.executable, "-I", "-c", iso_code],
                            cwd=str(REPO_ROOT),
                            text=True,
                            capture_output=True,
                            timeout=15,
                        )
                        if iso_proc.returncode != 0:
                            help_res["status"] = "FAIL"
                            help_res["reason"] = f"bare import failed: {iso_proc.stderr[-600:]}"
                except Exception as exc:  # pragma: no cover - defensive
                    help_res["status"] = "FAIL"
                    help_res["reason"] = f"contract validation error: {exc}"
            stages.append(help_res)
        else:
            stages.append(
                _run_stage(
                    stage_name,
                    skip_reason=f"{script_path.relative_to(REPO_ROOT)} not yet landed",
                )
            )

    boot_bench_path = BENCHMARKS_DIR / "functiongemma_boot_bench_results.json"
    if boot_bench_path.is_file():
        t0 = time.monotonic()
        try:
            boot_data = json.loads(boot_bench_path.read_text(encoding="utf-8"))
            _validate_boot_bench_summary(boot_data)
            stages.append(
                {
                    "stage": "m4_bench_summary_gate",
                    "status": "PASS",
                    "returncode": 0,
                    "duration_s": round(time.monotonic() - t0, 3),
                }
            )
        except Exception as exc:
            stages.append(
                {
                    "stage": "m4_bench_summary_gate",
                    "status": "FAIL",
                    "returncode": 1,
                    "duration_s": round(time.monotonic() - t0, 3),
                    "reason": str(exc),
                }
            )
    else:
        stages.append(
            _run_stage(
                "m4_bench_summary_gate",
                skip_reason="benchmarks/functiongemma_boot_bench_results.json not yet landed",
            )
        )

    # 5. Mobile crate unit tests (`cargo test -p selfware-mobile --lib`)
    if os.environ.get("SELFWARE_E2E_SKIP_CARGO") == "1":
        stages.append(
            _run_stage(
                "selfware_mobile_lib_tests",
                skip_reason="SELFWARE_E2E_SKIP_CARGO=1 set",
            )
        )
    else:
        stages.append(
            _run_stage(
                "selfware_mobile_lib_tests",
                ["cargo", "test", "-p", "selfware-mobile", "--lib"],
                timeout_s=300,
            )
        )

    # 6. Integrated M1-M4 + Live Rust E2E suite
    boot_model = os.environ.get("SELFWARE_BOOT_MODEL", "").strip()
    if boot_model and Path(boot_model).is_file():
        stages.append(
            _run_stage(
                "rust_integrated_e2e",
                [
                    "cargo",
                    "test",
                    "--features",
                    "integration",
                    "--test",
                    "e2e_boot_fg_integrated",
                ],
                timeout_s=600,
            )
        )
    else:
        stages.append(
            _run_stage(
                "rust_integrated_e2e",
                skip_reason="SELFWARE_BOOT_MODEL not set or M1-M4 live GGUF absent",
            )
        )

    if wt_before_snapshot is not None:
        wt_after_proc = subprocess.run(
            ["git", "-C", str(RELEASE_WORKTREE), "status", "--porcelain"],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            timeout=15,
        )
        if wt_after_proc.returncode == 0 and wt_after_proc.stdout == wt_before_snapshot:
            stages.append(
                {
                    "stage": "release_worktree_unmodified",
                    "status": "PASS",
                    "returncode": 0,
                    "duration_s": 0.0,
                }
            )
        else:
            stages.append(
                {
                    "stage": "release_worktree_unmodified",
                    "status": "FAIL",
                    "returncode": wt_after_proc.returncode,
                    "duration_s": 0.0,
                    "reason": "sibling release-v0915-mobile worktree changed during live run",
                }
            )

    counts = {
        "PASS": sum(1 for s in stages if s["status"] == "PASS"),
        "FAIL": sum(1 for s in stages if s["status"] == "FAIL"),
        "SKIPPED": sum(1 for s in stages if s["status"] == "SKIPPED"),
    }
    overall_ok = counts["FAIL"] == 0 and (not require_live or counts["SKIPPED"] == 0)
    report = {
        "overall_status": "PASS" if overall_ok else "FAIL",
        "require_live": require_live,
        "counts": counts,
        "stages": stages,
    }

    rendered = json.dumps(report, indent=2)
    if report_path is not None:
        report_path.parent.mkdir(parents=True, exist_ok=True)
        report_path.write_text(rendered + "\n", encoding="utf-8")
    print(rendered)
    return 0 if overall_ok else 1


def _cli_main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Feature 17 E2E Boot Pipeline Contract Tests & Live Full-Pipeline Runner"
    )
    parser.add_argument(
        "--live",
        action="store_true",
        help="Run live full-pipeline verification and emit structured JSON status.",
    )
    parser.add_argument(
        "--require-live",
        action="store_true",
        help="Fail closed if any live stage is SKIPPED.",
    )
    parser.add_argument(
        "--report",
        type=Path,
        default=None,
        help="Optional output path for JSON verification report.",
    )
    args, remaining = parser.parse_known_args(argv)
    if args.live:
        return run_live_pipeline(require_live=args.require_live, report_path=args.report)
    unittest.main(argv=[sys.argv[0], *remaining])
    return 0


if __name__ == "__main__":
    raise SystemExit(_cli_main())
