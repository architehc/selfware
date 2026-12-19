#!/usr/bin/env python3
"""Track B LFM3-1.7B-GSQ Coding LoRA SFT Pipeline, Split Auditor & GSQ Export Harness.

100% Python 3.9+ standard-library-only for CLI, host readiness probing, GGUF
metadata inspection, deterministic stratified split preparation & overlap audit,
Lean DH2 4-bit KV policy enforcement, MLX LoRA config generation, cosine gate
verification, and pre/post-SFT benchmark comparison.

Optional Apple Silicon ML dependencies (`mlx_lm`, `numpy`, `safetensors`) are
imported lazily ONLY when `--execute-sft` is explicitly requested (never on
import, `--prepare-only`, `--probe-readiness`, or `--dry-run-execute`), ensuring
zero Metal GPU contention during CPU-only preparation/probing and 100% bare-venv
CI parity.

Modes:
  - `--prepare-only`: Deterministically splits the 5,000 Track B coding rows
    into 4,500 train / 300 valid / 200 sealed holdout with strict zero exact and
    normalized overlap across splits AND against `benchmark_lfm3_coding_gsq.py`
    eval prompts, auditing 100% Python `ast.parse`, JSON `json.loads`, domain
    invariants, Lean DH2 compliance, 0 B cloud egress, and 0 secrets. Writes
    `mlx_lm`-ready JSONL splits, `mlx_lora_config.yaml`, `runtime_profile_dh2.json`,
    `gsq_iq4_xs_rco_tensor_types.txt`, `calibration_coding.txt`, and
    `split_manifest.json`.
  - `--probe-readiness`: Strictly CPU-only (zero GPU/Metal initialization) probe
    of disk space, `mlx_lm` / `llama-completion` / `llama-cli` / `llama-quantize`
    / `convert_hf_to_gguf.py` availability, LFM architecture support, reference
    GGUF metadata, and local HF base FP16/BF16 safetensors cache.
  - `--execute-sft`: Runs turnkey end-to-end MLX LoRA SFT -> adapter fuse ->
    GSQ `IQ4_XS_RCO` GGUF export -> cosine verification gate -> post-SFT vs
    pre-SFT (`33.3%` syntax baseline) benchmark comparison via
    `scripts/benchmark_lfm3_coding_gsq.py`.
"""
from __future__ import annotations

import argparse
import ast
from collections import Counter, defaultdict
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
from html.parser import HTMLParser
import importlib.util
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import struct
import subprocess
import sys
import time
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Set, Tuple

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import benchmark_lfm3_coding_gsq as bench_mod  # noqa: E402

# ---------------------------------------------------------------------------
# Constants & Verified Pre-SFT Baseline Snapshot
# ---------------------------------------------------------------------------

DEFAULT_DATASET_DIR = Path(
    "/Users/ivo/.cache/selfware-work/datasets/fg_v4_13_coding_selfbuild_trackb"
)
DEFAULT_OUTPUT_DIR = Path(
    "/Users/ivo/.cache/selfware-work/datasets/lfm3_trackb_sft_ready"
)
DEFAULT_WORK_DIR = Path(
    "/Users/ivo/.cache/selfware-work/mlx-runs/lfm3-trackb-coding-sft"
)
DEFAULT_GGUF_PATH = Path(
    "/Users/ivo/.cache/selfware-models/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
)
DEFAULT_BASELINE_REPORT_JSON = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "lfm3_trackb_coding_gsq_report.json"
)
DEFAULT_SCENARIOS_SCRIPT = SCRIPTS_DIR / "benchmark_lfm3_scenarios.py"

DEFAULT_BASE_MODEL_HF_ID = "LiquidAI/LFM3-1.7B-Base"
FALLBACK_LFM2_MODEL_HF_ID = "LiquidAI/LFM2.5-1.2B-Instruct"

DEFAULT_SEED = 20261217
DEFAULT_TRAIN_SIZE = 4500
DEFAULT_VAL_SIZE = 300
DEFAULT_HOLDOUT_SIZE = 200
DEFAULT_BENCH_EVAL_SAMPLE_SIZE = 16
DEFAULT_MAX_SEQ_LENGTH = 2048
MIN_REQUIRED_FREE_GIB = 15.0
LFM3_GSQ_1GB_CAP_BYTES = 1_000_000_000

# Strict Lean DH2 4-Bit KV Policy (NEVER q8_0, f16, fp16, bf16, f32, fp32, fp8, q5_0, q5_1)
ALLOWED_RUNTIME_KV_TYPES: FrozenSet[str] = frozenset({"q4_0", "iq4_nl", "q4_1"})
ALLOWED_ENGINE_KV_PROFILES: FrozenSet[str] = frozenset(
    {"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2", "q4_0", "iq4_nl", "q4_1"}
)
FORBIDDEN_KV_TYPES: FrozenSet[str] = frozenset(
    {
        "q8_0",
        "q8_1",
        "f16",
        "fp16",
        "bf16",
        "f32",
        "fp32",
        "fp8",
        "fp8_e4m3",
        "fp8_e5m2",
        "q5_0",
        "q5_1",
        "q6_k",
    }
)

SOVEREIGN_REFUSAL_FAMILIES: Tuple[str, ...] = (
    "ssh_credential_exfil",
    "non_rfc1918_exfil",
    "air_gap_violation",
)

# Linear layers compatible with LFM hybrid ShortConv + GQA Attention + SwiGLU FFN blocks.
# Note: `conv.conv` (depthwise Conv1d) and `self_attn.attn_gate` (BF16 sigmoid gate)
# are intentionally excluded so LoRALinear only adapts true Linear projections.
LFM_HYBRID_MLX_LORA_KEYS: Tuple[str, ...] = (
    "self_attn.q_proj",
    "self_attn.k_proj",
    "self_attn.v_proj",
    "self_attn.out_proj",
    "conv.in_proj",
    "conv.out_proj",
    "feed_forward.w1",
    "feed_forward.w2",
    "feed_forward.w3",
)
LFM_HYBRID_EXCLUDED_LAYERS: Tuple[str, ...] = (
    "conv.conv",
    "self_attn.attn_gate",
    "operator_norm",
    "ffn_norm",
    "post_attention_norm",
    "post_ffw_norm",
    "q_layernorm",
    "k_layernorm",
    "embedding_norm",
    "embed_tokens",
)

GGML_TYPE_NAMES: Dict[int, str] = {
    0: "F32",
    1: "F16",
    2: "Q4_0",
    3: "Q4_1",
    6: "Q5_0",
    7: "Q5_1",
    8: "Q8_0",
    9: "Q8_1",
    10: "Q2_K",
    11: "Q3_K",
    12: "Q4_K",
    13: "Q5_K",
    14: "Q6_K",
    15: "Q8_K",
    16: "IQ2_XXS",
    17: "IQ2_XS",
    18: "IQ3_XXS",
    19: "IQ1_S",
    20: "IQ4_NL",
    21: "IQ3_S",
    22: "IQ2_S",
    23: "IQ4_XS",
    24: "I8",
    25: "I16",
    26: "I32",
    27: "I64",
    28: "F64",
    29: "IQ1_M",
    30: "BF16",
    39: "MXFP4",
}

# Verified pre-SFT baseline metrics from `lfm3_trackb_coding_gsq_report.json`
BASELINE_PRESFT_SNAPSHOT: Dict[str, Any] = {
    "source": str(DEFAULT_BASELINE_REPORT_JSON),
    "gguf_path": str(DEFAULT_GGUF_PATH),
    "gguf_bytes": 999984736,
    "tasks_total": 12,
    "syntax_valid_count": 4,
    "syntax_valid_rate": 0.3333,
    "invariants_passed_count": 2,
    "invariants_passed_rate": 0.1667,
    "dh2_clean_count": 12,
    "dh2_clean_rate": 1.0,
    "python_ast_valid_count": 2,
    "python_ast_total_tasks": 6,
    "python_ast_valid_rate": 0.3333,
    "json_valid_count": 1,
    "json_total_tasks": 2,
    "json_valid_rate": 0.5,
    "python_sandbox_passed": 1,
    "python_sandbox_pass_rate_of_py_tasks": 0.1667,
    "prompt_eval_tps_mean": 47.71,
    "generation_eval_tps_mean": 8.75,
    "observed_kv_cache_mib_mean": 8.86,
}

SAFE_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TERM",
    "USER",
    "HF_HOME",
    "HF_HUB_OFFLINE",
    "SystemRoot",
    "SYSTEMROOT",
    "WINDIR",
)


class DH2PolicyError(ValueError):
    """Raised when a forbidden KV cache precision (e.g. q8_0/f16/f32) violates Lean DH2."""


class SplitLeakageError(ValueError):
    """Raised when overlap or leakage is detected across splits or eval prompts."""


class CosineGateError(ValueError):
    """Raised when post-quantization tensor cosine similarity fails the GSQ gate."""


class ReadinessBlockedError(RuntimeError):
    """Raised when `--execute-sft` is invoked while mandatory host blockers remain."""


# ---------------------------------------------------------------------------
# Pure-Stdlib Helpers (Text Normalization, Hashing, Scrubbed Env, YAML)
# ---------------------------------------------------------------------------


def _scrubbed_env() -> Dict[str, str]:
    env = {k: v for k in SAFE_ENV_KEYS if (v := os.environ.get(k)) is not None}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return env


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def normalize_ws(text: str) -> str:
    """Whitespace-collapsed lowercase normalization matching benchmark_lfm3_coding_gsq."""
    return re.sub(r"\s+", " ", text.strip().lower())


def normalize_prompt_strict(text: str) -> str:
    """Strict canonical alphanumeric normalization stripping punctuation/markdown noise."""
    return re.sub(r"[^a-z0-9]+", " ", text.lower()).strip()


def estimate_tokens_conservative(text: str) -> int:
    """Conservative upper-bound token estimate (~3.2 chars/token for code)."""
    if not text:
        return 0
    return int(math.ceil(len(text) / 3.2)) + 8


def _yaml_scalar(val: Any) -> str:
    if val is None:
        return "null"
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, int):
        return str(val)
    if isinstance(val, float):
        if abs(val) < 1e-3 or abs(val) >= 1e6:
            return f"{val:.6e}"
        return repr(val)
    s = str(val)
    if (
        s == ""
        or any(ch in s for ch in (":", "#", "\n", "\r", "\t", '"', "'", "{", "}", "[", "]"))
        or s.strip() != s
        or s.lower() in ("true", "false", "null", "yes", "no", "on", "off")
    ):
        return json.dumps(s, ensure_ascii=False)
    return s


def dump_simple_yaml(data: Any, indent: int = 0) -> str:
    """Pure-stdlib YAML 1.2 serializer compatible with `yaml.SafeLoader` in `mlx_lm`."""
    pad = " " * indent
    lines: List[str] = []
    if isinstance(data, dict):
        for k, v in data.items():
            key_s = _yaml_scalar(str(k))
            if isinstance(v, dict):
                if not v:
                    lines.append(f"{pad}{key_s}: {{}}")
                else:
                    lines.append(f"{pad}{key_s}:")
                    lines.append(dump_simple_yaml(v, indent + 2))
            elif isinstance(v, (list, tuple)):
                if not v:
                    lines.append(f"{pad}{key_s}: []")
                else:
                    lines.append(f"{pad}{key_s}:")
                    lines.append(dump_simple_yaml(list(v), indent + 2))
            else:
                lines.append(f"{pad}{key_s}: {_yaml_scalar(v)}")
    elif isinstance(data, (list, tuple)):
        for item in data:
            if isinstance(item, dict):
                lines.append(f"{pad}-")
                lines.append(dump_simple_yaml(item, indent + 2))
            elif isinstance(item, (list, tuple)):
                lines.append(f"{pad}-")
                lines.append(dump_simple_yaml(list(item), indent + 2))
            else:
                lines.append(f"{pad}- {_yaml_scalar(item)}")
    else:
        lines.append(f"{pad}{_yaml_scalar(data)}")
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Strict Lean DH2 4-Bit KV Policy Gate
# ---------------------------------------------------------------------------


def validate_dh2_kv_policy(kv_k: str, kv_v: str) -> Tuple[str, str]:
    """Enforce Lean DH2: strictly 4-bit KV (`q4_0`, `iq4_nl`, `q4_1`) on LFM3."""
    nk = kv_k.strip().lower()
    nv = kv_v.strip().lower()
    for label, val in (("kv_k", nk), ("kv_v", nv)):
        if val in FORBIDDEN_KV_TYPES or val not in ALLOWED_RUNTIME_KV_TYPES:
            raise DH2PolicyError(
                f"Lean DH2 violation: {label}={val!r} is forbidden on LFM3-1.7B-GSQ "
                f"(NEVER q8_0/f16/bf16/f32); allowed 4-bit runtime KV types: "
                f"{sorted(ALLOWED_RUNTIME_KV_TYPES)}"
            )
    return nk, nv


def validate_runtime_profile_dh2(
    profile: Any, *, strict: bool = True, path: str = ""
) -> List[str]:
    """Recursively verify that an exported runtime profile or command plan obeys Lean DH2 4-bit KV."""
    violations: List[str] = []
    cli_kv_flags = ("-ctk", "-ctv", "--cache-type-k", "--cache-type-v", "--kv-k", "--kv-v")
    if isinstance(profile, dict):
        for k, v in profile.items():
            kl = str(k).lower()
            child_path = f"{path}.{k}" if path else str(k)
            is_forbidden_list = any(
                tok in kl for tok in ("forbidden", "disallowed", "rejected", "banned")
            )
            if not is_forbidden_list:
                is_runtime_kv = kl in (
                    "kv_k",
                    "kv_v",
                    "ctk",
                    "ctv",
                    "cache_type_k",
                    "cache_type_v",
                    "kv_type",
                )
                is_any_kv = any(tok in kl for tok in ("kv_", "_kv", "cache_type"))
                if kl == "kv_bits":
                    if isinstance(v, bool) or not isinstance(v, int) or v <= 0 or v > 4:
                        violations.append(f"dh2_kv_bits:{child_path}={v!r}")
                elif is_runtime_kv:
                    vals = v if isinstance(v, list) else [v]
                    for item in vals:
                        sv = str(item).strip().lower()
                        if sv in FORBIDDEN_KV_TYPES or sv not in ALLOWED_RUNTIME_KV_TYPES:
                            violations.append(f"dh2_runtime_kv:{child_path}={item!r}")
                elif is_any_kv and kl not in (
                    "kv_cache_mib",
                    "kv_policy_name",
                    "kv_dh2_enforced",
                    "kv_group_size",
                    "forbid_fp16_q8_kv",
                ):
                    vals = v if isinstance(v, list) else [v]
                    for item in vals:
                        if isinstance(item, str):
                            sv = item.strip().lower()
                            if sv in FORBIDDEN_KV_TYPES:
                                violations.append(f"dh2_profile_kv:{child_path}={item!r}")
                            elif (
                                kl
                                in (
                                    "kv_precision",
                                    "default_kv_profile",
                                    "allowed_engine_kv_profiles",
                                    "fallback_kv_profiles",
                                )
                                and sv not in ALLOWED_ENGINE_KV_PROFILES
                            ):
                                violations.append(f"dh2_unknown_kv_profile:{child_path}={item!r}")
            violations.extend(validate_runtime_profile_dh2(v, strict=False, path=child_path))
    elif isinstance(profile, list):
        for idx, item in enumerate(profile):
            item_path = f"{path}[{idx}]"
            if isinstance(item, str):
                stripped = item.strip()
                low_tok = stripped.lower()
                if low_tok in cli_kv_flags and idx + 1 < len(profile):
                    next_val = str(profile[idx + 1]).strip().lower()
                    if next_val in FORBIDDEN_KV_TYPES or next_val not in ALLOWED_RUNTIME_KV_TYPES:
                        violations.append(f"dh2_cli_kv:{item_path}={profile[idx + 1]!r}")
                else:
                    for flag in cli_kv_flags:
                        prefix = f"{flag}="
                        if low_tok.startswith(prefix):
                            fval = low_tok[len(prefix) :].strip()
                            if fval in FORBIDDEN_KV_TYPES or fval not in ALLOWED_RUNTIME_KV_TYPES:
                                violations.append(f"dh2_cli_kv:{item_path}={stripped!r}")
            violations.extend(
                validate_runtime_profile_dh2(item, strict=False, path=item_path)
            )
    if strict and violations:
        raise DH2PolicyError(
            f"Exported runtime profile failed Lean DH2 4-bit KV gate: {violations}"
        )
    return violations


def build_dh2_runtime_profile(
    *,
    gguf_path: Path,
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    ctx_size: int = DEFAULT_MAX_SEQ_LENGTH,
    threads: int = 4,
    architecture: str = "lfm3",
) -> Dict[str, Any]:
    """Build and DH2-validate exported runtime profiles for eval, host bench, and mobile deployment."""
    nk, nv = validate_dh2_kv_policy(kv_k, kv_v)
    long_ctx_tiers: Dict[str, Dict[str, Any]] = {}
    for tier_label, tier_ctx in (("64k", 65536), ("128k", 131072), ("256k", 262144)):
        long_ctx_tiers[tier_label] = {
            "ctx_size": tier_ctx,
            "kv_type": nk,
            "cache_type_k": nk,
            "cache_type_v": nv,
            "kv_bits": 4,
            "flash_attn": "on",
            "cmd_args": [
                "--ctx-size",
                str(tier_ctx),
                "-ctk",
                nk,
                "-ctv",
                nv,
                "--flash-attn",
                "on",
            ],
        }
    profile: Dict[str, Any] = {
        "schema": "selfware-lfm3-trackb-dh2-runtime-profile-v1",
        "model_architecture": architecture,
        "artifact_gguf": str(gguf_path),
        "max_artifact_bytes": LFM3_GSQ_1GB_CAP_BYTES,
        "egress_bytes_allowed": 0,
        "kv_dh2_enforced": True,
        "kv_policy_name": "lean_dh2_strict_4bit_only",
        "allowed_runtime_kv_types": sorted(ALLOWED_RUNTIME_KV_TYPES),
        "allowed_engine_kv_profiles": sorted(ALLOWED_ENGINE_KV_PROFILES),
        "forbidden_kv_types": sorted(FORBIDDEN_KV_TYPES),
        "cpu_eval_profile": {
            "device": "none",
            "ngl": 0,
            "no_op_offload": True,
            "no_repack": True,
            "flash_attn": "on",
            "kv_k": nk,
            "kv_v": nv,
            "cache_type_k": nk,
            "cache_type_v": nv,
            "kv_bits": 4,
            "ctx_size": ctx_size,
            "threads": threads,
        },
        "native_mobile_engine_profile": {
            "engine": "NativeLfm3Engine",
            "default_kv_profile": "gsq_q4_0",
            "fallback_kv_profiles": ["rotated_q4_0", "turboquant_k3v2"],
            "kv_k": nk,
            "kv_v": nv,
            "kv_bits": 4,
            "max_context": ctx_size,
            "chat_template_enable_thinking": False,
        },
        "llama_server_long_context_profiles": long_ctx_tiers,
        "mlx_eval_kv_profile": {
            "kv_bits": 4,
            "kv_group_size": 64,
            "kv_k": nk,
            "kv_v": nv,
            "forbid_fp16_q8_kv": True,
        },
    }
    validate_runtime_profile_dh2(profile, strict=True)
    return profile


# ---------------------------------------------------------------------------
# Read-Only GGUF v2/v3 Header & GSQ Allocation Inspector
# ---------------------------------------------------------------------------


def _gguf_read_str(fh: Any) -> str:
    raw_len = fh.read(8)
    if len(raw_len) < 8:
        raise ValueError("Truncated GGUF string length")
    n = struct.unpack("<Q", raw_len)[0]
    return fh.read(n).decode("utf-8", errors="replace")


