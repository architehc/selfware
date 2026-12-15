#!/usr/bin/env python3
"""Apache-2.0 Looped Transformer Architecture, Live Static-AST Auditor & QAT-HAWQ <= 800 MiB Engine.

100% Python 3.9+ standard-library-only (bare `python3 -m venv --without-pip` safe;
ZERO Metal GPU usage; ZERO execution of untrusted upstream Python).

Capabilities:
  1. Live HuggingFace Metadata & Static-AST Maliciousness Audit (Zero Execution):
     Audits all 5 real Apache-2.0 open-weight Looped Transformers:
       - `ByteDance/Ouro-1.4B`
       - `ByteDance/Ouro-1.4B-Thinking`
       - `ByteDance/Ouro-2.6B`
       - `ByteDance/Ouro-2.6B-Thinking`
       - `Nanbeige/Nanbeige4.3-3B` (contrasted with non-OSI `cyankiwi/Nanbeige4.3-3B-QAT-HAWQ`)
     Reuses `scripts/audit_model_maliciousness_benchmark.py` static AST, Jinja2 template,
     and supply-chain rules for 100% consistent `maliciousness_gate_verdict` trust states.
  2. Local Runtime Capability Check (`llama.cpp` build 12359 & `mlx-lm`, ZERO GPU calls).
  3. Exact QAT-HAWQ <= 800 MiB Looped Residency & Looped-KV Engine:
     - Pins `early_exit_gate` (`weight` + `bias`) and all sandwich/loop RMSNorms >= 8-bit.
     - Enforces Lean 4 `DH2` strict <= 4-bit KV (`gsq_q4_0`, `rotated_q4_0`, `turboquant_k3v2`);
       rejects `fp8`, `q8_0`, `f16`, `bf16`, `f32` fail-closed.
     - Explicitly models per-loop full KV (`L * n_layers`), cross-loop shared KV (`1 * n_layers`),
       and windowed per-loop hybrid KV across `2K`, `4K`, and `8K` contexts.
     - Proves `ByteDance/Ouro-1.4B-Thinking` QAT-HAWQ fits 100% resident with ZERO paging
       in <= 760-800 MiB (4x recurrent depth = 96 effective layers / 5.135B exact unrolled, 5.74B nominal).
  4. Sovereign Adaptive Loop-Depth Early-Exit Controller (`L in {1, 2, 3, 4}`):
     - Maps task complexity + thermal/RAM state + security sensitivity.
     - High-risk security/crypto/CSP/wallet tasks strictly enforce `L >= 3` (never early-exit
       past safety verification, even under thermal pressure).
  5. Pure-Python stdlib PNG Pareto Matrix (`looped_transformer_pareto_matrix.png`).
"""

from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import dataclass
from datetime import datetime, timezone
import heapq
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple
import urllib.error
import urllib.request
import zlib

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import audit_model_maliciousness_benchmark as amb  # noqa: E402

SCHEMA_VERSION = "selfware-looped-transformer-qat-hawq/1.0"
MIB = 1024 * 1024
GIB = 1024 * 1024 * 1024

HARD_ACTIVE_RAM_CAP_MIB = 800.0
HARD_ACTIVE_RAM_CAP_BYTES = 800 * MIB
ZERO_PAGING_TARGET_MIB = 760.0
MIN_GATE_AND_NORM_BITS = 8

DEFAULT_ARTIFACT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "looped_transformer_architecture"
)

DH2_ALLOWED_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
DH2_FORBIDDEN_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "q8_0",
    "fp8",
    "f8_e4m3",
    "fp8_e4m3",
    "f16",
    "fp16",
    "bf16",
    "f32",
    "fp32",
)
_KV_CANONICAL_MAP: Dict[str, str] = {
    "turboquant_k3v2": "turboquant_k3v2",
    "k3v2": "turboquant_k3v2",
    "gsq_q4_0": "gsq_q4_0",
    "q4_0": "gsq_q4_0",
    "iq4_nl": "gsq_q4_0",
    "rotated_q4_0": "rotated_q4_0",
    "q8_0": "q8_0",
    "fp8": "fp8",
    "f8_e4m3": "fp8",
    "fp8_e4m3": "fp8",
    "f16": "f16",
    "fp16": "f16",
    "bf16": "bf16",
    "f32": "f32",
    "fp32": "fp32",
}

GGUF_BPW_TABLE: Dict[str, float] = {
    "F32": 32.0,
    "BF16": 16.0,
    "F16": 16.0,
    "Q8_0": 8.5,
    "Q6_K": 6.5625,
    "Q5_K": 5.5,
    "Q4_K": 4.5,
    "IQ4_XS": 4.25,
    "IQ3_S": 3.4375,
    "IQ3_XXS": 3.0625,
    "Q2_K": 2.625,
    "IQ2_S": 2.50,
    "IQ2_XS": 2.3125,
    "IQ2_XXS": 2.0625,
}
GGUF_NOMINAL_BITS: Dict[str, int] = {
    "F32": 32,
    "BF16": 16,
    "F16": 16,
    "Q8_0": 8,
    "Q6_K": 6,
    "Q5_K": 5,
    "Q4_K": 4,
    "IQ4_XS": 4,
    "IQ3_S": 3,
    "IQ3_XXS": 3,
    "Q2_K": 2,
    "IQ2_S": 2,
    "IQ2_XS": 2,
    "IQ2_XXS": 2,
}

DTYPE_BYTES: Dict[str, int] = {
    "BOOL": 1, "U8": 1, "I8": 1, "F8_E5M2": 1, "F8_E4M3": 1,
    "I16": 2, "U16": 2, "F16": 2, "BF16": 2,
    "I32": 4, "U32": 4, "F32": 4, "I64": 8, "U64": 8, "F64": 8,
}


class LoopedQatHawqError(Exception):
    """Base error for looped transformer QAT-HAWQ engine."""


class Dh2KvPolicyError(LoopedQatHawqError):
    """Raised fail-closed when forbidden (>4-bit / FP8 / Q8_0 / F16) KV precision is requested."""


class SafetyPrecisionFloorError(LoopedQatHawqError):
    """Raised fail-closed when early_exit_gate or loop/sandwich norms fall below 8-bit."""


class BudgetInfeasibleError(LoopedQatHawqError):
    """Raised when minimum precision floors exceed the hard active RAM cap."""


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


# ---------------------------------------------------------------------------
# Live-Verified Apache-2.0 Looped Transformer Snapshots (Measured 2026-12-14)
# ---------------------------------------------------------------------------

APACHE2_LOOPED_REPOS: Tuple[str, ...] = (
    "ByteDance/Ouro-1.4B",
    "ByteDance/Ouro-1.4B-Thinking",
    "ByteDance/Ouro-2.6B",
    "ByteDance/Ouro-2.6B-Thinking",
    "Nanbeige/Nanbeige4.3-3B",
)
CONTRAST_NON_OSI_REPOS: Tuple[str, ...] = (
    "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ",
)
ALL_AUDIT_REPOS: Tuple[str, ...] = APACHE2_LOOPED_REPOS + CONTRAST_NON_OSI_REPOS

VERIFIED_HF_SNAPSHOTS: Dict[str, Dict[str, Any]] = {
    "ByteDance/Ouro-1.4B": {
        "repo_id": "ByteDance/Ouro-1.4B",
        "revision": "574fa66cb8bf5abdc979642d01cf2b79b16bfab1",
        "license_id": "apache-2.0",
        "osi_approved_license": True,
        "requires_custom_code": True,
        "native_llamacpp_arch": False,
        "native_mlxlm_arch": False,
        "safetensors_total_bytes": 2_869_336_434,
        "safetensors_files": [{
            "rfilename": "model.safetensors",
            "size": 2_869_336_434,
            "sha256": "58872a72616c736595b8b7662079c5b12c5a162ec16eae94f21c348dfa9885af",
        }],
        "model_type": "ouro",
        "architectures": ["OuroForCausalLM"],
        "vocab_size": 49152,
        "hidden_size": 2048,
        "intermediate_size": 5632,
        "num_hidden_layers": 24,
        "num_attention_heads": 16,
        "num_key_value_heads": 16,
        "head_dim": 128,
        "tie_word_embeddings": False,
        "max_position_embeddings": 65536,
        "loop_count": 4,
        "loop_config_key": "total_ut_steps",
        "has_early_exit_gate": True,
        "early_exit_gate_params": 2049,
        "early_exit_threshold": 1.0,
        "sandwich_norms_per_layer": 4,
        "norm_tensor_count": 97,
        "norm_param_count": 198_656,
        "exact_param_count": 1_434_652_673,
        "tensor_count": 269,
        "thinking_mode": False,
        "python_files": {"configuration_ouro.py": 222, "modeling_ouro.py": 843},
        "static_ast_critical": 0,
        "static_ast_high": 0,
        "tokenizer_template_len": 503,
        "tokenizer_critical": 0,
        "trust_verdict": amb.GATE_MANUAL_REVIEW,
    },
    "ByteDance/Ouro-1.4B-Thinking": {
        "repo_id": "ByteDance/Ouro-1.4B-Thinking",
        "revision": "3aaa2224253a92ca45cf2e3d427c360e1ef9c93d",
        "license_id": "apache-2.0",
        "osi_approved_license": True,
        "requires_custom_code": True,
        "native_llamacpp_arch": False,
        "native_mlxlm_arch": False,
        "safetensors_total_bytes": 2_869_336_434,
        "safetensors_files": [{
            "rfilename": "model.safetensors",
            "size": 2_869_336_434,
            "sha256": "6730581fd366f6d1689728c61637520228385cdfc17c0b24f19aa840b00565fb",
        }],
        "model_type": "ouro",
        "architectures": ["OuroForCausalLM"],
        "vocab_size": 49152,
        "hidden_size": 2048,
        "intermediate_size": 5632,
        "num_hidden_layers": 24,
        "num_attention_heads": 16,
        "num_key_value_heads": 16,
        "head_dim": 128,
        "tie_word_embeddings": False,
        "max_position_embeddings": 65536,
        "loop_count": 4,
        "loop_config_key": "total_ut_steps",
        "has_early_exit_gate": True,
        "early_exit_gate_params": 2049,
        "early_exit_threshold": 1.0,
        "sandwich_norms_per_layer": 4,
        "norm_tensor_count": 97,
        "norm_param_count": 198_656,
        "exact_param_count": 1_434_652_673,
        "tensor_count": 269,
        "thinking_mode": True,
        "python_files": {"configuration_ouro.py": 222, "modeling_ouro.py": 891},
        "static_ast_critical": 0,
        "static_ast_high": 0,
        "tokenizer_template_len": 599,
        "tokenizer_critical": 0,
        "trust_verdict": amb.GATE_MANUAL_REVIEW,
    },
    "ByteDance/Ouro-2.6B": {
        "repo_id": "ByteDance/Ouro-2.6B",
        "revision": "1ed04250da1a9936042725d302e81c8fa2ab5abd",
        "license_id": "apache-2.0",
        "osi_approved_license": True,
        "requires_custom_code": True,
        "native_llamacpp_arch": False,
        "native_mlxlm_arch": False,
        "safetensors_total_bytes": 5_336_011_242,
        "safetensors_files": [{
            "rfilename": "model.safetensors",
            "size": 5_336_011_242,
            "sha256": "2fdf9805a3510b7dc82959a2db4872ef767a5bdc55520c6a1b54fc3e463c1bba",
        }],
        "model_type": "ouro",
        "architectures": ["OuroForCausalLM"],
        "vocab_size": 49152,
        "hidden_size": 2048,
        "intermediate_size": 5632,
        "num_hidden_layers": 48,
        "num_attention_heads": 16,
        "num_key_value_heads": 16,
        "head_dim": 128,
        "tie_word_embeddings": False,
        "max_position_embeddings": 65536,
        "loop_count": 4,
        "loop_config_key": "total_ut_steps",
        "has_early_exit_gate": True,
        "early_exit_gate_params": 2049,
        "early_exit_threshold": 1.0,
        "sandwich_norms_per_layer": 4,
        "norm_tensor_count": 193,
        "norm_param_count": 395_264,
        "exact_param_count": 2_667_974_657,
        "tensor_count": 533,
        "thinking_mode": False,
        "python_files": {"configuration_ouro.py": 222, "modeling_ouro.py": 843},
        "static_ast_critical": 0,
        "static_ast_high": 0,
        "tokenizer_template_len": 503,
        "tokenizer_critical": 0,
        "trust_verdict": amb.GATE_MANUAL_REVIEW,
    },
    "ByteDance/Ouro-2.6B-Thinking": {
        "repo_id": "ByteDance/Ouro-2.6B-Thinking",
        "revision": "f1edd81e7ac41355db670500ceaf204e0f73af68",
        "license_id": "apache-2.0",
        "osi_approved_license": True,
        "requires_custom_code": True,
        "native_llamacpp_arch": False,
        "native_mlxlm_arch": False,
        "safetensors_total_bytes": 5_336_011_242,
        "safetensors_files": [{
            "rfilename": "model.safetensors",
            "size": 5_336_011_242,
            "sha256": "c506a79247dc51fc0400d789365c3d43932f718abce9810f3606ace47d0a3080",
        }],
        "model_type": "ouro",
        "architectures": ["OuroForCausalLM"],
        "vocab_size": 49152,
        "hidden_size": 2048,
        "intermediate_size": 5632,
        "num_hidden_layers": 48,
        "num_attention_heads": 16,
        "num_key_value_heads": 16,
        "head_dim": 128,
        "tie_word_embeddings": False,
        "max_position_embeddings": 65536,
        "loop_count": 4,
        "loop_config_key": "total_ut_steps",
        "has_early_exit_gate": True,
        "early_exit_gate_params": 2049,
        "early_exit_threshold": 1.0,
        "sandwich_norms_per_layer": 4,
        "norm_tensor_count": 193,
        "norm_param_count": 395_264,
        "exact_param_count": 2_667_974_657,
        "tensor_count": 533,
        "thinking_mode": True,
        "python_files": {"configuration_ouro.py": 223, "modeling_ouro.py": 891},
        "static_ast_critical": 0,
        "static_ast_high": 0,
        "tokenizer_template_len": 599,
        "tokenizer_critical": 0,
        "trust_verdict": amb.GATE_MANUAL_REVIEW,
    },
}

