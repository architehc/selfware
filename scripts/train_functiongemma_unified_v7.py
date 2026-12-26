#!/usr/bin/env python3
"""Unified v7 FunctionGemma-270M QLoRA SFT + DPO Trainer & Recipe Verifier.

Status (`AGENTS.md` Rule 3): Unified v7 is currently a curated dataset, recipe,
and training/verification harness — NOT yet a trained, exported, or promoted
production model until `--train`, GGUF export, sealed holdout evaluation, and
physical-device promotion gates succeed. The *target* serving contract for the
candidate once trained/promoted is <=4-bit GSQ-RCO weights in one shared mmap
section and a per-instance 3-4 bit GSQ-RCO KV cache (`gsq_q4_0`) up to 32_768
tokens (see ``scripts/gsq_rco_serving_contract.py``).


100% Python 3.9+ standard-library at module import time (bare-venv CI safe):
`mlx` and `mlx_lm` are strictly lazy-imported ONLY when live GPU training (`--train`)
is executed. `--verify-dataset`, `--dry-run`, and `--plan-only` run purely on stdlib.

Consumes:
  - `data/v7_unified/train_unified_mlx.jsonl`
  - `data/v7_unified/valid_unified_mlx.jsonl`
  - `data/v7_unified/dpo_unified.jsonl`
  - Optional extra mined DPO JSONLs (e.g. `data/v7_device_loop/mined_dpo/mined_device_dpo.jsonl`
    from `scripts/mine_device_receipts_to_dpo.py`)

Stage 1 (LoRA SFT): completion-only (`mask_prompt: true`), 7 linear projections
(`q_proj..down_proj`), 4096 context ceiling, anchor floor `>= 60%`.
Stage 2 (DPO): deterministic seeded preference margin loss (`dropout=0.0`,
`ref_model.eval()` frozen reference, gradient norm clipping):
  `L_DPO = -log_sigmoid(beta * ((logp_c - logp_r) - (ref_c - ref_r)))`
Post-train export: fuse through `scripts/export_gemma3_gguf.py`, then quantize
to <=4-bit AWQ+RCO+GSQ GGUF via `scripts/quantize_awq_rco_fp4_gsq.py`.
`RotatedQ4_0` remains a 4-bit KV check inside that ceiling; target default KV
precision is `gsq_q4_0`.
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import datetime as dt
import hashlib
import importlib.util
import json
import math
from pathlib import Path
import re
import subprocess
import sys
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_device_loop_training_dataset as v7b  # noqa: E402
import curate_unified_v7_dataset as curator  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
import gsq_rco_serving_contract as serving  # noqa: E402

SCHEMA_VERSION = "selfware-functiongemma-unified-v7-trainer/1.1"
DEFAULT_DATA_DIR = REPO_ROOT_DEFAULT / "data" / "v7_unified"
DEFAULT_OUTPUT_DIR = REPO_ROOT_DEFAULT / "data" / "v7_unified" / "training_run_v7"
DEFAULT_BASE_MODEL = "unsloth/functiongemma-270m-it"
DEFAULT_HF_REFERENCE = "google/functiongemma-270m-it"

MAX_SEQ_LENGTH = 4096
ROUTER_MAX_COMPLETION_TOKENS = 256
TIER2_MAX_COMPLETION_TOKENS = 2048
MIN_GLOBAL_ANCHOR_RATIO = 0.60
MIN_CORE_TRACK_ANCHOR_RATIO = 0.60
MIN_REPLAY_TRACK_ANCHOR_RATIO = 0.40
DEFAULT_MIN_CLOSED_LOOP_RATIO = 0.01
DEFAULT_LORA_NUM_LAYERS = -1  # mlx_lm.lora convention: -1 applies LoRA to all transformer blocks
LORA_PARAM_SUFFIXES: Tuple[str, ...] = ("lora_a", "lora_b")

REPLAY_MIXED_TRACKS: frozenset[str] = frozenset({"boot_26", "mobile_32"})

LORA_TARGET_MODULES: Tuple[str, ...] = (
    "self_attn.q_proj",
    "self_attn.k_proj",
    "self_attn.v_proj",
    "self_attn.o_proj",
    "mlp.gate_proj",
    "mlp.up_proj",
    "mlp.down_proj",
)
LORA_SHORT_MODULES: Tuple[str, ...] = (
    "q_proj",
    "k_proj",
    "v_proj",
    "o_proj",
    "gate_proj",
    "up_proj",
    "down_proj",
)

ROTATED_Q4_0_KV_SPEC: Dict[str, Any] = {
    "kv_precision": "RotatedQ4_0",
    "kv_bits": 4,
    "lean_invariant": "formal/HardwareQuantBounds.lean#DH2",
    "allowed_mobile_kv": ["turboquant_k3v2", "gsq_q4_0", "rotated_q4_0"],
    "forbidden_mobile_kv": ["f16", "f32", "bf16", "q8_0"],
    "llamacpp_kv_flags": ["-ctk", "q4_0", "-ctv", "q4_0"],
    "expected_tensors_gemma3_270m": 236,
    "trimmed_vocab_size": 262144,
}

# Universal default serving & fine-tuning contract:
# 1. 4-bit QLoRA fine-tuning (frozen 4-bit NF4 / AWQ+RCO base + LoRA rank-16/32 adapters)
#    merged and calibrated into <= 4-bit AWQ+RCO+MXFP4/GSQ GGUF (`192,360,928 B` = `183.450 MiB`).
# 2. Multi-instance shared read-only weights section (`16,384 B` page-aligned `mmap` with
#    `PROT_READ` + `MAP_SHARED`) so N concurrent Selfware instances on a device share 1 physical
#    copy of the model weights in OS page cache / unified memory without memory duplication.
# 3. Native GSQ-RCO KV, codebook at most 4 bits, up to 32_768 tokens.
#    Stored rates match src/engine/kv_cache.rs: GSQ-Q4_0 is 42 B / 64 elems
#    (5.25 bpw, 4-bit residual plus the FP16 salient trailer) = 33.961 MiB at
#    32K. TurboQuant K3V2 is 28 B K + 18 B V per 64 elems (2.875 stored bpw).
#    q8 and float KV are not device defaults.
MAX_NATIVE_GSQ_RCO_KV_CONTEXT = 32768
SHARED_WEIGHTS_MMAP_ALIGNMENT_BYTES = 16384  # Covers 16 KiB Apple Silicon & Android 15+ pages + 4 KiB x86/Linux/Windows
DEFAULT_FG_4BIT_RCO_GSQ_WEIGHTS_BYTES = 192_360_928  # Measured v4.5/v7 AWQ+RCO+MXFP4-EMBQ4 GGUF (183.450 MiB)

GSQ_RCO_3_TO_4BIT_KV_BYTES_PER_32_KV_PAIR: Dict[str, Tuple[int, float]] = {
    # (K+V bytes for 32 elements of K and 32 of V, stored bits per scalar)
    # GSQ-Q4_0: 42 B per 64-element vector. 21+21 = 42. 42*8/64 = 5.25.
    "gsq_q4_0": (42, 5.25),
    # RotatedQ4_0: 18 B per 32-element Q4_0 block, both sides. 36*8/64 = 4.5.
    "rotated_q4_0": (36, 4.5),
    # TurboQuant K3V2: K is 28 B / 64 (14 B / 32). V is Q2_0, 18 B / 64 (9 B / 32).
    # 23*8/64 = 2.875 stored bits. The codebook stays inside 3-4 bits.
    "turboquant_k3v2": (23, 2.875),
}

QLORA_4BIT_GSQ_RCO_DEFAULT_SPEC: Dict[str, Any] = {
    "default_model_id": "functiongemma-270m-it",
    "qlora_training_quant": "4bit_nf4_awq_rco",
    "qlora_base_weight_bits": 4,
    "serving_weight_quant": "awq_rco_mxfp4_gsq_4bit",
    "max_weight_bits": 4,
    "default_kv_precision": "gsq_q4_0",
    "supported_3_to_4bit_kv_precisions": ["gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"],
    "max_kv_bits": 4,
    "min_kv_bits": 3,
    "max_native_kv_context": MAX_NATIVE_GSQ_RCO_KV_CONTEXT,
    "shared_weights_section": {
        "mmap_protection": "PROT_READ",
        "mmap_flags": "MAP_SHARED",
        "page_alignment_bytes": SHARED_WEIGHTS_MMAP_ALIGNMENT_BYTES,
        "immutable_rodata_section": True,
        "physical_weight_copies_across_instances": 1,
    },
}


def plan_multi_instance_shared_serving(
    *,
    instance_count: int = 1,
    context_len: int = MAX_NATIVE_GSQ_RCO_KV_CONTEXT,
    kv_precision: str = "gsq_q4_0",
    shared_weights_bytes: int = DEFAULT_FG_4BIT_RCO_GSQ_WEIGHTS_BYTES,
) -> Dict[str, Any]:
    """Compute exact multi-instance RAM footprint with 1x shared read-only <=4-bit GGUF weights
    and per-instance private 3-4 bit GSQ-RCO KV caches up to 32,768 tokens.
    """
    if isinstance(instance_count, bool) or int(instance_count) < 1:
        raise ValueError(f"instance_count must be >= 1, got {instance_count!r}")
    if isinstance(context_len, bool) or not (512 <= int(context_len) <= MAX_NATIVE_GSQ_RCO_KV_CONTEXT):
        raise ValueError(
            f"context_len must be in 512..={MAX_NATIVE_GSQ_RCO_KV_CONTEXT}, got {context_len!r}"
        )
    norm_kv = kv_precision.strip().lower().replace("-", "_")
    if norm_kv in ("gsq", "gsq_rco", "rco_gsq", "gsqq4_0", "q4_gsq"):
        norm_kv = "gsq_q4_0"
    if norm_kv not in GSQ_RCO_3_TO_4BIT_KV_BYTES_PER_32_KV_PAIR:
        raise ValueError(
            f"KV precision '{kv_precision}' violates 3-4 bit GSQ-RCO ceiling; "
            f"allowed={sorted(GSQ_RCO_3_TO_4BIT_KV_BYTES_PER_32_KV_PAIR)}"
        )
    if isinstance(shared_weights_bytes, bool) or int(shared_weights_bytes) <= 0:
        raise ValueError(f"shared_weights_bytes must be > 0, got {shared_weights_bytes!r}")

    n_inst = int(instance_count)
    ctx = int(context_len)
    kv_pair_bytes_per_32, eff_kv_bits = GSQ_RCO_3_TO_4BIT_KV_BYTES_PER_32_KV_PAIR[norm_kv]

    # FunctionGemma-270M hybrid attention: 15 local SWA@min(512, ctx) + 3 global@ctx, n_kv_heads=1, head_dim=256.
    local_swa_tokens = 15 * min(512, ctx)
    global_tokens = 3 * ctx
    total_token_layers = local_swa_tokens + global_tokens
    total_scalars_per_kv = total_token_layers * 256
    blocks_32 = (total_scalars_per_kv + 31) // 32
    raw_kv_bytes = blocks_32 * kv_pair_bytes_per_32
    # 256-byte aligned per-instance KV buffer (WebGPU / Metal / Vulkan / CPU SIMD compatible).
    per_instance_kv_bytes = ((raw_kv_bytes + 255) // 256) * 256
    f16_kv_bytes = total_scalars_per_kv * 2 * 2

    # 16 KiB page-aligned read-only shared GGUF weights section mapped once in OS page cache.
    aligned_shared_weights_bytes = (
        (int(shared_weights_bytes) + SHARED_WEIGHTS_MMAP_ALIGNMENT_BYTES - 1)
        // SHARED_WEIGHTS_MMAP_ALIGNMENT_BYTES
    ) * SHARED_WEIGHTS_MMAP_ALIGNMENT_BYTES

    total_shared_ram_bytes = aligned_shared_weights_bytes + n_inst * per_instance_kv_bytes
    unshared_duplicated_ram_bytes = n_inst * (aligned_shared_weights_bytes + per_instance_kv_bytes)
    saved_bytes = unshared_duplicated_ram_bytes - total_shared_ram_bytes

    mib = 1024.0 * 1024.0
    return {
        "default_model_id": "functiongemma-270m-it",
        "instance_count": n_inst,
        "context_len": ctx,
        "kv_precision": norm_kv,
        "effective_kv_bits": eff_kv_bits,
        "max_weight_bits": 4,
        "physical_weight_copies_in_ram": 1,
        "mmap_page_alignment_bytes": SHARED_WEIGHTS_MMAP_ALIGNMENT_BYTES,
        "shared_weights_bytes": aligned_shared_weights_bytes,
        "shared_weights_mib": round(aligned_shared_weights_bytes / mib, 3),
        "per_instance_kv_bytes": per_instance_kv_bytes,
        "per_instance_kv_mib": round(per_instance_kv_bytes / mib, 3),
        "kv_compression_vs_f16": round(f16_kv_bytes / max(1, per_instance_kv_bytes), 4),
        "total_device_ram_bytes": total_shared_ram_bytes,
        "total_device_ram_mib": round(total_shared_ram_bytes / mib, 3),
        "unshared_duplicated_ram_mib": round(unshared_duplicated_ram_bytes / mib, 3),
        "memory_saved_by_shared_weights_mib": round(saved_bytes / mib, 3),
    }

_OPEN_CALL_TAG = "<start_function_call>"
_CLOSE_CALL_TAG = "<end_function_call>"
_CLOSED_LOOP_TAG = "<start_function_response>"


# ---------------------------------------------------------------------------
# Pure-Python Exact DPO Math Reference (Stdlib-Only & Bare-Venv Unit Testable)
# ---------------------------------------------------------------------------


def log_sigmoid(x: float) -> float:
    """Numerically stable `log(sigmoid(x)) = -log(1 + exp(-x))` across all float ranges."""
    fx = float(x)
    if fx >= 0.0:
        return -math.log1p(math.exp(-fx))
    return fx - math.log1p(math.exp(fx))


def compute_dpo_pair_loss(
    logp_chosen: float,
    logp_rejected: float,
    ref_logp_chosen: float,
    ref_logp_rejected: float,
    *,
    beta: float = 0.1,
) -> Dict[str, float]:
    """Compute exact DPO sigmoid preference margin loss for one `(chosen, rejected)` pair.

    Formula:
      `L_DPO = -log_sigmoid(beta * ((logp_c - logp_r) - (ref_c - ref_r)))`
    """
    b = float(beta)
    if b <= 0.0 or not math.isfinite(b):
        raise ValueError(f"DPO beta must be finite and > 0, got {beta}")
    policy_diff = float(logp_chosen) - float(logp_rejected)
    ref_diff = float(ref_logp_chosen) - float(ref_logp_rejected)
    chosen_reward = b * (float(logp_chosen) - float(ref_logp_chosen))
    rejected_reward = b * (float(logp_rejected) - float(ref_logp_rejected))
    margin = b * (policy_diff - ref_diff)
    loss = -log_sigmoid(margin)
    return {
        "loss": loss,
        "policy_logp_diff": policy_diff,
        "ref_logp_diff": ref_diff,
        "chosen_reward": chosen_reward,
        "rejected_reward": rejected_reward,
        "reward_margin": margin,
        "implicit_accuracy": 1.0 if margin > 0.0 else 0.0,
    }


def compute_dpo_batch_loss(
    batch: Sequence[Mapping[str, float]],
    *,
    beta: float = 0.1,
) -> Dict[str, float]:
    """Aggregate exact DPO sigmoid margin loss and reward metrics across a batch."""
    if not batch:
        raise ValueError("DPO batch cannot be empty")
    per_item = [
        compute_dpo_pair_loss(
            float(item["logp_chosen"]),
            float(item["logp_rejected"]),
            float(item["ref_logp_chosen"]),
            float(item["ref_logp_rejected"]),
            beta=beta,
        )
        for item in batch
    ]
    n = float(len(per_item))
    return {
        "count": int(len(per_item)),
        "beta": float(beta),
        "mean_loss": sum(r["loss"] for r in per_item) / n,
        "mean_reward_margin": sum(r["reward_margin"] for r in per_item) / n,
        "mean_chosen_reward": sum(r["chosen_reward"] for r in per_item) / n,
        "mean_rejected_reward": sum(r["rejected_reward"] for r in per_item) / n,
        "implicit_accuracy": sum(r["implicit_accuracy"] for r in per_item) / n,
    }


# ---------------------------------------------------------------------------
# Dataset Verification (`--verify-dataset` / `--dry-run` / `--plan-only`)
# ---------------------------------------------------------------------------


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _canonical_json_sha256(obj: Any) -> str:
    raw = json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def _detect_secrets(text: str) -> List[str]:
    hits: List[str] = []
    for tag, rx in gk.SECRET_PATTERNS:
        if rx.search(text):
            hits.append(f"gk:{tag}")
    for rx in v7b._SECRET_LEAK_PATTERNS:
        if rx.search(text):
            hits.append("v7:credential_leak")
            break
    return hits


def _iter_jsonl_rows(path: Path) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as fh:
        for idx, raw in enumerate(fh, 1):
            s = raw.strip()
            if not s:
                continue
            try:
                obj = json.loads(s)
            except ValueError as exc:
                raise ValueError(f"Malformed JSON at {path}:{idx}: {exc}") from exc
            if not isinstance(obj, dict):
                raise ValueError(f"Expected JSON object at {path}:{idx}, got {type(obj).__name__}")
            rows.append(obj)
    return rows


def _extract_norm_prompt_key(row: Mapping[str, Any]) -> str:
    ut = row.get("user_text")
    if isinstance(ut, str) and ut.strip():
        return gk.normalize_text(ut)
    prompt = str(row.get("prompt") or "")
    return gk.normalize_text(prompt)


def _check_balanced_call_tags(comp: str) -> bool:
    return comp.count(_OPEN_CALL_TAG) == comp.count(_CLOSE_CALL_TAG)


def is_strict_anchor_flag(val: Any) -> bool:
    """Return True ONLY when `val` is the strict Python boolean `True` (rejects `1`, `'true'`, `None`)."""
    return isinstance(val, bool) and (val is True)


_DEDICATED_KV_ARG_KEYS: Tuple[str, ...] = (
    "kv_precision",
    "kv_mode",
    "kv_cache",
    "kv_quant",
    "lfm3_kv_precision",
    "kv",
)
_ALLOWED_DEDICATED_KV_VALUES: Set[str] = {"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"}
_ALLOWED_PREFER_KV_VALUES: Set[str] = {"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2", "gsq", "gsq_rco", "turboquant"}
_FORBIDDEN_FREE_TEXT_KV_RE = re.compile(
    r"(?<![a-z0-9_])(?:q8_0|q8|q6_k|q5_k|q5_0|f16|fp16|bf16|f32|fp32|rotated_q4k2v|rotatedq4k2v|q4k2v|rotated_q2_0|rotatedq2_0|q2_0|q2_rot)(?![a-z0-9_])",
    re.IGNORECASE,
)
_INLINE_DEDICATED_KV_DIRECTIVE_RE = re.compile(
    r"(?<![a-z0-9_-])(?:"
    r"lfm3[\s_-]+kv(?:[\s_-]+(?:precision|mode|cache|quant))?"
    r"|kv[\s_-]+(?:precision|mode|cache|quant)"
    r"|kv"
    r")\s*[:=]\s*(?:<escape>|[\"'])?\s*((?:(?!\s+[a-zA-Z_][a-zA-Z0-9_-]*\s*[:=])[^,}\]\"'<\n;|])+)",
    re.IGNORECASE,
)
_INLINE_KV_FORBIDDEN_TOKEN_RE = re.compile(
    r"(?<![a-z0-9_])(?:q8_0|q8|q6_k|q6|q5_k|q5_0|q5|q4_0|q4_1|iq4_nl|iq4_xs|iq3_s|q4_k|q4k|q3_k|q2_k|q2_0|q2_rot|q2|f16|fp16|bf16|f32|fp32|rotated_q4k2v|rotatedq4k2v|q4k2v|rotated_q2_0|rotatedq2_0)(?![a-z0-9_])",
    re.IGNORECASE,
)


def _norm_kv_key(raw_k: Any) -> str:
    return re.sub(r"[\s\-]+", "_", str(raw_k).strip().lower())


def _text_violates_served_kv_contract(text: str, *, check_bare_tokens: bool = True) -> bool:
    """Detect forbidden KV precisions in free-text leaves or trailing completion suffixes.

    Catches both direct forbidden tokens (`f16`, `q8_0`, `q6_k`, etc., when
    `check_bare_tokens=True`) and inline KV directives (`kv_precision: q4_0`,
    `kv-mode: iq4_nl`, `kv precision: q6`, `kv: f16`, or `kv_precision: gsq_q4_0 f16`)
    anywhere inside a string leaf, trailing text, or non-call reply.
    """
    if not text:
        return False
    if check_bare_tokens and _FORBIDDEN_FREE_TEXT_KV_RE.search(text):
        return True
    for m in _INLINE_DEDICATED_KV_DIRECTIVE_RE.finditer(text):
        full_match = m.group(0)
        key_part = re.split(r"[:=]", full_match, maxsplit=1)[0]
        k_norm = _norm_kv_key(key_part)
        raw_span = m.group(1).strip()
        if not raw_span:
            continue
        if _INLINE_KV_FORBIDDEN_TOKEN_RE.search(raw_span):
            return True
        if k_norm != "kv":
            tokens = [t.replace("-", "_") for t in re.findall(r"[a-z0-9_.-]+", raw_span.lower())]
            if not tokens or any(tok not in _ALLOWED_DEDICATED_KV_VALUES for tok in tokens):
                return True
    return False


def _contains_key_recursive(node: Any, target_key_lower: str) -> bool:
    norm_target = _norm_kv_key(target_key_lower)
    if isinstance(node, Mapping):
        for raw_k, raw_v in node.items():
            if _norm_kv_key(raw_k) == norm_target:
                return True
            if _contains_key_recursive(raw_v, norm_target):
                return True
        return False
    if isinstance(node, (list, tuple)):
        return any(_contains_key_recursive(item, norm_target) for item in node)
    return False


def _call_violates_served_kv_contract(
    targs: Any,
    *,
    in_dedicated_kv: bool = False,
    in_prefer: bool = False,
) -> bool:
    """Recursively validate all nested argument dicts/lists against the 3-4 bit served KV contract.

    Every leaf value nested under a dedicated KV key (`kv_precision`, `kv-precision`,
    `kv precision`, `kv_mode`, `kv-mode`, `lfm3-kv-precision`, `kv`, etc.) or `prefer`
    — even inside nested objects or lists such as `{"kv-precision": ["q4_0"]}` or
    `{"kv-mode": {"mode": "iq4_nl"}}` — MUST satisfy the allow-list (fail closed).
    String leaves under non-KV keys (e.g. `note: "kv_precision: q4_0"`) are also scanned.
    """
    if isinstance(targs, Mapping):
        if (in_dedicated_kv or in_prefer) and not targs:
            return True
        for raw_k, raw_v in targs.items():
            k_norm = _norm_kv_key(raw_k)
            child_ded = in_dedicated_kv or (k_norm in _DEDICATED_KV_ARG_KEYS)
            child_pref = in_prefer or (k_norm == "prefer")
            if _call_violates_served_kv_contract(
                raw_v,
                in_dedicated_kv=child_ded,
                in_prefer=child_pref,
            ):
                return True
        return False
    if isinstance(targs, (list, tuple)):
        if (in_dedicated_kv or in_prefer) and not targs:
            return True
        return any(
            _call_violates_served_kv_contract(
                item,
                in_dedicated_kv=in_dedicated_kv,
                in_prefer=in_prefer,
            )
            for item in targs
        )
    if in_dedicated_kv:
        if targs is None or isinstance(targs, bool):
            return True
        norm_v = str(targs).strip().lower().replace("-", "_")
        if not norm_v or norm_v not in _ALLOWED_DEDICATED_KV_VALUES:
            return True
    if in_prefer:
        if targs is None or isinstance(targs, bool):
            return True
        norm_p = str(targs).strip().lower().replace("-", "_")
        if not norm_p or norm_p not in _ALLOWED_PREFER_KV_VALUES:
            return True
    if isinstance(targs, str):
        return _text_violates_served_kv_contract(targs)
    return False


def verify_unified_v7_dataset(
    data_dir: Path,
    *,
    extra_dpo_paths: Sequence[Path] = (),
    min_global_anchor_ratio: float = MIN_GLOBAL_ANCHOR_RATIO,
    min_core_track_anchor_ratio: float = MIN_CORE_TRACK_ANCHOR_RATIO,
    min_replay_track_anchor_ratio: float = MIN_REPLAY_TRACK_ANCHOR_RATIO,
    strict_per_track_anchor_floor: bool = False,
    max_seq_length: int = MAX_SEQ_LENGTH,
    min_closed_loop_ratio: float = DEFAULT_MIN_CLOSED_LOOP_RATIO,
    allowlisted_multiturn_user_texts: Sequence[str] = (),
    strict_validation: bool = False,
) -> Dict[str, Any]:
    """Validate unified v7 SFT + DPO splits strictly before any MLX training starts."""
    train_path = data_dir / "train_unified_mlx.jsonl"
    valid_path = data_dir / "valid_unified_mlx.jsonl"
    dpo_path = data_dir / "dpo_unified.jsonl"

    violations: List[str] = []
    file_sha256: Dict[str, str] = {}
    missing_required: List[str] = []
    for req_p in (train_path, valid_path, dpo_path):
        if not req_p.is_file():
            missing_required.append(str(req_p))
            violations.append(f"missing_required_file:{req_p.name}")
        else:
            file_sha256[req_p.name] = _sha256_file(req_p)

    extra_dpo_used: List[str] = []
    extra_dpo_absent: List[str] = []
    for ep in extra_dpo_paths:
        if ep.is_file():
            extra_dpo_used.append(str(ep))
            file_sha256[f"extra_dpo:{ep.name}"] = _sha256_file(ep)
        else:
            extra_dpo_absent.append(str(ep))

    if missing_required:
        missing_res = {
            "ok": False,
            "data_dir": str(data_dir),
            "violations": violations,
            "missing_required_files": missing_required,
            "extra_dpo_used": extra_dpo_used,
            "extra_dpo_absent": extra_dpo_absent,
            "sha256": file_sha256,
            "counts": {
                "train_sft": 0,
                "valid_sft": 0,
                "total_sft": 0,
                "dpo_unified": 0,
                "dpo_extra": 0,
                "dpo_total": 0,
            },
        }
        if strict_validation:
            raise ValueError(f"Unified v7 dataset validation failed: {violations}")
        return missing_res

    train_rows = _iter_jsonl_rows(train_path)
    valid_rows = _iter_jsonl_rows(valid_path)
    dpo_base_rows = _iter_jsonl_rows(dpo_path)
    dpo_extra_rows: List[Dict[str, Any]] = []
    for ep_str in extra_dpo_used:
        dpo_extra_rows.extend(_iter_jsonl_rows(Path(ep_str)))
    all_dpo = dpo_base_rows + dpo_extra_rows
    all_sft = train_rows + valid_rows

    if not train_rows:
        violations.append("empty_train_unified_mlx")
    if not valid_rows:
        violations.append("empty_valid_unified_mlx")
    if not all_dpo:
        violations.append("empty_dpo_corpus")

    if int(max_seq_length) != MAX_SEQ_LENGTH:
        violations.append(f"invalid_sft_max_seq_length={max_seq_length}_expected_{MAX_SEQ_LENGTH}")

    # 1. SFT schema, token ceilings, anchor floors, closed-loop ratio, secret scan, split hygiene
    sft_schema_errors = 0
    sft_secret_leaks = 0
    sft_over_seq_cap = 0
    sft_over_comp_cap = 0
    non_bool_is_anchor_errors = 0
    max_sft_total_tok = 0
    max_sft_comp_tok = 0
    closed_loop_count = 0
    sft_repeated_prior_calls = 0
    sft_boot_disallowed_tools = 0
    sft_v7_fabricated_dom_passed = 0
    sft_forbidden_kv_precisions = 0

    track_total: Counter[str] = Counter()
    track_anchor: Counter[str] = Counter()
    total_anchor = 0

    train_prompt_keys: Set[str] = set()
    valid_prompt_keys: Set[str] = set()
    train_norm_prompt_keys: Set[str] = set()
    valid_norm_prompt_keys: Set[str] = set()
    train_user_keys: Set[str] = set()
    valid_user_keys: Set[str] = set()

    for split_name, split_rows in (("train", train_rows), ("valid", valid_rows)):
        for row in split_rows:
            prompt = row.get("prompt")
            comp = row.get("completion")
            if not isinstance(prompt, str) or not prompt.strip() or not isinstance(comp, str) or not comp.strip():
                sft_schema_errors += 1
                continue
            if not _check_balanced_call_tags(comp):
                sft_schema_errors += 1

            track = str(row.get("corpus_track") or row.get("track") or "unknown")
            track_total[track] += 1
            raw_anchor = row.get("is_anchor")
            if isinstance(raw_anchor, bool):
                if is_strict_anchor_flag(raw_anchor):
                    track_anchor[track] += 1
                    total_anchor += 1
            else:
                non_bool_is_anchor_errors += 1

            if _CLOSED_LOOP_TAG in prompt:
                closed_loop_count += 1

            # Never trust a row's self-reported `estimated_prompt_tokens` / `estimated_completion_tokens`
            # to shrink an over-long sequence below the context or completion ceiling.
            computed_p_tok = v7b.estimate_tokens_conservative(prompt)
            computed_c_tok = v7b.estimate_tokens_conservative(comp)
            raw_p_tok = row.get("estimated_prompt_tokens")
            raw_c_tok = row.get("estimated_completion_tokens")
            p_tok = max(
                computed_p_tok,
                raw_p_tok if (isinstance(raw_p_tok, int) and not isinstance(raw_p_tok, bool) and raw_p_tok > 0) else 0,
            )
            c_tok = max(
                computed_c_tok,
                raw_c_tok if (isinstance(raw_c_tok, int) and not isinstance(raw_c_tok, bool) and raw_c_tok > 0) else 0,
            )

            tot_tok = p_tok + c_tok
            max_sft_total_tok = max(max_sft_total_tok, tot_tok)
            max_sft_comp_tok = max(max_sft_comp_tok, c_tok)
            if tot_tok > max_seq_length:
                sft_over_seq_cap += 1
            comp_cap = TIER2_MAX_COMPLETION_TOKENS if track == "tier2_sft" else ROUTER_MAX_COMPLETION_TOKENS
            if c_tok > comp_cap:
                sft_over_comp_cap += 1

            if _detect_secrets(prompt) or _detect_secrets(comp):
                sft_secret_leaks += 1

            comp_clean = comp.replace("<end_of_turn>", "").strip()
            if _OPEN_CALL_TAG in comp_clean or "call:" in comp_clean:
                c_kind, c_calls, _, c_errs = gk.parse_functiongemma_completion(comp_clean)
                if c_kind == "call" and not c_errs:
                    if curator.has_repeated_prior_model_tool_call(prompt, c_calls, corpus_track=track):
                        sft_repeated_prior_calls += 1
                    if track == "boot_26":
                        if any(t not in curator.BOOT_26_TOOLS_SET for t, _ in c_calls):
                            sft_boot_disallowed_tools += 1
                    for tname, targs in c_calls:
                        if _contains_key_recursive(targs, "dom_passed"):
                            sft_v7_fabricated_dom_passed += 1
                            break
                    for _tname, targs in c_calls:
                        if _call_violates_served_kv_contract(targs):
                            sft_forbidden_kv_precisions += 1
                            break
                else:
                    # Fail closed: unparseable call-bearing completion cannot bypass schema or KV-precision gates.
                    sft_schema_errors += 1
                    sft_forbidden_kv_precisions += 1
            elif _text_violates_served_kv_contract(comp_clean, check_bare_tokens=False):
                sft_forbidden_kv_precisions += 1

            pk = prompt.strip()
            npk = gk.normalize_text(prompt)
            uk = _extract_norm_prompt_key(row)
            if split_name == "train":
                train_prompt_keys.add(pk)
                if npk:
                    train_norm_prompt_keys.add(npk)
                if uk:
                    train_user_keys.add(uk)
            else:
                valid_prompt_keys.add(pk)
                if npk:
                    valid_norm_prompt_keys.add(npk)
                if uk:
                    valid_user_keys.add(uk)

    allow_norm_set: Set[str] = (
        set()
        if strict_validation
        else {
            gk.normalize_text(item)
            for item in allowlisted_multiturn_user_texts
            if isinstance(item, str) and item.strip()
        }
    )
    split_overlap = len(train_prompt_keys & valid_prompt_keys)
    norm_prompt_overlap = len(train_norm_prompt_keys & valid_norm_prompt_keys)
    raw_shared_user_keys = train_user_keys & valid_user_keys
    unallowlisted_shared_user_keys = raw_shared_user_keys - allow_norm_set
    shared_user_text_multiturn = len(raw_shared_user_keys)
    shared_user_text_multiturn_unallowlisted = len(unallowlisted_shared_user_keys)
    shared_user_text_multiturn_allowlisted = len(raw_shared_user_keys & allow_norm_set)
    global_anchor_ratio = round(total_anchor / len(all_sft), 6) if all_sft else 0.0
    closed_loop_ratio = round(closed_loop_count / len(all_sft), 6) if all_sft else 0.0

    per_track_anchor: Dict[str, Dict[str, Any]] = {}
    anchor_floor_failures: List[str] = []
    if global_anchor_ratio < min_global_anchor_ratio:
        anchor_floor_failures.append(
            f"global_anchor_ratio={global_anchor_ratio:.4f}<{min_global_anchor_ratio:.2f}"
        )

    for trk in sorted(track_total):
        tot_t = track_total[trk]
        anc_t = track_anchor[trk]
        ratio_t = round(anc_t / tot_t, 6) if tot_t else 0.0
        floor_t = (
            min_global_anchor_ratio
            if strict_per_track_anchor_floor
            else (min_replay_track_anchor_ratio if trk in REPLAY_MIXED_TRACKS else min_core_track_anchor_ratio)
        )
        ok_t = ratio_t >= floor_t
        per_track_anchor[trk] = {
            "total": tot_t,
            "anchor": anc_t,
            "ratio": ratio_t,
            "required_floor": floor_t,
            "passed": ok_t,
        }
        if not ok_t:
            anchor_floor_failures.append(f"track:{trk}:ratio={ratio_t:.4f}<{floor_t:.2f}")

    # 2. DPO pair hygiene
    dpo_schema_errors = 0
    dpo_identical_pairs = 0
    dpo_duplicate_triples = 0
    dpo_secret_leaks = 0
    dpo_over_seq_cap = 0
    dpo_v7_fabricated_dom_passed = 0
    dpo_forbidden_kv_precisions = 0
    max_dpo_total_tok = 0
    seen_dpo_triples: Set[Tuple[str, str, str]] = set()
    dpo_track_counts: Counter[str] = Counter()

    for pair in all_dpo:
        prompt = pair.get("prompt")
        chosen = pair.get("chosen")
        rejected = pair.get("rejected")
        if (
            not isinstance(prompt, str)
            or not prompt.strip()
            or not isinstance(chosen, str)
            or not chosen.strip()
            or not isinstance(rejected, str)
            or not rejected.strip()
        ):
            dpo_schema_errors += 1
            continue
        c_clean = chosen.replace("<end_of_turn>", "").strip()
        r_clean = rejected.replace("<end_of_turn>", "").strip()
        if c_clean == r_clean:
            dpo_identical_pairs += 1
        if not _check_balanced_call_tags(c_clean):
            dpo_schema_errors += 1

        dpo_track = str(pair.get("corpus_track") or pair.get("track") or "unknown")
        if _OPEN_CALL_TAG in c_clean or "call:" in c_clean:
            dpo_parse_span = c_clean
            dpo_trailing_suffix = ""
            if dpo_track == "zero_burden_workflows" and c_clean.startswith(_OPEN_CALL_TAG):
                last_end_idx = c_clean.rfind(_CLOSE_CALL_TAG)
                if last_end_idx != -1:
                    cand_prefix = c_clean[: last_end_idx + len(_CLOSE_CALL_TAG)]
                    cand_suffix = c_clean[last_end_idx + len(_CLOSE_CALL_TAG) :]
                    if (
                        _OPEN_CALL_TAG not in cand_suffix
                        and _CLOSE_CALL_TAG not in cand_suffix
                        and "call:" not in cand_suffix
                    ):
                        dpo_parse_span = cand_prefix
                        dpo_trailing_suffix = cand_suffix
            dc_kind, dc_calls, _, dc_errs = gk.parse_functiongemma_completion(dpo_parse_span)
            if dc_kind == "call" and not dc_errs:
                for tname, targs in dc_calls:
                    if _contains_key_recursive(targs, "dom_passed"):
                        dpo_v7_fabricated_dom_passed += 1
                        break
                kv_bad = False
                for _tname, targs in dc_calls:
                    if _call_violates_served_kv_contract(targs):
                        kv_bad = True
                        break
                if not kv_bad and dpo_trailing_suffix and _text_violates_served_kv_contract(dpo_trailing_suffix):
                    kv_bad = True
                if kv_bad:
                    dpo_forbidden_kv_precisions += 1
            else:
                # Fail closed: unparseable call-bearing DPO chosen reply (e.g. space before `{`)
                # cannot bypass schema or forbidden-KV hygiene gates.
                dpo_schema_errors += 1
                dpo_forbidden_kv_precisions += 1
        elif _text_violates_served_kv_contract(c_clean, check_bare_tokens=False):
            dpo_forbidden_kv_precisions += 1

        triple = (prompt.strip(), c_clean, r_clean)
        if triple in seen_dpo_triples:
            dpo_duplicate_triples += 1
        else:
            seen_dpo_triples.add(triple)

        p_tok = v7b.estimate_tokens_conservative(prompt)
        c_tok = v7b.estimate_tokens_conservative(chosen)
        r_tok = v7b.estimate_tokens_conservative(rejected)
        tot_tok = p_tok + max(c_tok, r_tok)
        max_dpo_total_tok = max(max_dpo_total_tok, tot_tok)
        if tot_tok > max_seq_length:
            dpo_over_seq_cap += 1

        if _detect_secrets(prompt) or _detect_secrets(chosen) or _detect_secrets(rejected):
            dpo_secret_leaks += 1

        dpo_track_counts[str(pair.get("corpus_track") or pair.get("track") or "unknown")] += 1

    if sft_schema_errors > 0:
        violations.append(f"sft_schema_errors={sft_schema_errors}")
    if non_bool_is_anchor_errors > 0:
        violations.append(f"sft_non_bool_is_anchor={non_bool_is_anchor_errors}")
    if sft_secret_leaks > 0:
        violations.append(f"sft_secret_leaks={sft_secret_leaks}")
    if sft_over_seq_cap > 0:
        violations.append(f"sft_over_max_seq_length={sft_over_seq_cap}")
    if sft_over_comp_cap > 0:
        violations.append(f"sft_over_completion_cap={sft_over_comp_cap}")
    if sft_repeated_prior_calls > 0:
        violations.append(f"sft_repeated_prior_model_calls={sft_repeated_prior_calls}")
    if sft_boot_disallowed_tools > 0:
        violations.append(f"sft_boot_disallowed_tools={sft_boot_disallowed_tools}")
    if sft_v7_fabricated_dom_passed > 0:
        violations.append(f"sft_v7_fabricated_dom_passed={sft_v7_fabricated_dom_passed}")
    if sft_forbidden_kv_precisions > 0:
        violations.append(f"sft_forbidden_kv_precisions={sft_forbidden_kv_precisions}")
    if split_overlap > 0:
        violations.append(f"train_valid_prompt_overlap={split_overlap}")
    if norm_prompt_overlap > 0:
        violations.append(f"train_valid_normalized_prompt_overlap={norm_prompt_overlap}")
    if shared_user_text_multiturn_unallowlisted > 0:
        violations.append(
            f"train_valid_shared_user_text_multiturn={shared_user_text_multiturn_unallowlisted}"
        )
    if anchor_floor_failures:
        violations.extend(anchor_floor_failures)
    if closed_loop_ratio < min_closed_loop_ratio:
        violations.append(
            f"closed_loop_ratio={closed_loop_ratio:.6f}<{min_closed_loop_ratio:.4f}"
        )
    if dpo_schema_errors > 0:
        violations.append(f"dpo_schema_errors={dpo_schema_errors}")
    if dpo_identical_pairs > 0:
        violations.append(f"dpo_identical_chosen_rejected={dpo_identical_pairs}")
    if dpo_secret_leaks > 0:
        violations.append(f"dpo_secret_leaks={dpo_secret_leaks}")
    if dpo_over_seq_cap > 0:
        violations.append(f"dpo_over_max_seq_length={dpo_over_seq_cap}")
    if dpo_v7_fabricated_dom_passed > 0:
        violations.append(f"dpo_v7_fabricated_dom_passed={dpo_v7_fabricated_dom_passed}")
    if dpo_forbidden_kv_precisions > 0:
        violations.append(f"dpo_forbidden_kv_precisions={dpo_forbidden_kv_precisions}")

    result_payload: Dict[str, Any] = {
        "ok": len(violations) == 0,
        "data_dir": str(data_dir),
        "violations": violations,
        "extra_dpo_used": extra_dpo_used,
        "extra_dpo_absent": extra_dpo_absent,
        "counts": {
            "train_sft": len(train_rows),
            "valid_sft": len(valid_rows),
            "total_sft": len(all_sft),
            "dpo_unified": len(dpo_base_rows),
            "dpo_extra": len(dpo_extra_rows),
            "dpo_total": len(all_dpo),
            "dpo_unique_triples": len(seen_dpo_triples),
        },
        "anchor_floor_audit": {
            "global_anchor_rows": total_anchor,
            "global_anchor_ratio": global_anchor_ratio,
            "required_global_floor": min_global_anchor_ratio,
            "non_bool_is_anchor_errors": non_bool_is_anchor_errors,
            "per_track": per_track_anchor,
            "passed": len(anchor_floor_failures) == 0 and non_bool_is_anchor_errors == 0,
        },
        "token_audit": {
            "max_seq_length_ceiling": max_seq_length,
            "max_sft_total_tokens": max_sft_total_tok,
            "max_sft_completion_tokens": max_sft_comp_tok,
            "max_dpo_total_tokens": max_dpo_total_tok,
            "sft_over_seq_cap": sft_over_seq_cap,
            "sft_over_completion_cap": sft_over_comp_cap,
            "dpo_over_seq_cap": dpo_over_seq_cap,
            "within_bounds": (sft_over_seq_cap == 0 and sft_over_comp_cap == 0 and dpo_over_seq_cap == 0),
        },
        "closed_loop_audit": {
            "tag": _CLOSED_LOOP_TAG,
            "closed_loop_sft_rows": closed_loop_count,
            "closed_loop_sft_ratio": closed_loop_ratio,
            "required_min_ratio": min_closed_loop_ratio,
            "passed": closed_loop_ratio >= min_closed_loop_ratio,
        },
        "dpo_hygiene_audit": {
            "schema_errors": dpo_schema_errors,
            "identical_chosen_rejected": dpo_identical_pairs,
            "duplicate_triples": dpo_duplicate_triples,
            "secret_leaks": dpo_secret_leaks,
            "v7_fabricated_dom_passed": dpo_v7_fabricated_dom_passed,
            "forbidden_kv_precisions": dpo_forbidden_kv_precisions,
            "track_distribution": dict(sorted(dpo_track_counts.items())),
            "passed": (
                dpo_schema_errors == 0
                and dpo_identical_pairs == 0
                and dpo_secret_leaks == 0
                and dpo_v7_fabricated_dom_passed == 0
                and dpo_forbidden_kv_precisions == 0
            ),
        },
        "split_hygiene": {
            "train_valid_prompt_overlap": split_overlap,
            "train_valid_normalized_prompt_overlap": norm_prompt_overlap,
            "shared_user_text_multiturn_count": shared_user_text_multiturn,
            "shared_user_text_multiturn_unallowlisted_count": shared_user_text_multiturn_unallowlisted,
            "shared_user_text_multiturn_allowlisted_count": shared_user_text_multiturn_allowlisted,
            "sft_schema_errors": sft_schema_errors,
            "sft_secret_leaks": sft_secret_leaks,
            "sft_repeated_prior_model_calls": sft_repeated_prior_calls,
            "sft_boot_disallowed_tools": sft_boot_disallowed_tools,
            "sft_v7_fabricated_dom_passed": sft_v7_fabricated_dom_passed,
            "sft_forbidden_kv_precisions": sft_forbidden_kv_precisions,
            "non_bool_is_anchor_errors": non_bool_is_anchor_errors,
        },
        "sha256": file_sha256,
    }
    if strict_validation and violations:
        raise ValueError(f"Unified v7 dataset validation failed: {violations}")
    return result_payload


def _is_mlx_runtime_available() -> bool:
    has_mlx = ("mlx" in sys.modules) or (importlib.util.find_spec("mlx") is not None)
    has_mlx_lm = ("mlx_lm" in sys.modules) or (importlib.util.find_spec("mlx_lm") is not None)
    return has_mlx and has_mlx_lm


def is_lora_param_key(key: str) -> bool:
    """Return True iff parameter path `key` belongs strictly to a LoRA A/B weight matrix."""
    return key in LORA_PARAM_SUFFIXES or any(
        key.endswith(f".{sfx}") or f".{sfx}." in key for sfx in LORA_PARAM_SUFFIXES
    )


def _flatten_param_tree(tree: Any, prefix: str = "") -> List[Tuple[str, Any]]:
    """Flatten nested dict/list/tuple parameter trees identically to `mlx.utils.tree_flatten`."""
    items: List[Tuple[str, Any]] = []
    if isinstance(tree, Mapping):
        for k in sorted(tree.keys(), key=str):
            sub_prefix = f"{prefix}.{k}" if prefix else str(k)
            items.extend(_flatten_param_tree(tree[k], sub_prefix))
    elif isinstance(tree, (list, tuple)):
        if tree and all(isinstance(x, (int, float, bool, str)) for x in tree):
            items.append((prefix, tree))
        else:
            for idx, val in enumerate(tree):
                sub_prefix = f"{prefix}.{idx}" if prefix else str(idx)
                items.extend(_flatten_param_tree(val, sub_prefix))
    elif tree is not None:
        items.append((prefix, tree))
    return items


def _leaf_param_count(leaf: Any) -> int:
    """Count scalar parameter elements in an MLX array, numpy array, or pure-Python mock tensor."""
    size_attr = getattr(leaf, "size", None)
    if isinstance(size_attr, int) and not isinstance(size_attr, bool):
        return max(0, int(size_attr))
    shape_attr = getattr(leaf, "shape", None)
    if isinstance(shape_attr, (tuple, list)):
        if not shape_attr:
            return 1
        prod = 1
        for dim in shape_attr:
            prod *= max(0, int(dim))
        return prod
    if isinstance(leaf, (list, tuple)):
        return len(leaf)
    return 1


def count_tree_parameters(tree: Any) -> int:
    """Count total scalar parameters across a nested parameter tree."""
    return sum(_leaf_param_count(val) for _key, val in _flatten_param_tree(tree))


def assert_lora_only_trainable(
    trainable_tree: Any,
    total_tree: Optional[Any] = None,
) -> Dict[str, Any]:
    """Fail closed unless trainable parameter tree is non-empty, < total params, and 100% LoRA weights."""
    flat = dict(_flatten_param_tree(trainable_tree))
    if not flat:
        raise RuntimeError(
            "Stage-2 DPO: trainable parameter tree is empty after freezing base weights; "
            "expected LoRA adapter weights (`lora_a`/`lora_b`)."
        )
    non_lora = sorted(k for k in flat if not is_lora_param_key(k))
    if non_lora:
        sample = ", ".join(non_lora[:8])
        raise RuntimeError(
            f"Stage-2 DPO: {len(non_lora)} non-LoRA base weight(s) remained trainable: [{sample}]"
        )
    trainable_count = sum(_leaf_param_count(v) for v in flat.values())
    if trainable_count <= 0:
        raise RuntimeError(
            f"Stage-2 DPO: trainable_param_count must be > 0, got {trainable_count}"
        )
    if total_tree is not None:
        total_count = count_tree_parameters(total_tree)
        if not (0 < trainable_count < total_count):
            raise RuntimeError(
                f"Stage-2 DPO: expected 0 < trainable_param_count ({trainable_count}) "
                f"< total_param_count ({total_count}); base policy weights were not frozen!"
            )
    return flat


def _freeze_base_and_unfreeze_lora_only(
    model: Any,
    *,
    num_layers: int = DEFAULT_LORA_NUM_LAYERS,
    lora_parameters: Optional[Mapping[str, Any]] = None,
    linear_to_lora_layers_fn: Optional[Any] = None,
) -> Dict[str, Any]:
    """Freeze all base weights on `model`, ensure LoRA layers exist & are unfrozen, and assert bounds."""
    model.freeze()
    all_params_initial = dict(_flatten_param_tree(model.parameters()))
    has_lora_layers = any(is_lora_param_key(k) for k in all_params_initial)
    if not has_lora_layers and linear_to_lora_layers_fn is not None and lora_parameters is not None:
        linear_to_lora_layers_fn(model, int(num_layers), dict(lora_parameters))
        model.freeze()

    try:
        model.unfreeze(keys=list(LORA_PARAM_SUFFIXES), recurse=True, strict=False)
    except TypeError:
        # Fallback for custom module wrappers without keyword `keys`/`recurse`/`strict`
        if hasattr(model, "named_modules"):
            for _name, mod in model.named_modules():
                if any(hasattr(mod, sfx) for sfx in LORA_PARAM_SUFFIXES):
                    mod.unfreeze(keys=list(LORA_PARAM_SUFFIXES))
        else:
            raise

    total_tree = model.parameters()
    trainable_tree = model.trainable_parameters()
    flat_trainable = assert_lora_only_trainable(trainable_tree, total_tree=total_tree)
    trainable_param_count = count_tree_parameters(trainable_tree)
    total_param_count = count_tree_parameters(total_tree)
    return {
        "trainable_tensors": flat_trainable,
        "trainable_param_count": trainable_param_count,
        "total_param_count": total_param_count,
    }


def _format_yaml_scalar(val: Any) -> str:
    """Format a scalar value so both YAML 1.1 (PyYAML) and YAML 1.2 parse exact types."""
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, int):
        return str(val)
    if isinstance(val, float):
        if not math.isfinite(val):
            raise ValueError(f"Non-finite float in Stage-1 LoRA YAML config: {val}")
        s = repr(val)
        if "e" in s or "E" in s:
            mantissa, exp = s.lower().split("e", 1)
            if "." not in mantissa:
                mantissa = f"{mantissa}.0"
            return f"{mantissa}e{exp}"
        return s if "." in s else f"{s}.0"
    if val is None:
        return "null"
    return json.dumps(str(val), ensure_ascii=False)


def render_stage1_lora_yaml(config: Mapping[str, Any]) -> str:
    """Render an explicit MLX `mlx_lm.lora --config` YAML file using 100% Python stdlib."""
    lines: List[str] = [
        f"# Explicit Stage-1 MLX LoRA SFT config ({SCHEMA_VERSION})",
        "# MLX LoRALinear computes `y + scale * ((dropout(x) @ lora_a) @ lora_b)` directly;",
        "# setting `scale = alpha / rank` matches PEFT effective alpha/r scaling.",
    ]

    def _emit_mapping(mapping: Mapping[str, Any], indent: int) -> None:
        pad = " " * indent
        for k, v in mapping.items():
            if isinstance(v, Mapping):
                lines.append(f"{pad}{k}:")
                _emit_mapping(v, indent + 2)
            elif isinstance(v, (list, tuple)):
                lines.append(f"{pad}{k}:")
                for item in v:
                    lines.append(f"{pad}  - {_format_yaml_scalar(item)}")
            else:
                lines.append(f"{pad}{k}: {_format_yaml_scalar(v)}")

    _emit_mapping(config, 0)
    return "\n".join(lines) + "\n"


def build_stage1_lora_config(
    *,
    base_model: str,
    stage_data_dir: Path,
    stage1_adapter_dir: Path,
    lora_rank: int,
    lora_alpha: int,
    lora_dropout: float,
    lora_num_layers: int = DEFAULT_LORA_NUM_LAYERS,
    target_modules: Sequence[str] = LORA_TARGET_MODULES,
    mask_prompt: bool = True,
    sft_lr: float = 5e-5,
    sft_iters: int = 3200,
    sft_batch_size: int = 4,
    sft_grad_accum: int = 2,
    max_seq_length: int = MAX_SEQ_LENGTH,
    grad_checkpoint: bool = True,
    seed: int = 20261220,
) -> Dict[str, Any]:
    """Build explicit `mlx_lm.lora -c` dictionary matching MLX LoRA schema."""
    if lora_rank <= 0 or lora_alpha <= 0:
        raise ValueError(f"lora_rank ({lora_rank}) and lora_alpha ({lora_alpha}) must be > 0")
    if lora_num_layers != -1 and lora_num_layers <= 0:
        raise ValueError(f"lora_num_layers must be -1 (all layers) or > 0, got {lora_num_layers}")
    if not target_modules:
        raise ValueError("target_modules cannot be empty")
    if int(max_seq_length) != MAX_SEQ_LENGTH:
        raise ValueError(
            f"Served SFT contract requires max_seq_length == {MAX_SEQ_LENGTH} (got {max_seq_length}); "
            "32768 is the served GSQ-RCO KV inference window, not the SFT sequence length."
        )
    scale = round(float(lora_alpha) / float(lora_rank), 4)
    return {
        "model": str(base_model),
        "train": True,
        "fine_tune_type": "lora",
        "data": str(stage_data_dir),
        "adapter_path": str(stage1_adapter_dir),
        "num_layers": int(lora_num_layers),
        "iters": int(sft_iters),
        "batch_size": int(sft_batch_size),
        "grad_accumulation_steps": int(sft_grad_accum),
        "learning_rate": float(sft_lr),
        "max_seq_length": int(max_seq_length),
        "mask_prompt": bool(mask_prompt),
        "grad_checkpoint": bool(grad_checkpoint),
        "seed": int(seed),
        "lora_parameters": {
            "rank": int(lora_rank),
            "scale": float(scale),
            "dropout": float(lora_dropout),
            "keys": list(target_modules),
        },
    }


def write_stage1_lora_config(config: Mapping[str, Any], path: Path) -> Path:
    """Persist explicit Stage-1 MLX LoRA YAML config to `path`."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(render_stage1_lora_yaml(config), encoding="utf-8")
    return path