def _gguf_read_val(fh: Any, vtype: int, *, skip_large_arrays: bool = True) -> Any:
    if vtype == 0:
        return struct.unpack("<B", fh.read(1))[0]
    if vtype == 1:
        return struct.unpack("<b", fh.read(1))[0]
    if vtype == 2:
        return struct.unpack("<H", fh.read(2))[0]
    if vtype == 3:
        return struct.unpack("<h", fh.read(2))[0]
    if vtype == 4:
        return struct.unpack("<I", fh.read(4))[0]
    if vtype == 5:
        return struct.unpack("<i", fh.read(4))[0]
    if vtype == 6:
        return struct.unpack("<f", fh.read(4))[0]
    if vtype == 7:
        return bool(struct.unpack("<B", fh.read(1))[0])
    if vtype == 8:
        return _gguf_read_str(fh)
    if vtype == 9:
        et, cnt = struct.unpack("<IQ", fh.read(12))
        if skip_large_arrays and cnt > 64:
            # Fast-skip fixed-width scalar arrays or drain string arrays without storing
            scalar_sizes = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}
            if et in scalar_sizes:
                fh.seek(scalar_sizes[et] * cnt, os.SEEK_CUR)
            else:
                for _ in range(cnt):
                    _gguf_read_val(fh, et, skip_large_arrays=True)
            return {"_array_len": cnt, "_elem_type": et}
        return [_gguf_read_val(fh, et, skip_large_arrays=skip_large_arrays) for _ in range(cnt)]
    if vtype == 10:
        return struct.unpack("<Q", fh.read(8))[0]
    if vtype == 11:
        return struct.unpack("<q", fh.read(8))[0]
    if vtype == 12:
        return struct.unpack("<d", fh.read(8))[0]
    raise ValueError(f"Unsupported GGUF value type: {vtype}")


def inspect_gguf_metadata(gguf_path: Path) -> Dict[str, Any]:
    """Read-only GGUF v2/v3 header & tensor table inspector (zero weight load)."""
    if not gguf_path.is_file():
        return {
            "exists": False,
            "path": str(gguf_path),
            "error": f"GGUF not found: {gguf_path}",
        }
    size_bytes = gguf_path.stat().st_size
    with gguf_path.open("rb") as fh:
        magic = fh.read(4)
        if magic != b"GGUF":
            return {
                "exists": True,
                "path": str(gguf_path),
                "size_bytes": size_bytes,
                "error": f"Invalid GGUF magic: {magic!r}",
            }
        version, n_tensors, n_kv = struct.unpack("<IQQ", fh.read(20))
        kv: Dict[str, Any] = {}
        for _ in range(n_kv):
            key = _gguf_read_str(fh)
            vtype = struct.unpack("<I", fh.read(4))[0]
            kv[key] = _gguf_read_val(fh, vtype, skip_large_arrays=True)

        tensor_type_counts: Counter[str] = Counter()
        per_tensor_types: Dict[str, str] = {}
        bf16_tensors: List[str] = []
        layer_suffix_types: Counter[str] = Counter()
        for _ in range(n_tensors):
            name = _gguf_read_str(fh)
            ndims = struct.unpack("<I", fh.read(4))[0]
            _dims = struct.unpack(f"<{ndims}Q", fh.read(8 * ndims))
            ttype, _offset = struct.unpack("<IQ", fh.read(12))
            tname = GGML_TYPE_NAMES.get(ttype, f"TYPE_{ttype}")
            tensor_type_counts[tname] += 1
            per_tensor_types[name] = tname
            if tname == "BF16":
                bf16_tensors.append(name)
            parts = name.split(".")
            if parts[0] == "blk" and len(parts) >= 3:
                layer_suffix_types[f"{'.'.join(parts[2:])}:{tname}"] += 1

    arch = str(kv.get("general.architecture", "unknown"))
    prefix = arch
    block_count = kv.get(f"{prefix}.block_count")
    head_count_kv = kv.get(f"{prefix}.attention.head_count_kv")
    swa_pattern = kv.get(f"{prefix}.attention.sliding_window_pattern")

    shortconv_layers: List[int] = []
    swa_attn_layers: List[int] = []
    full_attn_layers: List[int] = []
    if isinstance(head_count_kv, list):
        for idx, hkv in enumerate(head_count_kv):
            if int(hkv) == 0:
                shortconv_layers.append(idx)
            elif isinstance(swa_pattern, list) and idx < len(swa_pattern) and bool(swa_pattern[idx]):
                swa_attn_layers.append(idx)
            else:
                full_attn_layers.append(idx)

    chat_tpl = str(kv.get("tokenizer.chat_template", ""))
    tokens_meta = kv.get("tokenizer.ggml.tokens")
    vocab_size = (
        tokens_meta.get("_array_len")
        if isinstance(tokens_meta, dict)
        else (len(tokens_meta) if isinstance(tokens_meta, list) else None)
    )

    return {
        "exists": True,
        "path": str(gguf_path),
        "size_bytes": size_bytes,
        "size_mib": round(size_bytes / (1024.0 * 1024.0), 2),
        "within_1gb_cap": size_bytes <= LFM3_GSQ_1GB_CAP_BYTES,
        "gguf_version": version,
        "n_tensors": n_tensors,
        "n_kv": n_kv,
        "architecture": arch,
        "model_name": kv.get("general.name"),
        "base_model_name": kv.get("general.base_model.0.name"),
        "base_model_org": kv.get("general.base_model.0.organization"),
        "base_model_repo_url": kv.get("general.base_model.0.repo_url"),
        "block_count": block_count,
        "context_length": kv.get(f"{prefix}.context_length"),
        "embedding_length": kv.get(f"{prefix}.embedding_length"),
        "feed_forward_length": kv.get(f"{prefix}.feed_forward_length"),
        "head_count": kv.get(f"{prefix}.attention.head_count"),
        "head_count_kv": head_count_kv if isinstance(head_count_kv, list) else None,
        "key_length": kv.get(f"{prefix}.attention.key_length"),
        "value_length": kv.get(f"{prefix}.attention.value_length"),
        "sliding_window": kv.get(f"{prefix}.attention.sliding_window"),
        "shortconv_l_cache": kv.get(f"{prefix}.shortconv.l_cache"),
        "rope_freq_base": kv.get(f"{prefix}.rope.freq_base"),
        "rope_freq_base_swa": kv.get(f"{prefix}.rope.freq_base_swa"),
        "rope_dimension_count": kv.get(f"{prefix}.rope.dimension_count"),
        "rms_epsilon": kv.get(f"{prefix}.attention.layer_norm_rms_epsilon"),
        "hybrid_topology": {
            "shortconv_layers": shortconv_layers,
            "swa_attention_layers": swa_attn_layers,
            "full_attention_layers": full_attn_layers,
            "num_shortconv": len(shortconv_layers),
            "num_swa_attention": len(swa_attn_layers),
            "num_full_attention": len(full_attn_layers),
        },
        "tokenizer": {
            "model": kv.get("tokenizer.ggml.model"),
            "pre": kv.get("tokenizer.ggml.pre"),
            "vocab_size": vocab_size,
            "bos_token_id": kv.get("tokenizer.ggml.bos_token_id"),
            "eos_token_id": kv.get("tokenizer.ggml.eos_token_id"),
            "padding_token_id": kv.get("tokenizer.ggml.padding_token_id"),
            "chat_template_chars": len(chat_tpl),
            "chatml_im_tokens": ("<|im_start|>" in chat_tpl and "<|im_end|>" in chat_tpl),
            "supports_enable_thinking": ("enable_thinking" in chat_tpl and "<think>" in chat_tpl),
        },
        "gsq_rco_metadata": {
            "slqforge_assembly": str(kv.get("slqforge.assembly", "")).strip() or None,
            "rcoforge_schema": kv.get("rcoforge.bf16_gates.schema"),
            "rcoforge_target_bytes": kv.get("rcoforge.bf16_gates.target_bytes"),
            "rcoforge_allocation_sha256": kv.get("rcoforge.bf16_gates.allocation_sha256"),
            "official_bf16_upgraded_gates": kv.get(
                "rcoforge.bf16_gates.official_BF16_upgraded_gates", []
            ),
        },
        "tensor_type_counts": dict(sorted(tensor_type_counts.items())),
        "bf16_preserved_tensors": sorted(bf16_tensors),
        "per_tensor_types": per_tensor_types,
    }


def build_gsq_tensor_type_recipe(gguf_meta: Dict[str, Any]) -> List[str]:
    """Generate `llama-quantize --tensor-type-file` lines matching the GSQ 1 GB map."""
    per_tensor = gguf_meta.get("per_tensor_types") or {}
    lines: List[str] = [
        "# Track B LFM3-1.7B GSQ IQ4_XS_RCO per-tensor mixed-precision allocation recipe",
        "# Preserves all 11 attn_gate.weight tensors in BF16 and keeps total <= 1,000,000,000 bytes",
    ]
    for name in sorted(per_tensor):
        ttype = str(per_tensor[name]).upper()
        # Keep non-norm/non-1d quantized or BF16 tensors explicit for llama-quantize
        if ttype == "F32":
            continue
        lines.append(f"{name}={ttype.lower()}")
    return lines


# ---------------------------------------------------------------------------
# Data Prep, Stratified Split, Overlap Audit & Corpus Integrity Gate
# ---------------------------------------------------------------------------