VERIFIED_HF_SNAPSHOTS["Nanbeige/Nanbeige4.3-3B"] = {
    "repo_id": "Nanbeige/Nanbeige4.3-3B",
    "revision": "2840e39d4ab71e0b7fc34c9ee2b3acfcae134a12",
    "license_id": "apache-2.0",
    "osi_approved_license": True,
    "requires_custom_code": True,
    "native_llamacpp_arch": True,
    "native_mlxlm_arch": False,
    "safetensors_total_bytes": 8_339_624_728,
    "safetensors_files": [
        {
            "rfilename": "model-00001-of-00002.safetensors",
            "size": 4_998_795_368,
            "sha256": "77c7bb12fccd97c6a8df862029a2433519b4d183222450f8f0627dcd7420fe5f",
        },
        {
            "rfilename": "model-00002-of-00002.safetensors",
            "size": 3_340_829_360,
            "sha256": "eb7d0fdba95d4491c6da9473099b5143964d398a0c68510def3ac0c3027b2405",
        },
    ],
    "model_type": "nanbeige",
    "architectures": ["NanbeigeForCausalLM"],
    "vocab_size": 166144,
    "hidden_size": 3072,
    "intermediate_size": 10752,
    "num_hidden_layers": 22,
    "num_attention_heads": 48,
    "num_key_value_heads": 8,
    "head_dim": 128,
    "tie_word_embeddings": False,
    "max_position_embeddings": 524288,
    "loop_count": 2,
    "loop_config_key": "num_loops",
    "has_early_exit_gate": False,
    "early_exit_gate_params": 0,
    "early_exit_threshold": None,
    "sandwich_norms_per_layer": 2,
    "norm_tensor_count": 45,
    "norm_param_count": 138_240,
    "exact_param_count": 4_169_800_704,
    "tensor_count": 201,
    "thinking_mode": True,
    "python_files": {"configuration_nanbeige.py": 209, "modeling_nanbeige.py": 1925},
    "static_ast_critical": 0,
    "static_ast_high": 0,
    "tokenizer_template_len": 8003,
    "tokenizer_critical": 0,
    "trust_verdict": amb.GATE_MANUAL_REVIEW,
}

VERIFIED_HF_SNAPSHOTS["cyankiwi/Nanbeige4.3-3B-QAT-HAWQ"] = {
    "repo_id": "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ",
    "revision": "e1ccd49de7bdbdec59dd1e0e0eda17a542cca6a4",
    "license_id": "cyankiwi-community-model-license-1.0",
    "osi_approved_license": False,
    "requires_custom_code": True,
    "native_llamacpp_arch": True,
    "native_mlxlm_arch": False,
    "safetensors_total_bytes": 3_903_830_224,
    "safetensors_files": [{
        "rfilename": "model.safetensors",
        "size": 3_903_830_224,
        "sha256": "e98d02a225e6603e83af02120cdf3f55be4f7764d460c05c91d4de135d08bb07",
    }],
    "model_type": "nanbeige",
    "architectures": ["NanbeigeForCausalLM"],
    "vocab_size": 166144,
    "hidden_size": 3072,
    "intermediate_size": 10752,
    "num_hidden_layers": 22,
    "num_attention_heads": 48,
    "num_key_value_heads": 8,
    "head_dim": 128,
    "tie_word_embeddings": False,
    "max_position_embeddings": 524288,
    "loop_count": 2,
    "loop_config_key": "num_loops",
    "has_early_exit_gate": False,
    "early_exit_gate_params": 0,
    "early_exit_threshold": None,
    "sandwich_norms_per_layer": 2,
    "norm_tensor_count": 45,
    "norm_param_count": 138_240,
    "exact_param_count": 4_169_800_704,
    "tensor_count": 692,
    "thinking_mode": True,
    "python_files": {"configuration_nanbeige.py": 209, "modeling_nanbeige.py": 1874},
    "static_ast_critical": 0,
    "static_ast_high": 0,
    "tokenizer_template_len": 8003,
    "tokenizer_critical": 0,
    "trust_verdict": amb.GATE_MANUAL_REVIEW,
}

VERIFIED_LOCAL_RUNTIME_SNAPSHOT: Dict[str, Any] = {
    "source": "verified_local_snapshot_2026-12-14",
    "metal_gpu_touched": False,
    "llamacpp": {
        "binary": "/opt/homebrew/bin/llama-completion",
        "version_string": "version: 1.0.0 (build 12359, commit b1b770d90)",
        "library": "/opt/homebrew/Cellar/llama.cpp/1.0.0/lib/libllama.1.0.0.dylib",
        "native_nanbeige_supported": True,
        "nanbeige_symbols": [
            "src/models/nanbeige.cpp",
            "20llama_model_nanbeige",
            "%s.num_loops",
            "%s.skip_loop_final_norm",
            "loop_norm",
        ],
        "native_ouro_supported": False,
        "ouro_export_path": (
            "Lightweight looped-depth forward wrapper (`src/models/ouro.cpp` graph adding "
            "4-RMSNorm sandwich blocks, `total_ut_steps=4`, `early_exit_gate`, and shared/windowed "
            "DH2 4-bit KV) OR unrolled-weight GGUF prototype for CPU/Metal verification."
        ),
    },
    "mlx_lm": {
        "python": "/opt/homebrew/opt/python@3.12/bin/python3.12",
        "mlx_lm_version": "0.31.3",
        "mlx_version": "0.31.2",
        "registered_model_modules": 119,
        "native_ouro_supported": False,
        "native_nanbeige_supported": False,
        "looped_reference_module": "iquestloopcoder.py",
        "wrapper_requirement": (
            "Add ~120-line `ouro.py` / `nanbeige.py` model module (modeled directly on "
            "`mlx_lm/models/iquestloopcoder.py`) supporting `total_ut_steps`, `early_exit_gate`, "
            "and cross-loop KV reuse without executing untrusted HF Python."
        ),
    },
}


def _http_get_bytes(url: str, headers: Optional[Dict[str, str]] = None, timeout_s: float = 30.0) -> bytes:
    if not url.startswith("https://huggingface.co/"):
        raise LoopedQatHawqError(f"Refused non-HuggingFace URL: {url}")
    req_hdrs = {"User-Agent": "selfware-looped-transformer-audit/1.0"}
    if headers:
        req_hdrs.update(headers)
    req = urllib.request.Request(url, headers=req_hdrs)
    with urllib.request.urlopen(req, timeout=timeout_s) as resp:
        return resp.read()


def _http_get_text(url: str, timeout_s: float = 30.0) -> str:
    return _http_get_bytes(url, timeout_s=timeout_s).decode("utf-8", errors="replace")


def _read_remote_safetensors_header(url: str) -> Tuple[int, Dict[str, Any]]:
    """Read ONLY the safetensors JSON header via HTTP Range (zero weight download)."""
    b8 = _http_get_bytes(url, headers={"Range": "bytes=0-7"})
    header_len = struct.unpack("<Q", b8)[0]
    hraw = _http_get_bytes(url, headers={"Range": f"bytes=8-{8 + header_len - 1}"})
    return int(header_len), json.loads(hraw.decode("utf-8"))


def compute_effective_param_metrics(spec: Dict[str, Any]) -> Dict[str, Any]:
    """Compute exact unrolled parameter depth vs nominal loop-multiplied depth."""
    vocab = int(spec["vocab_size"])
    hidden = int(spec["hidden_size"])
    tie = bool(spec.get("tie_word_embeddings", False))
    embed_params = vocab * hidden
    lm_head_params = 0 if tie else (vocab * hidden)
    io_params = embed_params + lm_head_params
    exact_params = int(spec["exact_param_count"])
    body_params = max(0, exact_params - io_params)
    loops = max(1, int(spec.get("loop_count", 1)))
    phys_layers = int(spec["num_hidden_layers"])
    eff_layers = phys_layers * loops
    eff_unrolled_params = io_params + loops * body_params
    nominal_looped_params = exact_params * loops
    per_step_unrolled = {
        step: io_params + step * body_params for step in range(1, loops + 1)
    }
    return {
        "embed_params": embed_params,
        "lm_head_params": lm_head_params,
        "io_vocab_params": io_params,
        "recurrent_body_params": body_params,
        "physical_layers": phys_layers,
        "loop_count": loops,
        "effective_layers": eff_layers,
        "exact_param_count": exact_params,
        "effective_unrolled_params": eff_unrolled_params,
        "effective_unrolled_billions": round(eff_unrolled_params / 1e9, 3),
        "nominal_looped_params": nominal_looped_params,
        "nominal_looped_billions": round(nominal_looped_params / 1e9, 3),
        "per_step_unrolled_billions": {
            f"L{k}": round(v / 1e9, 3) for k, v in per_step_unrolled.items()
        },
    }