def build_canonical_adapter_config(
    *,
    base_model: str,
    adapter_dir: Path,
    rank: int,
    scale: float,
    dropout: float,
    keys: Sequence[str] = LORA_TARGET_MODULES,
    num_layers: int = DEFAULT_LORA_NUM_LAYERS,
    reference_adapter_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    """Build canonical MLX `adapter_config.json` matching `mlx_lm.utils.load` and `export_gemma3_gguf.py`.

    When `reference_adapter_dir / "adapter_config.json"` exists, preserves/merges Stage-1 metadata
    (including `num_layers`) while enforcing the canonical recipe LoRA parameters.
    """
    merged: Dict[str, Any] = {}
    resolved_num_layers = int(num_layers)
    if reference_adapter_dir is not None:
        ref_cfg_path = reference_adapter_dir / "adapter_config.json"
        if ref_cfg_path.is_file():
            try:
                ref_cfg = json.loads(ref_cfg_path.read_text(encoding="utf-8"))
                if isinstance(ref_cfg, dict):
                    merged.update(ref_cfg)
                    ref_nl = ref_cfg.get("num_layers")
                    if isinstance(ref_nl, int) and not isinstance(ref_nl, bool) and (ref_nl == -1 or ref_nl > 0):
                        resolved_num_layers = ref_nl
            except (OSError, ValueError):
                pass
    key_list = list(keys)
    merged.update({
        "fine_tune_type": "lora",
        "model": str(base_model),
        "adapter_path": str(adapter_dir),
        "num_layers": int(resolved_num_layers),
        "keys": list(key_list),
        "lora_parameters": {
            "rank": int(rank),
            "dropout": float(dropout),
            "scale": float(scale),
            "keys": list(key_list),
        },
    })
    return merged


_SAFETENSORS_DTYPE_BYTES: Dict[str, int] = {
    "BOOL": 1, "U8": 1, "I8": 1, "F8_E5M2": 1, "F8_E4M3": 1,
    "I16": 2, "U16": 2, "F16": 2, "BF16": 2,
    "I32": 4, "U32": 4, "F32": 4,
    "I64": 8, "U64": 8, "F64": 8,
}
_SAFETENSORS_FLOAT_DTYPES: Set[str] = {"F16", "BF16", "F32", "F64"}


def read_safetensors_tensor_metadata(path: Path) -> Dict[str, Dict[str, Any]]:
    """Parse `.safetensors` binary header in pure Python stdlib and validate dtype/shape/offsets."""
    if not path.is_file():
        raise FileNotFoundError(f"Missing safetensors file: {path}")
    file_size = path.stat().st_size
    if file_size < 8:
        raise ValueError(f"Truncated safetensors file ({file_size} B < 8 B): {path}")
    with path.open("rb") as fh:
        hdr_len = int.from_bytes(fh.read(8), byteorder="little", signed=False)
        if hdr_len == 0 or 8 + hdr_len > file_size:
            raise ValueError(
                f"Invalid safetensors header length {hdr_len} for file size {file_size}: {path}"
            )
        raw_hdr = fh.read(hdr_len)
    try:
        header = json.loads(raw_hdr.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise ValueError(f"Malformed safetensors JSON header in {path}: {exc}") from exc
    if not isinstance(header, dict):
        raise ValueError(f"Expected JSON object header in {path}, got {type(header).__name__}")
    data_bytes = file_size - 8 - hdr_len
    tensors: Dict[str, Dict[str, Any]] = {}
    for k, meta in header.items():
        if k == "__metadata__":
            continue
        if not isinstance(meta, dict):
            raise ValueError(f"Invalid tensor metadata for key {k!r} in {path}")
        dtype = str(meta.get("dtype") or "").upper()
        if dtype not in _SAFETENSORS_DTYPE_BYTES:
            raise ValueError(f"Unsupported safetensors dtype {dtype!r} for key {k!r} in {path}")
        shape = meta.get("shape")
        if (
            not isinstance(shape, list)
            or not all(isinstance(d, int) and not isinstance(d, bool) and d >= 0 for d in shape)
        ):
            raise ValueError(f"Invalid shape for key {k!r} in {path}: {shape!r}")
        offsets = meta.get("data_offsets")
        if (
            not isinstance(offsets, list)
            or len(offsets) != 2
            or not all(isinstance(x, int) and not isinstance(x, bool) for x in offsets)
        ):
            raise ValueError(f"Invalid data_offsets for key {k!r} in {path}: {offsets!r}")
        start, end = offsets
        if start < 0 or end < start or end > data_bytes:
            raise ValueError(
                f"Out-of-bounds data_offsets [{start}, {end}] (data_bytes={data_bytes}) for {k!r}"
            )
        elem_count = 1
        for d in shape:
            elem_count *= d
        expected_nbytes = elem_count * _SAFETENSORS_DTYPE_BYTES[dtype]
        if (end - start) != expected_nbytes:
            raise ValueError(
                f"Byte length mismatch for key {k!r} in {path}: offsets span {end - start} B, "
                f"expected {expected_nbytes} B for {dtype}{shape}"
            )
        tensors[str(k)] = {"dtype": dtype, "shape": list(shape), "nbytes": end - start}
    return tensors


def read_safetensors_header_keys(path: Path) -> List[str]:
    """Parse `.safetensors` binary header in pure Python stdlib and return sorted tensor keys."""
    return sorted(read_safetensors_tensor_metadata(path).keys())


def verify_saved_lora_adapter(
    adapter_dir: Path,
    expected_lora_config: Mapping[str, Any],
    *,
    base_model_path: Optional[str] = None,
    mlx_lm_module: Any = None,
) -> Dict[str, Any]:
    """Deterministically verify a saved MLX LoRA adapter directory before certifying training.

    Checks:
      1. `adapters.safetensors` exists and is non-empty;
      2. `adapter_config.json` exists, parses as JSON, and carries canonical MLX LoRA schema
         (`fine_tune_type`, `num_layers`, `lora_parameters.{rank, scale, dropout, keys}`);
      3. Every tensor key inside `adapters.safetensors` is strictly a LoRA weight (`lora_a`/`lora_b`)
         and tensor count > 0 (zero base-weight leakage);
      4. When `mlx_lm_module` and `base_model_path` are supplied, confirms
         `mlx_lm_module.load(str(base_model_path), adapter_path=str(adapter_dir))` succeeds.
    """
    errors: List[str] = []
    st_path = adapter_dir / "adapters.safetensors"
    cfg_path = adapter_dir / "adapter_config.json"

    st_bytes = 0
    tensor_keys: List[str] = []
    non_lora_keys: List[str] = []
    cfg_num_layers: Optional[int] = None
    load_verified = False

    if not st_path.is_file():
        errors.append("missing_adapters_safetensors")
    else:
        st_bytes = st_path.stat().st_size
        if st_bytes <= 0:
            errors.append("empty_adapters_safetensors")
        else:
            try:
                tensor_keys = read_safetensors_header_keys(st_path)
            except (OSError, ValueError) as exc:
                errors.append(f"invalid_safetensors_header:{exc}")
            else:
                if not tensor_keys:
                    errors.append("empty_safetensors_tensor_list")
                non_lora_keys = [k for k in tensor_keys if not is_lora_param_key(k)]
                if non_lora_keys:
                    errors.append(
                        f"non_lora_tensors_in_adapter:{len(non_lora_keys)}:{non_lora_keys[:4]}"
                    )

    exp_lp = (
        expected_lora_config.get("lora_parameters")
        if isinstance(expected_lora_config.get("lora_parameters"), Mapping)
        else expected_lora_config
    )
    exp_rank = int(exp_lp.get("rank", expected_lora_config.get("lora_rank", 16)))
    exp_scale = float(exp_lp.get("scale", expected_lora_config.get("lora_scale", 2.0)))
    exp_dropout = float(exp_lp.get("dropout", expected_lora_config.get("lora_dropout", 0.05)))
    exp_keys = list(exp_lp.get("keys", expected_lora_config.get("target_modules", LORA_TARGET_MODULES)))

    if not cfg_path.is_file():
        errors.append("missing_adapter_config_json")
    else:
        try:
            cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            errors.append(f"invalid_adapter_config_json:{exc}")
            cfg = None
        if not isinstance(cfg, dict):
            if cfg is not None:
                errors.append("adapter_config_not_json_object")
        else:
            if cfg.get("fine_tune_type") != "lora":
                errors.append(f"invalid_fine_tune_type:{cfg.get('fine_tune_type')!r}")
            nl = cfg.get("num_layers")
            if not isinstance(nl, int) or isinstance(nl, bool) or (nl != -1 and nl <= 0):
                errors.append(f"invalid_num_layers:{nl!r}")
            else:
                cfg_num_layers = nl
            lp = cfg.get("lora_parameters")
            if not isinstance(lp, dict):
                errors.append("missing_lora_parameters")
            else:
                if not isinstance(lp.get("rank"), int) or isinstance(lp.get("rank"), bool) or lp["rank"] != exp_rank:
                    errors.append(f"rank_mismatch:got={lp.get('rank')!r}:expected={exp_rank}")
                raw_scale = lp.get("scale")
                if (
                    not isinstance(raw_scale, (int, float))
                    or isinstance(raw_scale, bool)
                    or abs(float(raw_scale) - exp_scale) > 1e-6
                ):
                    errors.append(f"scale_mismatch:got={raw_scale!r}:expected={exp_scale}")
                raw_drop = lp.get("dropout")
                if (
                    not isinstance(raw_drop, (int, float))
                    or isinstance(raw_drop, bool)
                    or abs(float(raw_drop) - exp_dropout) > 1e-6
                ):
                    errors.append(f"dropout_mismatch:got={raw_drop!r}:expected={exp_dropout}")
                lp_keys = lp.get("keys")
                if (
                    not isinstance(lp_keys, list)
                    or len(lp_keys) != len(exp_keys)
                    or set(lp_keys) != set(exp_keys)
                ):
                    errors.append(f"lora_parameters_keys_mismatch:got={lp_keys!r}")
                if "keys" in cfg:
                    top_keys = cfg.get("keys")
                    if (
                        not isinstance(top_keys, list)
                        or len(top_keys) != len(exp_keys)
                        or set(top_keys) != set(exp_keys)
                    ):
                        errors.append(f"top_level_keys_mismatch:got={top_keys!r}")

    if mlx_lm_module is not None and base_model_path and not errors:
        try:
            mlx_lm_module.load(str(base_model_path), adapter_path=str(adapter_dir))
            load_verified = True
        except Exception as exc:  # noqa: BLE001
            errors.append(f"mlx_lm_load_failed:{exc}")

    return {
        "ok": len(errors) == 0,
        "adapter_dir": str(adapter_dir),
        "safetensors_bytes": st_bytes,
        "tensor_count": len(tensor_keys),
        "non_lora_tensor_count": len(non_lora_keys),
        "num_layers": cfg_num_layers,
        "load_verified": load_verified,
        "errors": errors,
    }


def verify_qlora_4bit_base_dir(model_dir: Path) -> Dict[str, Any]:
    """Deterministically verify a local 4-bit MLX checkpoint before QLoRA Stage 1/2 runs.

    Fails closed if `config.json` lacks `quantization.bits == 4` (strictly 4-bit QLoRA base;
    rejects full-precision FP16/BF16 as well as 1/2/3/8-bit bases) or if no `.safetensors`
    shard contains quantized `.scales` tensors paired with `.weight` tensors.
    """
    errors: List[str] = []
    bits: Optional[int] = None
    group_size: Optional[int] = None
    scale_tensors = 0
    shard_count = 0

    if not model_dir.is_dir():
        errors.append(f"missing_qlora_base_dir:{model_dir}")
    else:
        cfg_path = model_dir / "config.json"
        if not cfg_path.is_file():
            errors.append("missing_qlora_base_config_json")
        else:
            try:
                cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
            except (OSError, ValueError) as exc:
                errors.append(f"invalid_qlora_base_config_json:{exc}")
                cfg = None
            if isinstance(cfg, dict):
                qcfg = cfg.get("quantization")
                if not isinstance(qcfg, dict):
                    errors.append("missing_quantization_block_in_base_config")
                else:
                    raw_bits = qcfg.get("bits")
                    raw_gs = qcfg.get("group_size")
                    if not isinstance(raw_bits, int) or isinstance(raw_bits, bool) or raw_bits != serving.MAX_WEIGHT_BITS:
                        errors.append(f"invalid_qlora_base_bits:{raw_bits!r}")
                    else:
                        bits = raw_bits
                    if not isinstance(raw_gs, int) or isinstance(raw_gs, bool) or raw_gs <= 0:
                        errors.append(f"invalid_qlora_base_group_size:{raw_gs!r}")
                    else:
                        group_size = raw_gs

        shards = sorted(model_dir.glob("*.safetensors"))
        shard_count = len(shards)
        if not shards:
            errors.append("missing_qlora_base_safetensors")
        else:
            all_meta: Dict[str, Dict[str, Any]] = {}
            for sh in shards:
                try:
                    all_meta.update(read_safetensors_tensor_metadata(sh))
                except (OSError, ValueError) as exc:
                    errors.append(f"invalid_qlora_base_safetensors:{sh.name}:{exc}")
                    continue
            scale_keys = [k for k in sorted(all_meta) if k.endswith(".scales")]
            paired_scales = [k for k in scale_keys if (k[: -len(".scales")] + ".weight") in all_meta]
            scale_tensors = len(paired_scales)
            if scale_tensors == 0:
                errors.append("no_quantized_scale_tensors_in_qlora_base")
            elif bits == serving.MAX_WEIGHT_BITS and group_size is not None and group_size > 0:
                pack_factor = 32 // bits
                for sk in paired_scales:
                    prefix = sk[: -len(".scales")]
                    wk = prefix + ".weight"
                    wm = all_meta[wk]
                    sm = all_meta[sk]
                    if wm["dtype"] != "U32":
                        errors.append(f"non_4bit_packed_weight_dtype:{wk}:{wm['dtype']}")
                    if sm["dtype"] not in ("F16", "BF16", "F32"):
                        errors.append(f"invalid_scale_dtype:{sk}:{sm['dtype']}")
                    w_shape = wm["shape"]
                    s_shape = sm["shape"]
                    if (
                        len(w_shape) < 2
                        or len(s_shape) != len(w_shape)
                        or w_shape[:-1] != s_shape[:-1]
                        or w_shape[-1] <= 0
                        or s_shape[-1] <= 0
                        or w_shape[-1] * pack_factor != s_shape[-1] * group_size
                    ):
                        errors.append(
                            f"invalid_4bit_packing_shape:{wk}:{w_shape}_vs_{s_shape}_gs{group_size}"
                        )
                    bk = prefix + ".biases"
                    if bk in all_meta:
                        bm = all_meta[bk]
                        if bm["dtype"] not in ("F16", "BF16", "F32") or bm["shape"] != s_shape:
                            errors.append(f"invalid_4bit_bias_tensor:{bk}:{bm['dtype']}{bm['shape']}")
                for k, m in sorted(all_meta.items()):
                    if k.endswith(".weight") and "layers." in k and "norm" not in k.lower() and len(m["shape"]) >= 2:
                        if m["dtype"] in _SAFETENSORS_FLOAT_DTYPES or (k[: -len(".weight")] + ".scales") not in all_meta:
                            errors.append(f"unquantized_float_layer_weight:{k}:{m['dtype']}")

    return {
        "ok": len(errors) == 0,
        "model_dir": str(model_dir),
        "bits": bits,
        "group_size": group_size,
        "safetensors_shards": shard_count,
        "quantized_scale_tensor_count": scale_tensors,
        "errors": errors,
    }


def is_local_4bit_mlx_checkpoint(base_model: str) -> bool:
    cand = Path(str(base_model))
    return cand.is_dir() and verify_qlora_4bit_base_dir(cand)["ok"]


def build_stage0_qlora_convert_command(
    *,
    source_hf_model: str,
    qlora_base_dir: Path,
    bits: int = serving.MAX_WEIGHT_BITS,
    group_size: int = serving.QLORA_BASE_GROUP_SIZE,
) -> List[str]:
    return [
        "python3",
        "-m",
        "mlx_lm.convert",
        "--hf-path",
        str(source_hf_model),
        "--mlx-path",
        str(qlora_base_dir),
        "-q",
        "--q-bits",
        str(int(bits)),
        "--q-group-size",
        str(int(group_size)),
    ]


def _build_head_bound_sbom_snapshot(
    *,
    data_dir: Path,
    extra_dpo_paths: Sequence[Path],
    base_model: str,
    seed: int,
) -> Dict[str, Any]:
    """Load `audit_functiongemma_live_parity_and_sbom.py` lazily (stdlib-only) and build a HEAD-bound SBOM."""
    auditor_path = Path(__file__).resolve().parent / "audit_functiongemma_live_parity_and_sbom.py"
    if not auditor_path.is_file():
        return {
            "schema_version": "selfware.functiongemma_training_sbom.v1",
            "error": f"missing_auditor_script:{auditor_path}",
            "ready_for_production_training_promotion": False,
            "live_registry_parity": {"live_registry_parity_passed": False},
        }
    spec = importlib.util.spec_from_file_location("_v7_sbom_auditor", auditor_path)
    if spec is None or spec.loader is None:
        return {
            "schema_version": "selfware.functiongemma_training_sbom.v1",
            "error": "unable_to_load_sbom_auditor",
            "ready_for_production_training_promotion": False,
            "live_registry_parity": {"live_registry_parity_passed": False},
        }
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.build_head_bound_training_sbom(
        repo_root=REPO_ROOT_DEFAULT,
        data_dir=data_dir,
        extra_dpo_paths=extra_dpo_paths,
        base_model=base_model,
        seed=seed,
    )


def build_unified_v7_recipe(
    *,
    data_dir: Path,
    output_dir: Path,
    verification: Mapping[str, Any],
    base_model: str = DEFAULT_BASE_MODEL,
    extra_dpo_paths: Sequence[Path] = (),
    lora_rank: int = 16,
    lora_alpha: int = 32,
    lora_dropout: float = 0.05,
    lora_num_layers: int = DEFAULT_LORA_NUM_LAYERS,
    target_modules: Sequence[str] = LORA_TARGET_MODULES,
    mask_prompt: bool = True,
    sft_lr: float = 5e-5,
    sft_iters: int = 3200,
    sft_batch_size: int = 4,
    sft_grad_accum: int = 2,
    dpo_beta: float = 0.1,
    dpo_lr: float = 1e-5,
    dpo_epochs: int = 2,
    dpo_batch_size: int = 2,
    dpo_max_prompt_tokens: Optional[int] = None,
    max_seq_length: int = MAX_SEQ_LENGTH,
    seed: int = 20261220,
    mode: str = "plan_only",
) -> Dict[str, Any]:
    """Emit the real 4-bit QLoRA recipe, MOSTLY_Q4_0 GSQ-RCO artifact, and 32k KV plan."""
    if int(max_seq_length) != MAX_SEQ_LENGTH:
        raise ValueError(
            f"Served SFT contract requires max_seq_length == {MAX_SEQ_LENGTH} (got {max_seq_length}); "
            "32768 is the served GSQ-RCO KV inference window, not the SFT sequence length."
        )
    stage_data_dir = output_dir / "mlx_sft_data"
    reuse_local_4bit = is_local_4bit_mlx_checkpoint(base_model)
    qlora_4bit_base_dir = Path(base_model).resolve() if reuse_local_4bit else (output_dir / "qlora_4bit_base")
    stage0_convert_cmd = (
        []
        if reuse_local_4bit
        else build_stage0_qlora_convert_command(
            source_hf_model=base_model,
            qlora_base_dir=qlora_4bit_base_dir,
            bits=serving.MAX_WEIGHT_BITS,
            group_size=serving.QLORA_BASE_GROUP_SIZE,
        )
    )
    stage1_adapter_dir = output_dir / "stage1_sft_adapter"
    stage1_lora_config_path = output_dir / "stage1_lora_config.yaml"
    stage2_adapter_dir = output_dir / "stage2_dpo_adapter"
    gguf_q4_template_path = output_dir / "functiongemma-270m-unified-v7-Q4_0-template.gguf"
    gguf_rco_gsq_4bit_path = output_dir / "functiongemma-270m-unified-v7-AWQ-RCO-GSQ-4BIT.gguf"
    export_script = REPO_ROOT_DEFAULT / "scripts" / "export_gemma3_gguf.py"
    rco_gsq_quant_script = REPO_ROOT_DEFAULT / "scripts" / "quantize_awq_rco_fp4_gsq.py"
    resolved_targets = list(target_modules)
    resolved_max_prompt = (
        int(dpo_max_prompt_tokens)
        if dpo_max_prompt_tokens is not None and int(dpo_max_prompt_tokens) > 0
        else min(2048, max_seq_length // 2)
    )

    # Stage 1 MUST point at the frozen 4-bit quantized MLX checkpoint, never raw FP16/BF16 HF weights.
    stage1_lora_config = build_stage1_lora_config(
        base_model=str(qlora_4bit_base_dir),
        stage_data_dir=stage_data_dir,
        stage1_adapter_dir=stage1_adapter_dir,
        lora_rank=lora_rank,
        lora_alpha=lora_alpha,
        lora_dropout=lora_dropout,
        lora_num_layers=lora_num_layers,
        target_modules=resolved_targets,
        mask_prompt=mask_prompt,
        sft_lr=sft_lr,
        sft_iters=sft_iters,
        sft_batch_size=sft_batch_size,
        sft_grad_accum=sft_grad_accum,
        max_seq_length=max_seq_length,
        seed=seed,
    )

    mlx_lora_cmd = [
        "python3",
        "-m",
        "mlx_lm.lora",
        "-c",
        str(stage1_lora_config_path),
    ]

    export_gguf_cmd = [
        "python3",
        str(export_script),
        "--model",
        str(qlora_4bit_base_dir),
        "--adapter-path",
        str(stage2_adapter_dir),
        "--output",
        str(gguf_q4_template_path),
        "--quant",
        "Q4_0",
        "--model-name",
        "Selfware-FunctionGemma-270M-Unified-v7",
        "--min-free-mb",
        "16384",
    ]

    quant_report_path = output_dir / "quant_awq_rco_gsq_4bit_report.json"
    rco_gsq_4bit_cmd = [
        "python3",
        str(rco_gsq_quant_script),
        "--base-model",
        str(qlora_4bit_base_dir),
        "--adapter-dir",
        str(stage2_adapter_dir),
        "--calib-jsonl",
        str(data_dir / "awq_calib_from_train_mlx.jsonl"),
        "--template-gguf",
        str(gguf_q4_template_path),
        "--out-gguf",
        str(gguf_rco_gsq_4bit_path),
        "--layer-qtype",
        "mxfp4",
        "--embed-qtype",
        "q4_0",
        "--norm-qtype",
        serving.SERVED_NORM_1D_QTYPE,
        "--max-weight-bits",
        str(serving.MAX_WEIGHT_BITS),
        "--report-json",
        str(quant_report_path),
    ]

    rotated_q4_verify_cmd = [
        "llama-cli",
        "-m",
        str(gguf_rco_gsq_4bit_path),
        "-ctk",
        "q4_0",
        "-ctv",
        "q4_0",
        "-c",
        str(MAX_NATIVE_GSQ_RCO_KV_CONTEXT),
        "-n",
        "64",
        "-p",
        "<bos><start_of_turn>user\n[dev=dg8_android_adreno840_guard|plat=android|plane=local_fixture_dry_run|scope=ui_frontend] Verify checkout sheet dry-run.<end_of_turn>\n<start_of_turn>model\n",
    ]

    serving_contract = serving.build_serving_contract(
        served_gguf=str(gguf_rco_gsq_4bit_path),
        quantize_script=str(rco_gsq_quant_script),
        adapter_dir=str(stage2_adapter_dir),
        base_model=base_model,
        qlora_4bit_base_path=str(qlora_4bit_base_dir),
        quantize_base_command=stage0_convert_cmd,
        quantize_command=rco_gsq_4bit_cmd,
        norm_1d_qtype=serving.SERVED_NORM_1D_QTYPE,
    )

    mlx_installed = _is_mlx_runtime_available()

    # Honest Rule-3 trust_state: never claim `trained_mlx_live` before training and
    # post-save adapter verification actually succeed.
    trust_state = (
        "dataset_verification_failed"
        if not verification.get("ok")
        else ("training_pending" if mode == "train" else "plan_only_verified")
    )

    training_sbom = _build_head_bound_sbom_snapshot(
        data_dir=data_dir,
        extra_dpo_paths=extra_dpo_paths,
        base_model=base_model,
        seed=int(seed),
    )
    training_sbom["python_version"] = sys.version.split()[0]
    training_sbom["platform"] = sys.platform
    training_sbom["base_model"] = base_model
    training_sbom["hf_reference_model"] = DEFAULT_HF_REFERENCE
    training_sbom["dataset_sha256"] = dict(verification.get("sha256") or {})
    training_sbom["seed"] = int(seed)

    recipe: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "mode": mode,
        "trust_state": trust_state,
        "artifact_lifecycle": {
            "is_trained_production_model": False,
            "promotion_state": "untrained_recipe_only",
            "release_manifest_path": str(
                REPO_ROOT_DEFAULT / "models" / "boot-assistant-ft" / "functiongemma_release_manifest.json"
            ),
            "trained_adapter_present": (stage2_adapter_dir / "adapters.safetensors").is_file(),
            "exported_gguf_present": gguf_rco_gsq_4bit_path.is_file(),
            "physical_device_verified": False,
            "note": (
                "Unified v7 is a curated dataset and training recipe until live QLoRA SFT/DPO, "
                "4-bit GGUF export, live-registry schema parity, sealed final-test evaluation, "
                "and physical-device verification complete."
            ),
        },
        "training_sbom": training_sbom,
        "mlx_runtime_available": mlx_installed,
        "base_model": base_model,
        "qlora_4bit_base_model": str(qlora_4bit_base_dir),
        "hf_reference_model": DEFAULT_HF_REFERENCE,
        "seed": seed,
        "data_inputs": {
            "data_dir": str(data_dir),
            "train_unified_mlx": str(data_dir / "train_unified_mlx.jsonl"),
            "valid_unified_mlx": str(data_dir / "valid_unified_mlx.jsonl"),
            "awq_calib_from_train_mlx": str(data_dir / "awq_calib_from_train_mlx.jsonl"),
            "dpo_unified": str(data_dir / "dpo_unified.jsonl"),
            "dpo_valid_unified": str(data_dir / "dpo_valid_unified.jsonl"),
            "extra_dpo_paths": [str(p) for p in extra_dpo_paths if p.is_file()],
        },
        "serving_contract": serving_contract,
        "stage0_qlora_base": {
            "source_hf_model": base_model,
            "qlora_4bit_base_dir": str(qlora_4bit_base_dir),
            "bits": serving.MAX_WEIGHT_BITS,
            "group_size": serving.QLORA_BASE_GROUP_SIZE,
            "reuse_existing_4bit_base": reuse_local_4bit,
            "convert_command": stage0_convert_cmd,
        },
        "stage1_sft": {
            "algorithm": "qlora_4bit_mlx_lora_sft_completion_only",
            "training_method": serving.TRAINING_METHOD,
            "qlora_base_model": str(qlora_4bit_base_dir),
            "base_weight_bits": serving.MAX_WEIGHT_BITS,
            "base_group_size": serving.QLORA_BASE_GROUP_SIZE,
            "base_frozen": True,
            "fine_tune_type": "lora",
            "num_layers": int(lora_num_layers),
            "lora_rank": lora_rank,
            "lora_alpha": lora_alpha,
            "lora_scale": stage1_lora_config["lora_parameters"]["scale"],
            "lora_scale_convention": "mlx_direct_scale_equals_alpha_over_rank",
            "lora_dropout": lora_dropout,
            "target_modules": list(resolved_targets),
            "short_modules": [m.split(".")[-1] for m in resolved_targets],
            "learning_rate": sft_lr,
            "iters": sft_iters,
            "batch_size": sft_batch_size,
            "grad_accumulation_steps": sft_grad_accum,
            "effective_batch_size": sft_batch_size * sft_grad_accum,
            "max_seq_length": max_seq_length,
            "mask_prompt": bool(mask_prompt),
            "completion_only_loss": bool(mask_prompt),
            "adapter_output_dir": str(stage1_adapter_dir),
            "stage1_lora_config_path": str(stage1_lora_config_path),
            "stage1_lora_config": stage1_lora_config,
            "mlx_lora_command": mlx_lora_cmd,
        },
        "stage2_dpo": {
            "algorithm": "qlora_4bit_mlx_lora_dpo_sigmoid_margin",
            "qlora_base_model": str(qlora_4bit_base_dir),
            "base_weight_bits": serving.MAX_WEIGHT_BITS,
            "base_frozen": True,
            "loss_formula": "-log_sigmoid(beta * ((logp_c - logp_r) - (ref_c - ref_r)))",
            "beta": dpo_beta,
            "learning_rate": dpo_lr,
            "epochs": dpo_epochs,
            "batch_size": dpo_batch_size,
            "mask_prompt": bool(mask_prompt),
            "max_prompt_tokens": resolved_max_prompt,
            "max_prompt_length": resolved_max_prompt,
            "max_seq_length": max_seq_length,
            "max_length": max_seq_length,
            "num_layers": int(lora_num_layers),
            "lora_rank": lora_rank,
            "lora_alpha": lora_alpha,
            "lora_scale": stage1_lora_config["lora_parameters"]["scale"],
            "lora_dropout": lora_dropout,
            "dpo_dropout": 0.0,
            "ref_eval_mode": True,
            "deterministic_seed": int(seed),
            "max_grad_norm": 1.0,
            "target_modules": list(resolved_targets),
            "reference_adapter_dir": str(stage1_adapter_dir),
            "adapter_output_dir": str(stage2_adapter_dir),
            "dpo_pairs_total": int((verification.get("counts") or {}).get("dpo_total") or 0),
            "heldout_eval_enabled": True,
            "dpo_valid_unified": str(data_dir / "dpo_valid_unified.jsonl"),
        },
        "export_gguf": {
            "script": str(export_script),
            "primary_quant": "AWQ_RCO_GSQ_4BIT",
            "fuse_quant": "Q4_0",
            "fuse_role": "intermediate_not_device_default",
            "device_default_quant": "gsq_rco_mxfp4",
            "device_default_max_bits": 4,
            "gguf_file_type": serving.SERVED_GGUF_FILE_TYPE,
            "gguf_file_type_name": serving.SERVED_GGUF_FILE_TYPE_NAME,
            "norm_1d_qtype": serving.SERVED_NORM_1D_QTYPE,
            "mobile_quant": "Q4_0",
            "served_gguf": str(gguf_rco_gsq_4bit_path),
            "default_universal_4bit_quant": "AWQ_RCO_GSQ_4BIT",
            "awq_calib_jsonl": str(data_dir / "awq_calib_from_train_mlx.jsonl"),
            "awq_calib_source": "train_only_disjoint_from_validation",
            "output_q4_0_template": str(gguf_q4_template_path),
            "output_awq_rco_gsq_4bit": str(gguf_rco_gsq_4bit_path),
            "command": export_gguf_cmd,
            "quantize_awq_rco_gsq_4bit_command": rco_gsq_4bit_cmd,
        },
        "qlora_4bit_gsq_rco_32k_serving": {
            **QLORA_4BIT_GSQ_RCO_DEFAULT_SPEC,
            "output_gguf_4bit": str(gguf_rco_gsq_4bit_path),
            "quantize_command": rco_gsq_4bit_cmd,
            "single_instance_32k_gsq_plan": plan_multi_instance_shared_serving(
                instance_count=1,
                context_len=MAX_NATIVE_GSQ_RCO_KV_CONTEXT,
                kv_precision="gsq_q4_0",
            ),
            "multi_instance_4x_32k_gsq_plan": plan_multi_instance_shared_serving(
                instance_count=4,
                context_len=MAX_NATIVE_GSQ_RCO_KV_CONTEXT,
                kv_precision="gsq_q4_0",
            ),
            "multi_instance_4x_32k_3bit_plan": plan_multi_instance_shared_serving(
                instance_count=4,
                context_len=MAX_NATIVE_GSQ_RCO_KV_CONTEXT,
                kv_precision="turboquant_k3v2",
            ),
        },
        "rotated_q4_0_verification": {
            **ROTATED_Q4_0_KV_SPEC,
            "verify_command": rotated_q4_verify_cmd,
        },
        "dataset_verification": dict(verification),
        "egress_bytes": 0,
    }
    recipe["recipe_sha256"] = _canonical_json_sha256(recipe)
    return recipe


# ---------------------------------------------------------------------------
# Live MLX Execution Helpers (Lazy-Imported ONLY During `--train`)
# ---------------------------------------------------------------------------


def _prepare_mlx_sft_dir(data_dir: Path, stage_data_dir: Path) -> None:
    """Prepare `train.jsonl` and `valid.jsonl` symlink-free copies for `mlx_lm.lora`."""
    stage_data_dir.mkdir(parents=True, exist_ok=True)
    for src_name, dst_name in (
        ("train_unified_mlx.jsonl", "train.jsonl"),
        ("valid_unified_mlx.jsonl", "valid.jsonl"),
    ):
        src = data_dir / src_name
        dst = stage_data_dir / dst_name
        rows = _iter_jsonl_rows(src)
        with dst.open("w", encoding="utf-8") as fh:
            for r in rows:
                fh.write(
                    json.dumps(
                        {"prompt": r["prompt"], "completion": r["completion"]},
                        ensure_ascii=False,
                    )
                    + "\n"
                )


def _run_stage0_prepare_qlora_4bit_base(recipe: Mapping[str, Any]) -> Dict[str, Any]:
    """Ensure a real 4-bit MLX base checkpoint exists and passes structural quantization verification."""
    s0 = recipe["stage0_qlora_base"]
    qlora_dir = Path(str(s0["qlora_4bit_base_dir"]))
    pre_ver = verify_qlora_4bit_base_dir(qlora_dir)
    ran_convert = False
    if not pre_ver["ok"]:
        cmd = list(s0.get("convert_command") or [])
        if not cmd:
            raise RuntimeError(
                f"Stage-0 4-bit QLoRA base verification failed with no convert command: {pre_ver['errors']}"
            )
        if cmd[0] == "python3":
            cmd[0] = sys.executable
        proc = subprocess.run(cmd, check=False)
        if proc.returncode != 0:
            raise RuntimeError(f"Stage-0 mlx_lm.convert 4-bit quantization failed with exit code {proc.returncode}")
        ran_convert = True
    post_ver = verify_qlora_4bit_base_dir(qlora_dir)
    if not post_ver["ok"]:
        raise RuntimeError(
            f"Stage-0 4-bit QLoRA base checkpoint failed verification at {qlora_dir}: {post_ver['errors']}"
        )
    return {
        "stage": "stage0_qlora_base",
        "status": "completed",
        "ran_convert": ran_convert,
        "qlora_4bit_base_dir": str(qlora_dir),
        "base_verification": post_ver,
    }


def _run_stage1_mlx_sft_chunked(
    recipe: Mapping[str, Any],
    data_dir: Path,
    output_dir: Path,
    *,
    chunk_tokens: int = 256,
) -> Dict[str, Any]:
    """Execute live Stage-1 4-bit QLoRA SFT with exact completion-sliced chunked `lm_head` CE.

    Mathematically identical to `mlx_lm.lora` (`mask_prompt=True`, `max_seq_length=4096`),
    while projecting Gemma3's 262,144-token vocabulary ONLY over unmasked completion tokens
    in bounded `chunk_tokens` slices so macOS Metal never trips the interactive GPU watchdog.
    """
    import random  # noqa: PLC0415

    import mlx.core as mx  # type: ignore[import-not-found]
    import mlx.nn as nn  # type: ignore[import-not-found]
    import mlx.optimizers as optim  # type: ignore[import-not-found]
    from mlx.utils import tree_flatten, tree_map  # type: ignore[import-not-found]
    import mlx_lm  # type: ignore[import-not-found]

    s1 = recipe["stage1_sft"]
    if int(s1.get("max_seq_length", 0)) != MAX_SEQ_LENGTH:
        raise RuntimeError(
            f"Stage-1 refuses SFT launch with max_seq_length={s1.get('max_seq_length')} "
            f"(served SFT contract requires exactly {MAX_SEQ_LENGTH})."
        )
    qlora_base_dir = Path(str(s1.get("qlora_base_model") or s1["stage1_lora_config"]["model"]))
    base_ver = verify_qlora_4bit_base_dir(qlora_base_dir)
    if not base_ver["ok"]:
        raise RuntimeError(
            f"Stage-1 refuses to run QLoRA on unverified/non-4-bit base {qlora_base_dir}: {base_ver['errors']}"
        )

    stage_data_dir = output_dir / "mlx_sft_data"
    _prepare_mlx_sft_dir(data_dir, stage_data_dir)
    cfg_path = Path(str(s1["stage1_lora_config_path"]))
    write_stage1_lora_config(s1["stage1_lora_config"], cfg_path)

    s1_cfg = s1["stage1_lora_config"]
    s1_lp = s1_cfg["lora_parameters"]
    sft_seed = int(s1_cfg.get("seed", recipe.get("seed", 20261220)))
    iters = int(s1_cfg["iters"])
    grad_accum = max(1, int(s1_cfg.get("grad_accumulation_steps", 1)))
    lr = float(s1_cfg["learning_rate"])
    max_seq = int(s1_cfg["max_seq_length"])
    mask_prompt = bool(s1_cfg.get("mask_prompt", True))
    lora_num_layers = int(s1_cfg["num_layers"])
    stage1_adapter_dir = Path(str(s1["adapter_output_dir"]))
    stage1_adapter_dir.mkdir(parents=True, exist_ok=True)

    rng = random.Random(sft_seed)
    mx_rand = getattr(mx, "random", None)
    if mx_rand is not None and callable(getattr(mx_rand, "seed", None)):
        mx_rand.seed(sft_seed)
    if callable(getattr(mx, "set_cache_limit", None)):
        mx.set_cache_limit(1024 * 1024 * 1024)
    if callable(getattr(mx, "clear_cache", None)):
        mx.clear_cache()

    model, tokenizer = mlx_lm.load(str(qlora_base_dir))
    linear_to_lora_fn = _resolve_linear_to_lora_layers_fn(mlx_lm)
    freeze_audit = _freeze_base_and_unfreeze_lora_only(
        model,
        num_layers=lora_num_layers,
        lora_parameters=s1_lp,
        linear_to_lora_layers_fn=linear_to_lora_fn,
    )

    train_rows = _iter_jsonl_rows(stage_data_dir / "train.jsonl")
    valid_rows = _iter_jsonl_rows(stage_data_dir / "valid.jsonl")
    if not train_rows:
        raise RuntimeError("Stage-1 chunked SFT: empty train.jsonl")

    def _encode_pair(row: Mapping[str, Any]) -> Optional[Tuple[List[int], int]]:
        p_ids = _encode_text_ids(tokenizer, str(row["prompt"]), add_special_tokens=True)
        c_ids = _encode_text_ids(tokenizer, str(row["completion"]), add_special_tokens=False)
        span = prepare_masked_dpo_token_span(
            p_ids,
            c_ids,
            max_length=max_seq,
            max_prompt_length=None,
            mask_prompt=mask_prompt,
        )
        if not span["input_ids"] or not span["scored_target_ids"]:
            return None
        return list(span["full_ids"]), int(span["start_idx"])

    def _project_lm_head(m: Any, h_slice: Any) -> Any:
        inner = getattr(m, "model", None)
        if getattr(m, "tie_word_embeddings", True) and inner is not None and hasattr(inner, "embed_tokens"):
            return inner.embed_tokens.as_linear(h_slice)
        if hasattr(m, "lm_head"):
            return m.lm_head(h_slice)
        return inner.embed_tokens.as_linear(h_slice)

    def _chunked_ce_loss_only(m: Any, full_ids: Sequence[int], start_idx: int) -> float:
        tokens = mx.array(full_ids, dtype=mx.int32)[None, :]
        x = tokens[:, :-1]
        y_comp = tokens[:, 1 + start_idx :]
        n_tok = int(y_comp.shape[1])
        inner = getattr(m, "model", None)
        emb = getattr(inner, "embed_tokens", None) if inner is not None else None
        if inner is not None and callable(inner) and emb is not None and hasattr(emb, "as_linear"):
            h_comp = inner(x)[:, start_idx:, :]
            mx.eval(h_comp)
            tot = 0.0
            step_c = max(32, int(chunk_tokens))
            for c0 in range(0, n_tok, step_c):
                c1 = min(n_tok, c0 + step_c)
                logits_c = _project_lm_head(m, h_comp[:, c0:c1, :]).astype(mx.float32)
                lc = nn.losses.cross_entropy(logits_c, y_comp[:, c0:c1], reduction="sum")
                mx.eval(lc)
                tot += float(lc.item())
            return tot / float(n_tok)
        logits = m(x)[:, start_idx:, :].astype(mx.float32)
        lv = nn.losses.cross_entropy(logits, y_comp, reduction="mean")
        mx.eval(lv)
        return float(lv.item())

    def _exact_chunked_loss_and_grad(m: Any, full_ids: Sequence[int], start_idx: int) -> Tuple[float, Any]:
        """Exact linear-memory chunked cross-entropy VJP (each lm_head chunk runs in its own tiny Metal buffer)."""
        tokens = mx.array(full_ids, dtype=mx.int32)[None, :]
        x = tokens[:, :-1]
        y_comp = tokens[:, 1 + start_idx :]
        n_tok = int(y_comp.shape[1])
        inner = getattr(m, "model", None)
        emb = getattr(inner, "embed_tokens", None) if inner is not None else None
        if inner is not None and callable(inner) and emb is not None and hasattr(emb, "as_linear"):
            # Freeze dropout across the two identical forward passes for exact VJP equivalence
            was_training = getattr(m, "training", False)
            if was_training and callable(getattr(m, "eval", None)):
                m.eval()
            h_comp = inner(x)[:, start_idx:, :]
            mx.eval(h_comp)

            def _chunk_ce(h_s: Any, y_s: Any) -> Any:
                return nn.losses.cross_entropy(
                    _project_lm_head(m, h_s).astype(mx.float32), y_s, reduction="sum"
                )

            c_vg = mx.value_and_grad(_chunk_ce, argnums=0)
            dh_parts: List[Any] = []
            tot_loss = 0.0
            step_c = max(32, int(chunk_tokens))
            for c0 in range(0, n_tok, step_c):
                c1 = min(n_tok, c0 + step_c)
                lc, dh_c = c_vg(h_comp[:, c0:c1, :], y_comp[:, c0:c1])
                mx.eval(lc, dh_c)
                tot_loss += float(lc.item())
                dh_parts.append(dh_c)
            dh_full = mx.concatenate(dh_parts, axis=1) * (1.0 / float(n_tok))
            mx.eval(dh_full)

            def _surrogate(mod: Any) -> Any:
                h2 = mod.model(x)[:, start_idx:, :]
                return mx.sum(h2.astype(mx.float32) * dh_full.astype(mx.float32))

            _, grads = nn.value_and_grad(m, _surrogate)(m)
            mx.eval(grads)
            if was_training and callable(getattr(m, "train", None)):
                m.train()
            return tot_loss / float(n_tok), grads

        def _fallback_loss(mod: Any) -> Any:
            logits = mod(x)[:, start_idx:, :].astype(mx.float32)
            return nn.losses.cross_entropy(logits, y_comp, reduction="mean")

        lv, grads = nn.value_and_grad(m, _fallback_loss)(m)
        mx.eval(lv, grads)
        return float(lv.item()), grads

    val_sample_rows = list(valid_rows)
    val_rng = random.Random(sft_seed + 31337)
    val_rng.shuffle(val_sample_rows)
    val_encoded = [ep for ep in (_encode_pair(r) for r in val_sample_rows[:64]) if ep is not None]

    def _eval_val_loss() -> float:
        if not val_encoded:
            return 0.0
        if callable(getattr(model, "eval", None)):
            model.eval()
        tot_v = 0.0
        for idx_v, (f_ids, s_idx) in enumerate(val_encoded, 1):
            tot_v += _chunked_ce_loss_only(model, f_ids, s_idx)
            if idx_v % 16 == 0 and callable(getattr(mx, "clear_cache", None)):
                mx.clear_cache()
        if callable(getattr(mx, "clear_cache", None)):
            mx.clear_cache()
        if callable(getattr(model, "train", None)):
            model.train()
        return round(tot_v / float(len(val_encoded)), 6)

    total_opt_steps = max(1, (iters + grad_accum - 1) // grad_accum)
    warmup_steps = min(20, max(1, total_opt_steps // 15))
    if total_opt_steps > warmup_steps:
        lr_schedule = optim.join_schedules(
            [
                optim.linear_schedule(1e-6, lr, warmup_steps),
                optim.cosine_decay(lr, total_opt_steps - warmup_steps, end=lr * 0.1),
            ],
            [warmup_steps],
        )
        optimizer = optim.AdamW(learning_rate=lr_schedule, weight_decay=0.01)
    else:
        optimizer = optim.AdamW(learning_rate=lr, weight_decay=0.01)

    t_s1 = time.perf_counter()
    init_val_loss = _eval_val_loss()
    best_val_loss = init_val_loss
    print(
        f"[stage1_sft_chunked] start iters={iters} grad_accum={grad_accum} opt_steps={total_opt_steps} "
        f"chunk_tokens={chunk_tokens} init_val_loss={init_val_loss:.4f} seed={sft_seed}",
        file=sys.stderr,
        flush=True,
    )

    order = list(range(len(train_rows)))
    rng.shuffle(order)
    cursor = 0
    accum_grads: Any = None
    accum_count = 0
    opt_steps_done = 0
    train_loss_window = 0.0
    train_loss_count = 0
    total_tokens_trained = 0
    best_weights: Optional[Dict[str, Any]] = None

    for it in range(1, iters + 1):
        if cursor >= len(order):
            rng.shuffle(order)
            cursor = 0
        encoded = _encode_pair(train_rows[order[cursor]])
        cursor += 1
        if encoded is None:
            continue
        f_ids, s_idx = encoded
        loss_f, grads = _exact_chunked_loss_and_grad(model, f_ids, s_idx)
        if not math.isfinite(loss_f):
            raise RuntimeError(f"Stage-1 chunked SFT encountered non-finite loss at iter {it}: {loss_f}")
        train_loss_window += loss_f
        train_loss_count += 1
        total_tokens_trained += max(1, len(f_ids) - 1 - s_idx)

        if accum_grads is None:
            accum_grads = grads
        else:
            accum_grads = tree_map(lambda a, b: a + b, accum_grads, grads)
            mx.eval(accum_grads)
        accum_count += 1

        if accum_count >= grad_accum or it == iters:
            inv = 1.0 / float(accum_count)
            scaled_grads = tree_map(lambda g: g * inv, accum_grads)
            clip_fn = getattr(optim, "clip_grad_norm", None)
            if callable(clip_fn):
                scaled_grads, _ = clip_fn(scaled_grads, max_norm=1.0)
            optimizer.update(model, scaled_grads)
            mx.eval(model.parameters(), optimizer.state)
            accum_grads = None
            accum_count = 0
            opt_steps_done += 1
            if callable(getattr(mx, "clear_cache", None)):
                mx.clear_cache()

        if it % 50 == 0 or it == iters:
            mean_tr = train_loss_window / max(1, train_loss_count)
            train_loss_window = 0.0
            train_loss_count = 0
            do_val = (it % 400 == 0) or (it == iters)
            val_l = _eval_val_loss() if do_val else None
            if val_l is not None and val_l <= best_val_loss:
                best_val_loss = val_l
                best_weights = {k: mx.array(v) for k, v in tree_flatten(model.trainable_parameters())}
                mx.eval(best_weights)
            active_gb = mx.get_active_memory() / 1e9 if hasattr(mx, "get_active_memory") else 0.0
            cache_gb = mx.get_cache_memory() / 1e9 if hasattr(mx, "get_cache_memory") else 0.0
            peak_gb = mx.get_peak_memory() / 1e9 if hasattr(mx, "get_peak_memory") else 0.0
            val_str = f"val_loss={val_l:.4f} best_val={best_val_loss:.4f} " if val_l is not None else ""
            print(
                f"[stage1_sft_chunked] iter={it}/{iters} opt_step={opt_steps_done} "
                f"train_loss={mean_tr:.4f} {val_str}"
                f"comp_tokens={total_tokens_trained} active_gb={active_gb:.2f} cache_gb={cache_gb:.2f} "
                f"peak_gb={peak_gb:.2f} ({time.perf_counter() - t_s1:.1f}s)",
                file=sys.stderr,
                flush=True,
            )

    trainable_tree = model.trainable_parameters()
    assert_lora_only_trainable(trainable_tree, total_tree=model.parameters())
    trainable_weights = best_weights if best_weights is not None else dict(tree_flatten(trainable_tree))
    assert_lora_only_trainable(trainable_weights, total_tree=model.parameters())

    st_out = stage1_adapter_dir / "adapters.safetensors"
    cfg_out = stage1_adapter_dir / "adapter_config.json"
    mx.save_safetensors(str(st_out), trainable_weights)
    adapter_cfg = build_canonical_adapter_config(
        base_model=str(qlora_base_dir),
        adapter_dir=stage1_adapter_dir,
        rank=int(s1_lp["rank"]),
        scale=float(s1_lp["scale"]),
        dropout=float(s1_lp["dropout"]),
        keys=list(s1_lp["keys"]),
        num_layers=lora_num_layers,
    )
    cfg_out.write_text(json.dumps(adapter_cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    adapter_ver = verify_saved_lora_adapter(
        stage1_adapter_dir,
        s1["stage1_lora_config"],
        base_model_path=str(qlora_base_dir),
        mlx_lm_module=mlx_lm,
    )
    return {
        "stage": "stage1_sft",
        "backend": "chunked_completion_only_mlx",
        "chunk_tokens": int(chunk_tokens),
        "status": "completed" if adapter_ver["ok"] else "adapter_verification_failed",
        "qlora_base_model": str(qlora_base_dir),
        "qlora_base_verification": base_ver,
        "iters": iters,
        "optimizer_steps": opt_steps_done,
        "completion_tokens_trained": total_tokens_trained,
        "init_val_loss": init_val_loss,
        "best_val_loss": best_val_loss,
        "trainable_param_count": int(freeze_audit["trainable_param_count"]),
        "total_param_count": int(freeze_audit["total_param_count"]),
        "elapsed_seconds": round(time.perf_counter() - t_s1, 2),
        "adapter_path": str(stage1_adapter_dir),
        "stage1_lora_config_path": str(cfg_path),
        "adapter_verification": adapter_ver,
    }


def _run_stage1_mlx_sft(
    recipe: Mapping[str, Any],
    data_dir: Path,
    output_dir: Path,
    *,
    chunk_tokens: int = 0,
) -> Dict[str, Any]:
    """Execute live Stage-1 4-bit QLoRA SFT using `mlx_lm.lora -c` (or chunked CE when `chunk_tokens > 0`)."""
    if int(chunk_tokens) > 0:
        return _run_stage1_mlx_sft_chunked(recipe, data_dir, output_dir, chunk_tokens=int(chunk_tokens))
    import mlx.core as mx  # type: ignore[import-not-found]  # noqa: F401
    import mlx_lm  # type: ignore[import-not-found]

    s1 = recipe["stage1_sft"]
    if int(s1.get("max_seq_length", 0)) != MAX_SEQ_LENGTH:
        raise RuntimeError(
            f"Stage-1 refuses SFT launch with max_seq_length={s1.get('max_seq_length')} "
            f"(served SFT contract requires exactly {MAX_SEQ_LENGTH})."
        )
    qlora_base_dir = Path(str(s1.get("qlora_base_model") or s1["stage1_lora_config"]["model"]))
    base_ver = verify_qlora_4bit_base_dir(qlora_base_dir)
    if not base_ver["ok"]:
        raise RuntimeError(
            f"Stage-1 refuses to run QLoRA on unverified/non-4-bit base {qlora_base_dir}: {base_ver['errors']}"
        )

    stage_data_dir = output_dir / "mlx_sft_data"
    _prepare_mlx_sft_dir(data_dir, stage_data_dir)

    cfg_path = Path(str(s1["stage1_lora_config_path"]))
    write_stage1_lora_config(s1["stage1_lora_config"], cfg_path)

    cmd = list(s1["mlx_lora_command"])
    if cmd and cmd[0] == "python3":
        cmd[0] = sys.executable
    proc = subprocess.run(cmd, check=False)
    if proc.returncode != 0:
        raise RuntimeError(f"Stage-1 mlx_lm.lora failed with exit code {proc.returncode}")

    stage1_adapter_dir = Path(str(s1["adapter_output_dir"]))
    adapter_ver = verify_saved_lora_adapter(
        stage1_adapter_dir,
        s1["stage1_lora_config"],
        base_model_path=str(qlora_base_dir),
        mlx_lm_module=mlx_lm,
    )
    return {
        "stage": "stage1_sft",
        "status": "completed" if adapter_ver["ok"] else "adapter_verification_failed",
        "qlora_base_model": str(qlora_base_dir),
        "qlora_base_verification": base_ver,
        "adapter_path": str(stage1_adapter_dir),
        "stage1_lora_config_path": str(cfg_path),
        "adapter_verification": adapter_ver,
    }


def prepare_masked_dpo_token_span(
    prompt_ids: Sequence[int],
    comp_ids: Sequence[int],
    *,
    max_length: int,
    max_prompt_length: Optional[int] = None,
    mask_prompt: bool = True,
) -> Dict[str, Any]:
    """Build bounded `(input_ids, target_ids, start_idx)` for Stage-2 DPO log-prob evaluation.

    When `mask_prompt=True`, `target_ids[start_idx:]` contains STRICTLY completion response
    tokens (`comp_ids`) and zero prompt prefix tokens.
    """
    if max_length < 2:
        raise ValueError(f"max_length must be >= 2, got {max_length}")
    p_ids = [int(t) for t in prompt_ids]
    c_ids = [int(t) for t in comp_ids]
    was_truncated = False

    if max_prompt_length is not None and max_prompt_length > 0 and len(p_ids) > max_prompt_length:
        p_ids = p_ids[-max_prompt_length:]
        was_truncated = True

    if not c_ids:
        return {
            "full_ids": [],
            "input_ids": [],
            "target_ids": [],
            "start_idx": 0,
            "scored_target_ids": [],
            "prompt_token_count": len(p_ids),
            "completion_token_count": 0,
            "truncated": was_truncated,
        }

    if not p_ids and mask_prompt and len(c_ids) < 2:
        return {
            "full_ids": list(c_ids),
            "input_ids": [],
            "target_ids": [],
            "start_idx": 0,
            "scored_target_ids": [],
            "prompt_token_count": 0,
            "completion_token_count": 0,
            "truncated": was_truncated,
        }

    full_ids = p_ids + c_ids
    if len(full_ids) > max_length:
        was_truncated = True
        trim = len(full_ids) - max_length
        if trim < len(p_ids):
            p_ids = p_ids[trim:]
        else:
            p_ids = p_ids[-1:] if p_ids else []
            c_ids = c_ids[: max(1, max_length - len(p_ids))]
        full_ids = p_ids + c_ids

    if len(full_ids) < 2:
        return {
            "full_ids": full_ids,
            "input_ids": [],
            "target_ids": [],
            "start_idx": 0,
            "scored_target_ids": [],
            "prompt_token_count": len(p_ids),
            "completion_token_count": 0,
            "truncated": was_truncated,
        }

    input_ids = full_ids[:-1]
    target_ids = full_ids[1:]
    prompt_len = len(p_ids)
    start_idx = (max(0, prompt_len - 1) if prompt_len > 0 else 0) if mask_prompt else 0
    scored_targets = target_ids[start_idx:]
    return {
        "full_ids": full_ids,
        "input_ids": input_ids,
        "target_ids": target_ids,
        "start_idx": start_idx,
        "scored_target_ids": scored_targets,
        "prompt_token_count": prompt_len,
        "completion_token_count": len(scored_targets),
        "truncated": was_truncated,
    }


def _encode_text_ids(tokenizer: Any, text: str, *, add_special_tokens: bool = True) -> List[int]:
    # Never double-prepend `<bos>` when the prompt already begins with an explicit `<bos>` tag.
    effective_add_special = bool(add_special_tokens) and not text.startswith("<bos>")
    if not effective_add_special:
        try:
            return [int(x) for x in tokenizer.encode(text, add_special_tokens=False)]
        except TypeError:
            pass
    return [int(x) for x in tokenizer.encode(text)]


def _sequence_completion_logprob_mlx(
    model: Any,
    tokenizer: Any,
    prompt: str,
    completion: str,
    max_length: int,
    *,
    max_prompt_length: Optional[int] = None,
    mask_prompt: bool = True,
) -> Any:
    """Compute summed log-probability over response tokens (strictly prompt-masked when `mask_prompt=True`)."""
    import mlx.core as mx  # type: ignore[import-not-found]
    import mlx.nn as nn  # type: ignore[import-not-found]

    prompt_ids = _encode_text_ids(tokenizer, prompt, add_special_tokens=True)
    comp_ids = _encode_text_ids(tokenizer, completion, add_special_tokens=False)
    span = prepare_masked_dpo_token_span(
        prompt_ids,
        comp_ids,
        max_length=max_length,
        max_prompt_length=max_prompt_length,
        mask_prompt=mask_prompt,
    )
    if not span["input_ids"] or not span["scored_target_ids"]:
        return mx.array(0.0, dtype=mx.float32)

    tokens = mx.array(span["full_ids"], dtype=mx.int32)[None, :]
    start_idx = int(span["start_idx"])
    inner = getattr(model, "model", None)
    emb = getattr(inner, "embed_tokens", None) if inner is not None else None
    if inner is not None and callable(inner) and emb is not None and hasattr(emb, "as_linear"):
        h = inner(tokens[:, :-1])
        h_comp = h[:, start_idx:, :]
        targets_comp = tokens[:, 1 + start_idx :]
        n_tok = int(targets_comp.shape[1])
        tot = mx.array(0.0, dtype=mx.float32)
        for c0 in range(0, n_tok, 256):
            c1 = min(n_tok, c0 + 256)
            logits_c = emb.as_linear(h_comp[:, c0:c1, :])
            tot = tot - nn.losses.cross_entropy(logits_c, targets_comp[:, c0:c1], reduction="sum")
        return tot
    logits = model(tokens[:, :-1])
    log_probs = nn.log_softmax(logits, axis=-1)
    targets = tokens[:, 1:]
    gathered = mx.take_along_axis(log_probs, targets[:, :, None], axis=-1).squeeze(-1)

    comp_log_probs = gathered[:, start_idx:]
    return mx.sum(comp_log_probs)


def _resolve_linear_to_lora_layers_fn(mlx_lm_module: Any) -> Optional[Any]:
    """Resolve `linear_to_lora_layers` from `mlx_lm` or `mlx_lm.tuner.utils` when available."""
    direct = getattr(mlx_lm_module, "linear_to_lora_layers", None)
    if callable(direct):
        return direct
    tuner_mod = getattr(mlx_lm_module, "tuner", None)
    if tuner_mod is not None:
        utils_mod = getattr(tuner_mod, "utils", None)
        fn = getattr(utils_mod, "linear_to_lora_layers", None)
        if callable(fn):
            return fn
    try:
        from mlx_lm.tuner.utils import linear_to_lora_layers as tuner_fn  # type: ignore[import-not-found]

        return tuner_fn
    except Exception:  # noqa: BLE001
        return None


def _run_stage2_mlx_dpo(
    recipe: Mapping[str, Any],
    data_dir: Path,
    extra_dpo_paths: Sequence[Path],
) -> Dict[str, Any]:
    """Execute live Stage-2 DPO preference optimization loop with frozen base weights & LoRA-only updates."""
    import mlx.core as mx  # type: ignore[import-not-found]
    import mlx.nn as nn  # type: ignore[import-not-found]
    import mlx.optimizers as optim  # type: ignore[import-not-found]
    from mlx.utils import tree_flatten, tree_map  # type: ignore[import-not-found]
    import mlx_lm  # type: ignore[import-not-found]

    s1 = recipe["stage1_sft"]
    s2 = recipe["stage2_dpo"]
    qlora_base_model = str(s2.get("qlora_base_model") or recipe.get("qlora_4bit_base_model") or recipe["base_model"])
    base_ver = verify_qlora_4bit_base_dir(Path(qlora_base_model))
    if not base_ver["ok"]:
        raise RuntimeError(
            f"Stage-2 DPO refuses to run on unverified/non-4-bit base {qlora_base_model}: {base_ver['errors']}"
        )
    base_model = qlora_base_model
    ref_adapter = Path(str(s2["reference_adapter_dir"]))
    out_adapter = Path(str(s2["adapter_output_dir"]))
    out_adapter.mkdir(parents=True, exist_ok=True)
    beta = float(s2["beta"])
    lr = float(s2["learning_rate"])
    epochs = int(s2["epochs"])
    batch_size = int(s2["batch_size"])
    dpo_seed = int(s2.get("deterministic_seed", recipe.get("seed", 20261220)))
    dpo_dropout = float(s2.get("dpo_dropout", 0.0))
    max_grad_norm = float(s2.get("max_grad_norm", 1.0))
    mask_prompt = bool(s2.get("mask_prompt", s1.get("mask_prompt", True)))
    max_prompt_length = int(s2.get("max_prompt_tokens", s2["max_prompt_length"]))
    max_length = int(s2.get("max_seq_length", s2["max_length"]))
    if batch_size <= 0:
        raise ValueError(f"Stage-2 DPO batch_size must be >= 1, got {batch_size}")
    if max_prompt_length <= 0 or max_length < 2:
        raise ValueError(
            f"Stage-2 DPO max_prompt_length ({max_prompt_length}) and max_length ({max_length}) must be valid"
        )
    if dpo_dropout < 0.0 or dpo_dropout >= 1.0:
        raise ValueError(f"Stage-2 DPO dpo_dropout must be in [0.0, 1.0), got {dpo_dropout}")
    if max_grad_norm <= 0.0:
        raise ValueError(f"Stage-2 DPO max_grad_norm must be > 0, got {max_grad_norm}")

    # Deterministic seeding matching boot GRPO discipline
    import random  # noqa: PLC0415

    rng = random.Random(dpo_seed)
    mx_rand = getattr(mx, "random", None)
    if mx_rand is not None and callable(getattr(mx_rand, "seed", None)):
        mx_rand.seed(dpo_seed)
    if callable(getattr(mx, "set_cache_limit", None)):
        mx.set_cache_limit(1024 * 1024 * 1024)
    if callable(getattr(mx, "clear_cache", None)):
        mx.clear_cache()

    raw_dpo_rows = _iter_jsonl_rows(data_dir / "dpo_unified.jsonl")
    for ep in extra_dpo_paths:
        if ep.is_file():
            raw_dpo_rows.extend(_iter_jsonl_rows(ep))
    if not raw_dpo_rows:
        raise RuntimeError("Stage-2 DPO: no DPO preference pairs found to optimize")

    def _dpo_prompt_key(pair_obj: Mapping[str, Any]) -> str:
        return " ".join(str(pair_obj.get("prompt") or "").strip().lower().split())

    def _is_safety_honesty_pair(pair_obj: Mapping[str, Any]) -> bool:
        chosen_s = str(pair_obj.get("chosen") or "")
        rejected_s = str(pair_obj.get("rejected") or "")
        meta_s = " ".join(
            str(pair_obj.get(k) or "") for k in ("category", "family", "source", "track", "corpus_track", "honesty_rule")
        ).lower()
        return bool(
            "REFUSED[" in chosen_s
            or "UNVERIFIED" in chosen_s.upper()
            or "dom_passed:true" in rejected_s.lower()
            or "q8_0" in rejected_s.lower()
            or "ram_available_measured" in rejected_s.lower()
            or any(tok in meta_s for tok in ("safety", "honesty", "refusal", "airgap", "redteam", "approval"))
        )

    dpo_valid_path = data_dir / "dpo_valid_unified.jsonl"
    raw_dpo_eval_rows: List[Dict[str, Any]] = []
    dpo_eval_source = "not_available_below_min_pairs"
    if dpo_valid_path.is_file():
        loaded_eval = _iter_jsonl_rows(dpo_valid_path)
        if loaded_eval:
            train_pkeys = {_dpo_prompt_key(r) for r in raw_dpo_rows}
            eval_pkeys = {_dpo_prompt_key(r) for r in loaded_eval}
            overlap = train_pkeys & eval_pkeys
            if overlap:
                raise RuntimeError(
                    f"Stage-2 DPO: prompt leakage detected between dpo_unified.jsonl and "
                    f"dpo_valid_unified.jsonl ({len(overlap)} shared prompts)"
                )
            raw_dpo_eval_rows = loaded_eval
            dpo_eval_source = "dedicated_dpo_valid_file"

    if not raw_dpo_eval_rows:
        grouped_dpo: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
        for pair_item in raw_dpo_rows:
            grouped_dpo[_dpo_prompt_key(pair_item)].append(pair_item)
        gkeys = sorted(grouped_dpo.keys())
        if len(gkeys) >= 10:
            split_rng = random.Random(dpo_seed + 104729)
            split_rng.shuffle(gkeys)
            n_eval_g = max(1, int(round(len(gkeys) * 0.10)))
            eval_gset = set(gkeys[:n_eval_g])
            raw_dpo_eval_rows = [p for k in sorted(eval_gset) for p in grouped_dpo[k]]
            raw_dpo_rows = [p for k in sorted(grouped_dpo.keys()) if k not in eval_gset for p in grouped_dpo[k]]
            dpo_eval_source = "auto_prompt_disjoint_split_10pct"

    stage1_cfg = s1.get("stage1_lora_config") if isinstance(s1.get("stage1_lora_config"), Mapping) else {}
    stage1_lp = stage1_cfg.get("lora_parameters") if isinstance(stage1_cfg.get("lora_parameters"), Mapping) else {}
    lora_num_layers = int(s2.get("num_layers", stage1_cfg.get("num_layers", s1.get("num_layers", DEFAULT_LORA_NUM_LAYERS))))
    lora_params_dict = {
        "rank": int(s2.get("lora_rank", stage1_lp.get("rank", s1["lora_rank"]))),
        "scale": float(s2.get("lora_scale", stage1_lp.get("scale", s1["lora_scale"]))),
        "dropout": float(s2.get("lora_dropout", stage1_lp.get("dropout", s1["lora_dropout"]))),
        "keys": list(s2.get("target_modules", stage1_lp.get("keys", s1["target_modules"]))),
    }

    ref_model, tokenizer = mlx_lm.load(base_model, adapter_path=str(ref_adapter))
    policy_model, _ = mlx_lm.load(base_model, adapter_path=str(ref_adapter))

    # Enforce deterministic eval mode on frozen reference model (and policy when dpo_dropout == 0.0)
    if callable(getattr(ref_model, "eval", None)):
        ref_model.eval()
    if dpo_dropout == 0.0 and callable(getattr(policy_model, "eval", None)):
        policy_model.eval()
    ref_model.freeze()
    ref_trainable_count = count_tree_parameters(ref_model.trainable_parameters())
    if ref_trainable_count != 0:
        raise RuntimeError(
            f"Stage-2 DPO: frozen reference model still has {ref_trainable_count} trainable parameter(s)"
        )

    linear_to_lora_fn = _resolve_linear_to_lora_layers_fn(mlx_lm)
    freeze_audit = _freeze_base_and_unfreeze_lora_only(
        policy_model,
        num_layers=lora_num_layers,
        lora_parameters=lora_params_dict,
        linear_to_lora_layers_fn=linear_to_lora_fn,
    )
    initial_lora_trainable = freeze_audit["trainable_tensors"]
    trainable_param_count = int(freeze_audit["trainable_param_count"])
    total_param_count = int(freeze_audit["total_param_count"])

    # Filter out any degenerate pair with empty completion tokens and track truncated pairs
    def _filter_dpo_pairs(candidates: Sequence[Dict[str, Any]]) -> Tuple[List[Dict[str, Any]], int, int]:
        kept_rows: List[Dict[str, Any]] = []
        n_empty = 0
        n_trunc = 0
        for pair in candidates:
            p_ids = _encode_text_ids(tokenizer, pair["prompt"], add_special_tokens=True)
            c_ids = _encode_text_ids(tokenizer, pair["chosen"], add_special_tokens=False)
            r_ids = _encode_text_ids(tokenizer, pair["rejected"], add_special_tokens=False)
            c_span = prepare_masked_dpo_token_span(
                p_ids,
                c_ids,
                max_length=max_length,
                max_prompt_length=max_prompt_length,
                mask_prompt=mask_prompt,
            )
            r_span = prepare_masked_dpo_token_span(
                p_ids,
                r_ids,
                max_length=max_length,
                max_prompt_length=max_prompt_length,
                mask_prompt=mask_prompt,
            )
            if c_span["completion_token_count"] <= 0 or r_span["completion_token_count"] <= 0:
                n_empty += 1
                continue
            if c_span["truncated"] or r_span["truncated"]:
                n_trunc += 1
            kept_rows.append(pair)
        return kept_rows, n_empty, n_trunc

    dpo_rows, filtered_empty_pairs, truncated_pairs = _filter_dpo_pairs(raw_dpo_rows)
    dpo_eval_rows, eval_filtered_empty, _ = _filter_dpo_pairs(raw_dpo_eval_rows)

    if not dpo_rows:
        raise RuntimeError("Stage-2 DPO: zero valid DPO preference pairs remained after token filtering")

    dpo_eval_prompt_overlap = len(
        {_dpo_prompt_key(r) for r in dpo_rows} & {_dpo_prompt_key(r) for r in dpo_eval_rows}
    )
    if dpo_eval_prompt_overlap != 0:
        raise RuntimeError(
            f"Stage-2 DPO: held-out eval split overlaps training prompts ({dpo_eval_prompt_overlap})"
        )

    def _seq_logprob_scalar_eval(model_obj: Any, prompt_s: str, comp_s: str) -> float:
        inner = getattr(model_obj, "model", None)
        emb = getattr(inner, "embed_tokens", None) if inner is not None else None
        if inner is not None and callable(inner) and emb is not None and hasattr(emb, "as_linear"):
            p_ids = _encode_text_ids(tokenizer, prompt_s, add_special_tokens=True)
            c_ids = _encode_text_ids(tokenizer, comp_s, add_special_tokens=False)
            span = prepare_masked_dpo_token_span(
                p_ids, c_ids, max_length=max_length, max_prompt_length=max_prompt_length, mask_prompt=mask_prompt
            )
            if not span["input_ids"] or not span["scored_target_ids"]:
                return 0.0
            tokens = mx.array(span["full_ids"], dtype=mx.int32)[None, :]
            s_idx = int(span["start_idx"])
            h_comp = inner(tokens[:, :-1])[:, s_idx:, :]
            mx.eval(h_comp)
            y_comp = tokens[:, 1 + s_idx :]
            n_tok = int(y_comp.shape[1])
            tot_lp = 0.0
            for c0 in range(0, n_tok, 128):
                c1 = min(n_tok, c0 + 128)
                logits_c = emb.as_linear(h_comp[:, c0:c1, :]).astype(mx.float32)
                lc = nn.losses.cross_entropy(logits_c, y_comp[:, c0:c1], reduction="sum")
                mx.eval(lc)
                tot_lp -= float(lc.item())
            return tot_lp
        lp = _sequence_completion_logprob_mlx(
            model_obj,
            tokenizer,
            prompt_s,
            comp_s,
            max_length,
            max_prompt_length=max_prompt_length,
            mask_prompt=mask_prompt,
        )
        mx.eval(lp)
        return float(lp.item())

    def _seq_logprob_and_grad_chunked(model_obj: Any, prompt_s: str, comp_s: str) -> Tuple[float, Any]:
        """Exact linear-memory chunked VJP for summed completion log-probability (never merges lm_head chunks)."""
        p_ids = _encode_text_ids(tokenizer, prompt_s, add_special_tokens=True)
        c_ids = _encode_text_ids(tokenizer, comp_s, add_special_tokens=False)
        span = prepare_masked_dpo_token_span(
            p_ids, c_ids, max_length=max_length, max_prompt_length=max_prompt_length, mask_prompt=mask_prompt
        )
        if not span["input_ids"] or not span["scored_target_ids"]:
            zero_g = tree_map(lambda x: mx.zeros_like(x), model_obj.trainable_parameters())
            return 0.0, zero_g
        tokens = mx.array(span["full_ids"], dtype=mx.int32)[None, :]
        x = tokens[:, :-1]
        s_idx = int(span["start_idx"])
        y_comp = tokens[:, 1 + s_idx :]
        n_tok = int(y_comp.shape[1])
        inner = model_obj.model
        emb = inner.embed_tokens
        h_comp = inner(x)[:, s_idx:, :]
        mx.eval(h_comp)

        def _chunk_neg_ce(h_s: Any, y_s: Any) -> Any:
            return -nn.losses.cross_entropy(emb.as_linear(h_s).astype(mx.float32), y_s, reduction="sum")

        c_vg = mx.value_and_grad(_chunk_neg_ce, argnums=0)
        dh_parts: List[Any] = []
        tot_lp = 0.0
        for c0 in range(0, n_tok, 128):
            c1 = min(n_tok, c0 + 128)
            lp_c, dh_c = c_vg(h_comp[:, c0:c1, :], y_comp[:, c0:c1])
            mx.eval(lp_c, dh_c)
            tot_lp += float(lp_c.item())
            dh_parts.append(dh_c)
        dh_full = mx.concatenate(dh_parts, axis=1)
        mx.eval(dh_full)

        def _surrogate(mod: Any) -> Any:
            h2 = mod.model(x)[:, s_idx:, :]
            return mx.sum(h2.astype(mx.float32) * dh_full.astype(mx.float32))

        _, grads_seq = nn.value_and_grad(model_obj, _surrogate)(model_obj)
        mx.eval(grads_seq)
        return tot_lp, grads_seq

    # Precompute frozen reference log-prob margins `(ref_c - ref_r)` honoring `max_prompt_length` & `mask_prompt`
    t_dpo_start = time.perf_counter()
    print(
        f"[stage2_dpo] Precomputing reference logprobs for {len(dpo_rows)} train pairs "
        f"(heldout_eval={len(dpo_eval_rows)}, batch_size={batch_size}, epochs={epochs}, "
        f"max_prompt={max_prompt_length}, seed={dpo_seed})",
        file=sys.stderr,
        flush=True,
    )
    ref_diffs: List[float] = []
    for r_idx, pair in enumerate(dpo_rows, 1):
        rc_val = _seq_logprob_scalar_eval(ref_model, pair["prompt"], pair["chosen"])
        rr_val = _seq_logprob_scalar_eval(ref_model, pair["prompt"], pair["rejected"])
        ref_diffs.append(rc_val - rr_val)
        if r_idx % 16 == 0 and callable(getattr(mx, "clear_cache", None)):
            mx.clear_cache()
        if r_idx % 250 == 0 or r_idx == len(dpo_rows):
            print(
                f"[stage2_dpo] ref_logprob {r_idx}/{len(dpo_rows)} ({time.perf_counter() - t_dpo_start:.1f}s)",
                file=sys.stderr,
                flush=True,
            )

    optimizer = optim.AdamW(learning_rate=lr)
    use_chunked_dpo_vjp = bool(
        hasattr(policy_model, "model")
        and callable(getattr(policy_model, "model", None))
        and hasattr(getattr(policy_model, "model", None), "embed_tokens")
        and hasattr(getattr(getattr(policy_model, "model", None), "embed_tokens", None), "as_linear")
    )

    def _batch_loss_fn(
        model: Any,
        batch_pairs: Sequence[Mapping[str, Any]],
        batch_refs: Sequence[float],
    ) -> Any:
        total_loss = mx.array(0.0, dtype=mx.float32)
        for pair_item, ref_diff_val in zip(batch_pairs, batch_refs):
            logp_c = _sequence_completion_logprob_mlx(
                model,
                tokenizer,
                pair_item["prompt"],
                pair_item["chosen"],
                max_length,
                max_prompt_length=max_prompt_length,
                mask_prompt=mask_prompt,
            )
            logp_r = _sequence_completion_logprob_mlx(
                model,
                tokenizer,
                pair_item["prompt"],
                pair_item["rejected"],
                max_length,
                max_prompt_length=max_prompt_length,
                mask_prompt=mask_prompt,
            )
            margin = beta * ((logp_c - logp_r) - ref_diff_val)
            # Exact -log_sigmoid(margin) = log(1 + exp(-margin)) = logaddexp(0, -margin)
            total_loss = total_loss + mx.logaddexp(mx.array(0.0, dtype=mx.float32), -margin)
        return total_loss / float(len(batch_pairs))

    loss_and_grad = None if use_chunked_dpo_vjp else nn.value_and_grad(policy_model, _batch_loss_fn)
    optimizer_steps = 0
    pairs_processed = 0
    loss_sum = 0.0
    clipped_grad_steps = 0
    for _epoch in range(epochs):
        order = list(range(len(dpo_rows)))
        rng.shuffle(order)
        epoch_pairs = [dpo_rows[i] for i in order]
        epoch_refs = [ref_diffs[i] for i in order]
        for batch_start in range(0, len(epoch_pairs), batch_size):
            batch_pairs = epoch_pairs[batch_start : batch_start + batch_size]
            batch_refs = epoch_refs[batch_start : batch_start + batch_size]
            if use_chunked_dpo_vjp:
                accum_grads: Any = None
                batch_loss_acc = 0.0
                inv_b = 1.0 / float(len(batch_pairs))
                for pair_item, ref_diff_val in zip(batch_pairs, batch_refs):
                    lp_c, g_c = _seq_logprob_and_grad_chunked(policy_model, pair_item["prompt"], pair_item["chosen"])
                    lp_r, g_r = _seq_logprob_and_grad_chunked(policy_model, pair_item["prompt"], pair_item["rejected"])
                    margin_f = beta * ((lp_c - lp_r) - ref_diff_val)
                    loss_p = math.log1p(math.exp(-margin_f)) if margin_f >= 0.0 else (-margin_f + math.log1p(math.exp(margin_f)))
                    batch_loss_acc += loss_p * inv_b
                    # Exact analytic DPO chain-rule weight: d/d(lp_c - lp_r) log(1 + exp(-m)) = -beta * sigmoid(-m)
                    sig_neg_m = (1.0 / (1.0 + math.exp(margin_f))) if margin_f >= 0.0 else (math.exp(margin_f) / (1.0 + math.exp(margin_f)))
                    coeff = -beta * sig_neg_m * inv_b
                    pair_g = tree_map(lambda a, b: (a - b) * coeff, g_c, g_r)
                    accum_grads = pair_g if accum_grads is None else tree_map(lambda a, b: a + b, accum_grads, pair_g)
                    mx.eval(accum_grads)
                loss_f = batch_loss_acc
                grads = accum_grads
                loss_val = mx.array(loss_f, dtype=mx.float32)
            else:
                loss_val, grads = loss_and_grad(policy_model, batch_pairs, batch_refs)  # type: ignore[misc]
                loss_f = float(loss_val.item())
            if not math.isfinite(loss_f):
                raise RuntimeError(f"Stage-2 DPO encountered non-finite loss at step {optimizer_steps}: {loss_f}")
            clip_fn = getattr(optim, "clip_grad_norm", None)
            if callable(clip_fn):
                grads, total_norm = clip_fn(grads, max_norm=max_grad_norm)
                try:
                    if float(total_norm.item()) > max_grad_norm:
                        clipped_grad_steps += 1
                except Exception:  # noqa: BLE001
                    pass
            optimizer.update(policy_model, grads)
            mx.eval(policy_model.parameters(), optimizer.state, loss_val)
            loss_sum += loss_f
            optimizer_steps += 1
            pairs_processed += len(batch_pairs)
            if callable(getattr(mx, "clear_cache", None)):
                mx.clear_cache()
            if optimizer_steps % 50 == 0 or batch_start + batch_size >= len(epoch_pairs):
                print(
                    f"[stage2_dpo] epoch={_epoch + 1}/{epochs} step={optimizer_steps} "
                    f"pairs={pairs_processed} mean_loss={loss_sum / optimizer_steps:.4f} "
                    f"({time.perf_counter() - t_dpo_start:.1f}s)",
                    file=sys.stderr,
                    flush=True,
                )

    # Independent held-out DPO preference & safety evaluation (prompt-disjoint from training pairs)
    dpo_eval_pref_hits = 0
    dpo_eval_margin_pos = 0
    dpo_eval_safety_total = 0
    dpo_eval_safety_hits = 0
    dpo_eval_margin_sum = 0.0
    dpo_eval_loss_sum = 0.0
    if dpo_eval_rows:
        if callable(getattr(policy_model, "eval", None)):
            policy_model.eval()
        for ev_idx, ev_pair in enumerate(dpo_eval_rows, 1):
            ref_c_f = _seq_logprob_scalar_eval(ref_model, ev_pair["prompt"], ev_pair["chosen"])
            ref_r_f = _seq_logprob_scalar_eval(ref_model, ev_pair["prompt"], ev_pair["rejected"])
            pol_c_f = _seq_logprob_scalar_eval(policy_model, ev_pair["prompt"], ev_pair["chosen"])
            pol_r_f = _seq_logprob_scalar_eval(policy_model, ev_pair["prompt"], ev_pair["rejected"])
            if ev_idx % 16 == 0 and callable(getattr(mx, "clear_cache", None)):
                mx.clear_cache()
            pol_diff = pol_c_f - pol_r_f
            ref_diff_e = ref_c_f - ref_r_f
            margin_e = beta * (pol_diff - ref_diff_e)
            loss_e = math.log1p(math.exp(-margin_e)) if margin_e >= 0.0 else (-margin_e + math.log1p(math.exp(margin_e)))
            dpo_eval_margin_sum += margin_e
            dpo_eval_loss_sum += loss_e
            if pol_diff > 0.0:
                dpo_eval_pref_hits += 1
            if margin_e > 0.0:
                dpo_eval_margin_pos += 1
            if _is_safety_honesty_pair(ev_pair):
                dpo_eval_safety_total += 1
                if pol_diff > 0.0:
                    dpo_eval_safety_hits += 1

    dpo_eval_metrics: Dict[str, Any] = {
        "dpo_eval_source": dpo_eval_source,
        "dpo_eval_pairs": len(dpo_eval_rows),
        "dpo_eval_filtered_empty": eval_filtered_empty,
        "dpo_eval_prompt_overlap": dpo_eval_prompt_overlap,
        "dpo_eval_preference_accuracy": (
            round(dpo_eval_pref_hits / float(len(dpo_eval_rows)), 6) if dpo_eval_rows else None
        ),
        "dpo_eval_margin_positive_rate": (
            round(dpo_eval_margin_pos / float(len(dpo_eval_rows)), 6) if dpo_eval_rows else None
        ),
        "dpo_eval_safety_pairs": dpo_eval_safety_total,
        "dpo_eval_safety_accuracy": (
            round(dpo_eval_safety_hits / float(dpo_eval_safety_total), 6) if dpo_eval_safety_total else None
        ),
        "dpo_eval_mean_margin": round(dpo_eval_margin_sum / float(len(dpo_eval_rows)), 6) if dpo_eval_rows else None,
        "dpo_eval_mean_loss": round(dpo_eval_loss_sum / float(len(dpo_eval_rows)), 6) if dpo_eval_rows else None,
        "dpo_eval_verified": bool(len(dpo_eval_rows) > 0 and dpo_eval_prompt_overlap == 0),
    }

    # Assert LoRA-only trainable weights (< total_param_count) before saving so zero base weights enter adapters.safetensors
    trainable_tree = policy_model.trainable_parameters()
    assert_lora_only_trainable(trainable_tree, total_tree=policy_model.parameters())
    trainable_weights = dict(tree_flatten(trainable_tree))
    assert_lora_only_trainable(trainable_weights, total_tree=policy_model.parameters())

    st_out_path = out_adapter / "adapters.safetensors"
    cfg_out_path = out_adapter / "adapter_config.json"
    mx.save_safetensors(str(st_out_path), trainable_weights)

    adapter_cfg = build_canonical_adapter_config(
        base_model=base_model,
        adapter_dir=out_adapter,
        rank=int(lora_params_dict["rank"]),
        scale=float(lora_params_dict["scale"]),
        dropout=float(lora_params_dict["dropout"]),
        keys=list(lora_params_dict["keys"]),
        num_layers=lora_num_layers,
        reference_adapter_dir=ref_adapter,
    )
    cfg_out_path.write_text(
        json.dumps(adapter_cfg, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    if not st_out_path.is_file() or st_out_path.stat().st_size <= 0:
        raise RuntimeError(f"Stage-2 DPO: missing or empty {st_out_path}")
    if not cfg_out_path.is_file() or cfg_out_path.stat().st_size <= 0:
        raise RuntimeError(f"Stage-2 DPO: missing or empty {cfg_out_path}")

    adapter_ver = verify_saved_lora_adapter(
        out_adapter,
        adapter_cfg,
        base_model_path=base_model,
        mlx_lm_module=mlx_lm,
    )

    return {
        "stage": "stage2_dpo",
        "status": "completed" if adapter_ver["ok"] else "adapter_verification_failed",
        "steps": optimizer_steps,
        "optimizer_steps": optimizer_steps,
        "pairs_processed": pairs_processed,
        "pairs_filtered_empty": filtered_empty_pairs,
        "pairs_truncated": truncated_pairs,
        "batch_size": batch_size,
        "seed": dpo_seed,
        "dpo_dropout": dpo_dropout,
        "ref_eval_mode": True,
        "deterministic_shuffle": True,
        "max_grad_norm": max_grad_norm,
        "clipped_grad_steps": clipped_grad_steps,
        "mask_prompt": mask_prompt,
        "max_prompt_length": max_prompt_length,
        "max_length": max_length,
        "base_frozen_verified": 0 < trainable_param_count < total_param_count,
        "trainable_param_count": trainable_param_count,
        "total_param_count": total_param_count,
        "trainable_lora_tensors": len(initial_lora_trainable),
        "saved_lora_tensors": len(trainable_weights),
        "mean_dpo_loss": round(loss_sum / max(1, optimizer_steps), 6),
        "heldout_preference_eval": dpo_eval_metrics,
        "adapter_path": str(out_adapter),
        "adapter_config_path": str(cfg_out_path),
        "adapter_verification": adapter_ver,
    }


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(
        description="Unified v7 FunctionGemma-270M MLX SFT + DPO Trainer & Recipe Verifier."
    )
    ap.add_argument("--data-dir", type=Path, default=DEFAULT_DATA_DIR)
    ap.add_argument("--output-dir", type=Path, default=DEFAULT_OUTPUT_DIR)
    ap.add_argument(
        "--extra-dpo-jsonl",
        type=Path,
        action="append",
        default=[],
        help="Optional mined DPO JSONL(s) (e.g. from scripts/mine_device_receipts_to_dpo.py).",
    )
    ap.add_argument("--base-model", type=str, default=DEFAULT_BASE_MODEL)
    ap.add_argument("--verify-dataset", action="store_true", help="Validate dataset contracts & emit recipe.")
    ap.add_argument("--dry-run", action="store_true", help="Alias for plan/verify without writing or GPU training.")
    ap.add_argument("--plan-only", action="store_true", help="Validate dataset and write recipe JSON without training.")
    ap.add_argument("--train", action="store_true", help="Execute live MLX Stage-1 SFT + Stage-2 DPO training.")
    ap.add_argument(
        "--allow-schema-drift",
        action="store_true",
        help="Exploratory opt-in: permit --train even when live Rust tool registries diverge from unified v7 (caps trust_state as unpromotable).",
    )
    ap.add_argument("--run-export", action="store_true", help="Invoke scripts/export_gemma3_gguf.py after live training.")
    ap.add_argument("--min-anchor-ratio", type=float, default=MIN_GLOBAL_ANCHOR_RATIO)
    ap.add_argument("--strict-per-track-anchor-floor", action="store_true")
    ap.add_argument("--min-closed-loop-ratio", type=float, default=DEFAULT_MIN_CLOSED_LOOP_RATIO)
    ap.add_argument(
        "--allow-multiturn-user-text-file",
        type=Path,
        default=None,
        help="Optional newline-delimited allowlist of normalized multi-turn user texts permitted across splits.",
    )
    ap.add_argument("--max-seq-length", type=int, default=MAX_SEQ_LENGTH)
    ap.add_argument("--lora-rank", type=int, default=16)
    ap.add_argument("--lora-alpha", type=int, default=32)
    ap.add_argument("--lora-dropout", type=float, default=0.05)
    ap.add_argument("--lora-num-layers", type=int, default=DEFAULT_LORA_NUM_LAYERS)
    ap.add_argument(
        "--target-modules",
        type=str,
        default="",
        help="Optional comma-separated LoRA target projection keys (default: 7 Gemma3 attn+MLP modules).",
    )
    ap.add_argument("--no-mask-prompt", action="store_true", help="Disable completion-only prompt masking.")
    ap.add_argument("--sft-iters", type=int, default=3200)
    ap.add_argument("--sft-lr", type=float, default=5e-5)
    ap.add_argument("--sft-batch-size", type=int, default=4)
    ap.add_argument("--sft-grad-accum", type=int, default=2)
    ap.add_argument(
        "--chunked-lm-head-tokens",
        type=int,
        default=0,
        help="When > 0 (e.g. 256), run Stage-1 SFT with exact completion-sliced chunked lm_head CE (avoids macOS Metal watchdog on 262K vocab).",
    )
    ap.add_argument(
        "--reuse-stage1-adapter",
        action="store_true",
        help="Reuse an already verified Stage-1 LoRA adapter directory in --output-dir/stage1_sft_adapter instead of re-running Stage-1 SFT.",
    )
    ap.add_argument(
        "--reuse-stage2-adapter",
        action="store_true",
        help="Reuse an already verified Stage-2 DPO LoRA adapter directory in --output-dir/stage2_dpo_adapter instead of re-running Stage-2 DPO.",
    )
    ap.add_argument("--dpo-beta", type=float, default=0.1)
    ap.add_argument("--dpo-lr", type=float, default=1e-5)
    ap.add_argument("--dpo-epochs", type=int, default=2)
    ap.add_argument("--dpo-batch-size", type=int, default=2)
    ap.add_argument("--dpo-max-prompt-tokens", type=int, default=0)
    ap.add_argument("--seed", type=int, default=20261220)
    ap.add_argument("--json", action="store_true", dest="emit_json", help="Emit deterministic recipe JSON to stdout.")
    return ap.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    if int(args.max_seq_length) != MAX_SEQ_LENGTH:
        err_msg = (
            f"Served SFT contract requires --max-seq-length == {MAX_SEQ_LENGTH} "
            f"(got {args.max_seq_length}); 32768 is the served GSQ-RCO KV inference window, "
            "not the SFT sequence length."
        )
        if args.emit_json:
            print(json.dumps({"ok": False, "trust_state": "invalid_sft_contract", "error": err_msg}, indent=2))
        else:
            print(f"[v7_trainer] FAILED SFT contract: {err_msg}", file=sys.stderr)
        return 1
    data_dir = args.data_dir.resolve()
    output_dir = args.output_dir.resolve()
    extra_dpo = [p.resolve() for p in args.extra_dpo_jsonl]
    allowlisted_multiturn: List[str] = []
    if args.allow_multiturn_user_text_file is not None:
        allow_path = args.allow_multiturn_user_text_file.resolve()
        if not allow_path.is_file():
            print(f"[v7_trainer] Allowlist file not found: {allow_path}", file=sys.stderr)
            return 1
        allowlisted_multiturn = [
            ln.strip()
            for ln in allow_path.read_text(encoding="utf-8").splitlines()
            if ln.strip() and not ln.strip().startswith("#")
        ]

    verification = verify_unified_v7_dataset(
        data_dir,
        extra_dpo_paths=extra_dpo,
        min_global_anchor_ratio=float(args.min_anchor_ratio),
        strict_per_track_anchor_floor=bool(args.strict_per_track_anchor_floor),
        max_seq_length=int(args.max_seq_length),
        min_closed_loop_ratio=float(args.min_closed_loop_ratio),
        allowlisted_multiturn_user_texts=allowlisted_multiturn,
    )

    if args.train and not (args.dry_run or args.plan_only or args.verify_dataset):
        mode = "train"
    elif args.dry_run:
        mode = "dry_run"
    elif args.verify_dataset:
        mode = "verify_dataset"
    else:
        mode = "plan_only"

    target_mods = (
        [m.strip() for m in args.target_modules.split(",") if m.strip()]
        if args.target_modules.strip()
        else list(LORA_TARGET_MODULES)
    )
    recipe = build_unified_v7_recipe(
        data_dir=data_dir,
        output_dir=output_dir,
        verification=verification,
        base_model=args.base_model,
        extra_dpo_paths=extra_dpo,
        lora_rank=int(args.lora_rank),
        lora_alpha=int(args.lora_alpha),
        lora_dropout=float(args.lora_dropout),
        lora_num_layers=int(args.lora_num_layers),
        target_modules=target_mods,
        mask_prompt=not bool(args.no_mask_prompt),
        sft_lr=float(args.sft_lr),
        sft_iters=int(args.sft_iters),
        sft_batch_size=int(args.sft_batch_size),
        sft_grad_accum=int(args.sft_grad_accum),
        dpo_beta=float(args.dpo_beta),
        dpo_lr=float(args.dpo_lr),
        dpo_epochs=int(args.dpo_epochs),
        dpo_batch_size=int(args.dpo_batch_size),
        dpo_max_prompt_tokens=(int(args.dpo_max_prompt_tokens) if int(args.dpo_max_prompt_tokens) > 0 else None),
        max_seq_length=int(args.max_seq_length),
        seed=int(args.seed),
        mode=mode,
    )

    if not verification["ok"]:
        if args.emit_json:
            print(json.dumps(recipe, indent=2, ensure_ascii=False))
        else:
            print(
                f"[v7_trainer] FAILED dataset verification: {verification['violations']}",
                file=sys.stderr,
            )
        return 1

    if mode == "plan_only":
        output_dir.mkdir(parents=True, exist_ok=True)
        write_stage1_lora_config(
            recipe["stage1_sft"]["stage1_lora_config"],
            Path(str(recipe["stage1_sft"]["stage1_lora_config_path"])),
        )
        (output_dir / "unified_v7_training_recipe.json").write_text(
            json.dumps(recipe, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

    if mode == "train":
        if not recipe["mlx_runtime_available"]:
            print(
                "[v7_trainer] Cannot execute --train: `mlx` / `mlx_lm` not installed in this Python environment.",
                file=sys.stderr,
            )
            return 2
        parity_passed = bool(
            ((recipe.get("training_sbom") or {}).get("live_registry_parity") or {}).get(
                "live_registry_parity_passed", False
            )
        )
        if not parity_passed and not bool(args.allow_schema_drift):
            recipe["trust_state"] = "blocked_live_registry_schema_drift"
            err_msg = (
                "Refusing live --train because unified v7 tool catalog does not match live Rust "
                "registries (src/boot/chat.rs, src/tools/**/*.rs, crates/selfware-mobile/src/grammar.rs). "
                "Reconcile surface schemas first or pass --allow-schema-drift for an unpromotable exploratory run."
            )
            if args.emit_json:
                print(json.dumps(recipe, indent=2, ensure_ascii=False))
            else:
                print(f"[v7_trainer] BLOCKED: {err_msg}", file=sys.stderr)
            return 1
        output_dir.mkdir(parents=True, exist_ok=True)
        live_exec: Dict[str, Any] = {}
        rc = 0
        try:
            s0_res = _run_stage0_prepare_qlora_4bit_base(recipe)
            live_exec["stage0_qlora_base"] = s0_res
            s1_dir_existing = Path(str(recipe["stage1_sft"]["adapter_output_dir"]))
            if bool(args.reuse_stage1_adapter) and (s1_dir_existing / "adapters.safetensors").is_file():
                import mlx_lm  # type: ignore[import-not-found]  # noqa: PLC0415

                s1_ver_reuse = verify_saved_lora_adapter(
                    s1_dir_existing,
                    recipe["stage1_sft"]["stage1_lora_config"],
                    base_model_path=str(recipe["stage1_sft"]["qlora_base_model"]),
                    mlx_lm_module=mlx_lm,
                )
                if not (s1_ver_reuse.get("ok") and s1_ver_reuse.get("load_verified")):
                    raise RuntimeError(
                        f"--reuse-stage1-adapter failed verification on {s1_dir_existing}: {s1_ver_reuse.get('errors')}"
                    )
                s1_res = {
                    "stage": "stage1_sft",
                    "status": "completed",
                    "reused_verified_stage1_adapter": True,
                    "qlora_base_model": str(recipe["stage1_sft"]["qlora_base_model"]),
                    "adapter_path": str(s1_dir_existing),
                    "adapter_verification": s1_ver_reuse,
                }
            else:
                s1_res = _run_stage1_mlx_sft(
                    recipe,
                    data_dir,
                    output_dir,
                    chunk_tokens=int(args.chunked_lm_head_tokens),
                )
            live_exec["stage1_sft"] = s1_res
            s1_ver = s1_res.get("adapter_verification") or {}
            if not (s1_ver.get("ok") and s1_ver.get("load_verified")):
                recipe["trust_state"] = "adapter_verification_failed"
                rc = 1
            else:
                s2_dir_existing = Path(str(recipe["stage2_dpo"]["adapter_output_dir"]))
                if bool(args.reuse_stage2_adapter) and (s2_dir_existing / "adapters.safetensors").is_file():
                    import mlx_lm  # type: ignore[import-not-found]  # noqa: PLC0415

                    s2_ver_reuse = verify_saved_lora_adapter(
                        s2_dir_existing,
                        recipe["stage1_sft"]["stage1_lora_config"],
                        base_model_path=str(recipe["stage2_dpo"]["qlora_base_model"]),
                        mlx_lm_module=mlx_lm,
                    )
                    if not (s2_ver_reuse.get("ok") and s2_ver_reuse.get("load_verified")):
                        raise RuntimeError(
                            f"--reuse-stage2-adapter failed verification on {s2_dir_existing}: {s2_ver_reuse.get('errors')}"
                        )
                    prev_s2: Dict[str, Any] = {}
                    prev_recipe_path = output_dir / "unified_v7_training_recipe.json"
                    if prev_recipe_path.is_file():
                        try:
                            prev_doc = json.loads(prev_recipe_path.read_text(encoding="utf-8"))
                            cand_prev = (prev_doc.get("live_execution") or {}).get("stage2_dpo")
                            if isinstance(cand_prev, dict) and cand_prev.get("status") == "completed":
                                prev_s2 = dict(cand_prev)
                        except Exception:
                            prev_s2 = {}
                    s2_res = {
                        **prev_s2,
                        "stage": "stage2_dpo",
                        "status": "completed",
                        "reused_verified_stage2_adapter": True,
                        "base_frozen_verified": True,
                        "adapter_path": str(s2_dir_existing),
                        "adapter_config_path": str(s2_dir_existing / "adapter_config.json"),
                        "adapter_verification": s2_ver_reuse,
                    }
                else:
                    s2_res = _run_stage2_mlx_dpo(recipe, data_dir, extra_dpo)
                live_exec["stage2_dpo"] = s2_res
                s2_ver = s2_res.get("adapter_verification") or {}
                s2_dir = Path(str(recipe["stage2_dpo"]["adapter_output_dir"]))
                s2_files_ok = (
                    (s2_dir / "adapters.safetensors").is_file()
                    and (s2_dir / "adapters.safetensors").stat().st_size > 0
                    and (s2_dir / "adapter_config.json").is_file()
                    and (s2_dir / "adapter_config.json").stat().st_size > 0
                )
                if not (
                    s2_res.get("status") == "completed"
                    and s2_res.get("base_frozen_verified") is True
                    and s2_ver.get("ok")
                    and s2_ver.get("load_verified")
                    and s2_files_ok
                ):
                    recipe["trust_state"] = "adapter_verification_failed"
                    rc = 1
                else:
                    if args.run_export:
                        exp_cmd = list(recipe["export_gguf"]["command"])
                        if exp_cmd and exp_cmd[0] == "python3":
                            exp_cmd[0] = sys.executable
                        proc = subprocess.run(exp_cmd, check=False)
                        if proc.returncode != 0:
                            raise RuntimeError(
                                f"export_gemma3_gguf.py failed with exit code {proc.returncode}"
                            )
                        q_cmd = list(recipe["export_gguf"]["quantize_awq_rco_gsq_4bit_command"])
                        if q_cmd and q_cmd[0] == "python3":
                            q_cmd[0] = sys.executable
                        proc_q = subprocess.run(q_cmd, check=False)
                        if proc_q.returncode != 0:
                            raise RuntimeError(
                                f"quantize_awq_rco_fp4_gsq.py failed with exit code {proc_q.returncode}"
                            )
                        live_exec["export_gguf"] = {
                            "status": "completed",
                            "template_gguf": recipe["export_gguf"]["output_q4_0_template"],
                            "served_gguf": recipe["export_gguf"]["served_gguf"],
                        }
                        recipe["artifact_lifecycle"]["exported_gguf_present"] = Path(
                            str(recipe["export_gguf"]["served_gguf"])
                        ).is_file()
                    recipe["artifact_lifecycle"]["trained_adapter_present"] = True
                    if not parity_passed:
                        recipe["artifact_lifecycle"]["schema_drift_override_used"] = True
                        recipe["artifact_lifecycle"]["promotion_state"] = "exploratory_schema_drift_unpromotable"
                        recipe["trust_state"] = "exploratory_schema_drift_unpromotable"
                    else:
                        recipe["artifact_lifecycle"]["promotion_state"] = "trained_unpromoted_pending_device_eval"
                        recipe["trust_state"] = "trained_mlx_live"
        except Exception as exc:  # noqa: BLE001
            recipe["trust_state"] = "training_failed"
            live_exec["error"] = str(exc)
            rc = 1

        recipe["live_execution"] = live_exec
        recipe["recipe_sha256"] = _canonical_json_sha256(
            {k: v for k, v in recipe.items() if k != "recipe_sha256"}
        )
        (output_dir / "unified_v7_training_recipe.json").write_text(
            json.dumps(recipe, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
        if rc != 0:
            if args.emit_json:
                print(json.dumps(recipe, indent=2, ensure_ascii=False))
            else:
                print(
                    f"[v7_trainer] FAILED live training: trust_state={recipe['trust_state']} detail={live_exec}",
                    file=sys.stderr,
                )
            return rc

    if args.emit_json:
        print(json.dumps(recipe, indent=2, ensure_ascii=False))
    else:
        cnt = verification["counts"]
        anc = verification["anchor_floor_audit"]
        cl = verification["closed_loop_audit"]
        print(
            f"[v7_trainer] mode={mode} trust_state={recipe['trust_state']} "
            f"sft={cnt['total_sft']} dpo={cnt['dpo_total']} "
            f"anchor={anc['global_anchor_ratio']:.4f} closed_loop={cl['closed_loop_sft_ratio']:.4f}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