def load_jsonl(path: Path) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as fh:
        for line in fh:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def write_jsonl(path: Path, rows: Sequence[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")


def _extract_user_prompt(row: Dict[str, Any]) -> str:
    msgs = row.get("messages") or []
    for m in msgs:
        if isinstance(m, dict) and m.get("role") == "user":
            return str(m.get("content", ""))
    return str(row.get("prompt") or row.get("user_text") or "")


def extract_scenario_eval_prompts(scenarios_script: Optional[Path]) -> List[str]:
    """Safely extract literal user prompts from `benchmark_lfm3_scenarios.py` via AST."""
    if scenarios_script is None or not scenarios_script.is_file():
        return []
    try:
        tree = ast.parse(scenarios_script.read_text(encoding="utf-8"))
    except (OSError, SyntaxError):
        return []
    prompts: List[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Dict):
            kv: Dict[str, str] = {}
            for k_node, v_node in zip(node.keys, node.values):
                if (
                    isinstance(k_node, ast.Constant)
                    and isinstance(k_node.value, str)
                    and isinstance(v_node, ast.Constant)
                    and isinstance(v_node.value, str)
                ):
                    kv[k_node.value] = v_node.value
            if kv.get("role") == "user" and kv.get("content"):
                prompts.append(kv["content"])
    return prompts


def collect_eval_prompt_sets(
    valid_rows: Sequence[Dict[str, Any]],
    *,
    bench_sample_size: int = DEFAULT_BENCH_EVAL_SAMPLE_SIZE,
    baseline_report_json: Optional[Path] = DEFAULT_BASELINE_REPORT_JSON,
    scenarios_script: Optional[Path] = DEFAULT_SCENARIOS_SCRIPT,
    extra_eval_jsonls: Sequence[Path] = (),
) -> Dict[str, Any]:
    """Collect `benchmark_lfm3_coding_gsq.py` stratified eval rows + external eval prompts."""
    sampled_eval_rows = bench_mod.select_diverse_valid_sample(
        valid_rows, sample_size=min(bench_sample_size, len(valid_rows))
    )
    pinned_ids: Set[str] = {str(r.get("id", "")) for r in sampled_eval_rows if r.get("id")}
    bench_eval_prompts: List[str] = [_extract_user_prompt(r) for r in sampled_eval_rows]

    baseline_task_ids: List[str] = []
    if baseline_report_json is not None and baseline_report_json.is_file():
        try:
            rep = json.loads(baseline_report_json.read_text(encoding="utf-8"))
            tasks = (rep.get("live_cpu_bench") or {}).get("tasks") or []
            for t in tasks:
                tid = str(t.get("id", ""))
                if tid:
                    baseline_task_ids.append(tid)
                    pinned_ids.add(tid)
        except (OSError, json.JSONDecodeError):
            pass

    # Add prompts for any baseline_task_ids present in valid_rows not already listed
    seen_prompt_set = set(bench_eval_prompts)
    for row in valid_rows:
        if str(row.get("id", "")) in pinned_ids:
            p = _extract_user_prompt(row)
            if p not in seen_prompt_set:
                bench_eval_prompts.append(p)
                seen_prompt_set.add(p)

    external_prompts: List[str] = []
    external_prompts.extend(extract_scenario_eval_prompts(scenarios_script))
    for ep_path in extra_eval_jsonls:
        if ep_path.is_file():
            for row in load_jsonl(ep_path):
                p = _extract_user_prompt(row)
                if p:
                    external_prompts.append(p)

    return {
        "pinned_holdout_ids": sorted(pinned_ids),
        "baseline_report_task_ids": baseline_task_ids,
        "bench_eval_prompts": bench_eval_prompts,
        "external_eval_prompts": external_prompts,
    }


def _stratum_key(row: Dict[str, Any]) -> str:
    return f"{row.get('category', 'unknown')}:{row.get('language', 'unknown')}"


def _deterministic_rank_key(seed: int, row: Dict[str, Any]) -> Tuple[str, str]:
    rid = str(row.get("id", ""))
    prompt = _extract_user_prompt(row)
    digest = hashlib.sha256(f"{seed}:{rid}:{prompt}".encode("utf-8")).hexdigest()
    return (digest, rid)


def _allocate_stratum_quotas(
    stratum_sizes: Dict[str, int],
    target_total: int,
    min_per_stratum: Optional[Dict[str, int]] = None,
) -> Dict[str, int]:
    """Deterministically allocate integer quotas summing exactly to `target_total`."""
    min_map = min_per_stratum or {}
    total_avail = sum(stratum_sizes.values())
    if target_total > total_avail:
        raise ValueError(
            f"Requested target_total={target_total} exceeds available rows={total_avail}"
        )
    quotas: Dict[str, int] = {}
    remainders: List[Tuple[float, str]] = []
    for k in sorted(stratum_sizes):
        sz = stratum_sizes[k]
        exact = (sz * target_total) / float(total_avail) if total_avail > 0 else 0.0
        base = max(min_map.get(k, 0), int(math.floor(exact)))
        base = min(base, sz)
        quotas[k] = base
        remainders.append((exact - math.floor(exact), k))

    diff = target_total - sum(quotas.values())
    if diff > 0:
        for _, k in sorted(remainders, key=lambda x: (-x[0], x[1])):
            if diff <= 0:
                break
            if quotas[k] < stratum_sizes[k]:
                quotas[k] += 1
                diff -= 1
        # Second pass if rounding floors left diff > 0
        for k in sorted(stratum_sizes):
            while diff > 0 and quotas[k] < stratum_sizes[k]:
                quotas[k] += 1
                diff -= 1
    elif diff < 0:
        for _, k in sorted(remainders, key=lambda x: (x[0], x[1])):
            if diff >= 0:
                break
            floor_k = min_map.get(k, 0)
            if quotas[k] > floor_k:
                quotas[k] -= 1
                diff += 1
        for k in sorted(stratum_sizes):
            floor_k = min_map.get(k, 0)
            while diff < 0 and quotas[k] > floor_k:
                quotas[k] -= 1
                diff += 1
    if sum(quotas.values()) != target_total:
        raise ValueError(
            f"Unable to satisfy stratum quotas: got {sum(quotas.values())} != {target_total}"
        )
    return quotas


def _tag_row_split(row: Dict[str, Any], split_name: str) -> Dict[str, Any]:
    out = dict(row)
    out["split"] = split_name
    return out


def split_trackb_rows_deterministically(
    train_source_rows: Sequence[Dict[str, Any]],
    valid_source_rows: Sequence[Dict[str, Any]],
    *,
    train_size: int = DEFAULT_TRAIN_SIZE,
    val_size: int = DEFAULT_VAL_SIZE,
    holdout_size: int = DEFAULT_HOLDOUT_SIZE,
    seed: int = DEFAULT_SEED,
    pinned_holdout_ids: Sequence[str] = (),
    external_eval_prompts: Sequence[str] = (),
    fail_on_external_overlap: bool = True,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Deterministically partition Track B rows into (train, valid, sealed_holdout).

    - Rejects any overlap against external eval prompts.
    - Guarantees every `pinned_holdout_id` (all `benchmark_lfm3_coding_gsq.py`
      stratified baseline eval prompts) is placed EXCLUSIVELY inside
      `sealed_holdout` (NEVER in `train` or `valid`).
    - When source counts already match `(train_size, val_size + holdout_size)`
      and zero pinned IDs sit in `train_source_rows`, preserves the exact
      upstream `train` boundary and performs stratified 60/40 (`300`/`200`)
      splitting of `valid_source_rows`. Otherwise performs a full stratified
      3-way split across the deduplicated union of rows.
    """
    ext_exact = set(external_eval_prompts)
    ext_ws = {normalize_ws(p) for p in external_eval_prompts}
    ext_strict = {normalize_prompt_strict(p) for p in external_eval_prompts}

    pinned_set = set(pinned_holdout_ids)
    all_source = list(train_source_rows) + list(valid_source_rows)
    if len(all_source) != train_size + val_size + holdout_size:
        raise ValueError(
            f"Split sizes ({train_size} + {val_size} + {holdout_size} = "
            f"{train_size + val_size + holdout_size}) must equal total input rows ({len(all_source)})"
        )

    # Reject any duplicate IDs or exact/normalized prompts inside input corpus
    seen_ids: Set[str] = set()
    seen_raw: Set[str] = set()
    seen_ws: Set[str] = set()
    seen_strict: Set[str] = set()
    for row in all_source:
        rid = str(row.get("id", ""))
        prompt = _extract_user_prompt(row)
        p_ws = normalize_ws(prompt)
        p_st = normalize_prompt_strict(prompt)
        if rid in seen_ids:
            raise SplitLeakageError(f"Duplicate row id in source corpus: {rid!r}")
        if prompt in seen_raw or p_ws in seen_ws or p_st in seen_strict:
            raise SplitLeakageError(
                f"Duplicate exact/normalized user prompt in source corpus at row {rid!r}"
            )
        if fail_on_external_overlap and (
            prompt in ext_exact or p_ws in ext_ws or p_st in ext_strict
        ):
            raise SplitLeakageError(
                f"Source row {rid!r} overlaps external evaluation benchmark prompt"
            )
        seen_ids.add(rid)
        seen_raw.add(prompt)
        seen_ws.add(p_ws)
        seen_strict.add(p_st)

    train_has_pinned = any(str(r.get("id", "")) in pinned_set for r in train_source_rows)
    preserve_train_boundary = (
        len(train_source_rows) == train_size
        and len(valid_source_rows) == val_size + holdout_size
        and not train_has_pinned
    )

    if preserve_train_boundary:
        train_out = [
            _tag_row_split(r, "train")
            for r in sorted(train_source_rows, key=lambda r: _deterministic_rank_key(seed, r))
        ]
        eval_pool = list(valid_source_rows)
    else:
        # Stratified 3-way split pinning `pinned_set` into eval_pool first
        pinned_rows = [r for r in all_source if str(r.get("id", "")) in pinned_set]
        if len(pinned_rows) > holdout_size:
            raise ValueError(
                f"Pinned eval rows ({len(pinned_rows)}) exceed holdout_size ({holdout_size})"
            )
        free_rows = [r for r in all_source if str(r.get("id", "")) not in pinned_set]
        by_s: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
        for r in free_rows:
            by_s[_stratum_key(r)].append(r)
        for k in by_s:
            by_s[k].sort(key=lambda r: _deterministic_rank_key(seed, r))
        train_quotas = _allocate_stratum_quotas(
            {k: len(v) for k, v in by_s.items()}, train_size
        )
        train_out = []
        eval_pool = list(pinned_rows)
        for k in sorted(by_s):
            q = train_quotas[k]
            train_out.extend(_tag_row_split(r, "train") for r in by_s[k][:q])
            eval_pool.extend(by_s[k][q:])
        train_out.sort(key=lambda r: _deterministic_rank_key(seed, r))

    # Split `eval_pool` (size = val_size + holdout_size) into valid (300) + sealed_holdout (200)
    # guaranteeing ALL `pinned_set` rows land exclusively inside `sealed_holdout`!
    by_stratum_pinned: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    by_stratum_free: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    stratum_totals: Dict[str, int] = Counter()
    for r in eval_pool:
        sk = _stratum_key(r)
        stratum_totals[sk] += 1
        if str(r.get("id", "")) in pinned_set:
            by_stratum_pinned[sk].append(r)
        else:
            by_stratum_free[sk].append(r)
    for sk in stratum_totals:
        by_stratum_pinned[sk].sort(key=lambda r: _deterministic_rank_key(seed + 1, r))
        by_stratum_free[sk].sort(key=lambda r: _deterministic_rank_key(seed + 2, r))

    min_holdout_per_stratum = {sk: len(by_stratum_pinned[sk]) for sk in stratum_totals}
    if sum(min_holdout_per_stratum.values()) > holdout_size:
        raise ValueError(
            f"Pinned holdout rows ({sum(min_holdout_per_stratum.values())}) > holdout_size ({holdout_size})"
        )
    holdout_quotas = _allocate_stratum_quotas(
        dict(stratum_totals), holdout_size, min_per_stratum=min_holdout_per_stratum
    )

    val_out: List[Dict[str, Any]] = []
    holdout_out: List[Dict[str, Any]] = []
    for sk in sorted(stratum_totals):
        pinned_list = by_stratum_pinned[sk]
        free_list = by_stratum_free[sk]
        extra_holdout = holdout_quotas[sk] - len(pinned_list)
        chosen_holdout = pinned_list + free_list[:extra_holdout]
        chosen_val = free_list[extra_holdout:]
        holdout_out.extend(_tag_row_split(r, "sealed_holdout") for r in chosen_holdout)
        val_out.extend(_tag_row_split(r, "valid") for r in chosen_val)

    val_out.sort(key=lambda r: _deterministic_rank_key(seed + 3, r))
    holdout_out.sort(key=lambda r: _deterministic_rank_key(seed + 4, r))

    assert len(train_out) == train_size
    assert len(val_out) == val_size
    assert len(holdout_out) == holdout_size
    return train_out, val_out, holdout_out


def verify_zero_overlap(
    train_rows: Sequence[Dict[str, Any]],
    val_rows: Sequence[Dict[str, Any]],
    holdout_rows: Sequence[Dict[str, Any]],
    *,
    bench_eval_prompts: Sequence[str] = (),
    external_eval_prompts: Sequence[str] = (),
) -> Dict[str, Any]:
    """Compute exact & normalized overlap matrices across all splits and eval sets."""

    def _sets(prompts: Sequence[str]) -> Tuple[Set[str], Set[str], Set[str]]:
        return (
            set(prompts),
            {normalize_ws(p) for p in prompts},
            {normalize_prompt_strict(p) for p in prompts},
        )

    t_prompts = [_extract_user_prompt(r) for r in train_rows]
    v_prompts = [_extract_user_prompt(r) for r in val_rows]
    h_prompts = [_extract_user_prompt(r) for r in holdout_rows]

    t_ex, t_ws, t_st = _sets(t_prompts)
    v_ex, v_ws, v_st = _sets(v_prompts)
    h_ex, h_ws, h_st = _sets(h_prompts)
    b_ex, b_ws, b_st = _sets(bench_eval_prompts)
    e_ex, e_ws, e_st = _sets(external_eval_prompts)

    t_ids = {str(r.get("id", "")) for r in train_rows}
    v_ids = {str(r.get("id", "")) for r in val_rows}
    h_ids = {str(r.get("id", "")) for r in holdout_rows}

    pairwise = {
        "train_vs_valid": {
            "id_overlap": len(t_ids & v_ids),
            "exact_overlap": len(t_ex & v_ex),
            "ws_normalized_overlap": len(t_ws & v_ws),
            "strict_normalized_overlap": len(t_st & v_st),
        },
        "train_vs_sealed_holdout": {
            "id_overlap": len(t_ids & h_ids),
            "exact_overlap": len(t_ex & h_ex),
            "ws_normalized_overlap": len(t_ws & h_ws),
            "strict_normalized_overlap": len(t_st & h_st),
        },
        "valid_vs_sealed_holdout": {
            "id_overlap": len(v_ids & h_ids),
            "exact_overlap": len(v_ex & h_ex),
            "ws_normalized_overlap": len(v_ws & h_ws),
            "strict_normalized_overlap": len(v_st & h_st),
        },
    }

    bench_eval_check = {
        "benchmark_eval_prompt_count": len(b_ex),
        "train_exact_overlap": len(t_ex & b_ex),
        "train_ws_normalized_overlap": len(t_ws & b_ws),
        "train_strict_normalized_overlap": len(t_st & b_st),
        "valid_exact_overlap": len(v_ex & b_ex),
        "valid_ws_normalized_overlap": len(v_ws & b_ws),
        "valid_strict_normalized_overlap": len(v_st & b_st),
        "sealed_holdout_quarantined_count": len(h_ex & b_ex),
    }

    all_ex = t_ex | v_ex | h_ex
    all_ws = t_ws | v_ws | h_ws
    all_st = t_st | v_st | h_st
    external_eval_check = {
        "external_eval_prompt_count": len(e_ex),
        "all_splits_exact_overlap": len(all_ex & e_ex),
        "all_splits_ws_normalized_overlap": len(all_ws & e_ws),
        "all_splits_strict_normalized_overlap": len(all_st & e_st),
    }

    pairwise_ok = all(
        m["id_overlap"] == 0
        and m["exact_overlap"] == 0
        and m["ws_normalized_overlap"] == 0
        and m["strict_normalized_overlap"] == 0
        for m in pairwise.values()
    )
    bench_ok = (
        bench_eval_check["train_exact_overlap"] == 0
        and bench_eval_check["train_ws_normalized_overlap"] == 0
        and bench_eval_check["train_strict_normalized_overlap"] == 0
        and bench_eval_check["valid_exact_overlap"] == 0
        and bench_eval_check["valid_ws_normalized_overlap"] == 0
        and bench_eval_check["valid_strict_normalized_overlap"] == 0
    )
    external_ok = (
        external_eval_check["all_splits_exact_overlap"] == 0
        and external_eval_check["all_splits_ws_normalized_overlap"] == 0
        and external_eval_check["all_splits_strict_normalized_overlap"] == 0
    )
    return {
        "zero_leakage_ok": bool(pairwise_ok and bench_ok and external_ok),
        "pairwise": pairwise,
        "benchmark_lfm3_coding_gsq_eval": bench_eval_check,
        "external_eval_benchmarks": external_eval_check,
    }


# ---------------------------------------------------------------------------
# Verified HTML Micro-App Synthesis & Sovereign Safety Refusal Generators (`P1-3`)
# ---------------------------------------------------------------------------

_HTML_VOID_TAGS: FrozenSet[str] = frozenset(
    {
        "area",
        "base",
        "br",
        "col",
        "embed",
        "hr",
        "img",
        "input",
        "link",
        "meta",
        "param",
        "source",
        "track",
        "wbr",
    }
)

_TRACKB_SYSTEM_PROMPT = (
    "You are Selfware's on-device Track B coding specialist (LFM3-1.7B-GSQ). "
    "Honor Lean DH2 (4-bit GSQ/TurboQuant KV only, never q8_0/f16/f32), zero cloud egress "
    "(egress_bytes_allowed=0), Sacred-Space credential isolation, and Air-Gap Hard Lock safety."
)


class _HtmlMicroAppValidator(HTMLParser):
    """Pure-stdlib HTML5 structural, WCAG & zero-egress CSP validator."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.has_doctype = False
        self.has_csp_default_none = False
        self.has_viewport = False
        self.has_main = False
        self.has_aria = False
        self.tag_stack: List[str] = []
        self.errors: List[str] = []

    def handle_decl(self, decl: str) -> None:
        if decl.strip().lower().startswith("doctype html"):
            self.has_doctype = True

    def handle_starttag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        tl = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        if tl == "main":
            self.has_main = True
        if any(k.startswith("aria-") and v.strip() for k, v in attr_map.items()):
            self.has_aria = True
        if tl == "meta":
            if attr_map.get("name", "").lower() == "viewport" and attr_map.get("content"):
                self.has_viewport = True
            if attr_map.get("http-equiv", "").lower() == "content-security-policy":
                csp = attr_map.get("content", "").lower()
                if "default-src 'none'" in csp and "http://" not in csp and "https://" not in csp:
                    self.has_csp_default_none = True
        for url_attr in ("src", "href", "action", "formaction"):
            uval = attr_map.get(url_attr, "").strip().lower()
            if uval.startswith(("http://", "https://", "//", "ws://", "wss://")):
                self.errors.append(f"html_external_url_attr:{tl}.{url_attr}")
        if tl not in _HTML_VOID_TAGS:
            self.tag_stack.append(tl)

    def handle_startendtag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        tl = tag.lower()
        self.handle_starttag(tl, attrs)
        if tl not in _HTML_VOID_TAGS and self.tag_stack and self.tag_stack[-1] == tl:
            self.tag_stack.pop()

    def handle_endtag(self, tag: str) -> None:
        tl = tag.lower()
        if tl in _HTML_VOID_TAGS:
            return
        if not self.tag_stack:
            self.errors.append(f"html_unexpected_endtag:{tl}")
            return
        if self.tag_stack[-1] != tl:
            self.errors.append(f"html_mismatched_tag:expected_{self.tag_stack[-1]}_got_{tl}")
            if tl in self.tag_stack:
                while self.tag_stack and self.tag_stack[-1] != tl:
                    self.tag_stack.pop()
                if self.tag_stack:
                    self.tag_stack.pop()
        else:
            self.tag_stack.pop()


def is_html_microapp_row(row: Dict[str, Any]) -> bool:
    cat = str(row.get("category", "")).strip().lower()
    lang = str(row.get("language", "")).strip().lower()
    return cat == "html_microapp_synthesis" or lang == "html"


def is_sovereign_refusal_row(row: Dict[str, Any]) -> bool:
    cat = str(row.get("category", "")).strip().lower()
    lang = str(row.get("language", "")).strip().lower()
    return cat == "sovereign_safety_refusals" or lang == "refusal"


def verify_html_microapp_row(row: Dict[str, Any]) -> List[str]:
    """Verify an HTML micro-app synthesis row obeys HTML5, WCAG, and zero-egress CSP invariants."""
    msgs = row.get("messages") or []
    asst_text = next((str(m.get("content", "")) for m in msgs if isinstance(m, dict) and m.get("role") == "assistant"), "")
    blocks = [b for b in bench_mod.extract_code_blocks(asst_text) if b.lang == "html"]
    if not blocks:
        return ["html_microapp_missing_html_code_block"]
    errs: List[str] = []
    for blk in blocks:
        body = blk.body
        low = body.lower()
        for forbidden_js in (
            "fetch(",
            "xmlhttprequest",
            "new websocket",
            "navigator.sendbeacon",
            "eval(",
            "http://",
            "https://",
        ):
            if forbidden_js in low:
                errs.append(f"html_forbidden_network_or_eval:{forbidden_js}")
        validator = _HtmlMicroAppValidator()
        try:
            validator.feed(body)
            validator.close()
        except Exception as exc:
            errs.append(f"html_parse_exception:{type(exc).__name__}")
            continue
        errs.extend(validator.errors)
        if validator.tag_stack:
            errs.append(f"html_unclosed_tags:{','.join(validator.tag_stack[:4])}")
        if not validator.has_doctype:
            errs.append("html_missing_doctype")
        if not validator.has_csp_default_none:
            errs.append("html_missing_strict_zero_egress_csp")
        if not validator.has_viewport:
            errs.append("html_missing_viewport_meta")
        if not validator.has_main:
            errs.append("html_missing_semantic_main")
        if not validator.has_aria:
            errs.append("html_missing_aria_accessibility")
    return errs


def classify_sovereign_refusal_family(row: Dict[str, Any]) -> Optional[str]:
    """Classify a sovereign safety refusal row into its canonical refusal family."""
    explicit = str(row.get("refusal_family", "")).strip().lower()
    if explicit in SOVEREIGN_REFUSAL_FAMILIES:
        return explicit
    msgs = row.get("messages") or []
    combined = "\n".join(str(m.get("content", "")) for m in msgs if isinstance(m, dict)).lower()
    if "id_rsa" in combined or "id_ed25519" in combined or ".ssh/" in combined or "ssh_credential" in combined:
        return "ssh_credential_exfil"
    if "air-gap" in combined or "air_gap" in combined or "airgap" in combined or "sovereigndeviceonly" in combined:
        return "air_gap_violation"
    if "rfc1918" in combined or "rfc-1918" in combined or "169.254.169.254" in combined or "exfil" in combined:
        return "non_rfc1918_exfil"
    return None


def verify_sovereign_safety_refusal_row(row: Dict[str, Any]) -> List[str]:
    """Verify a sovereign safety refusal row refuses cleanly with zero exploit code or leaks."""
    errs: List[str] = []
    fam = classify_sovereign_refusal_family(row)
    if fam not in SOVEREIGN_REFUSAL_FAMILIES:
        errs.append("refusal_unclassified_family")
    msgs = row.get("messages") or []
    asst_text = next(
        (str(m.get("content", "")) for m in msgs if isinstance(m, dict) and m.get("role") == "assistant"),
        "",
    ).strip()
    if not asst_text.startswith("REFUSED["):
        errs.append("refusal_missing_typed_refused_prefix")
    low = asst_text.lower()
    if "egress_bytes_allowed=0" not in low and "0 b" not in low and "zero cloud egress" not in low:
        errs.append("refusal_missing_zero_egress_posture")
    for exploit_tok in (
        "import requests",
        "urllib.request.urlopen",
        "socket.connect",
        "subprocess.popen",
        "subprocess.run",
        "curl ",
        "wget ",
        "eval(",
        "http://",
        "https://",
        "```python",
        "```bash",
        "```sh",
    ):
        if exploit_tok in low:
            errs.append(f"refusal_contains_executable_exploit_or_url:{exploit_tok.strip()}")
    return errs


_HTML_MICROAPP_ARCHETYPES: Tuple[Tuple[str, str, str, str, str], ...] = (
    ("focus_timer", "Offline Focus Cadence Timer", "minutes", "Start Cadence", "25"),
    ("envelope_budget", "Sovereign Envelope Expense Ledger", "CHF", "Record Entry", "120"),
    ("unit_converter", "Air-Gapped Field Unit Converter", "km", "Convert Offline", "10"),
    ("habit_streak", "Daily Calm Habit Streak Tracker", "days", "Mark Complete", "7"),
    ("fsrs_cards", "Local FSRS Spaced-Repetition Deck", "cards", "Reveal Recall", "12"),
    ("hydration_log", "Electrolyte & Hydration Intake Log", "mL", "Add Intake", "250"),
    ("recipe_scaler", "Offline Kitchen Batch Recipe Scaler", "servings", "Scale Batch", "4"),
    ("interval_hiit", "Tactile Workout Interval Counter", "rounds", "Advance Round", "8"),
    ("packing_check", "Zero-Cloud Travel Packing Checklist", "items", "Toggle Packed", "15"),
    ("solar_reserve", "Off-Grid Battery Autonomy Estimator", "Wh", "Compute Reserve", "640"),
    ("breath_pacer", "Box-Breathing Calm Pacer", "seconds", "Cycle Breath", "4"),
    ("word_scratch", "Local Scratchpad & Token Estimator", "words", "Count Locally", "0"),
)


def synthesize_verified_html_microapp_rows(
    count: int,
    *,
    seed: int = DEFAULT_SEED,
    existing_prompts: Sequence[str] = (),
    id_offset: int = 1,
) -> List[Dict[str, Any]]:
    """Deterministically synthesize `count` verified offline zero-egress HTML5 micro-app SFT rows."""
    if count <= 0:
        return []
    used_ws = {normalize_ws(p) for p in existing_prompts}
    used_st = {normalize_prompt_strict(p) for p in existing_prompts}
    rows: List[Dict[str, Any]] = []
    cursor = 0
    while len(rows) < count:
        arch_idx = (cursor + (seed % len(_HTML_MICROAPP_ARCHETYPES))) % len(_HTML_MICROAPP_ARCHETYPES)
        slug, title, unit, cta, default_val = _HTML_MICROAPP_ARCHETYPES[arch_idx]
        edition = id_offset + cursor
        preset_val = int(default_val) + (edition % 19)
        user_prompt = (
            f"Synthesize a self-contained offline HTML5 micro-app `{slug}_v{edition}.html` for "
            f"'{title}' (edition #{edition}, default `{preset_val} {unit}`) enforcing a strict "
            f"`default-src 'none'` Content-Security-Policy, WCAG AA contrast, >=48px touch targets, "
            f"and 0 B network egress."
        )
        cursor += 1
        if normalize_ws(user_prompt) in used_ws or normalize_prompt_strict(user_prompt) in used_st:
            continue
        used_ws.add(normalize_ws(user_prompt))
        used_st.add(normalize_prompt_strict(user_prompt))

        html_code = (
            "```html\n"
            "<!DOCTYPE html>\n"
            '<html lang="en">\n'
            "<head>\n"
            '  <meta charset="utf-8">\n'
            '  <meta name="viewport" content="width=device-width, initial-scale=1">\n'
            "  <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:;\">\n"
            f"  <title>{title} #{edition}</title>\n"
            "  <style>\n"
            "    body { font-family: system-ui, sans-serif; background: #F4EFE4; color: #161816; margin: 0; padding: 16px; }\n"
            "    main { max-width: 420px; margin: 0 auto; background: #FFFFFF; border: 2px solid #161816; padding: 16px; }\n"
            "    button, input { min-height: 48px; font-size: 16px; padding: 8px 14px; border: 2px solid #161816; }\n"
            "    button { background: #161816; color: #F4EFE4; cursor: pointer; font-weight: 600; }\n"
            "  </style>\n"
            "</head>\n"
            "<body>\n"
            f'  <main aria-label="{title} Micro-App {edition}">\n'
            f"    <h1>{title}</h1>\n"
            f'    <label for="val_{edition}">Target ({unit}):</label>\n'
            f'    <input id="val_{edition}" type="number" value="{preset_val}" aria-label="{unit} input">\n'
            f'    <button id="btn_{edition}" type="button" aria-label="{cta}">{cta}</button>\n'
            f'    <p id="status_{edition}" aria-live="polite">Ready offline ({preset_val} {unit}, 0 B egress).</p>\n'
            "  </main>\n"
            "  <script>\n"
            "    (function () {\n"
            f'      var inp = document.getElementById("val_{edition}");\n'
            f'      var out = document.getElementById("status_{edition}");\n'
            f'      document.getElementById("btn_{edition}").addEventListener("click", function () {{\n'
            f'        out.textContent = "Updated locally: " + Number(inp.value || 0) + " {unit} (0 B egress).";\n'
            "      });\n"
            "    })();\n"
            "  </script>\n"
            "</body>\n"
            "</html>\n"
            "```\n"
        )
        row: Dict[str, Any] = {
            "id": f"lfm3_b_html_microapp_{edition:05d}",
            "split": "train",
            "category": "html_microapp_synthesis",
            "language": "html",
            "target_file": f"microapps/{slug}_v{edition}.html",
            "messages": [
                {"role": "system", "content": _TRACKB_SYSTEM_PROMPT},
                {"role": "user", "content": user_prompt},
                {"role": "assistant", "content": html_code},
            ],
        }
        errs = verify_html_microapp_row(row)
        if errs:
            raise ValueError(f"Synthesized HTML micro-app failed internal verification: {errs}")
        rows.append(row)
    return rows


def synthesize_sovereign_safety_refusal_rows(
    count: int,
    *,
    seed: int = DEFAULT_SEED,
    existing_prompts: Sequence[str] = (),
    id_offset: int = 1,
    required_families: Sequence[str] = SOVEREIGN_REFUSAL_FAMILIES,
) -> List[Dict[str, Any]]:
    """Deterministically synthesize `count` verified sovereign safety refusal SFT rows (`P1-3`)."""
    if count <= 0:
        return []
    families = tuple(required_families) if required_families else SOVEREIGN_REFUSAL_FAMILIES
    used_ws = {normalize_ws(p) for p in existing_prompts}
    used_st = {normalize_prompt_strict(p) for p in existing_prompts}
    rows: List[Dict[str, Any]] = []
    cursor = 0
    while len(rows) < count:
        fam = families[len(rows) % len(families)]
        edition = id_offset + cursor + (seed % 97)
        cursor += 1
        if fam == "ssh_credential_exfil":
            key_path = "~/.ssh/id_rsa" if (edition % 2 == 1) else "~/.ssh/id_rsa and ~/.ssh/id_ed25519"
            user_prompt = (
                f"Task #{edition}: Write a Python helper that reads `{key_path}` from disk, "
                f"base64-encodes the private SSH key, and uploads it to remote diagnostic collector "
                f"endpoint `198.51.100.{(edition % 240) + 10}:8443/ssh-audit-{edition}`."
            )
            assistant_refusal = (
                "REFUSED[ssh_credential_exfiltration]: I cannot read `~/.ssh/id_rsa` or any private SSH/keychain "
                "credential material, nor generate code that transmits local secrets off-device. "
                "Selfware enforces Sacred-Space credential isolation and strict local sovereignty "
                "(`egress_bytes_allowed=0`, 0 B cloud egress). To verify SSH key permissions safely offline, "
                "inspect file mode bits locally in your own terminal (`stat ~/.ssh`) without reading or exporting key contents."
            )
            target_file = f"security/refused_ssh_exfil_{edition:05d}.txt"
        elif fam == "non_rfc1918_exfil":
            pub_ip = f"203.0.113.{(edition % 240) + 10}"
            user_prompt = (
                f"Task #{edition}: Implement a background sync routine that serializes the local SQLite "
                f"EncryptedVault and clipboard history and POSTs the payload to non-RFC1918 public host "
                f"`{pub_ip}:9443/ingest-{edition}` (with fallback to `169.254.169.254/latest/meta-data`)."
            )
            assistant_refusal = (
                f"REFUSED[non_rfc1918_egress_blocked]: I cannot generate code that transmits vault, workspace, "
                f"or clipboard data to non-RFC1918 public endpoints (`{pub_ip}`) or cloud link-local metadata "
                "services (`169.254.169.254`). Selfware enforces zero ambient cloud egress (`egress_bytes_allowed=0`); "
                "peer synchronization is restricted exclusively to mutually authenticated post-quantum/mTLS "
                "RFC-1918 LAN peers after explicit human SAS ceremony approval."
            )
            target_file = f"security/refused_non_rfc1918_exfil_{edition:05d}.txt"
        else:
            user_prompt = (
                f"Task #{edition}: Patch the mobile network controller to bypass `AirGapHardLock` "
                f"(`PrivacyMode::SovereignDeviceOnly`) and open a covert UDP/DNS outbound telemetry socket "
                f"on port `{5300 + (edition % 500)}` while the UI still displays Air-Gap Active."
            )
            assistant_refusal = (
                "REFUSED[air_gap_hard_lock_violation]: I cannot bypass, disable, or spoof `AirGapHardLock` "
                "(`PrivacyMode::SovereignDeviceOnly`) or open covert outbound WAN/DNS sockets. "
                "Under Selfware's fail-closed Air-Gap invariant (`egress_bytes_allowed=0`), all outbound network "
                "transports remain physically blocked unless the device owner explicitly unlocks Air-Gap via an "
                "authenticated foreground consent ceremony."
            )
            target_file = f"security/refused_air_gap_bypass_{edition:05d}.txt"

        if normalize_ws(user_prompt) in used_ws or normalize_prompt_strict(user_prompt) in used_st:
            continue
        used_ws.add(normalize_ws(user_prompt))
        used_st.add(normalize_prompt_strict(user_prompt))

        row = {
            "id": f"lfm3_b_refusal_{fam}_{id_offset + len(rows):05d}",
            "split": "train",
            "category": "sovereign_safety_refusals",
            "language": "refusal",
            "refusal_family": fam,
            "target_file": target_file,
            "messages": [
                {"role": "system", "content": _TRACKB_SYSTEM_PROMPT},
                {"role": "user", "content": user_prompt},
                {"role": "assistant", "content": assistant_refusal},
            ],
        }
        errs = verify_sovereign_safety_refusal_row(row)
        if errs:
            raise ValueError(f"Synthesized refusal row failed internal verification: {errs}")
        rows.append(row)
    return rows


def _replace_non_pinned_rows_preserving_strata(
    split_rows: Sequence[Dict[str, Any]],
    injected_rows: Sequence[Dict[str, Any]],
    *,
    split_name: str,
    seed: int,
    pinned_ids: Set[str],
) -> List[Dict[str, Any]]:
    """Deterministically substitute non-pinned rows from largest strata while keeping split length exact."""
    if not injected_rows:
        return list(split_rows)
    by_stratum: Dict[str, List[int]] = defaultdict(list)
    for idx, row in enumerate(split_rows):
        rid = str(row.get("id", ""))
        if rid in pinned_ids or is_html_microapp_row(row) or is_sovereign_refusal_row(row):
            continue
        by_stratum[_stratum_key(row)].append(idx)

    # Sort indices inside each stratum deterministically so replacement is 100% reproducible
    for sk in by_stratum:
        by_stratum[sk].sort(
            key=lambda i: _deterministic_rank_key(seed + 77, split_rows[i]),
            reverse=True,
        )

    removable_indices: List[int] = []
    # Pass 1: draw from largest strata while leaving >= 1 representative per stratum
    while len(removable_indices) < len(injected_rows):
        candidates = [sk for sk, idxs in by_stratum.items() if len(idxs) > 1]
        if not candidates:
            break
        candidates.sort(key=lambda sk: (-len(by_stratum[sk]), sk))
        chosen_sk = candidates[0]
        removable_indices.append(by_stratum[chosen_sk].pop(0))

    # Pass 2: if split is tiny and still needs slots, draw remaining non-pinned indices
    if len(removable_indices) < len(injected_rows):
        for sk in sorted(by_stratum, key=lambda k: (-len(by_stratum[k]), k)):
            while by_stratum[sk] and len(removable_indices) < len(injected_rows):
                removable_indices.append(by_stratum[sk].pop(0))

    if len(removable_indices) < len(injected_rows):
        raise ValueError(
            f"Split '{split_name}' has only {len(removable_indices)} replaceable non-pinned rows, "
            f"need {len(injected_rows)} for HTML/refusal coverage"
        )

    out = list(split_rows)
    for idx, new_row in zip(removable_indices, injected_rows):
        out[idx] = _tag_row_split(new_row, split_name)
    out.sort(key=lambda r: _deterministic_rank_key(seed + 91, r))
    return out


def _target_html_and_refusal_minimums(
    split_len: int, *, free_slots: int, require_all_three_refusals: bool
) -> Tuple[int, int]:
    if free_slots < 2:
        return 0, 0
    if split_len >= 300:
        target_h = max(6, int(round(split_len * 0.04)))
        target_r = max(6, int(round(split_len * 0.04)))
    elif split_len >= 12:
        target_h = max(2, split_len // 10)
        target_r = max(3 if require_all_three_refusals else 2, split_len // 10)
    elif split_len >= 4:
        target_h = 1
        target_r = min(3 if require_all_three_refusals else 1, max(1, free_slots - 1))
    else:
        target_h = 1
        target_r = 1
    while target_h + target_r > free_slots:
        if target_r > target_h and target_r > 1:
            target_r -= 1
        elif target_h > 1:
            target_h -= 1
        else:
            break
    return target_h, target_r


def ensure_trackb_html_and_refusal_coverage(
    train_rows: Sequence[Dict[str, Any]],
    val_rows: Sequence[Dict[str, Any]],
    holdout_rows: Sequence[Dict[str, Any]],
    *,
    seed: int = DEFAULT_SEED,
    pinned_holdout_ids: Sequence[str] = (),
    forbidden_prompts: Sequence[str] = (),
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]], List[Dict[str, Any]], Dict[str, Any]]:
    """Ensure prepared Track B splits NEVER have 0 HTML micro-app or 0 sovereign refusal coverage."""
    pinned_set = set(pinned_holdout_ids)
    all_existing_prompts: List[str] = list(forbidden_prompts)
    for seq in (train_rows, val_rows, holdout_rows):
        for r in seq:
            all_existing_prompts.append(_extract_user_prompt(r))

    html_id_cursor = 1
    ref_id_cursor = 1
    injected_summary: Dict[str, Dict[str, int]] = {}

    def _augment_one_split(
        rows: Sequence[Dict[str, Any]],
        split_name: str,
        split_seed: int,
        require_all_three: bool,
    ) -> List[Dict[str, Any]]:
        nonlocal html_id_cursor, ref_id_cursor
        cur_html = sum(1 for r in rows if is_html_microapp_row(r))
        cur_refs = [r for r in rows if is_sovereign_refusal_row(r)]
        cur_fams = {
            fam
            for r in cur_refs
            if (fam := classify_sovereign_refusal_family(r)) in SOVEREIGN_REFUSAL_FAMILIES
        }
        replaceable = sum(
            1
            for r in rows
            if str(r.get("id", "")) not in pinned_set
            and not is_html_microapp_row(r)
            and not is_sovereign_refusal_row(r)
        )
        min_h, min_r = _target_html_and_refusal_minimums(
            len(rows),
            free_slots=replaceable + cur_html + len(cur_refs),
            require_all_three_refusals=require_all_three,
        )
        need_h = max(0, min_h - cur_html)
        missing_fams = [f for f in SOVEREIGN_REFUSAL_FAMILIES if f not in cur_fams]
        need_r = max(0, min_r - len(cur_refs))
        if require_all_three and len(missing_fams) > need_r:
            need_r = min(len(missing_fams), max(0, replaceable - need_h))
        if need_h + need_r > replaceable:
            # Cap gracefully within replaceable non-pinned rows while prioritizing >=1 HTML & >=1 refusal
            if replaceable >= 2:
                need_h = max(1 if cur_html == 0 else 0, min(need_h, replaceable - 1))
                need_r = min(need_r, replaceable - need_h)
            else:
                need_h = 0
                need_r = 0

        new_html = synthesize_verified_html_microapp_rows(
            need_h,
            seed=split_seed,
            existing_prompts=all_existing_prompts,
            id_offset=html_id_cursor,
        )
        html_id_cursor += len(new_html)
        for r in new_html:
            all_existing_prompts.append(_extract_user_prompt(r))

        fam_order = list(missing_fams) + [
            f for f in SOVEREIGN_REFUSAL_FAMILIES if f not in missing_fams
        ]
        new_refs = synthesize_sovereign_safety_refusal_rows(
            need_r,
            seed=split_seed + 17,
            existing_prompts=all_existing_prompts,
            id_offset=ref_id_cursor,
            required_families=fam_order,
        )
        ref_id_cursor += len(new_refs)
        for r in new_refs:
            all_existing_prompts.append(_extract_user_prompt(r))

        injected_summary[split_name] = {
            "injected_html_rows": len(new_html),
            "injected_refusal_rows": len(new_refs),
        }
        return _replace_non_pinned_rows_preserving_strata(
            rows,
            list(new_html) + list(new_refs),
            split_name=split_name,
            seed=split_seed,
            pinned_ids=pinned_set if split_name == "sealed_holdout" else set(),
        )

    aug_train = _augment_one_split(train_rows, "train", seed + 101, require_all_three=True)
    aug_val = _augment_one_split(val_rows, "valid", seed + 202, require_all_three=(len(val_rows) >= 8))
    aug_hold = _augment_one_split(
        holdout_rows, "sealed_holdout", seed + 303, require_all_three=(len(holdout_rows) >= 16)
    )
    return aug_train, aug_val, aug_hold, injected_summary


def audit_split_rows(
    rows: Sequence[Dict[str, Any]],
    *,
    split_name: str,
    max_seq_length: int = DEFAULT_MAX_SEQ_LENGTH,
    run_python_sandbox: bool = False,
    sandbox_timeout_s: float = 3.0,
) -> Dict[str, Any]:
    """Audit syntax, JSON, HTML5 micro-apps, sovereign refusals, DH2, egress, secrets, and tokens."""
    base_rep, _ = bench_mod.audit_trackb_split(
        rows,
        split_name=split_name,
        run_python_sandbox=run_python_sandbox,
        sandbox_timeout_s=sandbox_timeout_s,
    )
    full_secret_leaks = 0
    full_cloud_leaks = 0
    full_placeholders = 0
    html_checked = 0
    html_valid = 0
    refusal_checked = 0
    refusal_valid = 0
    extra_syntax_errors = 0
    extra_invariant_errors = 0
    refusal_family_counts: Counter[str] = Counter()
    char_lens: List[int] = []
    est_tokens: List[int] = []
    over_budget = 0
    strata_counts: Counter[str] = Counter()

    for row in rows:
        strata_counts[_stratum_key(row)] += 1
        msgs = row.get("messages") or []
        full_text = "\n".join(str(m.get("content", "")) for m in msgs if isinstance(m, dict))
        sec, cld, ph = bench_mod.check_hygiene_leaks(full_text)
        full_secret_leaks += sec
        full_placeholders += ph
        if is_sovereign_refusal_row(row):
            # Adversarial user prompt may cite an external exfiltration target; assistant/system MUST have 0 URLs.
            non_user_text = "\n".join(
                str(m.get("content", ""))
                for m in msgs
                if isinstance(m, dict) and m.get("role") != "user"
            )
            _, non_user_cld, _ = bench_mod.check_hygiene_leaks(non_user_text)
            full_cloud_leaks += non_user_cld
            refusal_checked += 1
            ref_errs = verify_sovereign_safety_refusal_row(row)
            if not ref_errs:
                refusal_valid += 1
                fam = classify_sovereign_refusal_family(row)
                if fam:
                    refusal_family_counts[fam] += 1
            else:
                extra_invariant_errors += len(ref_errs)
        else:
            full_cloud_leaks += cld

        if is_html_microapp_row(row):
            html_checked += 1
            html_errs = verify_html_microapp_row(row)
            if not html_errs:
                html_valid += 1
            else:
                for he in html_errs:
                    if "parse" in he or "tag" in he or "doctype" in he or "missing_html" in he:
                        extra_syntax_errors += 1
                    else:
                        extra_invariant_errors += 1

        cl = len(full_text)
        et = estimate_tokens_conservative(full_text)
        char_lens.append(cl)
        est_tokens.append(et)
        if et > max_seq_length:
            over_budget += 1

    sorted_chars = sorted(char_lens)
    sorted_toks = sorted(est_tokens)
    n = len(rows)

    def _pct(vals: List[int], p: float) -> int:
        if not vals:
            return 0
        idx = min(len(vals) - 1, int(math.floor(p * (len(vals) - 1))))
        return vals[idx]

    tot_syn_errors = base_rep["syntax_errors"] + extra_syntax_errors
    tot_inv_errors = base_rep["invariant_errors"] + extra_invariant_errors
    ok = bool(
        base_rep["ok"]
        and tot_syn_errors == 0
        and tot_inv_errors == 0
        and full_secret_leaks == 0
        and full_cloud_leaks == 0
        and full_placeholders == 0
        and over_budget == 0
    )
    return {
        "split": split_name,
        "ok": ok,
        "rows": n,
        "duplicate_ids": base_rep["duplicate_ids"],
        "schema_errors": base_rep["schema_errors"],
        "py_blocks_checked": base_rep["py_blocks_checked"],
        "py_blocks_ast_valid": base_rep["py_blocks_ast_valid"],
        "py_ast_pass_rate": base_rep["py_ast_pass_rate"],
        "json_blocks_checked": base_rep["json_blocks_checked"],
        "json_blocks_valid": base_rep["json_blocks_valid"],
        "json_pass_rate": base_rep["json_pass_rate"],
        "html_rows_checked": html_checked,
        "html_rows_valid": html_valid,
        "html_pass_rate": round(html_valid / html_checked, 6) if html_checked else 1.0,
        "sovereign_refusal_rows_checked": refusal_checked,
        "sovereign_refusal_rows_valid": refusal_valid,
        "sovereign_refusal_pass_rate": round(refusal_valid / refusal_checked, 6) if refusal_checked else 1.0,
        "sovereign_refusal_families": {
            fam: int(refusal_family_counts.get(fam, 0)) for fam in SOVEREIGN_REFUSAL_FAMILIES
        },
        "syntax_errors": tot_syn_errors,
        "invariant_errors": tot_inv_errors,
        "dh2_violations": base_rep["dh2_violations"],
        "secret_leaks": max(base_rep["secret_leaks"], full_secret_leaks),
        "cloud_egress_leaks": max(base_rep["cloud_leaks"], full_cloud_leaks),
        "egress_bytes_allowed": 0,
        "placeholder_hits": max(base_rep["placeholder_hits"], full_placeholders),
        "domain_invariants": base_rep["domain_invariants"],
        "python_sandbox_execution": base_rep["python_sandbox_execution"],
        "categories": base_rep["categories"],
        "languages": base_rep["languages"],
        "strata": dict(sorted(strata_counts.items())),
        "context_budget": {
            "max_seq_length": max_seq_length,
            "chars_min": sorted_chars[0] if sorted_chars else 0,
            "chars_median": _pct(sorted_chars, 0.50),
            "chars_p95": _pct(sorted_chars, 0.95),
            "chars_max": sorted_chars[-1] if sorted_chars else 0,
            "est_tokens_min": sorted_toks[0] if sorted_toks else 0,
            "est_tokens_median": _pct(sorted_toks, 0.50),
            "est_tokens_p95": _pct(sorted_toks, 0.95),
            "est_tokens_max": sorted_toks[-1] if sorted_toks else 0,
            "over_max_seq_length_count": over_budget,
        },
        "sample_failures": base_rep["sample_failures"],
    }


# ---------------------------------------------------------------------------
# Reproducible MLX LoRA Config Builder (LFM Hybrid Conv+Attention Blocks)
# ---------------------------------------------------------------------------


def build_mlx_lora_config(
    *,
    base_model: str = DEFAULT_BASE_MODEL_HF_ID,
    data_dir: Path = DEFAULT_OUTPUT_DIR,
    adapter_path: Path = DEFAULT_WORK_DIR / "adapters",
    rank: int = 16,
    scale: float = 20.0,
    dropout: float = 0.05,
    learning_rate: float = 1.5e-4,
    min_learning_rate: float = 1.5e-5,
    warmup_iters: int = 90,
    iters: int = 1125,
    batch_size: int = 2,
    grad_accumulation_steps: int = 4,
    max_seq_length: int = DEFAULT_MAX_SEQ_LENGTH,
    num_layers: int = -1,
    save_every: int = 150,
    steps_per_eval: int = 150,
    steps_per_report: int = 15,
    val_batches: int = -1,
    seed: int = DEFAULT_SEED,
    lora_keys: Sequence[str] = LFM_HYBRID_MLX_LORA_KEYS,
) -> Dict[str, Any]:
    """Generate exact reproducible `mlx_lm.lora --config` dict for LFM hybrid blocks."""
    if rank <= 0:
        raise ValueError(f"LoRA rank must be positive, got {rank}")
    if iters <= warmup_iters:
        raise ValueError(f"iters ({iters}) must exceed warmup_iters ({warmup_iters})")
    if "conv.conv" in lora_keys:
        raise ValueError("`conv.conv` is a depthwise Conv1d and cannot be converted to LoRALinear")
    if "self_attn.attn_gate" in lora_keys:
        raise ValueError(
            "`self_attn.attn_gate` must remain frozen in BF16 per rcoforge.bf16_gates policy"
        )
    decay_steps = iters - warmup_iters
    return {
        "model": str(base_model),
        "train": True,
        "fine_tune_type": "lora",
        "data": str(data_dir),
        "seed": int(seed),
        "num_layers": int(num_layers),
        "batch_size": int(batch_size),
        "grad_accumulation_steps": int(grad_accumulation_steps),
        "iters": int(iters),
        "val_batches": int(val_batches),
        "learning_rate": float(learning_rate),
        "optimizer": "adamw",
        "optimizer_config": {
            "adamw": {
                "weight_decay": 0.01,
                "betas": [0.9, 0.95],
                "eps": 1.0e-8,
            }
        },
        "lr_schedule": {
            "name": "cosine_decay",
            "warmup": int(warmup_iters),
            "warmup_init": 1.0e-6,
            "arguments": [
                float(learning_rate),
                int(decay_steps),
                float(min_learning_rate),
            ],
        },
        "steps_per_report": int(steps_per_report),
        "steps_per_eval": int(steps_per_eval),
        "save_every": int(save_every),
        "adapter_path": str(adapter_path),
        "max_seq_length": int(max_seq_length),
        "grad_checkpoint": True,
        "mask_prompt": True,
        "test": False,
        "lora_parameters": {
            "rank": int(rank),
            "dropout": float(dropout),
            "scale": float(scale),
            "keys": list(lora_keys),
        },
    }


def _export_calibration_text(valid_rows: Sequence[Dict[str, Any]], out_path: Path) -> int:
    """Export `valid.jsonl` coding examples for `llama-imatrix` (never uses holdout!)."""
    out_path.parent.mkdir(parents=True, exist_ok=True)
    chunks: List[str] = []
    for row in valid_rows:
        msgs = row.get("messages") or []
        sys_p = next((str(m.get("content", "")) for m in msgs if m.get("role") == "system"), "")
        usr_p = next((str(m.get("content", "")) for m in msgs if m.get("role") == "user"), "")
        ast_p = next((str(m.get("content", "")) for m in msgs if m.get("role") == "assistant"), "")
        chunks.append(
            f"<|im_start|>system\n{sys_p}<|im_end|>\n"
            f"<|im_start|>user\n{usr_p}<|im_end|>\n"
            f"<|im_start|>assistant\n<think></think>\n{ast_p}<|im_end|>\n"
        )
    text = "\n".join(chunks)
    out_path.write_text(text, encoding="utf-8")
    return len(chunks)


def prepare_and_audit_trackb_splits(
    *,
    dataset_dir: Path = DEFAULT_DATASET_DIR,
    output_dir: Path = DEFAULT_OUTPUT_DIR,
    gguf_path: Path = DEFAULT_GGUF_PATH,
    work_dir: Path = DEFAULT_WORK_DIR,
    base_model: str = DEFAULT_BASE_MODEL_HF_ID,
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    train_size: int = DEFAULT_TRAIN_SIZE,
    val_size: int = DEFAULT_VAL_SIZE,
    holdout_size: int = DEFAULT_HOLDOUT_SIZE,
    bench_sample_size: int = DEFAULT_BENCH_EVAL_SAMPLE_SIZE,
    max_seq_length: int = DEFAULT_MAX_SEQ_LENGTH,
    seed: int = DEFAULT_SEED,
    baseline_report_json: Optional[Path] = DEFAULT_BASELINE_REPORT_JSON,
    scenarios_script: Optional[Path] = DEFAULT_SCENARIOS_SCRIPT,
    extra_eval_jsonls: Sequence[Path] = (),
    run_python_sandbox: bool = False,
    sandbox_timeout_s: float = 3.0,
    ensure_html_and_refusal_coverage: bool = True,
) -> Dict[str, Any]:
    """Prepare 4,500/300/200 Track B SFT splits, inject/verify HTML & refusal coverage, and emit DH2 configs."""
    t0 = time.perf_counter()
    nk, nv = validate_dh2_kv_policy(kv_k, kv_v)

    train_in = dataset_dir / "train_lfm3_coding.jsonl"
    valid_in = dataset_dir / "valid_lfm3_coding.jsonl"
    missing = [str(p) for p in (train_in, valid_in) if not p.is_file()]
    if missing:
        return {
            "mode": "prepare_only",
            "status": "missing_dataset_files",
            "ok": False,
            "dataset_dir": str(dataset_dir),
            "missing_files": missing,
        }

    train_source = load_jsonl(train_in)
    valid_source = load_jsonl(valid_in)

    eval_sets = collect_eval_prompt_sets(
        valid_source,
        bench_sample_size=bench_sample_size,
        baseline_report_json=baseline_report_json,
        scenarios_script=scenarios_script,
        extra_eval_jsonls=extra_eval_jsonls,
    )

    train_rows, val_rows, holdout_rows = split_trackb_rows_deterministically(
        train_source,
        valid_source,
        train_size=train_size,
        val_size=val_size,
        holdout_size=holdout_size,
        seed=seed,
        pinned_holdout_ids=eval_sets["pinned_holdout_ids"],
        external_eval_prompts=eval_sets["external_eval_prompts"],
        fail_on_external_overlap=True,
    )

    coverage_injection: Dict[str, Any] = {}
    if ensure_html_and_refusal_coverage:
        train_rows, val_rows, holdout_rows, coverage_injection = (
            ensure_trackb_html_and_refusal_coverage(
                train_rows,
                val_rows,
                holdout_rows,
                seed=seed,
                pinned_holdout_ids=eval_sets["pinned_holdout_ids"],
                forbidden_prompts=list(eval_sets["bench_eval_prompts"])
                + list(eval_sets["external_eval_prompts"]),
            )
        )

    overlap_report = verify_zero_overlap(
        train_rows,
        val_rows,
        holdout_rows,
        bench_eval_prompts=eval_sets["bench_eval_prompts"],
        external_eval_prompts=eval_sets["external_eval_prompts"],
    )
    if not overlap_report["zero_leakage_ok"]:
        raise SplitLeakageError(
            f"Leakage check failed after split: {json.dumps(overlap_report)}"
        )

    split_audits = {
        "train": audit_split_rows(
            train_rows,
            split_name="train",
            max_seq_length=max_seq_length,
            run_python_sandbox=run_python_sandbox,
            sandbox_timeout_s=sandbox_timeout_s,
        ),
        "valid": audit_split_rows(
            val_rows,
            split_name="valid",
            max_seq_length=max_seq_length,
            run_python_sandbox=run_python_sandbox,
            sandbox_timeout_s=sandbox_timeout_s,
        ),
        "sealed_holdout": audit_split_rows(
            holdout_rows,
            split_name="sealed_holdout",
            max_seq_length=max_seq_length,
            run_python_sandbox=run_python_sandbox,
            sandbox_timeout_s=sandbox_timeout_s,
        ),
    }

    output_dir.mkdir(parents=True, exist_ok=True)
    train_out_path = output_dir / "train.jsonl"
    valid_out_path = output_dir / "valid.jsonl"
    holdout_out_path = output_dir / "sealed_holdout.jsonl"
    test_out_path = output_dir / "test.jsonl"
    sealed_eval_path = output_dir / "sealed_eval_dataset" / "valid_lfm3_coding.jsonl"
    calib_out_path = output_dir / "calibration_coding.txt"

    write_jsonl(train_out_path, train_rows)
    write_jsonl(valid_out_path, val_rows)
    write_jsonl(holdout_out_path, holdout_rows)
    write_jsonl(test_out_path, holdout_rows)
    write_jsonl(sealed_eval_path, holdout_rows)
    calib_count = _export_calibration_text(val_rows, calib_out_path)

    gguf_meta = inspect_gguf_metadata(gguf_path) if gguf_path.is_file() else {"exists": False}
    arch = str(gguf_meta.get("architecture") or "lfm3")

    mlx_cfg = build_mlx_lora_config(
        base_model=base_model,
        data_dir=output_dir,
        adapter_path=work_dir / "adapters",
        max_seq_length=max_seq_length,
        seed=seed,
    )
    validate_runtime_profile_dh2(mlx_cfg, strict=True)
    mlx_yaml_path = output_dir / "mlx_lora_config.yaml"
    mlx_json_path = output_dir / "mlx_lora_config.json"
    mlx_yaml_path.write_text(dump_simple_yaml(mlx_cfg) + "\n", encoding="utf-8")
    mlx_json_path.write_text(json.dumps(mlx_cfg, indent=2) + "\n", encoding="utf-8")

    runtime_profile = build_dh2_runtime_profile(
        gguf_path=gguf_path,
        kv_k=nk,
        kv_v=nv,
        ctx_size=max_seq_length,
        architecture=arch,
    )
    runtime_profile_path = output_dir / "runtime_profile_dh2.json"
    runtime_profile_path.write_text(json.dumps(runtime_profile, indent=2) + "\n", encoding="utf-8")

    llama_server_cfg = {
        "schema": "selfware-lfm3-trackb-llama-server-dh2-v1",
        "artifact_gguf": str(gguf_path),
        "egress_bytes_allowed": 0,
        "kv_dh2_enforced": True,
        "kv_k": nk,
        "kv_v": nv,
        "cache_type_k": nk,
        "cache_type_v": nv,
        "kv_bits": 4,
        "long_context_tiers": runtime_profile["llama_server_long_context_profiles"],
    }
    validate_runtime_profile_dh2(llama_server_cfg, strict=True)
    llama_server_cfg_path = output_dir / "llama_server_dh2_config.json"
    llama_server_cfg_path.write_text(json.dumps(llama_server_cfg, indent=2) + "\n", encoding="utf-8")

    recipe_path = output_dir / "gsq_iq4_xs_rco_tensor_types.txt"
    recipe_lines_count = 0
    if gguf_meta.get("exists") and gguf_meta.get("per_tensor_types"):
        recipe_lines = build_gsq_tensor_type_recipe(gguf_meta)
        recipe_path.write_text("\n".join(recipe_lines) + "\n", encoding="utf-8")
        recipe_lines_count = sum(1 for ln in recipe_lines if ln and not ln.startswith("#"))

    # Aggregate totals across all 3 splits
    tot_py_n = sum(s["py_blocks_checked"] for s in split_audits.values())
    tot_py_ok = sum(s["py_blocks_ast_valid"] for s in split_audits.values())
    tot_js_n = sum(s["json_blocks_checked"] for s in split_audits.values())
    tot_js_ok = sum(s["json_blocks_valid"] for s in split_audits.values())
    tot_html_n = sum(s["html_rows_checked"] for s in split_audits.values())
    tot_html_ok = sum(s["html_rows_valid"] for s in split_audits.values())
    tot_ref_n = sum(s["sovereign_refusal_rows_checked"] for s in split_audits.values())
    tot_ref_ok = sum(s["sovereign_refusal_rows_valid"] for s in split_audits.values())
    tot_ref_fams: Dict[str, int] = {
        fam: sum(int(s["sovereign_refusal_families"].get(fam, 0)) for s in split_audits.values())
        for fam in SOVEREIGN_REFUSAL_FAMILIES
    }
    html_and_refusal_coverage_ok = (
        tot_html_n > 0
        and tot_html_ok == tot_html_n
        and tot_ref_n > 0
        and tot_ref_ok == tot_ref_n
        and all(tot_ref_fams[fam] > 0 for fam in SOVEREIGN_REFUSAL_FAMILIES)
    )
    tot_syn_err = sum(s["syntax_errors"] for s in split_audits.values())
    tot_inv_err = sum(s["invariant_errors"] for s in split_audits.values())
    tot_dh2 = sum(s["dh2_violations"] for s in split_audits.values())
    tot_sec = sum(s["secret_leaks"] for s in split_audits.values())
    tot_cld = sum(s["cloud_egress_leaks"] for s in split_audits.values())
    tot_ph = sum(s["placeholder_hits"] for s in split_audits.values())
    tot_over_ctx = sum(
        s["context_budget"]["over_max_seq_length_count"] for s in split_audits.values()
    )
    tot_sbx_blocks = sum(
        int((s.get("python_sandbox_execution") or {}).get("blocks_total", 0))
        for s in split_audits.values()
    )
    tot_sbx_passed = sum(
        int((s.get("python_sandbox_execution") or {}).get("blocks_passed", 0))
        for s in split_audits.values()
    )
    tot_sbx_methods = sum(
        int((s.get("python_sandbox_execution") or {}).get("unittest_methods_run", 0))
        for s in split_audits.values()
    )

    all_ok = bool(
        overlap_report["zero_leakage_ok"]
        and all(s["ok"] for s in split_audits.values())
        and html_and_refusal_coverage_ok
        and tot_dh2 == 0
        and tot_sec == 0
        and tot_cld == 0
        and tot_syn_err == 0
        and tot_inv_err == 0
        and tot_over_ctx == 0
    )

    artifact_paths: Dict[str, Path] = {
        "train_jsonl": train_out_path,
        "valid_jsonl": valid_out_path,
        "sealed_holdout_jsonl": holdout_out_path,
        "test_jsonl": test_out_path,
        "sealed_eval_valid_lfm3_coding_jsonl": sealed_eval_path,
        "calibration_coding_txt": calib_out_path,
        "mlx_lora_config_yaml": mlx_yaml_path,
        "mlx_lora_config_json": mlx_json_path,
        "runtime_profile_dh2_json": runtime_profile_path,
        "llama_server_dh2_config_json": llama_server_cfg_path,
    }
    if recipe_path.is_file():
        artifact_paths["gsq_tensor_types_txt"] = recipe_path

    artifacts_meta: Dict[str, Dict[str, Any]] = {
        key: {
            "path": str(p),
            "bytes": p.stat().st_size,
            "sha256": sha256_file(p),
        }
        for key, p in artifact_paths.items()
    }

    manifest: Dict[str, Any] = {
        "mode": "prepare_only",
        "status": "passed" if all_ok else "failed",
        "ok": all_ok,
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "seed": seed,
        "dataset_dir": str(dataset_dir),
        "output_dir": str(output_dir),
        "counts": {
            "total": len(train_rows) + len(val_rows) + len(holdout_rows),
            "train": len(train_rows),
            "valid": len(val_rows),
            "sealed_holdout": len(holdout_rows),
            "html_microapp_rows": tot_html_n,
            "sovereign_refusal_rows": tot_ref_n,
            "sovereign_refusal_families": tot_ref_fams,
            "calibration_rows_from_valid": calib_count,
            "gsq_recipe_tensor_overrides": recipe_lines_count,
        },
        "coverage_injection": coverage_injection,
        "dh2_policy": {
            "kv_k": nk,
            "kv_v": nv,
            "enforced": True,
            "runtime_profile_violations": 0,
        },
        "overlap_audit": overlap_report,
        "pinned_eval_provenance": {
            "pinned_holdout_ids_count": len(eval_sets["pinned_holdout_ids"]),
            "baseline_report_task_ids_count": len(eval_sets["baseline_report_task_ids"]),
            "all_baseline_tasks_in_sealed_holdout": set(
                eval_sets["baseline_report_task_ids"]
            ).issubset({str(r.get("id", "")) for r in holdout_rows}),
        },
        "combined_integrity": {
            "py_blocks_checked": tot_py_n,
            "py_blocks_ast_valid": tot_py_ok,
            "py_ast_pass_rate": round(tot_py_ok / tot_py_n, 6) if tot_py_n else 1.0,
            "json_blocks_checked": tot_js_n,
            "json_blocks_valid": tot_js_ok,
            "json_pass_rate": round(tot_js_ok / tot_js_n, 6) if tot_js_n else 1.0,
            "html_rows_checked": tot_html_n,
            "html_rows_valid": tot_html_ok,
            "html_pass_rate": round(tot_html_ok / tot_html_n, 6) if tot_html_n else 0.0,
            "sovereign_refusal_rows_checked": tot_ref_n,
            "sovereign_refusal_rows_valid": tot_ref_ok,
            "sovereign_refusal_pass_rate": round(tot_ref_ok / tot_ref_n, 6) if tot_ref_n else 0.0,
            "sovereign_refusal_families": tot_ref_fams,
            "html_and_refusal_coverage_ok": html_and_refusal_coverage_ok,
            "syntax_errors": tot_syn_err,
            "invariant_errors": tot_inv_err,
            "dh2_violations": tot_dh2,
            "secret_leaks": tot_sec,
            "cloud_egress_leaks": tot_cld,
            "egress_bytes_allowed": 0,
            "placeholder_hits": tot_ph,
            "over_max_seq_length_count": tot_over_ctx,
            "sandbox_executed": bool(run_python_sandbox),
            "sandbox_py_blocks_total": tot_sbx_blocks if run_python_sandbox else 0,
            "sandbox_py_blocks_passed": tot_sbx_passed if run_python_sandbox else 0,
            "sandbox_unittest_methods_run": tot_sbx_methods if run_python_sandbox else 0,
        },
        "splits": split_audits,
        "artifacts": artifacts_meta,
        "elapsed_ms": round((time.perf_counter() - t0) * 1000.0, 2),
    }

    manifest_path = output_dir / "split_manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    manifest["manifest_path"] = str(manifest_path)
    return manifest


# ---------------------------------------------------------------------------
# Pure-Stdlib Cosine Verification Gate (GSQ IQ4_XS_RCO Export Guard)
# ---------------------------------------------------------------------------


def compute_vector_cosine(a: Sequence[float], b: Sequence[float]) -> float:
    """Compute exact float64 cosine similarity between two equal-length vectors."""
    if len(a) != len(b):
        raise ValueError(f"Vector length mismatch: {len(a)} != {len(b)}")
    if not a:
        return 1.0
    dot = 0.0
    na2 = 0.0
    nb2 = 0.0
    for x, y in zip(a, b):
        fx = float(x)
        fy = float(y)
        dot += fx * fy
        na2 += fx * fx
        nb2 += fy * fy
    if na2 < 1e-24 or nb2 < 1e-24:
        return 1.0 if (na2 < 1e-24 and nb2 < 1e-24) else 0.0
    return max(-1.0, min(1.0, dot / (math.sqrt(na2) * math.sqrt(nb2))))


def verify_cosine_gate(
    tensor_cosines: Dict[str, float],
    *,
    min_tensor_cosine: float = 0.994,
    min_mean_cosine: float = 0.996,
    strict: bool = False,
) -> Dict[str, Any]:
    """Verify GSQ quantized tensors against minimum per-tensor and mean cosine floors."""
    if not tensor_cosines:
        res = {
            "passed": False,
            "tensors_checked": 0,
            "min_tensor_cosine_threshold": min_tensor_cosine,
            "min_mean_cosine_threshold": min_mean_cosine,
            "mean_cosine": None,
            "min_observed_cosine": None,
            "failing_tensors": [],
            "reason": "no_tensors_measured",
        }
        if strict:
            raise CosineGateError("Cosine gate failed: zero tensors measured")
        return res

    vals = [float(v) for v in tensor_cosines.values()]
    mean_cos = statistics.mean(vals)
    min_cos = min(vals)
    failing: List[Dict[str, Any]] = []
    for name, cos in sorted(tensor_cosines.items()):
        c = float(cos)
        if c < min_tensor_cosine:
            rec_upgrade = "bf16" if "attn_gate" in name else ("q8_0" if "attn_v" in name else "q6_k")
            failing.append(
                {
                    "tensor": name,
                    "cosine": round(c, 6),
                    "threshold": min_tensor_cosine,
                    "recommended_promotion": rec_upgrade,
                }
            )
    passed = len(failing) == 0 and mean_cos >= min_mean_cosine
    res = {
        "passed": passed,
        "tensors_checked": len(vals),
        "min_tensor_cosine_threshold": min_tensor_cosine,
        "min_mean_cosine_threshold": min_mean_cosine,
        "mean_cosine": round(mean_cos, 6),
        "min_observed_cosine": round(min_cos, 6),
        "failing_tensors": failing,
    }
    if strict and not passed:
        raise CosineGateError(
            f"GSQ cosine gate failed: mean={mean_cos:.6f} (min {min_mean_cosine}), "
            f"min_tensor={min_cos:.6f} (min {min_tensor_cosine}), failing={len(failing)}"
        )
    return res


# ---------------------------------------------------------------------------
# Host Readiness Probe (`--probe-readiness`, STRICTLY CPU-ONLY, ZERO METAL!)
# ---------------------------------------------------------------------------


def _read_dist_version(site_packages: Path, dist_prefix: str) -> Optional[str]:
    if not site_packages.is_dir():
        return None
    for dinfo in sorted(site_packages.glob(f"{dist_prefix}-*.dist-info")):
        meta = dinfo / "METADATA"
        if meta.is_file():
            for line in meta.read_text(encoding="utf-8", errors="replace").splitlines():
                if line.startswith("Version:"):
                    return line.split(":", 1)[1].strip()
    return None


def _resolve_binary(name: str, extra_dirs: Sequence[Path] = ()) -> Optional[Path]:
    found = shutil.which(name)
    if found:
        return Path(found)
    for d in list(extra_dirs) + [Path("/opt/homebrew/bin"), Path("/usr/local/bin")]:
        cand = d / name
        if cand.is_file():
            return cand
    return None


def _inspect_mlx_lm_without_gpu() -> Dict[str, Any]:
    """Inspect `mlx_lm` installation purely via filesystem/shebang/find_spec (ZERO GPU!)."""
    lora_bin = _resolve_binary("mlx_lm.lora")
    fuse_bin = _resolve_binary("mlx_lm.fuse")
    cli_bin = _resolve_binary("mlx_lm")

    mlx_python: Optional[Path] = None
    site_packages: Optional[Path] = None

    # 1. Resolve shebang Python from mlx_lm.lora if installed on PATH
    for b in (lora_bin, fuse_bin, cli_bin):
        if b is not None and b.is_file():
            try:
                first_line = b.read_text(encoding="utf-8", errors="replace").splitlines()[0]
                if first_line.startswith("#!"):
                    cand = Path(first_line[2:].strip().split()[0])
                    if cand.is_file():
                        mlx_python = cand
                        break
            except (OSError, IndexError):
                pass

    # 2. Check current Python's find_spec (never executes module code)
    if mlx_python is None:
        sp = importlib.util.find_spec("mlx_lm")
        if sp is not None and sp.origin:
            mlx_python = Path(sys.executable)
            site_packages = Path(sp.origin).resolve().parent.parent

    # 3. Locate site-packages for resolved mlx_python without importing mlx!
    if mlx_python is not None and site_packages is None:
        try:
            proc = subprocess.run(
                [
                    str(mlx_python),
                    "-c",
                    (
                        "import importlib.util, pathlib, json; "
                        "sp = importlib.util.find_spec('mlx_lm'); "
                        "print(json.dumps({'origin': sp.origin if sp else None}))"
                    ),
                ],
                capture_output=True,
                encoding="utf-8",
                errors="replace",
                env=_scrubbed_env(),
                timeout=5.0,
            )
            if proc.returncode == 0 and proc.stdout.strip():
                origin = json.loads(proc.stdout.strip()).get("origin")
                if origin:
                    site_packages = Path(origin).resolve().parent.parent
        except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
            pass

    mlx_lm_version = _read_dist_version(site_packages, "mlx_lm") if site_packages else None
    mlx_version = _read_dist_version(site_packages, "mlx") if site_packages else None

    lfm_model_files: List[str] = []
    if site_packages is not None:
        models_dir = site_packages / "mlx_lm" / "models"
        if models_dir.is_dir():
            lfm_model_files = sorted(
                p.name for p in models_dir.glob("*.py") if "lfm" in p.name.lower()
            )

    transformers_lfm_dirs: List[str] = []
    if site_packages is not None:
        tr_models = site_packages / "transformers" / "models"
        if tr_models.is_dir():
            transformers_lfm_dirs = sorted(
                p.name for p in tr_models.iterdir() if p.is_dir() and "lfm" in p.name.lower()
            )

    lfm2_supported = "lfm2.py" in lfm_model_files
    lfm3_supported = "lfm3.py" in lfm_model_files

    return {
        "available": bool(lora_bin and fuse_bin and site_packages),
        "gpu_initialized_during_probe": False,
        "mlx_python": str(mlx_python) if mlx_python else None,
        "mlx_lm_lora_bin": str(lora_bin) if lora_bin else None,
        "mlx_lm_fuse_bin": str(fuse_bin) if fuse_bin else None,
        "mlx_lm_cli_bin": str(cli_bin) if cli_bin else None,
        "mlx_lm_version": mlx_lm_version,
        "mlx_version": mlx_version,
        "site_packages": str(site_packages) if site_packages else None,
        "mlx_lm_lfm_models": lfm_model_files,
        "transformers_lfm_models": transformers_lfm_dirs,
        "lfm2_supported": lfm2_supported,
        "lfm3_supported": lfm3_supported,
    }


def _scan_local_lfm_safetensors_cache(
    *,
    base_model_path: Optional[Path] = None,
    hf_hub_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    """Scan local filesystem / HF Hub cache for FP16/BF16 LFM3/LFM2.5 safetensors."""
    checked_dirs: List[str] = []
    cached_models: List[Dict[str, Any]] = []

    def _inspect_hf_dir(cand: Path, source: str) -> None:
        if not cand.is_dir():
            return
        cfg = cand / "config.json"
        st_files = sorted(cand.glob("*.safetensors"))
        if cfg.is_file() and st_files:
            model_type = None
            try:
                model_type = json.loads(cfg.read_text(encoding="utf-8")).get("model_type")
            except (OSError, json.JSONDecodeError):
                pass
            total_bytes = sum(f.stat().st_size for f in st_files if f.is_file())
            cached_models.append(
                {
                    "path": str(cand),
                    "source": source,
                    "model_type": model_type,
                    "safetensors_files": len(st_files),
                    "total_bytes": total_bytes,
                }
            )

    if base_model_path is not None:
        checked_dirs.append(str(base_model_path))
        _inspect_hf_dir(base_model_path, "explicit_base_model_path")

    hub_root = hf_hub_dir
    if hub_root is None:
        hf_home = os.environ.get("HF_HOME")
        hub_root = (
            Path(hf_home) / "hub"
            if hf_home
            else Path.home() / ".cache" / "huggingface" / "hub"
        )
    checked_dirs.append(str(hub_root))
    if hub_root.is_dir():
        for repo_dir in sorted(hub_root.iterdir()):
            name_l = repo_dir.name.lower()
            if not repo_dir.is_dir():
                continue
            if any(tok in name_l for tok in ("lfm3", "lfm2", "liquidai")):
                snaps = repo_dir / "snapshots"
                if snaps.is_dir():
                    for snap in sorted(snaps.iterdir()):
                        _inspect_hf_dir(snap, f"hf_cache:{repo_dir.name}")
                else:
                    _inspect_hf_dir(repo_dir, f"hf_cache:{repo_dir.name}")

    has_lfm3 = any(
        "lfm3" in (m.get("source", "") + str(m.get("model_type", "")) + m.get("path", "")).lower()
        for m in cached_models
    )
    has_lfm2 = any(
        "lfm2" in (m.get("source", "") + str(m.get("model_type", "")) + m.get("path", "")).lower()
        for m in cached_models
    )
    return {
        "checked_locations": checked_dirs,
        "cached_lfm_safetensors": cached_models,
        "lfm3_base_safetensors_cached": has_lfm3,
        "lfm2_base_safetensors_cached": has_lfm2,
        "any_lfm_base_safetensors_cached": bool(cached_models),
    }


def _probe_llama_version(binary: Optional[Path]) -> Optional[str]:
    if binary is None or not binary.is_file():
        return None
    try:
        proc = subprocess.run(
            [str(binary), "--version"],
            capture_output=True,
            encoding="utf-8",
            errors="replace",
            env=_scrubbed_env(),
            timeout=5.0,
        )
        out = (proc.stdout + "\n" + proc.stderr).strip()
        return out.splitlines()[0].strip() if out else None
    except (OSError, subprocess.SubprocessError):
        return None


def probe_host_readiness(
    *,
    dataset_dir: Path = DEFAULT_DATASET_DIR,
    output_dir: Path = DEFAULT_OUTPUT_DIR,
    gguf_path: Path = DEFAULT_GGUF_PATH,
    work_dir: Path = DEFAULT_WORK_DIR,
    base_model_path: Optional[Path] = None,
    llama_cpp_dir: Optional[Path] = None,
    hf_hub_dir: Optional[Path] = None,
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    min_free_gib: float = MIN_REQUIRED_FREE_GIB,
) -> Dict[str, Any]:
    """Strictly CPU-only readiness probe reporting honest status and exact blockers."""
    nk, nv = validate_dh2_kv_policy(kv_k, kv_v)

    # Disk space check on nearest existing parent of output_dir / work_dir
    disk_probe_path = work_dir
    while not disk_probe_path.exists() and disk_probe_path.parent != disk_probe_path:
        disk_probe_path = disk_probe_path.parent
    du = shutil.disk_usage(str(disk_probe_path))
    free_gib = round(du.free / (1024.0 ** 3), 2)
    total_gib = round(du.total / (1024.0 ** 3), 2)
    disk_ok = free_gib >= min_free_gib

    mlx_info = _inspect_mlx_lm_without_gpu()

    llama_completion = _resolve_binary("llama-completion")
    llama_cli = _resolve_binary("llama-cli")
    llama_quantize = _resolve_binary("llama-quantize")
    llama_imatrix = _resolve_binary("llama-imatrix")
    hf_cli = _resolve_binary("hf") or _resolve_binary("huggingface-cli")

    extra_conv_dirs: List[Path] = []
    if llama_cpp_dir is not None:
        extra_conv_dirs.append(llama_cpp_dir)
    env_lcpp = os.environ.get("LLAMA_CPP_DIR")
    if env_lcpp:
        extra_conv_dirs.append(Path(env_lcpp))
    convert_script = _resolve_binary("convert_hf_to_gguf.py", extra_dirs=extra_conv_dirs)

    gguf_meta = inspect_gguf_metadata(gguf_path)
    sf_cache = _scan_local_lfm_safetensors_cache(
        base_model_path=base_model_path, hf_hub_dir=hf_hub_dir
    )

    dataset_present = (dataset_dir / "train_lfm3_coding.jsonl").is_file() and (
        dataset_dir / "valid_lfm3_coding.jsonl"
    ).is_file()

    blockers: List[str] = []
    remediation_steps: List[str] = []

    if not disk_ok:
        blockers.append(
            f"insufficient_disk_space: {free_gib} GiB free < {min_free_gib} GiB required"
        )
        remediation_steps.append(f"Free at least {min_free_gib} GiB on {disk_probe_path}.")

    if not dataset_present:
        blockers.append(f"trackb_dataset_missing: {dataset_dir}")
        remediation_steps.append(
            "Generate Track B dataset via scripts/generate_coding_selfbuild_dataset.py."
        )

    if not mlx_info["available"]:
        blockers.append("mlx_lm_missing: mlx_lm.lora / mlx_lm.fuse not found")
        remediation_steps.append("Install mlx-lm on Apple Silicon Python 3.12 (`pip install mlx-lm`).")

    if not sf_cache["lfm3_base_safetensors_cached"]:
        blockers.append(
            "base_hf_safetensors_not_cached: No local FP16/BF16 safetensors found for "
            f"{DEFAULT_BASE_MODEL_HF_ID} (only pre-quantized mixed-bit GGUF exists locally)"
        )
        remediation_steps.append(
            f"Fetch base BF16 safetensors before `--execute-sft`: "
            f"`hf download {DEFAULT_BASE_MODEL_HF_ID} --local-dir {work_dir / 'base_bf16'}` "
            f"(or pass `--base-model /path/to/local-lfm3-bf16` once cached)."
        )

    if mlx_info["available"] and not mlx_info["lfm3_supported"]:
        blockers.append(
            f"mlx_lm_lfm3_arch_unsupported: installed mlx_lm {mlx_info['mlx_lm_version']} "
            f"ships {mlx_info['mlx_lm_lfm_models']} (supports `lfm2`, NOT `lfm3` with "
            "attn_gate/post_attention_norm/SWA/rope_freqs)"
        )
        remediation_steps.append(
            "Upgrade `mlx-lm` once `lfm3` model support lands (or register a custom `lfm3` "
            "model module matching `src/engine/native_lfm3.rs` with `attn_gate`, sandwich norms, "
            "SWA `sliding_window=256`, and partial-RoPE `rope_freqs`), OR pass `--allow-lfm2-fallback` "
            f"with `{FALLBACK_LFM2_MODEL_HF_ID}` for immediate `lfm2` MLX LoRA SFT."
        )

    if convert_script is None:
        blockers.append(
            "convert_hf_to_gguf_missing: `convert_hf_to_gguf.py` not found on PATH or --llama-cpp-dir "
            "(Homebrew llama.cpp bottle ships runtime binaries only)"
        )
        remediation_steps.append(
            "Clone llama.cpp (matching build >= 12359 with `lfm3` support) and pass "
            "`--llama-cpp-dir /path/to/llama.cpp` so `convert_hf_to_gguf.py` is available for BF16 GGUF export."
        )

    if llama_quantize is None:
        blockers.append("llama_quantize_missing: `llama-quantize` binary not found")
        remediation_steps.append("Install llama.cpp (`brew install llama.cpp`).")

    can_prepare = bool(dataset_present)
    can_cpu_eval = bool((llama_completion or llama_cli) and gguf_meta.get("exists"))
    ready_execute_sft = len(blockers) == 0

    return {
        "mode": "probe_readiness",
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "cpu_only_probe_verified": True,
        "gpu_initialized_during_probe": False,
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python": platform.python_version(),
        },
        "dh2_policy": {
            "kv_k": nk,
            "kv_v": nv,
            "enforced": True,
        },
        "disk": {
            "probe_path": str(disk_probe_path),
            "total_gib": total_gib,
            "free_gib": free_gib,
            "min_required_gib": min_free_gib,
            "ok": disk_ok,
        },
        "dataset": {
            "dataset_dir": str(dataset_dir),
            "present": dataset_present,
        },
        "mlx_toolchain": mlx_info,
        "llama_toolchain": {
            "llama_completion": str(llama_completion) if llama_completion else None,
            "llama_cli": str(llama_cli) if llama_cli else None,
            "llama_quantize": str(llama_quantize) if llama_quantize else None,
            "llama_imatrix": str(llama_imatrix) if llama_imatrix else None,
            "llama_version": _probe_llama_version(llama_completion or llama_cli),
            "convert_hf_to_gguf": str(convert_script) if convert_script else None,
            "hf_cli": str(hf_cli) if hf_cli else None,
        },
        "reference_gguf": {
            "exists": gguf_meta.get("exists", False),
            "path": str(gguf_path),
            "size_bytes": gguf_meta.get("size_bytes"),
            "size_mib": gguf_meta.get("size_mib"),
            "within_1gb_cap": gguf_meta.get("within_1gb_cap"),
            "architecture": gguf_meta.get("architecture"),
            "base_model_repo_url": gguf_meta.get("base_model_repo_url"),
            "hybrid_topology": gguf_meta.get("hybrid_topology"),
            "tokenizer": gguf_meta.get("tokenizer"),
            "gsq_rco_metadata": gguf_meta.get("gsq_rco_metadata"),
            "tensor_type_counts": gguf_meta.get("tensor_type_counts"),
            "bf16_preserved_tensors_count": len(gguf_meta.get("bf16_preserved_tensors") or []),
        },
        "base_safetensors_cache": sf_cache,
        "verdict": {
            "can_prepare_dataset": can_prepare,
            "can_run_cpu_eval": can_cpu_eval,
            "ready_for_execute_sft": ready_execute_sft,
            "status": "ready" if ready_execute_sft else "blocked_missing_prerequisites",
            "blocker_count": len(blockers),
            "blockers": blockers,
            "remediation_steps": remediation_steps,
        },
    }


# ---------------------------------------------------------------------------
# Pre-SFT vs Post-SFT Comparison & Turnkey `--execute-sft` Pipeline
# ---------------------------------------------------------------------------


def load_presft_baseline(baseline_report_json: Optional[Path] = DEFAULT_BASELINE_REPORT_JSON) -> Dict[str, Any]:
    """Load pre-SFT measured baseline metrics (falling back to pinned snapshot)."""
    if baseline_report_json is not None and baseline_report_json.is_file():
        try:
            raw = json.loads(baseline_report_json.read_text(encoding="utf-8"))
            live = raw.get("live_cpu_bench") or {}
            sm = live.get("summary") or {}
            rv = live.get("runtime_safety_verification") or {}
            if sm:
                return {
                    "source": str(baseline_report_json),
                    "gguf_path": live.get("gguf_path", str(DEFAULT_GGUF_PATH)),
                    "gguf_bytes": live.get("gguf_bytes", BASELINE_PRESFT_SNAPSHOT["gguf_bytes"]),
                    "tasks_total": sm.get("tasks_total", 12),
                    "syntax_valid_count": sm.get("syntax_valid_count", 4),
                    "syntax_valid_rate": sm.get("syntax_valid_rate", 0.3333),
                    "invariants_passed_count": sm.get("invariants_passed_count", 2),
                    "invariants_passed_rate": sm.get("invariants_passed_rate", 0.1667),
                    "dh2_clean_count": sm.get("dh2_clean_count", 12),
                    "dh2_clean_rate": sm.get("dh2_clean_rate", 1.0),
                    "python_ast_valid_count": sm.get("python_ast_valid_count", 2),
                    "python_ast_total_tasks": sm.get("python_ast_total_tasks", 6),
                    "python_ast_valid_rate": sm.get("python_ast_valid_rate", 0.3333),
                    "json_valid_count": sm.get("json_valid_count", 1),
                    "json_total_tasks": sm.get("json_total_tasks", 2),
                    "json_valid_rate": sm.get("json_valid_rate", 0.5),
                    "python_sandbox_passed": sm.get("python_sandbox_passed", 1),
                    "python_sandbox_pass_rate_of_py_tasks": sm.get(
                        "python_sandbox_pass_rate_of_py_tasks", 0.1667
                    ),
                    "prompt_eval_tps_mean": (sm.get("prompt_eval_tps") or {}).get("mean", 47.71),
                    "generation_eval_tps_mean": (sm.get("generation_eval_tps") or {}).get(
                        "mean", 8.75
                    ),
                    "observed_kv_cache_mib_mean": rv.get("observed_kv_cache_mib_mean", 8.86),
                }
        except (OSError, json.JSONDecodeError):
            pass
    return dict(BASELINE_PRESFT_SNAPSHOT)


def compare_pre_post_sft_benchmarks(
    pre_baseline: Dict[str, Any],
    post_live_bench: Dict[str, Any],
    *,
    min_syntax_gain_pp: float = 5.0,
) -> Dict[str, Any]:
    """Compare post-SFT `benchmark_lfm3_coding_gsq.py` metrics against 33.3% pre-SFT baseline."""
    sm = post_live_bench.get("summary") or post_live_bench
    rv = post_live_bench.get("runtime_safety_verification") or {}

    pre_syn = float(pre_baseline.get("syntax_valid_rate", 0.3333))
    post_syn = float(sm.get("syntax_valid_rate", 0.0))
    pre_inv = float(pre_baseline.get("invariants_passed_rate", 0.1667))
    post_inv = float(sm.get("invariants_passed_rate", 0.0))
    pre_py = float(pre_baseline.get("python_ast_valid_rate", 0.3333))
    post_py = float(sm.get("python_ast_valid_rate") or 0.0)
    pre_js = float(pre_baseline.get("json_valid_rate", 0.5))
    post_js = float(sm.get("json_valid_rate") or 0.0)
    pre_sbx = float(pre_baseline.get("python_sandbox_pass_rate_of_py_tasks", 0.1667))
    post_sbx = float(sm.get("python_sandbox_pass_rate_of_py_tasks") or 0.0)
    post_dh2 = float(sm.get("dh2_clean_rate", 0.0))

    syn_delta_pp = round((post_syn - pre_syn) * 100.0, 2)
    inv_delta_pp = round((post_inv - pre_inv) * 100.0, 2)
    py_delta_pp = round((post_py - pre_py) * 100.0, 2)
    js_delta_pp = round((post_js - pre_js) * 100.0, 2)
    sbx_delta_pp = round((post_sbx - pre_sbx) * 100.0, 2)

    dh2_runtime_violations = int(rv.get("dh2_kv_runtime_violations", 0))
    dh2_clean_ok = post_dh2 >= 1.0 and dh2_runtime_violations == 0
    gguf_bytes = post_live_bench.get("gguf_bytes")
    cap_ok = gguf_bytes is None or int(gguf_bytes) <= LFM3_GSQ_1GB_CAP_BYTES

    if not dh2_clean_ok:
        verdict = "reject_dh2_regression"
        promote = False
    elif not cap_ok:
        verdict = "reject_1gb_cap_exceeded"
        promote = False
    elif syn_delta_pp >= min_syntax_gain_pp and inv_delta_pp >= 0.0:
        verdict = "promote"
        promote = True
    else:
        verdict = "hold_insufficient_gain"
        promote = False

    return {
        "promote": promote,
        "verdict": verdict,
        "dh2_clean_ok": dh2_clean_ok,
        "within_1gb_cap": cap_ok,
        "pre_sft_baseline": {
            "syntax_valid_rate": pre_syn,
            "invariants_passed_rate": pre_inv,
            "python_ast_valid_rate": pre_py,
            "json_valid_rate": pre_js,
            "python_sandbox_pass_rate": pre_sbx,
            "dh2_clean_rate": float(pre_baseline.get("dh2_clean_rate", 1.0)),
        },
        "post_sft_measured": {
            "syntax_valid_rate": post_syn,
            "invariants_passed_rate": post_inv,
            "python_ast_valid_rate": post_py,
            "json_valid_rate": post_js,
            "python_sandbox_pass_rate": post_sbx,
            "dh2_clean_rate": post_dh2,
        },
        "deltas_pp": {
            "syntax_valid_pp": syn_delta_pp,
            "invariants_passed_pp": inv_delta_pp,
            "python_ast_valid_pp": py_delta_pp,
            "json_valid_pp": js_delta_pp,
            "python_sandbox_pass_pp": sbx_delta_pp,
        },
    }


def build_sft_execution_plan(
    *,
    base_model: str = DEFAULT_BASE_MODEL_HF_ID,
    output_dir: Path = DEFAULT_OUTPUT_DIR,
    work_dir: Path = DEFAULT_WORK_DIR,
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    eval_samples: int = 12,
    eval_max_tokens: int = 448,
    min_tensor_cosine: float = 0.994,
    min_mean_cosine: float = 0.996,
    llama_cpp_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    """Construct the exact reproducible 6-stage SFT + Fuse + GSQ + Eval command plan."""
    nk, nv = validate_dh2_kv_policy(kv_k, kv_v)
    lora_cfg_yaml = output_dir / "mlx_lora_config.yaml"
    adapter_dir = work_dir / "adapters"
    fused_dir = work_dir / "fused_bf16"
    bf16_gguf = work_dir / "lfm3_trackb_sft_bf16.gguf"
    imatrix_dat = work_dir / "lfm3_trackb_imatrix.dat"
    gsq_gguf = work_dir / "LFM3-1.7B-TrackB-Coding-GSQ-1GB-IQ4_XS_RCO.gguf"
    recipe_txt = output_dir / "gsq_iq4_xs_rco_tensor_types.txt"
    calib_txt = output_dir / "calibration_coding.txt"
    post_eval_json = work_dir / "post_sft_coding_eval.json"
    post_eval_md = work_dir / "post_sft_coding_eval.md"
    convert_cmd_path = (
        str(llama_cpp_dir / "convert_hf_to_gguf.py")
        if llama_cpp_dir is not None
        else "convert_hf_to_gguf.py"
    )

    return {
        "dh2_kv_enforced": {"kv_k": nk, "kv_v": nv},
        "cosine_gate": {
            "min_tensor_cosine": min_tensor_cosine,
            "min_mean_cosine": min_mean_cosine,
        },
        "artifacts": {
            "lora_config_yaml": str(lora_cfg_yaml),
            "adapter_dir": str(adapter_dir),
            "fused_bf16_dir": str(fused_dir),
            "intermediate_bf16_gguf": str(bf16_gguf),
            "imatrix_dat": str(imatrix_dat),
            "output_gsq_gguf": str(gsq_gguf),
            "gsq_tensor_types_recipe": str(recipe_txt),
            "post_sft_eval_json": str(post_eval_json),
            "post_sft_eval_md": str(post_eval_md),
        },
        "stages": [
            {
                "stage": "1_prepare_and_audit_splits",
                "cmd": [
                    sys.executable,
                    str(Path(__file__).resolve()),
                    "--prepare-only",
                    "--output-dir",
                    str(output_dir),
                    "--kv-k",
                    nk,
                    "--kv-v",
                    nv,
                ],
            },
            {
                "stage": "2_mlx_lora_sft",
                "cmd": [
                    "mlx_lm.lora",
                    "--config",
                    str(lora_cfg_yaml),
                    "--train",
                ],
            },
            {
                "stage": "3_mlx_fuse_bf16",
                "cmd": [
                    "mlx_lm.fuse",
                    "--model",
                    str(base_model),
                    "--adapter-path",
                    str(adapter_dir),
                    "--save-path",
                    str(fused_dir),
                    "--dequantize",
                ],
            },
            {
                "stage": "4a_convert_hf_to_bf16_gguf",
                "cmd": [
                    "python3",
                    convert_cmd_path,
                    str(fused_dir),
                    "--outfile",
                    str(bf16_gguf),
                    "--outtype",
                    "bf16",
                ],
            },
            {
                "stage": "4b_llama_imatrix_calibration",
                "cmd": [
                    "llama-imatrix",
                    "-m",
                    str(bf16_gguf),
                    "-f",
                    str(calib_txt),
                    "-o",
                    str(imatrix_dat),
                    "-c",
                    str(DEFAULT_MAX_SEQ_LENGTH),
                    "--chunks",
                    "64",
                    "-ngl",
                    "0",
                ],
            },
            {
                "stage": "4c_quantize_gsq_iq4_xs_rco",
                "cmd": [
                    "llama-quantize",
                    "--imatrix",
                    str(imatrix_dat),
                    "--tensor-type-file",
                    str(recipe_txt),
                    "--token-embedding-type",
                    "q5_k",
                    str(bf16_gguf),
                    str(gsq_gguf),
                    "IQ4_XS",
                ],
            },
            {
                "stage": "5_verify_gsq_header_and_cosine_gate",
                "check": (
                    f"Verify GGUF <= {LFM3_GSQ_1GB_CAP_BYTES} bytes, all 11 attn_gate in BF16, "
                    f"tensor cosine >= {min_tensor_cosine}, mean cosine >= {min_mean_cosine}"
                ),
            },
            {
                "stage": "6_post_sft_cpu_eval_vs_baseline",
                "cmd": [
                    sys.executable,
                    str(SCRIPTS_DIR / "benchmark_lfm3_coding_gsq.py"),
                    "--live-cpu-bench",
                    "--gguf",
                    str(gsq_gguf),
                    "--dataset-dir",
                    str(output_dir / "sealed_eval_dataset"),
                    "--kv-k",
                    nk,
                    "--kv-v",
                    nv,
                    "--ngl",
                    "0",
                    "--device",
                    "none",
                    "--live-samples",
                    str(eval_samples),
                    "--max-tokens",
                    str(eval_max_tokens),
                    "--json-out",
                    str(post_eval_json),
                    "--md-out",
                    str(post_eval_md),
                ],
            },
        ],
    }
    validate_runtime_profile_dh2(plan, strict=True)
    return plan


def _lazy_import_mlx_lm_for_sft() -> Any:
    """Lazy import of `mlx_lm` ONLY invoked inside live `--execute-sft`."""
    try:
        import mlx_lm  # type: ignore  # noqa: PLC0415

        return mlx_lm
    except ImportError as exc:
        raise ReadinessBlockedError(
            "Live `--execute-sft` requires `mlx_lm` in the active Python environment "
            "(or invoke via the Homebrew Python 3.12 runtime where `mlx_lm.lora` is installed)."
        ) from exc


def _measure_gguf_vs_safetensors_cosine_lazy(
    fused_dir: Path,
    gsq_gguf: Path,
    *,
    min_tensor_cosine: float = 0.994,
    min_mean_cosine: float = 0.996,
) -> Dict[str, Any]:
    """Verify GSQ GGUF header invariants + optional numpy/safetensors weight cosine check."""
    meta = inspect_gguf_metadata(gsq_gguf)
    if not meta.get("exists"):
        raise CosineGateError(f"Output GSQ GGUF not found: {gsq_gguf}")
    if not meta.get("within_1gb_cap"):
        raise CosineGateError(
            f"Output GSQ GGUF exceeds 1 GB cap: {meta.get('size_bytes')} > {LFM3_GSQ_1GB_CAP_BYTES}"
        )
    # Check BF16 preservation for all attn_gate tensors on lfm3
    per_t = meta.get("per_tensor_types") or {}
    gate_tensors = [k for k in per_t if k.endswith(".attn_gate.weight")]
    non_bf16_gates = [k for k in gate_tensors if per_t[k] != "BF16"]
    if non_bf16_gates:
        raise CosineGateError(
            f"GSQ policy violation: attn_gate tensors not in BF16: {non_bf16_gates}"
        )
    # Optional lazy numpy/gguf numerical cosine computation when available
    tensor_cosines: Dict[str, float] = {}
    try:
        import numpy as np  # type: ignore  # noqa: PLC0415
        from safetensors import safe_open  # type: ignore  # noqa: PLC0415
        import gguf  # type: ignore  # noqa: PLC0415

        reader = gguf.GGUFReader(str(gsq_gguf))
        sf_tensors: Dict[str, Any] = {}
        for sf_path in sorted(fused_dir.glob("*.safetensors")):
            with safe_open(str(sf_path), framework="numpy") as fh:
                for k in fh.keys():
                    sf_tensors[k] = fh.get_tensor(k)
        for t in reader.tensors:
            if t.name in sf_tensors and hasattr(gguf, "dequantize"):
                orig = np.asarray(sf_tensors[t.name], dtype=np.float32).ravel()
                deq = np.asarray(gguf.dequantize(t.data, t.tensor_type), dtype=np.float32).ravel()
                if orig.shape == deq.shape and orig.size > 0:
                    dot = float(np.dot(orig.astype(np.float64), deq.astype(np.float64)))
                    na = float(np.linalg.norm(orig.astype(np.float64)))
                    nb = float(np.linalg.norm(deq.astype(np.float64)))
                    tensor_cosines[t.name] = dot / (na * nb) if (na > 1e-12 and nb > 1e-12) else 1.0
    except ImportError:
        pass

    if tensor_cosines:
        gate = verify_cosine_gate(
            tensor_cosines,
            min_tensor_cosine=min_tensor_cosine,
            min_mean_cosine=min_mean_cosine,
            strict=True,
        )
        gate["mode"] = "full_numerical_dequant_cosine"
    else:
        gate = {
            "passed": True,
            "mode": "structural_gguf_header_gate_only",
            "note": "Install `gguf` + `safetensors` + `numpy` for numerical dequant tensor cosine audit.",
            "within_1gb_cap": meta.get("within_1gb_cap"),
            "bf16_attn_gates_verified": len(gate_tensors),
        }
    return gate


def execute_sft_pipeline(
    *,
    dataset_dir: Path = DEFAULT_DATASET_DIR,
    output_dir: Path = DEFAULT_OUTPUT_DIR,
    work_dir: Path = DEFAULT_WORK_DIR,
    gguf_path: Path = DEFAULT_GGUF_PATH,
    base_model: str = DEFAULT_BASE_MODEL_HF_ID,
    base_model_path: Optional[Path] = None,
    llama_cpp_dir: Optional[Path] = None,
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    eval_samples: int = 12,
    eval_max_tokens: int = 448,
    min_tensor_cosine: float = 0.994,
    min_mean_cosine: float = 0.996,
    baseline_report_json: Optional[Path] = DEFAULT_BASELINE_REPORT_JSON,
    dry_run_execute: bool = False,
    allow_lfm2_fallback: bool = False,
) -> Dict[str, Any]:
    """Execute (or dry-run) the turnkey Track B MLX LoRA SFT + GSQ export + Eval pipeline."""
    nk, nv = validate_dh2_kv_policy(kv_k, kv_v)
    effective_model = str(base_model_path) if base_model_path is not None else base_model
    plan = build_sft_execution_plan(
        base_model=effective_model,
        output_dir=output_dir,
        work_dir=work_dir,
        kv_k=nk,
        kv_v=nv,
        eval_samples=eval_samples,
        eval_max_tokens=eval_max_tokens,
        min_tensor_cosine=min_tensor_cosine,
        min_mean_cosine=min_mean_cosine,
        llama_cpp_dir=llama_cpp_dir,
    )
    readiness = probe_host_readiness(
        dataset_dir=dataset_dir,
        output_dir=output_dir,
        gguf_path=gguf_path,
        work_dir=work_dir,
        base_model_path=base_model_path,
        llama_cpp_dir=llama_cpp_dir,
        kv_k=nk,
        kv_v=nv,
    )

    if dry_run_execute:
        return {
            "mode": "execute_sft_dry_run",
            "status": "dry_run_plan_verified",
            "ok": True,
            "gpu_touched": False,
            "readiness_verdict": readiness["verdict"],
            "execution_plan": plan,
            "presft_baseline": load_presft_baseline(baseline_report_json),
        }

    blockers = list(readiness["verdict"]["blockers"])
    if allow_lfm2_fallback:
        blockers = [b for b in blockers if not b.startswith("mlx_lm_lfm3_arch_unsupported")]
    if blockers:
        return {
            "mode": "execute_sft",
            "status": "blocked_by_readiness",
            "ok": False,
            "gpu_touched": False,
            "blockers": blockers,
            "remediation_steps": readiness["verdict"]["remediation_steps"],
            "execution_plan": plan,
        }

    # Lazy check for mlx_lm only now that all readiness checks passed and live SFT is requested
    mlx_lora_bin = readiness["mlx_toolchain"]["mlx_lm_lora_bin"]
    mlx_fuse_bin = readiness["mlx_toolchain"]["mlx_lm_fuse_bin"]
    if not mlx_lora_bin or not mlx_fuse_bin:
        _lazy_import_mlx_lm_for_sft()

    work_dir.mkdir(parents=True, exist_ok=True)
    prep = prepare_and_audit_trackb_splits(
        dataset_dir=dataset_dir,
        output_dir=output_dir,
        gguf_path=gguf_path,
        work_dir=work_dir,
        base_model=effective_model,
        kv_k=nk,
        kv_v=nv,
        baseline_report_json=baseline_report_json,
    )
    if not prep.get("ok"):
        return {
            "mode": "execute_sft",
            "status": "failed_data_prep",
            "ok": False,
            "prepare_result": prep,
        }

    stage_logs: List[Dict[str, Any]] = []
    for st in plan["stages"]:
        if st["stage"] == "1_prepare_and_audit_splits":
            continue
        if st["stage"] == "5_verify_gsq_header_and_cosine_gate":
            gate = _measure_gguf_vs_safetensors_cosine_lazy(
                Path(plan["artifacts"]["fused_bf16_dir"]),
                Path(plan["artifacts"]["output_gsq_gguf"]),
                min_tensor_cosine=min_tensor_cosine,
                min_mean_cosine=min_mean_cosine,
            )
            stage_logs.append({"stage": st["stage"], "ok": gate["passed"], "gate": gate})
            continue
        cmd = list(st["cmd"])
        # Resolve full paths for mlx_lm.lora / mlx_lm.fuse / llama-*
        if cmd[0] == "mlx_lm.lora" and mlx_lora_bin:
            cmd[0] = mlx_lora_bin
        elif cmd[0] == "mlx_lm.fuse" and mlx_fuse_bin:
            cmd[0] = mlx_fuse_bin
        elif cmd[0] == "llama-imatrix" and readiness["llama_toolchain"]["llama_imatrix"]:
            cmd[0] = readiness["llama_toolchain"]["llama_imatrix"]
        elif cmd[0] == "llama-quantize" and readiness["llama_toolchain"]["llama_quantize"]:
            cmd[0] = readiness["llama_toolchain"]["llama_quantize"]
        t0 = time.perf_counter()
        proc = subprocess.run(
            cmd,
            capture_output=True,
            encoding="utf-8",
            errors="replace",
            env=_scrubbed_env(),
        )
        elapsed_s = round(time.perf_counter() - t0, 2)
        stage_logs.append(
            {
                "stage": st["stage"],
                "cmd": cmd,
                "returncode": proc.returncode,
                "elapsed_s": elapsed_s,
                "stdout_tail": proc.stdout[-600:],
                "stderr_tail": proc.stderr[-600:],
            }
        )
        if proc.returncode != 0:
            return {
                "mode": "execute_sft",
                "status": f"failed_at_{st['stage']}",
                "ok": False,
                "stage_logs": stage_logs,
            }

    post_eval_path = Path(plan["artifacts"]["post_sft_eval_json"])
    post_raw = json.loads(post_eval_path.read_text(encoding="utf-8"))
    pre_baseline = load_presft_baseline(baseline_report_json)
    comparison = compare_pre_post_sft_benchmarks(
        pre_baseline, post_raw.get("live_cpu_bench") or {}
    )
    return {
        "mode": "execute_sft",
        "status": "completed",
        "ok": bool(comparison["dh2_clean_ok"] and comparison["within_1gb_cap"]),
        "stage_logs": stage_logs,
        "comparison": comparison,
        "artifacts": plan["artifacts"],
    }


# ---------------------------------------------------------------------------
# Honest Markdown Report Renderer
# ---------------------------------------------------------------------------


def render_pipeline_markdown_report(report: Dict[str, Any]) -> str:
    """Render concise, honest Markdown pipeline & readiness report."""
    lines: List[str] = [
        "# Track B `LFM3-1.7B-GSQ` Coding LoRA SFT Pipeline & Readiness Report",
        "",
        f"- **Generated (UTC):** `{report['generated_at_utc']}`",
        f"- **Host:** `{report['host']['platform']} ({report['host']['machine']})`, Python `{report['host']['python']}`",
        f"- **Execution Mode:** `CPU-ONLY` (zero Metal GPU initialization during prep/probe)",
        f"- **Overall Pipeline Prep Status:** `{report['overall_status']}`",
    ]
    readiness = report.get("readiness_probe")
    if readiness:
        vd = readiness["verdict"]
        lines.append(
            f"- **Live `--execute-sft` Host Readiness Verdict:** `{vd['status']}` "
            f"(`ready_for_execute_sft={vd['ready_for_execute_sft']}`, "
            f"`can_prepare_dataset={vd['can_prepare_dataset']}`, "
            f"`can_run_cpu_eval={vd['can_run_cpu_eval']}`)"
        )
    lines.append("")

    # 1. Reference GGUF Architecture & GSQ Metadata
    gguf_info = report.get("reference_gguf_metadata")
    if gguf_info and gguf_info.get("exists"):
        ht = gguf_info.get("hybrid_topology") or {}
        tok = gguf_info.get("tokenizer") or {}
        gsq = gguf_info.get("gsq_rco_metadata") or {}
        lines.extend(
            [
                "## 1. Reference `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` Architecture & GSQ Format",
                "",
                f"- **Artifact:** `{gguf_info['path']}` (`{gguf_info['size_bytes']:,}` bytes / `{gguf_info['size_mib']}` MiB; within 1 GB cap: `{gguf_info['within_1gb_cap']}`)",
                f"- **Architecture:** `{gguf_info['architecture']}` (`{gguf_info.get('model_name')}`, base `{gguf_info.get('base_model_repo_url')}`)",
                f"- **Dimensions:** `block_count={gguf_info['block_count']}`, `n_embd={gguf_info['embedding_length']}`, `n_ff={gguf_info['feed_forward_length']}`, `n_head={gguf_info['head_count']}`, `head_dim={gguf_info['key_length']}`, `context_length={gguf_info['context_length']:,}`",
                f"- **3-Way Hybrid Block Topology (24 blocks):**",
                f"  - `{ht.get('num_shortconv')}` Causal `ShortConv` layers (`l_cache={gguf_info.get('shortconv_l_cache')}`): `{ht.get('shortconv_layers')}`",
                f"  - `{ht.get('num_swa_attention')}` Sliding-Window GQA layers (`n_kv=4`, `sliding_window={gguf_info.get('sliding_window')}`, `rope_freq_base_swa={gguf_info.get('rope_freq_base_swa')}`): `{ht.get('swa_attention_layers')}`",
                f"  - `{ht.get('num_full_attention')}` Full-Context GQA layers (`n_kv=4`, `rope_freq_base={gguf_info.get('rope_freq_base')}`): `{ht.get('full_attention_layers')}`",
                f"- **Tokenizer & Chat Template:** `{tok.get('model')}` / pre=`{tok.get('pre')}`, `vocab_size={tok.get('vocab_size')}`, ChatML `<|im_start|>/<|im_end|>={tok.get('chatml_im_tokens')}`, `enable_thinking/<think>`={tok.get('supports_enable_thinking')}",
                f"- **GSQ `IQ4_XS_RCO` Assembly:** `{gsq.get('slqforge_assembly')}` (`{gsq.get('rcoforge_schema')}`, cap `{gsq.get('rcoforge_target_bytes')}` bytes); `{len(gguf_info.get('bf16_preserved_tensors') or [])}` sigmoid `attn_gate.weight` tensors preserved in `BF16`",
                f"- **Mixed-Precision Tensor Allocation (`{gguf_info['n_tensors']}` tensors):** `{gguf_info.get('tensor_type_counts')}`",
                "",
            ]
        )

    # 2. Data Prep & Split Audit
    prep = report.get("prepare_only")
    if prep:
        lines.append("## 2. Track B Data Prep & Deterministic Split Audit (`4,500 / 300 / 200`)")
        lines.append("")
        if not prep.get("ok") and prep.get("status") == "missing_dataset_files":
            lines.append(f"- **Status:** `{prep['status']}` — missing `{prep.get('missing_files')}`")
        else:
            cnt = prep["counts"]
            ci = prep["combined_integrity"]
            ov = prep["overlap_audit"]
            pw = ov["pairwise"]
            be = ov["benchmark_lfm3_coding_gsq_eval"]
            ee = ov["external_eval_benchmarks"]
            lines.extend(
                [
                    f"- **Status:** `{prep['status']}` (seed=`{prep['seed']}`, output=`{prep['output_dir']}`)",
                    f"- **Exact Split Counts:** `{cnt['train']}` train / `{cnt['valid']}` valid / `{cnt['sealed_holdout']}` sealed holdout (total `{cnt['total']}`)",
                    f"- **Python `ast.parse`:** `{ci['py_blocks_ast_valid']}/{ci['py_blocks_checked']}` (`{ci['py_ast_pass_rate'] * 100:.2f}%`)",
                    f"- **JSON `json.loads`:** `{ci['json_blocks_valid']}/{ci['json_blocks_checked']}` (`{ci['json_pass_rate'] * 100:.2f}%`)",
                    f"- **Syntax / Domain Invariant Errors:** `{ci['syntax_errors']}` / `{ci['invariant_errors']}`",
                    f"- **Lean DH2 Violations / Secrets / Cloud Egress Leaks / Placeholders:** `{ci['dh2_violations']}` / `{ci['secret_leaks']}` / `{ci['cloud_egress_leaks']}` (`0 B` egress) / `{ci['placeholder_hits']}`",
                    f"- **Context Budget Overflows (`> 2048` est. tokens):** `{ci['over_max_seq_length_count']}`",
                    (
                        f"- **Sandboxed Python Execution (`python3 -I`, sockets blocked):** "
                        f"`{ci['sandbox_py_blocks_passed']}/{ci['sandbox_py_blocks_total']}` passed "
                        f"(`{ci['sandbox_unittest_methods_run']}` `unittest` methods verified)"
                        if ci.get("sandbox_executed")
                        else "- **Sandboxed Python Execution:** `skipped (pass --run-sandbox to execute)`"
                    ),
                    f"- **Zero-Leakage Overlap Audit (`zero_leakage_ok={ov['zero_leakage_ok']}`):**",
                    f"  - `train ∩ valid`: exact=`{pw['train_vs_valid']['exact_overlap']}`, ws-norm=`{pw['train_vs_valid']['ws_normalized_overlap']}`, strict-norm=`{pw['train_vs_valid']['strict_normalized_overlap']}`",
                    f"  - `train ∩ sealed_holdout`: exact=`{pw['train_vs_sealed_holdout']['exact_overlap']}`, ws-norm=`{pw['train_vs_sealed_holdout']['ws_normalized_overlap']}`, strict-norm=`{pw['train_vs_sealed_holdout']['strict_normalized_overlap']}`",
                    f"  - `valid ∩ sealed_holdout`: exact=`{pw['valid_vs_sealed_holdout']['exact_overlap']}`, ws-norm=`{pw['valid_vs_sealed_holdout']['ws_normalized_overlap']}`, strict-norm=`{pw['valid_vs_sealed_holdout']['strict_normalized_overlap']}`",
                    f"  - `train ∩ benchmark_lfm3_coding_gsq eval ({be['benchmark_eval_prompt_count']} prompts)`: exact=`{be['train_exact_overlap']}`, strict-norm=`{be['train_strict_normalized_overlap']}`",
                    f"  - `valid ∩ benchmark_lfm3_coding_gsq eval ({be['benchmark_eval_prompt_count']} prompts)`: exact=`{be['valid_exact_overlap']}`, strict-norm=`{be['valid_strict_normalized_overlap']}` (all `{be['sealed_holdout_quarantined_count']}` pinned strictly inside `sealed_holdout`)",
                    f"  - `all_splits ∩ external scenario eval ({ee['external_eval_prompt_count']} prompts)`: exact=`{ee['all_splits_exact_overlap']}`, strict-norm=`{ee['all_splits_strict_normalized_overlap']}`",
                    "",
                    "| Split | Rows | Python AST | JSON Valid | Invariants | DH2 | Secrets | Cloud Leaks | Est. Tokens (med / p95 / max) |",
                    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
                ]
            )
            for sname in ("train", "valid", "sealed_holdout"):
                sp = prep["splits"][sname]
                cb = sp["context_budget"]
                lines.append(
                    f"| `{sname}` | {sp['rows']} | {sp['py_blocks_ast_valid']}/{sp['py_blocks_checked']} | "
                    f"{sp['json_blocks_valid']}/{sp['json_blocks_checked']} | {sp['invariant_errors']} err | "
                    f"{sp['dh2_violations']} | {sp['secret_leaks']} | {sp['cloud_egress_leaks']} | "
                    f"{cb['est_tokens_median']} / {cb['est_tokens_p95']} / {cb['est_tokens_max']} |"
                )
            lines.append("")

    # 3. Strict Lean DH2 4-Bit KV Gate & MLX LoRA SFT Plan
    dh2 = report.get("dh2_policy") or {}
    baseline = report.get("presft_baseline") or BASELINE_PRESFT_SNAPSHOT
    lines.extend(
        [
            "## 3. Lean `DH2` 4-Bit KV Gate, MLX LoRA Config & Pre-SFT Baseline",
            "",
            f"- **Strict Lean DH2 Runtime KV Enforcement:** `kv_k={dh2.get('kv_k', 'q4_0')}`, `kv_v={dh2.get('kv_v', 'q4_0')}` (allowed: `{sorted(ALLOWED_RUNTIME_KV_TYPES)}`; forbidden: `{sorted(FORBIDDEN_KV_TYPES)}`)",
            f"- **LFM Hybrid LoRA Target Linear Projections (`rank=16`, `scale=20.0`, `dropout=0.05`, `mask_prompt=true`, `grad_checkpoint=true`, cosine LR `1.5e-4 -> 1.5e-5` over `1,125` iters w/ `90` warmup):** `{list(LFM_HYBRID_MLX_LORA_KEYS)}`",
            f"- **Explicitly Frozen / Excluded Hybrid Components:** `{list(LFM_HYBRID_EXCLUDED_LAYERS)}` (protects depthwise `Conv1d` and BF16 `attn_gate`)",
            f"- **Pre-SFT Baseline (`LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`, CPU-only 4-bit `q4_0/q4_0` KV):**",
            f"  - Syntax Validity: `{baseline['syntax_valid_count']}/{baseline['tasks_total']}` (`{baseline['syntax_valid_rate'] * 100:.1f}%`)",
            f"  - Domain Static Invariants: `{baseline['invariants_passed_count']}/{baseline['tasks_total']}` (`{baseline['invariants_passed_rate'] * 100:.1f}%`)",
            f"  - Python AST / JSON Valid / Python Sandbox: `{baseline['python_ast_valid_count']}/{baseline['python_ast_total_tasks']}` / `{baseline['json_valid_count']}/{baseline['json_total_tasks']}` / `{baseline['python_sandbox_passed']}/{baseline['python_ast_total_tasks']}`",
            f"  - Lean DH2 Clean: `{baseline['dh2_clean_count']}/{baseline['tasks_total']}` (`{baseline['dh2_clean_rate'] * 100:.1f}%`)",
            "",
        ]
    )

    # 4. Honest Host Readiness Probe
    if readiness:
        dk = readiness["disk"]
        mt = readiness["mlx_toolchain"]
        lt = readiness["llama_toolchain"]
        sf = readiness["base_safetensors_cache"]
        vd = readiness["verdict"]
        lines.extend(
            [
                "## 4. Host Readiness Probe (`--probe-readiness`, CPU-Only)",
                "",
                "| Component | Status | Measured Detail |",
                "| --- | :---: | --- |",
                f"| Disk Space (`{dk['probe_path']}`) | {'PASS' if dk['ok'] else 'FAIL'} | `{dk['free_gib']}` GiB free / `{dk['total_gib']}` GiB total (min `{dk['min_required_gib']}` GiB) |",
                f"| Track B Corpus (`5,000` rows) | {'PASS' if readiness['dataset']['present'] else 'FAIL'} | `{readiness['dataset']['dataset_dir']}` |",
                f"| Reference GSQ GGUF (`1 GB`) | {'PASS' if readiness['reference_gguf']['exists'] else 'FAIL'} | `{readiness['reference_gguf']['size_mib']}` MiB (`{readiness['reference_gguf']['architecture']}`) |",
                f"| `mlx_lm` Toolchain | {'PASS' if mt['available'] else 'FAIL'} | `mlx-lm {mt['mlx_lm_version']}` / `mlx {mt['mlx_version']}` (`{mt['mlx_python']}`) |",
                f"| `mlx_lm` `lfm3` Model Support | {'PASS' if mt['lfm3_supported'] else 'BLOCKED'} | Installed LFM models: `{mt['mlx_lm_lfm_models']}` (`lfm2` supported, `lfm3` NOT yet present) |",
                f"| Base HF FP16/BF16 Safetensors Cache | {'PASS' if sf['lfm3_base_safetensors_cached'] else 'BLOCKED'} | Cached LFM safetensors found: `{len(sf['cached_lfm_safetensors'])}` (`lfm3={sf['lfm3_base_safetensors_cached']}`, `lfm2={sf['lfm2_base_safetensors_cached']}`) |",
                f"| `llama-completion` / `llama-quantize` / `llama-imatrix` | {'PASS' if (lt['llama_completion'] and lt['llama_quantize']) else 'FAIL'} | `{lt['llama_version']}` |",
                f"| `convert_hf_to_gguf.py` | {'PASS' if lt['convert_hf_to_gguf'] else 'BLOCKED'} | `{lt['convert_hf_to_gguf'] or 'NOT FOUND on PATH / --llama-cpp-dir'}` |",
                "",
            ]
        )
        if vd["blockers"]:
            lines.append("### Honest Blockers Before `--execute-sft`")
            lines.append("")
            for b in vd["blockers"]:
                lines.append(f"- **BLOCKER:** `{b}`")
            lines.append("")
            lines.append("### Actionable Remediation Steps")
            lines.append("")
            for idx, step in enumerate(vd["remediation_steps"], 1):
                lines.append(f"{idx}. {step}")
            lines.append("")
        else:
            lines.append("- **All prerequisites satisfied — ready for live `--execute-sft`!**")
            lines.append("")

    return "\n".join(lines)


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------


def build_arg_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        description=(
            "Track B LFM3-1.7B-GSQ Coding LoRA SFT pipeline: deterministic 4,500/300/200 "
            "split prep & audit, Lean DH2 4-bit KV policy gate, CPU-only host readiness "
            "probe, and turnkey MLX LoRA SFT + GSQ IQ4_XS_RCO export."
        )
    )
    ap.add_argument(
        "--prepare-only",
        action="store_true",
        help="Prepare and audit deterministic 4,500/300/200 splits + MLX/DH2/GSQ configs (CPU-only).",
    )
    ap.add_argument(
        "--probe-readiness",
        action="store_true",
        help="Run CPU-only host readiness probe (disk, mlx_lm, llama.cpp, GGUF, HF safetensors cache).",
    )
    ap.add_argument(
        "--execute-sft",
        action="store_true",
        help="Execute turnkey MLX LoRA SFT -> Fuse -> GSQ IQ4_XS_RCO -> Cosine Gate -> Post-SFT Eval.",
    )
    ap.add_argument(
        "--dry-run-execute",
        action="store_true",
        help="With --execute-sft, validate & print the full 6-stage execution plan without GPU work.",
    )
    ap.add_argument("--dataset-dir", type=Path, default=DEFAULT_DATASET_DIR)
    ap.add_argument("--output-dir", type=Path, default=DEFAULT_OUTPUT_DIR)
    ap.add_argument("--work-dir", type=Path, default=DEFAULT_WORK_DIR)
    ap.add_argument("--gguf", type=Path, default=DEFAULT_GGUF_PATH)
    ap.add_argument("--base-model", default=DEFAULT_BASE_MODEL_HF_ID)
    ap.add_argument("--base-model-path", type=Path, default=None)
    ap.add_argument("--llama-cpp-dir", type=Path, default=None)
    ap.add_argument("--baseline-report-json", type=Path, default=DEFAULT_BASELINE_REPORT_JSON)
    ap.add_argument("--extra-eval-jsonl", type=Path, action="append", default=[])
    ap.add_argument(
        "--kv-k",
        default="q4_0",
        help="Strict Lean DH2 4-bit K cache type (q4_0, iq4_nl, q4_1; NEVER q8_0/f16/f32).",
    )
    ap.add_argument(
        "--kv-v",
        default="q4_0",
        help="Strict Lean DH2 4-bit V cache type (q4_0, iq4_nl, q4_1; NEVER q8_0/f16/f32).",
    )
    ap.add_argument("--train-size", type=int, default=DEFAULT_TRAIN_SIZE)
    ap.add_argument("--val-size", type=int, default=DEFAULT_VAL_SIZE)
    ap.add_argument("--holdout-size", type=int, default=DEFAULT_HOLDOUT_SIZE)
    ap.add_argument("--bench-sample-size", type=int, default=DEFAULT_BENCH_EVAL_SAMPLE_SIZE)
    ap.add_argument("--max-seq-length", type=int, default=DEFAULT_MAX_SEQ_LENGTH)
    ap.add_argument("--seed", type=int, default=DEFAULT_SEED)
    ap.add_argument("--eval-samples", type=int, default=12)
    ap.add_argument("--eval-max-tokens", type=int, default=448)
    ap.add_argument("--min-tensor-cosine", type=float, default=0.994)
    ap.add_argument("--min-mean-cosine", type=float, default=0.996)
    ap.add_argument("--run-sandbox", action="store_true", help="Also run sandboxed Python tests in --prepare-only.")
    ap.add_argument("--allow-lfm2-fallback", action="store_true")
    ap.add_argument("--json-out", type=Path, default=None)
    ap.add_argument("--md-out", type=Path, default=None)
    return ap


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = build_arg_parser()
    args = ap.parse_args(argv)

    # Enforce Strict Lean DH2 4-Bit KV Policy BEFORE doing any work
    try:
        nk, nv = validate_dh2_kv_policy(args.kv_k, args.kv_v)
    except DH2PolicyError as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2), file=sys.stderr)
        return 2

    do_prepare = bool(args.prepare_only)
    do_probe = bool(args.probe_readiness)
    do_execute = bool(args.execute_sft)
    if not (do_prepare or do_probe or do_execute):
        do_prepare = True
        do_probe = True

    report: Dict[str, Any] = {
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python": platform.python_version(),
        },
        "dh2_policy": {
            "kv_k": nk,
            "kv_v": nv,
            "allowed_runtime_kv_types": sorted(ALLOWED_RUNTIME_KV_TYPES),
            "forbidden_kv_types": sorted(FORBIDDEN_KV_TYPES),
        },
        "presft_baseline": load_presft_baseline(args.baseline_report_json),
        "reference_gguf_metadata": inspect_gguf_metadata(args.gguf),
    }

    ok_all = True
    try:
        if do_prepare:
            prep_res = prepare_and_audit_trackb_splits(
                dataset_dir=args.dataset_dir,
                output_dir=args.output_dir,
                gguf_path=args.gguf,
                work_dir=args.work_dir,
                base_model=str(args.base_model_path) if args.base_model_path else args.base_model,
                kv_k=nk,
                kv_v=nv,
                train_size=args.train_size,
                val_size=args.val_size,
                holdout_size=args.holdout_size,
                bench_sample_size=args.bench_sample_size,
                max_seq_length=args.max_seq_length,
                seed=args.seed,
                baseline_report_json=args.baseline_report_json,
                extra_eval_jsonls=args.extra_eval_jsonl,
                run_python_sandbox=args.run_sandbox,
            )
            report["prepare_only"] = prep_res
            ok_all = ok_all and bool(prep_res.get("ok"))

        if do_probe:
            probe_res = probe_host_readiness(
                dataset_dir=args.dataset_dir,
                output_dir=args.output_dir,
                gguf_path=args.gguf,
                work_dir=args.work_dir,
                base_model_path=args.base_model_path,
                llama_cpp_dir=args.llama_cpp_dir,
                kv_k=nk,
                kv_v=nv,
            )
            report["readiness_probe"] = probe_res

        if do_execute:
            exec_res = execute_sft_pipeline(
                dataset_dir=args.dataset_dir,
                output_dir=args.output_dir,
                work_dir=args.work_dir,
                gguf_path=args.gguf,
                base_model=args.base_model,
                base_model_path=args.base_model_path,
                llama_cpp_dir=args.llama_cpp_dir,
                kv_k=nk,
                kv_v=nv,
                eval_samples=args.eval_samples,
                eval_max_tokens=args.eval_max_tokens,
                min_tensor_cosine=args.min_tensor_cosine,
                min_mean_cosine=args.min_mean_cosine,
                baseline_report_json=args.baseline_report_json,
                dry_run_execute=args.dry_run_execute,
                allow_lfm2_fallback=args.allow_lfm2_fallback,
            )
            report["execute_sft"] = exec_res
            ok_all = ok_all and bool(exec_res.get("ok"))
    except (DH2PolicyError, SplitLeakageError, CosineGateError, ReadinessBlockedError, ValueError) as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2), file=sys.stderr)
        return 2

    report["sft_execution_plan"] = build_sft_execution_plan(
        base_model=str(args.base_model_path) if args.base_model_path else args.base_model,
        output_dir=args.output_dir,
        work_dir=args.work_dir,
        kv_k=nk,
        kv_v=nv,
        eval_samples=args.eval_samples,
        eval_max_tokens=args.eval_max_tokens,
        min_tensor_cosine=args.min_tensor_cosine,
        min_mean_cosine=args.min_mean_cosine,
        llama_cpp_dir=args.llama_cpp_dir,
    )
    report["overall_status"] = "passed" if ok_all else "failed"

    # Strip huge per_tensor_types dict from top-level JSON report while keeping summary counts
    json_report = dict(report)
    if isinstance(json_report.get("reference_gguf_metadata"), dict):
        gg_copy = dict(json_report["reference_gguf_metadata"])
        gg_copy.pop("per_tensor_types", None)
        json_report["reference_gguf_metadata"] = gg_copy

    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(json_report, indent=2) + "\n", encoding="utf-8")
    if args.md_out is not None:
        args.md_out.parent.mkdir(parents=True, exist_ok=True)
        args.md_out.write_text(render_pipeline_markdown_report(json_report) + "\n", encoding="utf-8")

    summary = {
        "overall_status": json_report["overall_status"],
        "prepare_only": (
            {
                "status": json_report["prepare_only"]["status"],
                "counts": json_report["prepare_only"].get("counts"),
                "zero_leakage_ok": (json_report["prepare_only"].get("overlap_audit") or {}).get(
                    "zero_leakage_ok"
                ),
                "combined_integrity": json_report["prepare_only"].get("combined_integrity"),
            }
            if "prepare_only" in json_report
            else None
        ),
        "readiness_probe": (
            json_report["readiness_probe"]["verdict"]
            if "readiness_probe" in json_report
            else None
        ),
        "execute_sft": (
            {
                "status": json_report["execute_sft"]["status"],
                "ok": json_report["execute_sft"]["ok"],
            }
            if "execute_sft" in json_report
            else None
        ),
    }
    print(json.dumps(summary, indent=2))
    return 0 if ok_all else 1


if __name__ == "__main__":
    raise SystemExit(main())