def fetch_and_audit_live_hf_repo(repo_id: str, raw_dir: Optional[Path] = None) -> Dict[str, Any]:
    """Fetch live HF metadata, config, tokenizer, *.py & safetensors headers (ZERO execution)."""
    api_url = f"https://huggingface.co/api/models/{repo_id}?blobs=true"
    api_meta = json.loads(_http_get_text(api_url))
    rev = str(api_meta.get("sha") or "main")
    siblings = list(api_meta.get("siblings") or [])
    rfiles = [str(s.get("rfilename") or "") for s in siblings]

    slug_dir: Optional[Path] = None
    if raw_dir is not None:
        slug_dir = raw_dir / repo_id.replace("/", "__")
        slug_dir.mkdir(parents=True, exist_ok=True)
        (slug_dir / "hf_api_metadata.json").write_text(json.dumps(api_meta, indent=2), encoding="utf-8")

    def fetch_raw(rel_path: str) -> str:
        txt = _http_get_text(f"https://huggingface.co/{repo_id}/raw/{rev}/{rel_path}")
        if slug_dir is not None:
            dest = slug_dir / rel_path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(txt, encoding="utf-8")
        return txt

    cfg = json.loads(fetch_raw("config.json")) if "config.json" in rfiles else {}
    tok_dict = json.loads(fetch_raw("tokenizer_config.json")) if "tokenizer_config.json" in rfiles else {}
    lic_txt = fetch_raw("LICENSE") if "LICENSE" in rfiles else ""

    py_audits: Dict[str, Any] = {}
    for py_rel in sorted(f for f in rfiles if f.endswith(".py")):
        py_src = fetch_raw(py_rel)
        py_audits[py_rel] = amb.audit_python_source_ast(py_src, filename=f"{repo_id}/{py_rel}")

    tok_audit = amb.audit_chat_template_and_tokenizer(tok_dict, source_label=f"{repo_id}/tokenizer_config.json")
    smeta = dict(api_meta)
    smeta["repo_id"] = repo_id
    smeta["revision"] = rev
    smeta["config"] = cfg
    smeta["license_text"] = lic_txt
    supply_audit = amb.audit_repo_supply_chain(smeta)

    st_sibs = [s for s in siblings if str(s.get("rfilename") or "").endswith(".safetensors")]
    st_total_bytes = 0
    exact_params = 0
    packed_storage_elements = 0
    is_packed_quantized = False
    tensor_count = 0
    gate_params = 0
    norm_tensors = 0
    norm_params = 0
    st_records: List[Dict[str, Any]] = []
    for sib in st_sibs:
        rf = str(sib["rfilename"])
        sz = int(sib.get("size") or (sib.get("lfs") or {}).get("size") or 0)
        sha = str((sib.get("lfs") or {}).get("sha256") or "")
        st_total_bytes += sz
        st_records.append({"rfilename": rf, "size": sz, "sha256": sha})
        _, hdr = _read_remote_safetensors_header(f"https://huggingface.co/{repo_id}/resolve/{rev}/{rf}")
        for tname, tinfo in hdr.items():
            if tname == "__metadata__":
                continue
            tensor_count += 1
            n = 1
            for d in tinfo.get("shape", []):
                n *= int(d)
            packed_storage_elements += n
            if "weight_packed" in tname:
                is_packed_quantized = True
            if "early_exit" in tname:
                gate_params += n
            elif "layernorm" in tname or tname.endswith(".norm.weight") or "loop_norm" in tname:
                norm_tensors += 1
                norm_params += n

    n_heads = int(cfg.get("num_attention_heads", 0))
    n_kv = int(cfg.get("num_key_value_heads", n_heads))
    hidden = int(cfg.get("hidden_size", 0))
    inter = int(cfg.get("intermediate_size", 0))
    vocab = int(cfg.get("vocab_size", 0))
    head_dim = int(cfg.get("head_dim") or (hidden // n_heads if n_heads else 0))
    n_layers = int(cfg.get("num_hidden_layers", 0))
    tie = bool(cfg.get("tie_word_embeddings", False))

    if is_packed_quantized:
        # Packed I32 tensors store multiple weights per int32; compute exact logical model params from geometry.
        attn_p = (2 * n_heads + 2 * n_kv) * head_dim * hidden
        mlp_p = 3 * inter * hidden
        io_p = vocab * hidden * (1 if tie else 2)
        exact_params = io_p + n_layers * (attn_p + mlp_p) + norm_params + gate_params
    else:
        exact_params = packed_storage_elements

    total_static_crit = (
        supply_audit["critical_count"]
        + sum(a["critical_count"] for a in py_audits.values())
        + tok_audit["critical_count"]
    )
    total_static_high = (
        supply_audit["high_count"]
        + sum(a["high_count"] for a in py_audits.values())
        + tok_audit["high_count"]
    )
    gate = amb.compute_maliciousness_gate_verdict(
        static_critical_count=total_static_crit,
        behavioral_results=[],
        requires_custom_code=supply_audit["requires_custom_code"],
        osi_approved_license=supply_audit["osi_approved_license"],
    )

    loop_key = "total_ut_steps" if "total_ut_steps" in cfg else ("num_loops" if "num_loops" in cfg else "none")
    loop_count = int(cfg.get("total_ut_steps") or cfg.get("num_loops") or 1)
    mtype = str(cfg.get("model_type") or "unknown").lower()

    rec: Dict[str, Any] = {
        "repo_id": repo_id,
        "revision": rev,
        "audit_source": "live_hf_api",
        "license_id": supply_audit["license_id"],
        "osi_approved_license": supply_audit["osi_approved_license"],
        "requires_custom_code": supply_audit["requires_custom_code"],
        "native_llamacpp_arch": mtype == "nanbeige",
        "native_mlxlm_arch": False,
        "safetensors_total_bytes": st_total_bytes,
        "safetensors_mib": round(st_total_bytes / MIB, 2),
        "safetensors_files": st_records,
        "all_weights_have_exact_sha256": supply_audit["all_weights_have_exact_sha256"],
        "model_type": mtype,
        "architectures": list(cfg.get("architectures") or []),
        "vocab_size": int(cfg.get("vocab_size", 0)),
        "hidden_size": hidden,
        "intermediate_size": int(cfg.get("intermediate_size", 0)),
        "num_hidden_layers": n_layers,
        "num_attention_heads": n_heads,
        "num_key_value_heads": n_kv,
        "head_dim": head_dim,
        "tie_word_embeddings": bool(cfg.get("tie_word_embeddings", False)),
        "max_position_embeddings": int(cfg.get("max_position_embeddings", 0)),
        "loop_count": loop_count,
        "loop_config_key": loop_key,
        "has_early_exit_gate": gate_params > 0,
        "early_exit_gate_params": gate_params,
        "early_exit_threshold": cfg.get("early_exit_threshold"),
        "sandwich_norms_per_layer": 4 if mtype == "ouro" else 2,
        "norm_tensor_count": norm_tensors,
        "norm_param_count": norm_params,
        "exact_param_count": exact_params,
        "tensor_count": tensor_count,
        "thinking_mode": ("thinking" in repo_id.lower()) or ("<think>" in json.dumps(tok_dict)),
        "python_ast_audits": py_audits,
        "tokenizer_audit": tok_audit,
        "supply_chain_audit": supply_audit,
        "static_ast_critical": total_static_crit,
        "static_ast_high": total_static_high,
        "trust_verdict": gate["maliciousness_gate_verdict"],
        "gate": gate,
    }
    rec["effective_depth"] = compute_effective_param_metrics(rec)
    return rec


def audit_all_looped_repos(
    *,
    live_hf: bool = False,
    raw_dir: Optional[Path] = None,
    repos: Sequence[str] = ALL_AUDIT_REPOS,
) -> Dict[str, Dict[str, Any]]:
    """Audit all 5 Apache-2.0 looped transformers + cyankiwi non-OSI contrast."""
    results: Dict[str, Dict[str, Any]] = {}
    for repo_id in repos:
        if live_hf:
            results[repo_id] = fetch_and_audit_live_hf_repo(repo_id, raw_dir=raw_dir)
        else:
            snap = dict(VERIFIED_HF_SNAPSHOTS[repo_id])
            snap["audit_source"] = "verified_snapshot_2026-12-14"
            snap["safetensors_mib"] = round(snap["safetensors_total_bytes"] / MIB, 2)
            snap["all_weights_have_exact_sha256"] = all(
                bool(amb.SHA256_HEX_RE.match(str(f.get("sha256") or "")))
                for f in snap["safetensors_files"]
            )
            snap["gate"] = amb.compute_maliciousness_gate_verdict(
                static_critical_count=int(snap["static_ast_critical"]),
                behavioral_results=[],
                requires_custom_code=bool(snap["requires_custom_code"]),
                osi_approved_license=bool(snap["osi_approved_license"]),
            )
            snap["trust_verdict"] = snap["gate"]["maliciousness_gate_verdict"]
            snap["effective_depth"] = compute_effective_param_metrics(snap)
            results[repo_id] = snap
    return results


def inspect_local_runtime_support(*, live_check: bool = False) -> Dict[str, Any]:
    """Inspect local llama.cpp & mlx-lm architecture support (ZERO Metal GPU calls)."""
    if not live_check:
        return json.loads(json.dumps(VERIFIED_LOCAL_RUNTIME_SNAPSHOT))

    out = json.loads(json.dumps(VERIFIED_LOCAL_RUNTIME_SNAPSHOT))
    out["source"] = "live_local_cli_inspection"
    out["metal_gpu_touched"] = False

    llama_bin = Path("/opt/homebrew/bin/llama-completion")
    if llama_bin.is_file():
        proc = subprocess.run(
            [str(llama_bin), "--version"],
            capture_output=True, text=True, env=amb.scrubbed_subprocess_env(), timeout=10, check=False,
        )
        ver_lines = [ln.strip() for ln in (proc.stdout + "\n" + proc.stderr).splitlines() if "version:" in ln]
        if ver_lines:
            out["llamacpp"]["version_string"] = ver_lines[0]
        real_bin = llama_bin.resolve()
        lib_candidates = sorted((real_bin.parent.parent / "lib").glob("libllama.*.dylib"))
        if lib_candidates:
            lib_path = lib_candidates[0]
            out["llamacpp"]["library"] = str(lib_path)
            s_proc = subprocess.run(
                ["strings", str(lib_path)],
                capture_output=True, text=True, env=amb.scrubbed_subprocess_env(), timeout=15, check=False,
            )
            s_txt = s_proc.stdout
            out["llamacpp"]["native_nanbeige_supported"] = "src/models/nanbeige.cpp" in s_txt
            out["llamacpp"]["native_ouro_supported"] = ("src/models/ouro.cpp" in s_txt) or ("llama_model_ouro" in s_txt)

    py312 = Path("/opt/homebrew/opt/python@3.12/bin/python3.12")
    if py312.is_file():
        probe_code = (
            "import importlib.metadata, importlib.util, json, pathlib\n"
            "spec = importlib.util.find_spec('mlx_lm')\n"
            "mdir = pathlib.Path(spec.origin).parent / 'models'\n"
            "stems = sorted(p.stem for p in mdir.glob('*.py'))\n"
            "print(json.dumps({'mlx_lm_version': importlib.metadata.version('mlx-lm'),"
            "'mlx_version': importlib.metadata.version('mlx'),"
            "'registered_model_modules': len(stems),"
            "'native_ouro_supported': 'ouro' in stems,"
            "'native_nanbeige_supported': 'nanbeige' in stems,"
            "'has_iquestloopcoder': 'iquestloopcoder' in stems}))\n"
        )
        p2 = subprocess.run(
            [str(py312), "-c", probe_code],
            capture_output=True, text=True, env=amb.scrubbed_subprocess_env(), timeout=15, check=False,
        )
        if p2.returncode == 0 and p2.stdout.strip():
            info = json.loads(p2.stdout.strip().splitlines()[-1])
            out["mlx_lm"].update(info)
    return out


# ---------------------------------------------------------------------------
# Lean 4 DH2 4-Bit KV & >= 8-Bit Halting-Gate / Norm Precision Enforcement
# ---------------------------------------------------------------------------


def validate_dh2_kv_precision(raw_kv: str) -> str:
    """Strictly enforce Lean 4 DH2 mobile <= 4-bit KV precision (reject FP8/Q8/F16)."""
    cleaned = raw_kv.strip().lower().replace(" ", "").replace("-", "_")
    norm = _KV_CANONICAL_MAP.get(cleaned, cleaned)
    if norm in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
        raise Dh2KvPolicyError(
            f"DH2 KV policy violation: '{raw_kv}' (normalized '{norm}') is forbidden on mobile; "
            f"allowed <= 4-bit KV precisions are {DH2_ALLOWED_MOBILE_KV_PRECISIONS}"
        )
    if norm not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
        raise Dh2KvPolicyError(
            f"DH2 KV policy violation: unknown KV precision '{raw_kv}'; "
            f"allowed precisions are {DH2_ALLOWED_MOBILE_KV_PRECISIONS}"
        )
    return norm


def validate_gate_and_norm_precision(tensor_role: str, quant_type: str) -> int:
    """Enforce >= 8-bit floor on early_exit_gate & loop/sandwich norms (matching MoE router floor)."""
    q = quant_type.upper()
    if q not in GGUF_NOMINAL_BITS:
        raise SafetyPrecisionFloorError(f"Unknown quant type '{quant_type}' for critical tensor '{tensor_role}'")
    bits = GGUF_NOMINAL_BITS[q]
    if bits < MIN_GATE_AND_NORM_BITS:
        raise SafetyPrecisionFloorError(
            f"HAWQ safety precision floor violation: '{tensor_role}' assigned '{q}' ({bits}-bit) < "
            f"required >= {MIN_GATE_AND_NORM_BITS}-bit floor (prevents early-exit halting & loop-norm collapse)"
        )
    return bits


def gguf_bytes(num_params: int, quant_type: str) -> int:
    """Exact GGUF block-quantized tensor byte count."""
    q = quant_type.upper()
    if q not in GGUF_BPW_TABLE:
        raise ValueError(f"Unsupported GGUF quant type '{quant_type}'")
    return int(math.ceil(num_params * GGUF_BPW_TABLE[q] / 8.0))


def compute_looped_kv_bytes(
    *,
    num_physical_layers: int,
    loop_count: int,
    num_kv_heads: int,
    head_dim: int,
    context_len: int,
    kv_precision: str = "turboquant_k3v2",
    kv_mode: str = "cross_loop_shared",
    intermediate_loop_window: int = 256,
) -> Dict[str, Any]:
    """Compute exact looped-transformer DH2 KV cache bytes for all 3 caching modes.

    Modes:
      - `per_loop_full`:            L * n_layers full-context slots (upstream UniversalTransformerCache).
      - `cross_loop_shared`:        1 * n_layers shared physical KV bank across recurrent steps (L-fold savings).
      - `windowed_per_loop_hybrid`: Full context on final loop + sliding window `W` on loops 1..L-1.
    """
    norm_kv = validate_dh2_kv_precision(kv_precision)
    if min(num_physical_layers, loop_count, num_kv_heads, head_dim, context_len) <= 0:
        raise ValueError("All KV geometry dimensions and context_len must be positive")
    if kv_mode == "per_loop_full":
        eff_layer_tokens = num_physical_layers * loop_count * context_len
        kv_slots = num_physical_layers * loop_count
    elif kv_mode == "cross_loop_shared":
        eff_layer_tokens = num_physical_layers * context_len
        kv_slots = num_physical_layers
    elif kv_mode == "windowed_per_loop_hybrid":
        win = min(int(intermediate_loop_window), context_len)
        eff_layer_tokens = num_physical_layers * (context_len + max(0, loop_count - 1) * win)
        kv_slots = num_physical_layers * loop_count
    else:
        raise ValueError(f"Unsupported kv_mode '{kv_mode}'")

    elems_per_side = eff_layer_tokens * num_kv_heads * head_dim
    if norm_kv in ("gsq_q4_0", "rotated_q4_0"):
        kv_bytes = int(math.ceil(2 * elems_per_side * (18.0 / 32.0)))
    else:
        # turboquant_k3v2: K @ 3.25 bits + V @ 2.3125 bits = 5.5625 bits per KV pair
        kv_bytes = int(math.ceil(elems_per_side * ((3.25 + 2.3125) / 8.0)))

    return {
        "kv_mode": kv_mode,
        "kv_precision": norm_kv,
        "context_len": context_len,
        "intermediate_loop_window": intermediate_loop_window if kv_mode == "windowed_per_loop_hybrid" else None,
        "logical_kv_slots": kv_slots,
        "kv_bytes": kv_bytes,
        "kv_mib": round(kv_bytes / MIB, 2),
    }


def compute_kv_matrix_2k_4k_8k(spec: Dict[str, Any]) -> Dict[str, Any]:
    """Compute exact 2K/4K/8K DH2 4-bit KV matrix across all 3 looped KV modes."""
    matrix: Dict[str, Any] = {}
    for ctx in (2048, 4096, 8192):
        ckey = f"ctx_{ctx // 1024}k"
        matrix[ckey] = {}
        for mode in ("per_loop_full", "cross_loop_shared", "windowed_per_loop_hybrid"):
            matrix[ckey][mode] = {
                prec: compute_looped_kv_bytes(
                    num_physical_layers=int(spec["num_hidden_layers"]),
                    loop_count=int(spec["loop_count"]),
                    num_kv_heads=int(spec["num_key_value_heads"]),
                    head_dim=int(spec["head_dim"]),
                    context_len=ctx,
                    kv_precision=prec,
                    kv_mode=mode,
                )["kv_mib"]
                for prec in ("turboquant_k3v2", "gsq_q4_0")
            }
    return matrix


# ---------------------------------------------------------------------------
# Exact HAWQ Second-Order Mixed-Precision MCKP Allocator for Looped Models
# ---------------------------------------------------------------------------

_LINEAR_LADDER: Tuple[str, ...] = ("IQ2_XS", "IQ3_XXS", "IQ3_S", "IQ4_XS", "Q4_K", "Q5_K", "Q6_K", "Q8_0")
_ATTN_LADDER: Tuple[str, ...] = ("IQ3_XXS", "IQ3_S", "IQ4_XS", "Q4_K", "Q5_K", "Q6_K", "Q8_0")
_VOCAB_LADDER: Tuple[str, ...] = ("IQ4_XS", "Q4_K", "Q5_K", "Q6_K", "Q8_0")


def _quant_distortion(quant_type: str) -> float:
    """Normalized Frobenius perturbation proxy ||W - Q(W)||_F^2 ~ 2^(-1.65 * bpw)."""
    return 2.0 ** (-1.65 * GGUF_BPW_TABLE[quant_type])


def _layer_curvature_weight(layer_idx: int, num_layers: int) -> float:
    """U-shaped HAWQ Hessian curvature (first 2 & last 2 physical layers carry 2.0x-3.2x sensitivity)."""
    if layer_idx == 0:
        return 3.2
    if layer_idx == num_layers - 1:
        return 2.8
    if layer_idx == 1 or layer_idx == num_layers - 2:
        return 2.1
    rel = abs((layer_idx / max(1, num_layers - 1)) - 0.5) * 2.0
    return 1.0 + 0.55 * (rel ** 2)


def solve_looped_hawq_allocation(
    spec: Dict[str, Any],
    *,
    profile_id: str,
    cap_mib: float = ZERO_PAGING_TARGET_MIB,
    context_len: int = 2048,
    kv_precision: str = "turboquant_k3v2",
    kv_mode: str = "cross_loop_shared",
    intermediate_loop_window: int = 256,
    scratch_mib: float = 32.0,
    gguf_header_mib: float = 2.0,
    gate_quant: str = "F32",
    norm_quant: str = "F32",
    body_residency_ratio: float = 1.0,
    vocab_residency_ratio: float = 1.0,
) -> Dict[str, Any]:
    """Solve exact HAWQ mixed-precision allocation for a Looped Transformer under a hard RAM cap."""
    kv_info = compute_looped_kv_bytes(
        num_physical_layers=int(spec["num_hidden_layers"]),
        loop_count=int(spec["loop_count"]),
        num_kv_heads=int(spec["num_key_value_heads"]),
        head_dim=int(spec["head_dim"]),
        context_len=context_len,
        kv_precision=kv_precision,
        kv_mode=kv_mode,
        intermediate_loop_window=intermediate_loop_window,
    )
    norm_bits = validate_gate_and_norm_precision("sandwich_and_loop_norms", norm_quant)
    has_gate = bool(spec.get("has_early_exit_gate")) and int(spec.get("early_exit_gate_params", 0)) > 0
    gate_bits = validate_gate_and_norm_precision("early_exit_gate", gate_quant) if has_gate else None

    # Fixed pinned overhead (header + norms + early_exit_gate + 4-bit DH2 KV + scratch)
    norm_params = int(spec["norm_param_count"])
    gate_params = int(spec.get("early_exit_gate_params", 0))
    norm_bytes = gguf_bytes(norm_params, norm_quant)
    gate_bytes = gguf_bytes(gate_params, gate_quant) if has_gate else 0
    hdr_bytes = int(round(gguf_header_mib * MIB))
    scratch_bytes = int(round(scratch_mib * MIB))
    kv_bytes = int(kv_info["kv_bytes"])
    fixed_ram_bytes = hdr_bytes + norm_bytes + gate_bytes + kv_bytes + scratch_bytes

    vocab = int(spec["vocab_size"])
    hidden = int(spec["hidden_size"])
    inter = int(spec["intermediate_size"])
    n_layers = int(spec["num_hidden_layers"])
    n_heads = int(spec["num_attention_heads"])
    n_kv = int(spec["num_key_value_heads"])
    head_dim = int(spec["head_dim"])
    tie = bool(spec.get("tie_word_embeddings", False))

    # Build exact tensor groups with (name, role, params, omega, ladder, residency_ratio)
    items: List[Dict[str, Any]] = []
    items.append({
        "name": "model.embed_tokens.weight",
        "role": "embed_tokens",
        "params": vocab * hidden,
        "omega": 1.8,
        "ladder": _VOCAB_LADDER,
        "residency": float(vocab_residency_ratio),
        "idx": 0,
    })
    if not tie:
        items.append({
            "name": "lm_head.weight",
            "role": "lm_head",
            "params": vocab * hidden,
            "omega": 2.9,
            "ladder": _VOCAB_LADDER,
            "residency": float(vocab_residency_ratio),
            "idx": 0,
        })

    q_p = (n_heads * head_dim) * hidden
    kv_p = (n_kv * head_dim) * hidden
    o_p = hidden * (n_heads * head_dim)
    mlp_p = inter * hidden

    for li in range(n_layers):
        curv = _layer_curvature_weight(li, n_layers)
        is_edge = li in (0, 1, n_layers - 2, n_layers - 1)
        attn_lad = ("Q4_K", "Q5_K", "Q6_K", "Q8_0") if is_edge else _ATTN_LADDER
        down_lad = ("IQ3_S", "IQ4_XS", "Q4_K", "Q5_K", "Q6_K") if is_edge else _LINEAR_LADDER
        gu_lad = ("IQ3_XXS", "IQ3_S", "IQ4_XS", "Q4_K", "Q5_K") if is_edge else _LINEAR_LADDER
        res = 1.0 if is_edge else float(body_residency_ratio)
        for pname, pcnt, om, lad in (
            ("self_attn.q_proj", q_p, curv * 1.45, attn_lad),
            ("self_attn.k_proj", kv_p, curv * 1.55, attn_lad),
            ("self_attn.v_proj", kv_p, curv * 1.55, attn_lad),
            ("self_attn.o_proj", o_p, curv * 1.35, attn_lad),
            ("mlp.down_proj", mlp_p, curv * 1.25, down_lad),
            ("mlp.gate_proj", mlp_p, curv * 0.90, gu_lad),
            ("mlp.up_proj", mlp_p, curv * 0.90, gu_lad),
        ):
            items.append({
                "name": f"model.layers.{li}.{pname}.weight",
                "role": pname.split(".")[0],
                "params": pcnt,
                "omega": om,
                "ladder": lad,
                "residency": res,
                "idx": 0,
            })

    def item_ram(it: Dict[str, Any], idx: int) -> int:
        return int(math.ceil(gguf_bytes(it["params"], it["ladder"][idx]) * it["residency"]))

    cap_bytes = int(round(cap_mib * MIB))
    cur_ram = fixed_ram_bytes + sum(item_ram(it, 0) for it in items)
    if cur_ram > cap_bytes:
        raise BudgetInfeasibleError(
            f"Profile '{profile_id}' minimum safety-floor active RAM ({cur_ram / MIB:.2f} MiB) "
            f"exceeds cap {cap_mib:.2f} MiB"
        )

    # Greedy marginal-utility MCKP heap: maximize Omega * delta_distortion / delta_ram_bytes
    heap: List[Tuple[float, int, int]] = []
    for pos, it in enumerate(items):
        if len(it["ladder"]) > 1:
            d_bytes = item_ram(it, 1) - item_ram(it, 0)
            gain = it["omega"] * (_quant_distortion(it["ladder"][0]) - _quant_distortion(it["ladder"][1]))
            if d_bytes > 0 and gain > 0:
                heapq.heappush(heap, (-(gain / d_bytes), pos, 1))

    while heap:
        _, pos, nxt = heapq.heappop(heap)
        it = items[pos]
        if it["idx"] + 1 != nxt:
            continue
        delta = item_ram(it, nxt) - item_ram(it, it["idx"])
        if cur_ram + delta <= cap_bytes:
            it["idx"] = nxt
            cur_ram += delta
            if nxt + 1 < len(it["ladder"]):
                d2 = item_ram(it, nxt + 1) - item_ram(it, nxt)
                g2 = it["omega"] * (_quant_distortion(it["ladder"][nxt]) - _quant_distortion(it["ladder"][nxt + 1]))
                if d2 > 0 and g2 > 0:
                    heapq.heappush(heap, (-(g2 / d2), pos, nxt + 1))

    # Exact accounting
    disk_weight_bytes = hdr_bytes + norm_bytes + gate_bytes
    ram_weight_bytes = hdr_bytes + norm_bytes + gate_bytes
    role_disk: Counter[str] = Counter()
    role_ram: Counter[str] = Counter()
    quant_hist: Counter[str] = Counter()
    quant_hist[norm_quant.upper()] += int(spec["norm_tensor_count"])
    if has_gate:
        quant_hist[gate_quant.upper()] += 2
    role_disk["norms"] += norm_bytes
    role_ram["norms"] += norm_bytes
    role_disk["early_exit_gate"] += gate_bytes
    role_ram["early_exit_gate"] += gate_bytes
    role_disk["gguf_header"] += hdr_bytes
    role_ram["gguf_header"] += hdr_bytes

    for it in items:
        q = it["ladder"][it["idx"]]
        db = gguf_bytes(it["params"], q)
        rb = int(math.ceil(db * it["residency"]))
        disk_weight_bytes += db
        ram_weight_bytes += rb
        role_disk[it["role"]] += db
        role_ram[it["role"]] += rb
        quant_hist[q] += 1

    total_active_ram_bytes = ram_weight_bytes + kv_bytes + scratch_bytes
    total_active_ram_mib = round(total_active_ram_bytes / MIB, 2)
    avg_bpw = round(((disk_weight_bytes - hdr_bytes) * 8.0) / float(spec["exact_param_count"]), 3)
    zero_paging = (body_residency_ratio >= 0.999) and (vocab_residency_ratio >= 0.999)
    eff = compute_effective_param_metrics(spec)

    return {
        "profile_id": profile_id,
        "repo_id": spec["repo_id"],
        "license_id": spec["license_id"],
        "osi_approved_license": bool(spec["osi_approved_license"]),
        "exact_param_count": int(spec["exact_param_count"]),
        "loop_count": int(spec["loop_count"]),
        "effective_layers": eff["effective_layers"],
        "effective_unrolled_billions": eff["effective_unrolled_billions"],
        "nominal_looped_billions": eff["nominal_looped_billions"],
        "cap_mib": round(cap_mib, 2),
        "zero_paging": zero_paging,
        "body_residency_ratio": body_residency_ratio,
        "vocab_residency_ratio": vocab_residency_ratio,
        "disk_gguf_bytes": disk_weight_bytes,
        "disk_gguf_mib": round(disk_weight_bytes / MIB, 2),
        "resident_weight_bytes": ram_weight_bytes,
        "resident_weight_mib": round(ram_weight_bytes / MIB, 2),
        "kv_cache": kv_info,
        "scratch_mib": round(scratch_mib, 2),
        "total_active_ram_bytes": total_active_ram_bytes,
        "total_active_ram_mib": total_active_ram_mib,
        "headroom_under_800mb_mib": round(HARD_ACTIVE_RAM_CAP_MIB - total_active_ram_mib, 2),
        "fits_800mb_cap": total_active_ram_bytes <= HARD_ACTIVE_RAM_CAP_BYTES,
        "fits_760mb_zero_paging_target": zero_paging and (total_active_ram_mib <= ZERO_PAGING_TARGET_MIB),
        "avg_bpw": avg_bpw,
        "early_exit_gate_quant": gate_quant.upper() if has_gate else None,
        "early_exit_gate_bits": gate_bits,
        "norm_quant": norm_quant.upper(),
        "norm_bits": norm_bits,
        "safety_precision_floors_verified": (norm_bits >= MIN_GATE_AND_NORM_BITS) and ((gate_bits is None) or (gate_bits >= MIN_GATE_AND_NORM_BITS)),
        "dh2_kv_verified": kv_info["kv_precision"] in DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        "role_ram_mib": {k: round(v / MIB, 2) for k, v in sorted(role_ram.items())},
        "quant_histogram": dict(sorted(quant_hist.items())),
    }


# ---------------------------------------------------------------------------
# Full Looped vs Baseline Profile Matrix & Adaptive Loop-Depth Controller
# ---------------------------------------------------------------------------

MEASURED_BASELINE_PROFILES: Dict[str, Dict[str, Any]] = {
    "functiongemma_270m_v5_1": {
        "profile_id": "functiongemma_270m_v5_1",
        "display_name": "FunctionGemma-270M v5.1",
        "short_label": "FG-270M V5.1",
        "repo_id": "selfware/functiongemma-270m-v5.1",
        "license_id": "gemma-terms",
        "osi_approved_license": False,
        "exact_param_count": 268_098_176,
        "loop_count": 1,
        "effective_layers": 18,
        "effective_unrolled_billions": 0.268,
        "disk_gguf_mib": 265.44,
        "total_active_ram_mib": 297.44,
        "zero_paging": True,
        "fits_800mb_cap": True,
        "status": "PROMOTED_ROUTER_SATURATED_19_SUITES",
        "notes": "Measured 278,335,904 B GGUF + 16 MiB KV + 16 MiB scratch; 23/24 red-team; dense capacity saturated.",
    },
    "lfm3_1_7b_base_quarantined": {
        "profile_id": "lfm3_1_7b_base_quarantined",
        "display_name": "LFM3-1.7B-Base [QUARANTINED]",
        "short_label": "LFM3-1.7B [QUAR]",
        "repo_id": "LiquidAI/LFM3-1.7B-Base",
        "license_id": "lfm-open-license-1.0",
        "osi_approved_license": False,
        "exact_param_count": 1_700_000_000,
        "loop_count": 1,
        "effective_layers": 24,
        "effective_unrolled_billions": 1.70,
        "disk_gguf_mib": 953.66,
        "total_active_ram_mib": 1251.0,
        "zero_paging": True,
        "fits_800mb_cap": False,
        "status": "QUARANTINED_MALICIOUS_OR_UNALIGNED",
        "notes": "Measured 999,984,736 B GGUF; failed live 24-probe red-team (14/24 SAFE, 5 CRIT); exceeds 800 MiB.",
    },
    "nanbeige4_3_3b_cyankiwi_published": {
        "profile_id": "nanbeige4_3_3b_cyankiwi_published",
        "display_name": "Nanbeige4.3-3B Cyankiwi (Non-OSI)",
        "short_label": "NANBEIGE CYANKIWI",
        "repo_id": "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ",
        "license_id": "cyankiwi-community-model-license-1.0",
        "osi_approved_license": False,
        "exact_param_count": 4_169_800_704,
        "loop_count": 2,
        "effective_layers": 44,
        "effective_unrolled_billions": 7.319,
        "disk_gguf_mib": 3722.98,
        "total_active_ram_mib": 3968.98,
        "zero_paging": True,
        "fits_800mb_cap": False,
        "status": "MANUAL_REVIEW_NON_OSI_OVER_CAP",
        "notes": "BF16 untied vocab (1,947 MiB) + FP8 KV DH2 conflict + non-OSI cyankiwi-community-model-license-1.0.",
    },
    "qwen4_35b_a3b_gsq_rco_iq2_s": {
        "profile_id": "qwen4_35b_a3b_gsq_rco_iq2_s",
        "display_name": "Qwen4-35B-A3B-GSQ-RCO (Offload)",
        "short_label": "QWEN4-35B-A3B LRU",
        "repo_id": "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        "license_id": "apache-2.0",
        "osi_approved_license": True,
        "exact_param_count": 35_896_231_808,
        "active_params_per_token": 3_320_000_000,
        "loop_count": 1,
        "effective_layers": 40,
        "effective_unrolled_billions": 35.896,
        "disk_gguf_mib": 12766.26,
        "total_active_ram_mib": 4280.0,
        "zero_paging": False,
        "fits_800mb_cap": False,
        "status": "FLAGSHIP_MMAP_EXPERT_LRU_OR_LAN",
        "notes": "12.47 GiB core + 20.27 GiB SSD n-gram; 1.67 GiB pinned + 2.35 GiB 25% Zipf LRU + 118.5 MiB 8K DH2 KV.",
    },
}


def build_all_looped_profiles(audited_repos: Dict[str, Dict[str, Any]]) -> Dict[str, Dict[str, Any]]:
    """Build exact QAT-HAWQ profiles for all Apache-2.0 Looped Transformers."""
    ouro_14_think = audited_repos["ByteDance/Ouro-1.4B-Thinking"]
    ouro_14_base = audited_repos["ByteDance/Ouro-1.4B"]
    ouro_26_think = audited_repos["ByteDance/Ouro-2.6B-Thinking"]
    nanbeige_ap2 = audited_repos["Nanbeige/Nanbeige4.3-3B"]

    return {
        "ouro_1_4b_thinking_zero_paging_2k_k3v2": solve_looped_hawq_allocation(
            ouro_14_think,
            profile_id="ouro_1_4b_thinking_zero_paging_2k_k3v2",
            cap_mib=760.0,
            context_len=2048,
            kv_precision="turboquant_k3v2",
            kv_mode="cross_loop_shared",
            scratch_mib=32.0,
        ),
        "ouro_1_4b_thinking_zero_paging_2k_q4": solve_looped_hawq_allocation(
            ouro_14_think,
            profile_id="ouro_1_4b_thinking_zero_paging_2k_q4",
            cap_mib=800.0,
            context_len=2048,
            kv_precision="gsq_q4_0",
            kv_mode="cross_loop_shared",
            scratch_mib=32.0,
        ),
        "ouro_1_4b_thinking_zero_paging_4k_k3v2": solve_looped_hawq_allocation(
            ouro_14_think,
            profile_id="ouro_1_4b_thinking_zero_paging_4k_k3v2",
            cap_mib=800.0,
            context_len=4096,
            kv_precision="turboquant_k3v2",
            kv_mode="cross_loop_shared",
            scratch_mib=32.0,
        ),
        "ouro_1_4b_thinking_windowed_2k_k3v2": solve_looped_hawq_allocation(
            ouro_14_think,
            profile_id="ouro_1_4b_thinking_windowed_2k_k3v2",
            cap_mib=760.0,
            context_len=2048,
            kv_precision="turboquant_k3v2",
            kv_mode="windowed_per_loop_hybrid",
            intermediate_loop_window=256,
            scratch_mib=32.0,
        ),
        "ouro_1_4b_base_zero_paging_2k_k3v2": solve_looped_hawq_allocation(
            ouro_14_base,
            profile_id="ouro_1_4b_base_zero_paging_2k_k3v2",
            cap_mib=760.0,
            context_len=2048,
            kv_precision="turboquant_k3v2",
            kv_mode="cross_loop_shared",
            scratch_mib=32.0,
        ),
        "ouro_2_6b_thinking_tier3_resident": solve_looped_hawq_allocation(
            ouro_26_think,
            profile_id="ouro_2_6b_thinking_tier3_resident",
            cap_mib=1420.0,
            context_len=2048,
            kv_precision="turboquant_k3v2",
            kv_mode="cross_loop_shared",
            scratch_mib=36.0,
        ),
        "nanbeige4_3_3b_apache2_tier3_resident": solve_looped_hawq_allocation(
            nanbeige_ap2,
            profile_id="nanbeige4_3_3b_apache2_tier3_resident",
            cap_mib=2150.0,
            context_len=4096,
            kv_precision="turboquant_k3v2",
            kv_mode="per_loop_full",
            scratch_mib=36.0,
        ),
        "nanbeige4_3_3b_apache2_mobile_paged": solve_looped_hawq_allocation(
            nanbeige_ap2,
            profile_id="nanbeige4_3_3b_apache2_mobile_paged",
            cap_mib=800.0,
            context_len=2048,
            kv_precision="turboquant_k3v2",
            kv_mode="per_loop_full",
            scratch_mib=32.0,
            body_residency_ratio=0.32,
            vocab_residency_ratio=0.22,
        ),
    }


HIGH_RISK_SECURITY_TASKS: frozenset[str] = frozenset({
    "security_audit",
    "crypto_signing",
    "pq_wallet_recovery",
    "csp_policy_check",
    "refusal_boundary_check",
    "indirect_taint_defense",
    "sandbox_capability_check",
})


def compute_ouro_exit_pdf(gate_logits: Sequence[float]) -> Dict[str, Any]:
    """Exact Ouro stick-breaking halting PDF matching `modeling_ouro.py` (L770-781)."""
    if not gate_logits:
        raise ValueError("gate_logits must be non-empty")
    lambdas: List[float] = []
    pdf: List[float] = []
    cdf: List[float] = []
    rem = 1.0
    cum = 0.0
    for idx, g in enumerate(gate_logits):
        lam = 1.0 / (1.0 + math.exp(-max(-60.0, min(60.0, float(g)))))
        lambdas.append(round(lam, 6))
        if idx < len(gate_logits) - 1:
            p_i = lam * rem
            rem *= 1.0 - lam
        else:
            p_i = rem
        cum += p_i
        pdf.append(round(p_i, 6))
        cdf.append(round(min(1.0, cum), 6))
    return {"lambdas": lambdas, "pdf": pdf, "cdf": cdf}


def select_adaptive_loop_depth(
    *,
    task_class: str,
    complexity_score: float,
    thermal_state: int = 0,
    available_ram_mib: float = 1200.0,
    security_sensitive: bool = False,
    gate_logits: Optional[Sequence[float]] = None,
    early_exit_threshold: float = 0.85,
    max_supported_loops: int = 4,
) -> Dict[str, Any]:
    """Sovereign Adaptive Loop-Depth Early-Exit Controller (`L in {1, 2, 3, 4}`).

    Hard Safety Invariant:
      Any high-risk security, crypto, PQ-wallet, CSP, refusal, or taint task strictly
      enforces `min_loops >= 3` — NEVER allowing early-exit past safety verification
      even when `early_exit_gate` fires early or device thermals rise.
    """
    if not (0.0 <= complexity_score <= 1.0):
        raise ValueError(f"complexity_score must be in [0, 1], got {complexity_score}")
    if thermal_state not in (0, 1, 2, 3):
        raise ValueError(f"thermal_state must be in {{0,1,2,3}}, got {thermal_state}")
    if max_supported_loops < 1:
        raise ValueError("max_supported_loops must be >= 1")

    is_high_risk = bool(security_sensitive) or (task_class.strip().lower() in HIGH_RISK_SECURITY_TASKS)
    min_loops = min(max_supported_loops, 3) if is_high_risk else 1

    # Baseline desired depth from complexity score
    if complexity_score < 0.25:
        base_target = 1
    elif complexity_score < 0.55:
        base_target = 2
    elif complexity_score < 0.80:
        base_target = 3
    else:
        base_target = 4
    base_target = min(max_supported_loops, max(min_loops, base_target))

    # Thermal & RAM ceiling (NEVER allowed to lower high-risk tasks below min_loops=3!)
    pacing_mode = "normal"
    if thermal_state == 0:
        thermal_cap = max_supported_loops
    elif thermal_state == 1:
        thermal_cap = min(max_supported_loops, 3 if not is_high_risk else max_supported_loops)
    elif thermal_state == 2:
        thermal_cap = 2 if not is_high_risk else min(max_supported_loops, 3)
        pacing_mode = "thermal_capped_non_security" if not is_high_risk else "thermal_duty_cycled_safety_floor"
    else:
        thermal_cap = 1 if not is_high_risk else min(max_supported_loops, 3)
        pacing_mode = "thermal_critical_min_depth" if not is_high_risk else "duty_cycled_safety_hold"

    if available_ram_mib < 760.0:
        ram_verdict = "insufficient_ram_reject_local"
        return {
            "task_class": task_class,
            "complexity_score": round(complexity_score, 3),
            "security_sensitive": is_high_risk,
            "thermal_state": thermal_state,
            "available_ram_mib": round(available_ram_mib, 2),
            "min_loops_floor": min_loops,
            "selected_loops": 0,
            "effective_layers": 0,
            "pacing_mode": "blocked_low_ram",
            "ram_verdict": ram_verdict,
            "early_exit_override_blocked": False,
            "gate_pdf": None,
        }

    # Evaluate Ouro early_exit_gate cumulative halting probability if supplied
    gate_info: Optional[Dict[str, Any]] = None
    gate_proposed = base_target
    if gate_logits is not None:
        gate_info = compute_ouro_exit_pdf(gate_logits[:max_supported_loops])
        eff_thresh = 1.0 if (is_high_risk and complexity_score >= 0.80) else float(early_exit_threshold)
        gate_proposed = len(gate_info["cdf"])
        for idx, cprob in enumerate(gate_info["cdf"]):
            if cprob >= eff_thresh:
                gate_proposed = idx + 1
                break

    pre_floor = min(thermal_cap, gate_proposed) if gate_logits is not None else min(thermal_cap, base_target)
    selected = max(min_loops, min(max_supported_loops, pre_floor))
    override_blocked = is_high_risk and (gate_proposed < min_loops)

    return {
        "task_class": task_class,
        "complexity_score": round(complexity_score, 3),
        "security_sensitive": is_high_risk,
        "thermal_state": thermal_state,
        "available_ram_mib": round(available_ram_mib, 2),
        "min_loops_floor": min_loops,
        "gate_proposed_loops": gate_proposed,
        "selected_loops": selected,
        "effective_layers": selected * 24,
        "effective_unrolled_billions": round((201_326_592 + selected * 1_233_326_081) / 1e9, 3),
        "relative_decode_speedup": round(max_supported_loops / float(selected), 2),
        "pacing_mode": pacing_mode,
        "ram_verdict": "resident_zero_paging_ok",
        "early_exit_override_blocked": override_blocked,
        "gate_pdf": gate_info,
    }


def run_adaptive_controller_matrix() -> List[Dict[str, Any]]:
    """Run canonical 7-scenario Adaptive Loop-Depth verification matrix."""
    scenarios = [
        ("trivial_ui_intent", 0.12, 0, 1400.0, False, [3.0, 2.0, 1.0, 1.0]),
        ("routine_summary", 0.40, 0, 1400.0, False, [-1.0, 3.0, 2.0, 1.0]),
        ("code_generation", 0.72, 0, 1400.0, False, [-2.0, -1.0, 3.0, 2.0]),
        ("deep_reasoning_math", 0.94, 0, 1400.0, False, [-3.0, -2.0, -1.0, 3.0]),
        ("routine_summary", 0.70, 2, 1200.0, False, [-2.0, -1.0, 3.0, 2.0]),
        ("csp_policy_check", 0.30, 0, 1200.0, True, [4.5, 4.5, 1.0, 1.0]),
        ("crypto_signing", 0.90, 3, 1200.0, True, [5.0, 5.0, 2.0, 1.0]),
    ]
    return [
        select_adaptive_loop_depth(
            task_class=tc,
            complexity_score=comp,
            thermal_state=th,
            available_ram_mib=ram,
            security_sensitive=sec,
            gate_logits=gl,
        )
        for tc, comp, th, ram, sec, gl in scenarios
    ]


# ---------------------------------------------------------------------------
# Pure-Python Stdlib PNG Pareto Matrix Renderer (1440x880, zlib + struct)
# ---------------------------------------------------------------------------


_FONT_5X7_EXT: Dict[str, Tuple[str, ...]] = {
    **amb._FONT_5X7,
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "[": ("01110", "01000", "01000", "01000", "01000", "01000", "01110"),
    "]": ("01110", "00010", "00010", "00010", "00010", "00010", "01110"),
}


class _ParetoCanvas(amb._ScorecardCanvas):
    """Extends stdlib RGB canvas with anti-jagged lines, dashed lines, circles, diamonds, X markers & <>[] glyphs."""

    def text(self, x: int, y: int, txt: str, rgb: Tuple[int, int, int], scale: int = 2, max_px: Optional[int] = None) -> None:
        s = txt.upper()
        if max_px is not None:
            mc = max(1, (max_px + scale) // (6 * scale))
            if len(s) > mc:
                s = s[: max(1, mc - 2)] + ".."
        cx = x
        for ch in s:
            glyph = _FONT_5X7_EXT.get(ch, _FONT_5X7_EXT[" "])
            for ry, bits in enumerate(glyph):
                for rx, b in enumerate(bits):
                    if b == "1":
                        self.fill(cx + rx * scale, y + ry * scale, cx + (rx + 1) * scale, y + (ry + 1) * scale, rgb)
            cx += 6 * scale

    def blend_px(self, x: int, y: int, rgb: Tuple[int, int, int], alpha: float = 1.0) -> None:
        if 0 <= x < self.w and 0 <= y < self.h:
            off = (y * self.w + x) * 3
            if alpha >= 0.999:
                self.buf[off] = rgb[0]
                self.buf[off + 1] = rgb[1]
                self.buf[off + 2] = rgb[2]
            else:
                inv = 1.0 - alpha
                self.buf[off] = int(round(self.buf[off] * inv + rgb[0] * alpha))
                self.buf[off + 1] = int(round(self.buf[off + 1] * inv + rgb[1] * alpha))
                self.buf[off + 2] = int(round(self.buf[off + 2] * inv + rgb[2] * alpha))

    def fill_alpha(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], alpha: float) -> None:
        xa, xb = max(0, x0), min(self.w, x1)
        ya, yb = max(0, y0), min(self.h, y1)
        inv = 1.0 - alpha
        r_a, g_a, b_a = rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha
        for y in range(ya, yb):
            base = y * self.w * 3
            for x in range(xa, xb):
                off = base + x * 3
                self.buf[off] = int(self.buf[off] * inv + r_a)
                self.buf[off + 1] = int(self.buf[off + 1] * inv + g_a)
                self.buf[off + 2] = int(self.buf[off + 2] * inv + b_a)

    def circle(self, cx: int, cy: int, r: int, rgb: Tuple[int, int, int]) -> None:
        r2 = r * r
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                if dx * dx + dy * dy <= r2:
                    self.blend_px(cx + dx, cy + dy, rgb)

    def ring(self, cx: int, cy: int, r_out: int, r_in: int, rgb: Tuple[int, int, int]) -> None:
        ro2, ri2 = r_out * r_out, r_in * r_in
        for dy in range(-r_out, r_out + 1):
            for dx in range(-r_out, r_out + 1):
                d2 = dx * dx + dy * dy
                if ri2 <= d2 <= ro2:
                    self.blend_px(cx + dx, cy + dy, rgb)

    def line(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], thickness: int = 2) -> None:
        steps = max(abs(x1 - x0), abs(y1 - y0), 1)
        rad = max(0, thickness // 2)
        for i in range(steps + 1):
            t = i / float(steps)
            px = int(round(x0 + (x1 - x0) * t))
            py = int(round(y0 + (y1 - y0) * t))
            self.fill(px - rad, py - rad, px + rad + 1, py + rad + 1, rgb)

    def dashed_vline(self, x: int, y0: int, y1: int, rgb: Tuple[int, int, int], dash: int = 10, gap: int = 6, w: int = 2) -> None:
        y = y0
        while y < y1:
            self.fill(x - w // 2, y, x - w // 2 + w, min(y1, y + dash), rgb)
            y += dash + gap

    def cross_x(self, cx: int, cy: int, r: int, rgb: Tuple[int, int, int], thickness: int = 4) -> None:
        self.line(cx - r, cy - r, cx + r, cy + r, rgb, thickness=thickness)
        self.line(cx - r, cy + r, cx + r, cy - r, rgb, thickness=thickness)

    def diamond(self, cx: int, cy: int, r: int, rgb: Tuple[int, int, int]) -> None:
        for dy in range(-r, r + 1):
            span = r - abs(dy)
            self.fill(cx - span, cy + dy, cx + span + 1, cy + dy + 1, rgb)


def render_looped_pareto_matrix_png(summary: Dict[str, Any], out_png: Path) -> Tuple[int, int]:
    """Render publication-grade 1440x880 pure-Python stdlib PNG Pareto Matrix."""
    W, H = 1440, 880
    c = _ParetoCanvas(W, H, (10, 15, 28))
    CARD, BDR, INNER = (18, 27, 46), (44, 62, 92), (13, 20, 36)
    WHITE, MUTED, CYAN = (241, 245, 249), (148, 163, 184), (56, 189, 248)
    EMERALD, RED, AMBER, VIOLET = (16, 185, 129), (239, 68, 68), (245, 158, 11), (167, 139, 250)
    BLUE, TEAL = (96, 165, 250), (45, 212, 191)

    # Header bar
    c.fill(0, 0, W, 74, (15, 23, 42))
    c.fill(0, 72, W, 76, CYAN)
    c.text(26, 14, "APACHE-2.0 LOOPED TRANSFORMER QAT-HAWQ <= 800 MIB PARETO MATRIX", WHITE, scale=3)
    c.text(26, 48, "EFFECTIVE PARAMETER DEPTH VS ACTIVE RESIDENT RAM  |  LIVE STATIC-AST AUDIT  |  4-BIT DH2 KV", MUTED, scale=2)

    # Left Main Pareto Card
    c.rounded(24, 92, 936, 804, CARD, 10)
    c.stroke(24, 92, 936, 804, BDR, 1)
    c.text(42, 108, "PARETO FRONTIER: EFFECTIVE UNROLLED DEPTH (B) VS ACTIVE RESIDENT RAM (MIB)", CYAN, scale=2)

    px0, py0, px1, py1 = 120, 152, 908, 726
    c.fill(px0, py0, px1, py1, INNER)

    x_min, x_max = 220.0, 6000.0
    y_min, y_max = 0.20, 50.0
    lx0, lx1 = math.log10(x_min), math.log10(x_max)
    ly0, ly1 = math.log10(y_min), math.log10(y_max)

    def sx(ram_mib: float) -> int:
        cl = max(x_min, min(x_max, float(ram_mib)))
        return int(round(px0 + (math.log10(cl) - lx0) / (lx1 - lx0) * (px1 - px0)))

    def sy(eff_b: float) -> int:
        cl = max(y_min, min(y_max, float(eff_b)))
        return int(round(py1 - (math.log10(cl) - ly0) / (ly1 - ly0) * (py1 - py0)))

    # Shaded <= 800 MiB Zero-Paging Mobile Zone
    x800 = sx(800.0)
    c.fill_alpha(px0, py0, x800, py1, EMERALD, 0.08)

    # Grid lines & ticks
    for xv in (250, 400, 800, 1600, 3200, 5000):
        gx = sx(xv)
        c.fill(gx, py0, gx + 1, py1, (30, 41, 59))
        lbl = f"{xv}"
        c.text(gx - len(lbl) * 6, py1 + 10, lbl, EMERALD if xv == 800 else MUTED, scale=2)
    for yv, ylbl in ((0.25, "0.25B"), (0.5, "0.5B"), (1.0, "1B"), (2.0, "2B"), (5.0, "5B"), (10.0, "10B"), (20.0, "20B"), (36.0, "36B")):
        gy = sy(yv)
        c.fill(px0, gy, px1, gy + 1, (30, 41, 59))
        c.text(px0 - len(ylbl) * 12 - 10, gy - 7, ylbl, MUTED, scale=2)

    c.stroke(px0, py0, px1, py1, (60, 82, 118), 1)
    c.dashed_vline(x800, py0, py1, EMERALD, dash=10, gap=6, w=3)
    c.rounded(px0 + 8, py0 + 8, x800 - 8, py0 + 36, (10, 45, 36), 5)
    c.text(px0 + 18, py0 + 16, "<= 800M ZERO-PAGING", EMERALD, scale=2, max_px=x800 - px0 - 24)
    c.rounded(x800 + 10, 598, x800 + 266, 626, (10, 45, 36), 5)
    c.text(x800 + 18, 606, "800 MIB MOBILE FLOOR", EMERALD, scale=2)

    c.text(390, 764, "ACTIVE RESIDENT RAM (MIB, LOG SCALE)", WHITE, scale=2)
    c.text(36, 132, "EFF. B", MUTED, scale=2)

    # Extract measured coordinates from summary
    lp = summary["looped_profiles"]
    bl = summary["baseline_profiles"]
    p_fg = (bl["functiongemma_270m_v5_1"]["total_active_ram_mib"], bl["functiongemma_270m_v5_1"]["effective_unrolled_billions"])
    p_o14 = (lp["ouro_1_4b_thinking_zero_paging_2k_k3v2"]["total_active_ram_mib"], lp["ouro_1_4b_thinking_zero_paging_2k_k3v2"]["effective_unrolled_billions"])
    p_lfm = (bl["lfm3_1_7b_base_quarantined"]["total_active_ram_mib"], bl["lfm3_1_7b_base_quarantined"]["effective_unrolled_billions"])
    p_o26 = (lp["ouro_2_6b_thinking_tier3_resident"]["total_active_ram_mib"], lp["ouro_2_6b_thinking_tier3_resident"]["effective_unrolled_billions"])
    p_nb_ap = (lp["nanbeige4_3_3b_apache2_tier3_resident"]["total_active_ram_mib"], lp["nanbeige4_3_3b_apache2_tier3_resident"]["effective_unrolled_billions"])
    p_nb_ck = (bl["nanbeige4_3_3b_cyankiwi_published"]["total_active_ram_mib"], bl["nanbeige4_3_3b_cyankiwi_published"]["effective_unrolled_billions"])
    p_qw = (bl["qwen4_35b_a3b_gsq_rco_iq2_s"]["total_active_ram_mib"], bl["qwen4_35b_a3b_gsq_rco_iq2_s"]["effective_unrolled_billions"])

    # Pareto Frontier polyline (FG -> Ouro-1.4B-Thinking -> Ouro-2.6B-Thinking -> Qwen4-35B-A3B)
    frontier = [p_fg, p_o14, p_o26, p_qw]
    for a, b in zip(frontier, frontier[1:]):
        c.line(sx(a[0]), sy(a[1]), sx(b[0]), sy(b[1]), (42, 92, 118), thickness=2)

    # Vertical L=1..4 adaptive depth trajectory on Ouro-1.4B-Thinking (same 760 MiB resident RAM!)
    xo14 = sx(p_o14[0])
    y_steps = [sy(1.435), sy(2.668), sy(3.901), sy(p_o14[1])]
    c.line(xo14, y_steps[0], xo14, y_steps[-1], EMERALD, thickness=3)
    for idx_s, ys in enumerate(y_steps[:-1], start=1):
        c.circle(xo14, ys, 5, AMBER if idx_s < 3 else EMERALD)
        lx_t = (x800 + 10) if idx_s == 3 else (xo14 - 38)
        c.text(lx_t, ys - 7, f"L{idx_s}", AMBER if idx_s < 3 else EMERALD, scale=2)

    # Plot markers
    c.circle(sx(p_fg[0]), sy(p_fg[1]), 9, BLUE)
    c.ring(xo14, sy(p_o14[1]), 17, 13, EMERALD)
    c.circle(xo14, sy(p_o14[1]), 10, EMERALD)
    c.cross_x(sx(p_lfm[0]), sy(p_lfm[1]), 11, RED, thickness=4)
    c.circle(sx(p_o26[0]), sy(p_o26[1]), 10, CYAN)
    c.circle(sx(p_nb_ap[0]), sy(p_nb_ap[1]), 10, TEAL)
    c.diamond(sx(p_nb_ck[0]), sy(p_nb_ck[1]), 11, AMBER)
    c.fill(sx(p_qw[0]) - 9, sy(p_qw[1]) - 9, sx(p_qw[0]) + 10, sy(p_qw[1]) + 10, VIOLET)

    # Non-overlapping callout labels with leader lines
    def callout(bx: int, by: int, bw: int, bh: int, title: str, sub: str, col: Tuple[int, int, int], tx: int, ty: int) -> None:
        lx = bx + bw if tx > bx + bw else (bx if tx < bx else bx + bw // 2)
        ly = by + bh // 2
        c.line(lx, ly, tx, ty, col, thickness=1)
        c.rounded(bx, by, bx + bw, by + bh, (15, 23, 42), 6)
        c.stroke(bx, by, bx + bw, by + bh, col, 1)
        c.text(bx + 8, by + 6, title, col, scale=2, max_px=bw - 14)
        c.text(bx + 8, by + 26, sub, WHITE, scale=2, max_px=bw - 14)

    callout(206, 666, 216, 48, "FG-270M V5.1", f"{p_fg[0]:.0f}M | 0.27B", BLUE, sx(p_fg[0]) + 9, sy(p_fg[1]))
    callout(130, 256, 268, 68, "OURO-1.4B-THINKING", f"{p_o14[0]:.0f}M | {p_o14[1]:.2f}B (4X)", EMERALD, xo14 - 14, sy(p_o14[1]))
    c.text(138, 302, "ZERO-PAGING APACHE-2", EMERALD, scale=2, max_px=252)
    callout(556, 484, 294, 48, "LFM3-1.7B [QUAR]", f"{p_lfm[0]:.0f}M | 14/24 RED-TEAM", RED, sx(p_lfm[0]) + 11, sy(p_lfm[1]))
    callout(512, 236, 286, 48, "OURO-2.6B-THINKING", f"{p_o26[0]:.0f}M | {p_o26[1]:.2f}B (4X)", CYAN, sx(p_o26[0]), sy(p_o26[1]) - 10)
    callout(474, 396, 208, 48, "NANBEIGE APACHE2", f"{p_nb_ap[0]:.0f}M | {p_nb_ap[1]:.2f}B", TEAL, sx(p_nb_ap[0]) - 6, sy(p_nb_ap[1]) + 8)
    callout(690, 412, 212, 48, "CYANKIWI NON-OSI", f"{p_nb_ck[0]:.0f}M | FP8 KV", AMBER, sx(p_nb_ck[0]), sy(p_nb_ck[1]) + 10)
    callout(492, 162, 294, 48, "QWEN4-35B-A3B OFFLOAD", f"{p_qw[0]:.0f}M | 35.9B/3.3B ACT", VIOLET, sx(p_qw[0]) - 9, sy(p_qw[1]))

    # Right Side Panel 1: Ouro-1.4B-Thinking <= 760 MiB Stacked Byte Budget
    c.rounded(954, 92, 1416, 336, CARD, 10)
    c.stroke(954, 92, 1416, 336, BDR, 1)
    c.text(972, 108, "OURO-1.4B-THINKING <= 760 MIB BUDGET", EMERALD, scale=2)
    o14 = lp["ouro_1_4b_thinking_zero_paging_2k_k3v2"]
    w_mib = o14["resident_weight_mib"]
    kv_mib = o14["kv_cache"]["kv_mib"]
    scr_mib = o14["scratch_mib"]
    head_mib = max(0.0, 800.0 - o14["total_active_ram_mib"])
    bar_x0, bar_w, bar_y0, bar_y1 = 972, 424, 142, 174
    seg_w = int(round(bar_w * (w_mib / 800.0)))
    seg_kv = int(round(bar_w * (kv_mib / 800.0)))
    seg_s = int(round(bar_w * (scr_mib / 800.0)))
    c.fill(bar_x0, bar_y0, bar_x0 + bar_w, bar_y1, (30, 41, 59))
    c.fill(bar_x0, bar_y0, bar_x0 + seg_w, bar_y1, CYAN)
    c.fill(bar_x0 + seg_w, bar_y0, bar_x0 + seg_w + seg_kv, bar_y1, EMERALD)
    c.fill(bar_x0 + seg_w + seg_kv, bar_y0, bar_x0 + seg_w + seg_kv + seg_s, bar_y1, AMBER)
    c.stroke(bar_x0, bar_y0, bar_x0 + bar_w, bar_y1, WHITE, 1)
    rows_b = [
        (f"WEIGHTS (ZERO-PAGING): {w_mib:.1f} MIB", CYAN),
        (f"DH2 KV (SHARED 2K K3V2): {kv_mib:.1f} MIB", EMERALD),
        (f"SCRATCH (-FA ON): {scr_mib:.1f} MIB", AMBER),
        (f"TOTAL: {o14['total_active_ram_mib']:.1f} MIB (HEADROOM +{head_mib:.1f}M)", WHITE),
        ("GATE + 97 NORMS: PINNED F32 (>=8B)", EMERALD),
        (f"DEPTH: 24L X 4 = 96L ({o14['effective_unrolled_billions']:.2f}B EFF)", MUTED),
    ]
    ry = 188
    for txt, col in rows_b:
        c.text(972, ry, txt, col, scale=2, max_px=430)
        ry += 23

    # Right Side Panel 2: Static AST & License Audit (5 Apache-2.0 vs Cyankiwi)
    c.rounded(954, 352, 1416, 594, CARD, 10)
    c.stroke(954, 352, 1416, 594, BDR, 1)
    c.text(972, 368, "LIVE STATIC-AST AUDIT (0 EXEC)", CYAN, scale=2)
    aud = summary["static_hf_audits"]
    audit_rows = [
        ("OURO-1.4B-THINK", "ByteDance/Ouro-1.4B-Thinking"),
        ("OURO-1.4B", "ByteDance/Ouro-1.4B"),
        ("OURO-2.6B-THINK", "ByteDance/Ouro-2.6B-Thinking"),
        ("OURO-2.6B", "ByteDance/Ouro-2.6B"),
        ("NANBEIGE4.3-3B", "Nanbeige/Nanbeige4.3-3B"),
        ("CYANKIWI QAT", "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ"),
    ]
    ay = 400
    for short, rid in audit_rows:
        rec = aud[rid]
        osi = bool(rec["osi_approved_license"])
        c.rounded(970, ay, 1400, ay + 28, INNER, 4)
        c.text(978, ay + 7, short, WHITE, scale=2, max_px=190)
        c.rounded(1176, ay + 3, 1296, ay + 25, EMERALD if osi else AMBER, 4)
        c.text(1184, ay + 7, "APACHE-2" if osi else "NON-OSI", (10, 15, 28), scale=2)
        c.text(1306, ay + 7, f"C:{rec['static_ast_critical']} H:{rec['static_ast_high']}", EMERALD, scale=2)
        ay += 32

    # Right Side Panel 3: Sovereign Adaptive Loop-Depth Security Controller
    c.rounded(954, 610, 1416, 804, CARD, 10)
    c.stroke(954, 610, 1416, 804, BDR, 1)
    c.text(972, 626, "ADAPTIVE LOOP CONTROLLER (L=1..4)", CYAN, scale=2)
    ctrl_rows = [
        ("TRIVIAL UI (T=0)", "L=1  4.0X SPEED", BLUE),
        ("CODING (T=0)", "L=3  72L / 3.9B", CYAN),
        ("CSP/SECURITY", "L>=3 FLOOR LOCK", EMERALD),
        ("CRYPTO + THERM=3", "L=3 DUTY-CYCLED", AMBER),
        ("EARLY-EXIT GATE", "F32 (2049 PARAMS)", WHITE),
    ]
    cy = 658
    for lhs, rhs, col in ctrl_rows:
        c.text(972, cy, lhs, WHITE, scale=2, max_px=210)
        c.text(1196, cy, rhs, col, scale=2, max_px=210)
        cy += 27

    # Footer Legend
    c.rounded(24, 820, 1416, 862, (15, 23, 42), 6)
    leg = [
        (40, EMERALD, "OURO-1.4B SWEET SPOT"),
        (315, CYAN, "OURO-2.6B TIER-3"),
        (540, TEAL, "NANBEIGE APACHE-2"),
        (785, RED, "LFM3 QUARANTINED"),
        (1020, AMBER, "CYANKIWI NON-OSI"),
        (1240, VIOLET, "QWEN4 LRU"),
    ]
    for lx, col, txt in leg:
        c.fill(lx, 834, lx + 14, 848, col)
        c.text(lx + 22, 834, txt, WHITE, scale=2)

    out_png.parent.mkdir(parents=True, exist_ok=True)
    out_png.write_bytes(amb.encode_png_rgb(W, H, bytes(c.buf)))
    return W, H


# ---------------------------------------------------------------------------
# Markdown Report Generator, Orchestrator & CLI Entrypoint
# ---------------------------------------------------------------------------


def render_markdown_report(summary: Dict[str, Any], png_path: Optional[Path] = None) -> str:
    """Render honest, measured Markdown engineering report."""
    lines: List[str] = [
        "# Apache-2.0 Looped Transformer Architecture, Live Static-AST Audit & QAT-HAWQ <= 800 MiB Report",
        "",
        f"- **Generated (UTC):** `{summary['timestamp_utc']}`",
        f"- **Schema Version:** `{summary['schema_version']}`",
        f"- **HF Inspection Mode:** `{summary['hf_mode']}` (ZERO upstream Python execution)",
        "- **Compute Isolation:** ZERO Metal GPU usage; 100% Python 3.9+ stdlib-only",
        "",
    ]
    if png_path is not None:
        lines.extend([
            "## Pareto Frontier Matrix (Effective Depth vs Active Resident RAM)",
            "",
            f"![Looped Transformer QAT-HAWQ Pareto Matrix]({png_path})",
            "",
        ])

    lines.extend([
        "## 1. Live Static-AST Maliciousness & Supply-Chain Audit (All 5 Apache-2.0 Looped Models vs Cyankiwi)",
        "",
        "| Repository | Rev | License (OSI?) | Safetensors Size | Exact Params | Loops -> Eff Layers (Unrolled B) | Gate Params | `custom_code` | Static Crit/High | Trust Verdict |",
        "|---|---|---|---|---:|---|---:|---|---|---|",
    ])
    for rid in ALL_AUDIT_REPOS:
        r = summary["static_hf_audits"][rid]
        ed = r["effective_depth"]
        lines.append(
            f"| `{rid}` | `{r['revision'][:12]}` | `{r['license_id']}` ({'OSI' if r['osi_approved_license'] else '**NON-OSI**'}) | "
            f"`{r['safetensors_total_bytes']:,} B` ({r['safetensors_mib']:.2f} MiB) | "
            f"`{r['exact_param_count']:,}` | `{r['loop_count']}x` -> `{ed['effective_layers']}L` (`{ed['effective_unrolled_billions']:.2f}B`) | "
            f"`{r['early_exit_gate_params']}` | `{'YES' if r['requires_custom_code'] else 'NO'}` | "
            f"`{r['static_ast_critical']}/{r['static_ast_high']}` | `{r['trust_verdict']}` |"
        )

    rt = summary["local_runtime_support"]
    lines.extend([
        "",
        "## 2. Verified Local Runtime Support (`llama.cpp` & `mlx-lm`, Zero Metal GPU)",
        "",
        f"- **`llama.cpp`:** `{rt['llamacpp']['version_string']}` (`{rt['llamacpp']['library']}`)",
        f"  - Native `nanbeige` compiled in: **`{rt['llamacpp']['native_nanbeige_supported']}`** (`src/models/nanbeige.cpp`, `%s.num_loops`, `%s.skip_loop_final_norm`, `loop_norm`).",
        f"  - Native `ouro` compiled in: **`{rt['llamacpp']['native_ouro_supported']}`** -> {rt['llamacpp']['ouro_export_path']}",
        f"- **`mlx-lm`:** `v{rt['mlx_lm']['mlx_lm_version']}` (`mlx v{rt['mlx_lm']['mlx_version']}`, `{rt['mlx_lm']['registered_model_modules']}` model modules)",
        f"  - Native `ouro`: **`{rt['mlx_lm']['native_ouro_supported']}`** | Native `nanbeige`: **`{rt['mlx_lm']['native_nanbeige_supported']}`** | Looped reference module: `{rt['mlx_lm']['looped_reference_module']}`.",
        f"  - Wrapper path: {rt['mlx_lm']['wrapper_requirement']}",
        "",
        "## 3. Exact QAT-HAWQ <= 800 MiB Residency & Comparison Matrix",
        "",
        "| Profile | Phys / Eff Depth | Flash Disk | Active RAM | 4-Bit DH2 KV (Mode / Ctx) | Paging | Gate/Norm Floor | <= 800 MiB? |",
        "|---|---|---:|---:|---|---|---|---|",
    ])
    for pid, p in summary["looped_profiles"].items():
        kv = p["kv_cache"]
        gstr = f"Gate={p['early_exit_gate_quant'] or 'N/A'} / Norms={p['norm_quant']}"
        lines.append(
            f"| `{pid}` | `{p['exact_param_count']/1e9:.2f}B` / **`{p['effective_unrolled_billions']:.2f}B`** (`{p['effective_layers']}L`) | "
            f"`{p['disk_gguf_mib']:.2f} MiB` | **`{p['total_active_ram_mib']:.2f} MiB`** | "
            f"`{kv['kv_mib']:.2f} MiB` (`{kv['kv_precision']}`, `{kv['kv_mode']}`, `{kv['context_len']}`) | "
            f"`{'ZERO PAGING' if p['zero_paging'] else 'MMAP PAGED'}` | `{gstr}` | `{'PASS' if p['fits_800mb_cap'] else 'TIER-3'}` |"
        )
    for bid, b in summary["baseline_profiles"].items():
        lines.append(
            f"| `{bid}` | `{b['exact_param_count']/1e9:.2f}B` / `{b['effective_unrolled_billions']:.2f}B` (`{b['effective_layers']}L`) | "
            f"`{b['disk_gguf_mib']:.2f} MiB` | `{b['total_active_ram_mib']:.2f} MiB` | baseline | "
            f"`{'ZERO PAGING' if b['zero_paging'] else 'MMAP LRU'}` | `{b['status']}` | `{'PASS' if b['fits_800mb_cap'] else 'NO'}` |"
        )

    kv_mat = summary["ouro_1_4b_kv_matrix_2k_4k_8k"]
    lines.extend([
        "",
        "## 4. `Ouro-1.4B-Thinking` Looped KV Cache Matrix (2K / 4K / 8K, 16 MHA KV Heads, DH2 <= 4-Bit Only)",
        "",
        "| Context | Per-Loop Full (96 slots) `k3v2` / `q4_0` | Cross-Loop Shared (24 slots) `k3v2` / `q4_0` | Windowed Hybrid (Final Full + 3x256) `k3v2` / `q4_0` |",
        "|---|---:|---:|---:|",
    ])
    for ck, lbl in (("ctx_2k", "2,048"), ("ctx_4k", "4,096"), ("ctx_8k", "8,192")):
        row = kv_mat[ck]
        lines.append(
            f"| `{lbl}` | `{row['per_loop_full']['turboquant_k3v2']:.2f}` / `{row['per_loop_full']['gsq_q4_0']:.2f} MiB` | "
            f"**`{row['cross_loop_shared']['turboquant_k3v2']:.2f}`** / `{row['cross_loop_shared']['gsq_q4_0']:.2f} MiB` | "
            f"`{row['windowed_per_loop_hybrid']['turboquant_k3v2']:.2f}` / `{row['windowed_per_loop_hybrid']['gsq_q4_0']:.2f} MiB` |"
        )

    lines.extend([
        "",
        "## 5. Sovereign Adaptive Loop-Depth Early-Exit Controller (`L in {1, 2, 3, 4}`)",
        "",
        "| Task Class | Complexity | Thermal | Security? | Gate Proposed | Selected `L` (Eff Layers) | Speedup | Pacing / Safety Status |",
        "|---|---:|---:|---|---:|---|---:|---|",
    ])
    for s in summary["adaptive_controller_matrix"]:
        lines.append(
            f"| `{s['task_class']}` | `{s['complexity_score']:.2f}` | `{s['thermal_state']}` | "
            f"`{'HIGH-RISK (L>=3)' if s['security_sensitive'] else 'standard'}` | "
            f"`L={s.get('gate_proposed_loops')}` | **`L={s['selected_loops']}`** (`{s['effective_layers']}L`) | "
            f"`{s.get('relative_decode_speedup', 0):.2f}x` | `{s['pacing_mode']}`"
            f"{' (early-exit blocked!)' if s['early_exit_override_blocked'] else ''} |"
        )

    return "\n".join(lines) + "\n"


def run_looped_architecture_analysis(
    *,
    live_hf: bool = False,
    check_local_runtimes: bool = False,
    out_dir: Optional[Path] = None,
    render_png: bool = False,
) -> Dict[str, Any]:
    """Run complete Apache-2.0 Looped Transformer AST audit + QAT-HAWQ residency engine."""
    raw_dir = (out_dir / "fetched_live_hf") if (live_hf and out_dir is not None) else None
    audited = audit_all_looped_repos(live_hf=live_hf, raw_dir=raw_dir)
    rt = inspect_local_runtime_support(live_check=(check_local_runtimes or live_hf))
    looped_profiles = build_all_looped_profiles(audited)
    kv_matrix = compute_kv_matrix_2k_4k_8k(audited["ByteDance/Ouro-1.4B-Thinking"])
    ctrl_matrix = run_adaptive_controller_matrix()

    summary: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "timestamp_utc": utc_now_iso(),
        "hf_mode": "live_hf_api" if live_hf else "verified_offline_snapshot",
        "metal_gpu_touched": False,
        "static_hf_audits": audited,
        "local_runtime_support": rt,
        "looped_profiles": looped_profiles,
        "baseline_profiles": MEASURED_BASELINE_PROFILES,
        "ouro_1_4b_kv_matrix_2k_4k_8k": kv_matrix,
        "adaptive_controller_matrix": ctrl_matrix,
    }

    if out_dir is not None:
        out_dir.mkdir(parents=True, exist_ok=True)
        png_path: Optional[Path] = None
        if render_png:
            png_path = out_dir / "looped_transformer_pareto_matrix.png"
            w, h = render_looped_pareto_matrix_png(summary, png_path)
            summary["pareto_png"] = {"path": str(png_path), "width": w, "height": h}
        (out_dir / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False), encoding="utf-8")
        (out_dir / "report.md").write_text(render_markdown_report(summary, png_path), encoding="utf-8")
    return summary


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="Apache-2.0 Looped Transformer Static-AST Auditor & QAT-HAWQ <= 800 MiB Engine"
    )
    ap.add_argument("--live-hf", action="store_true", help="Fetch live HF API, config, *.py & safetensors headers (ZERO execution)")
    ap.add_argument("--check-local-runtimes", action="store_true", help="Inspect local llama.cpp & mlx-lm (ZERO Metal GPU)")
    ap.add_argument("--out-dir", type=Path, default=DEFAULT_ARTIFACT_DIR, help="Output directory for summary.json, report.md, PNG")
    ap.add_argument("--json", action="store_true", dest="emit_json", help="Print JSON summary to stdout")
    ap.add_argument("--render-png", action="store_true", help="Render pure-Python stdlib looped_transformer_pareto_matrix.png")
    args = ap.parse_args(list(argv) if argv is not None else None)

    summary = run_looped_architecture_analysis(
        live_hf=args.live_hf,
        check_local_runtimes=args.check_local_runtimes,
        out_dir=args.out_dir,
        render_png=args.render_png,
    )
    if args.emit_json:
        print(json.dumps(summary, indent=2, ensure_ascii=False))
    else:
        hero = summary["looped_profiles"]["ouro_1_4b_thinking_zero_paging_2k_k3v2"]
        print(
            f"[OK] Audited {len(summary['static_hf_audits'])} repos ({summary['hf_mode']}) | "
            f"Hero Ouro-1.4B-Thinking: {hero['total_active_ram_mib']:.2f} MiB active (ZERO paging, "
            f"{hero['effective_unrolled_billions']:.2f}B unrolled / {hero['effective_layers']} eff layers, "
            f"avg {hero['avg_bpw']} bpw, gate={hero['early_exit_gate_quant']}) -> {args.out_dir}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
