#!/usr/bin/env python3
"""
Selfware Unified AWQ + RCO + OCP MXFP4 (E2M1 + E8M0, GGML type 39) Calibrator & GGUF Exporter
for Small Models (FunctionGemma-270M, Qwen2.5-Coder-1.5B, Gemma 3 1B).

Zero-runtime-overhead mathematical transforms folded directly into GGUF weights:
  1. AWQ Fold 1 (Attention Input): input_layernorm /= s1, {q,k,v}_proj *= s1
  2. RCO + AWQ Fold 2 (V/O MQA-safe): v_proj <- H_d * v_proj,
     o_proj <- o_proj * (I_nheads kron H_d^T) (100% exact for arbitrary GQA/MQA!)
  3. AWQ Fold 3 (MLP Input + FFN Internal): pre_feedforward_layernorm /= s3,
     {gate,up}_proj *= s3; up_proj rows /= s4, down_proj cols *= s4
  4. Sensitivity Gate (Strict Max-4-Bit Default): Measures activation-weighted cosine
     for every MXFP4 tensor (4.25 bpw) and promotes outlier-sensitive tensors below
     `--min-tensor-cosine` to `q4_0` (4.50 bpw FP16-scale 4-bit) while honoring
     `--max-weight-bits 4` by default (never silently exceeding 4-bit unless
     `--max-weight-bits 8` is explicitly requested). Supports 4-bit QLoRA adapters via
     `fuse(dequantize=True)` so QLoRA-trained Gemma 3 models fold cleanly into GSQ-RCO
     max-4-bit GGUF files served via shared read-only `mmap` across multiple instances.

Pure-Python 3.9 stdlib helpers (`e8m0_to_f32_half_scalar`, `quantize_mxfp4_block_py`,
`dequantize_mxfp4_block_py`, `sylvester_hadamard_py`) work with zero optional deps;
vectorized calibration/export uses numpy + mlx when invoked on Apple Silicon.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import struct
import sys
import time
from pathlib import Path
from typing import Any, List, Optional, Sequence, Tuple

KVALUES_MXFP4_X2: Tuple[int, ...] = (
    0, 1, 2, 3, 4, 6, 8, 12,
    0, -1, -2, -3, -4, -6, -8, -12,
)
E2M1_BOUNDS: Tuple[float, ...] = (0.25, 0.75, 1.25, 1.75, 2.5, 3.5, 5.0)


def e8m0_to_f32_half_scalar(x: int) -> float:
    """Exact bit-for-bit match to ggml_e8m0_to_fp32_half(uint8_t x) = 0.5 * 2^(x - 127)."""
    x = int(x) & 0xFF
    if x == 255:
        return 0.0
    bits = (0x00200000 << x) if x < 2 else ((x - 1) << 23)
    return struct.unpack("<f", struct.pack("<I", bits))[0]


def quantize_mxfp4_block_py(vals32: Sequence[float]) -> bytes:
    """Pure-stdlib exact OCP MXFP4 encoder for one 32-element block -> 17 bytes."""
    if len(vals32) != 32:
        raise ValueError(f"Expected 32 values, got {len(vals32)}")
    amax = max(abs(float(v)) for v in vals32)
    if amax <= 0.0:
        return bytes(17)
    exp_f = math.ceil(math.log2(max(amax, 1e-38) / 6.0)) + 127
    e_u8 = max(0, min(254, int(exp_f)))
    scale = 2.0 * e8m0_to_f32_half_scalar(e_u8)
    inv_scale = 1.0 / max(scale, 1e-38)

    codes: List[int] = []
    for v in vals32:
        sv = float(v) * inv_scale
        mag = abs(sv)
        code_mag = 0
        for bnd in E2M1_BOUNDS:
            if mag > bnd:
                code_mag += 1
            else:
                break
        if code_mag == 0:
            codes.append(0)
        else:
            codes.append((8 if sv < 0.0 else 0) | code_mag)

    out = bytearray(17)
    out[0] = e_u8
    for j in range(16):
        out[1 + j] = codes[j] | (codes[16 + j] << 4)
    return bytes(out)


def dequantize_mxfp4_block_py(block17: bytes) -> List[float]:
    """Pure-stdlib exact OCP MXFP4 decoder matching Rust k_quants::dequantize_mxfp4_block."""
    if len(block17) != 17:
        raise ValueError(f"Expected 17 bytes, got {len(block17)}")
    d_half = e8m0_to_f32_half_scalar(block17[0])
    out = [0.0] * 32
    for j in range(16):
        q = block17[1 + j]
        out[j] = d_half * float(KVALUES_MXFP4_X2[q & 0x0F])
        out[16 + j] = d_half * float(KVALUES_MXFP4_X2[q >> 4])
    return out


def sylvester_hadamard_py(n: int) -> List[List[float]]:
    """Pure-stdlib normalized orthogonal Sylvester Walsh-Hadamard matrix H_n."""
    if n <= 0 or (n & (n - 1)) != 0:
        raise ValueError(f"n={n} must be a positive power of 2")
    h: List[List[float]] = [[1.0]]
    while len(h) < n:
        top = [row + row for row in h]
        bot = [row + [-x for x in row] for row in h]
        h = top + bot
    inv_s = 1.0 / math.sqrt(float(n))
    return [[x * inv_s for x in row] for row in h]


MAX_DEFAULT_WEIGHT_BITS = 4
GGUF_FILE_TYPE_MOSTLY_Q4_0 = 2
GGUF_FILE_TYPE_MOSTLY_Q8_0 = 7
GGUF_KV_TYPE_UINT32 = 4
GGUF_KV_TYPE_BOOL = 7
GGUF_KV_TYPE_STRING = 8
GGUF_KV_TYPE_ARRAY = 9

_GGUF_SCALAR_FMT: dict[int, str] = {
    0: "<B",
    1: "<b",
    2: "<H",
    3: "<h",
    4: "<I",
    5: "<i",
    6: "<f",
    7: "<?",
    10: "<Q",
    11: "<q",
    12: "<d",
}

QTYPE_MAX_BITS: dict[str, int] = {
    "mxfp4": 4,
    "q4_0": 4,
    "iq4_nl": 4,
    "q8_0": 8,
}
ALLOWED_NORM_QTYPES: Tuple[str, ...] = ("f32", "q4_0", "mxfp4")


def _pack_gguf_str(text: str) -> bytes:
    raw = text.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def _read_gguf_kv_value(fp: Any, vtype: int) -> Tuple[Any, Optional[int]]:
    if vtype == GGUF_KV_TYPE_STRING:
        slen = struct.unpack("<Q", fp.read(8))[0]
        return fp.read(slen).decode("utf-8", errors="replace"), None
    if vtype == GGUF_KV_TYPE_ARRAY:
        elem_type, count = struct.unpack("<IQ", fp.read(12))
        items: List[Any] = []
        for _ in range(count):
            val, _ = _read_gguf_kv_value(fp, elem_type)
            items.append(val)
        return items, elem_type
    fmt = _GGUF_SCALAR_FMT.get(vtype)
    if fmt is None:
        raise ValueError(f"Unsupported GGUF KV type: {vtype}")
    return struct.unpack(fmt, fp.read(struct.calcsize(fmt)))[0], None


def _pack_gguf_kv_value(vtype: int, value: Any, elem_type: Optional[int] = None) -> bytes:
    if vtype == GGUF_KV_TYPE_STRING:
        return _pack_gguf_str(str(value))
    if vtype == GGUF_KV_TYPE_ARRAY:
        if elem_type is None:
            raise ValueError("GGUF array KV requires elem_type")
        items = list(value)
        chunks = [struct.pack("<IQ", elem_type, len(items))]
        if elem_type == GGUF_KV_TYPE_STRING:
            for item in items:
                chunks.append(_pack_gguf_str(str(item)))
        else:
            fmt = _GGUF_SCALAR_FMT.get(elem_type)
            if fmt is None:
                raise ValueError(f"Unsupported GGUF array element type: {elem_type}")
            for item in items:
                chunks.append(struct.pack(fmt, item))
        return b"".join(chunks)
    fmt = _GGUF_SCALAR_FMT.get(vtype)
    if fmt is None:
        raise ValueError(f"Unsupported GGUF KV type: {vtype}")
    return struct.pack(fmt, value)


def _rewrite_model_name_for_quant(raw_name: str, layer_qtype: str, embed_qtype: str, norm_qtype: str) -> str:
    cleaned = raw_name.strip()
    for suffix in ("-Q8_0", "_Q8_0", " Q8_0", "-Q6_K", "_Q6_K", "-F16", "_F16", "-F32", "_F32"):
        if cleaned.endswith(suffix):
            cleaned = cleaned[: -len(suffix)]
    tag = (
        f"AWQ-RCO-{layer_qtype.upper()}-EMB{embed_qtype.upper()}"
        if norm_qtype == "f32"
        else f"AWQ-RCO-{layer_qtype.upper()}-EMB{embed_qtype.upper()}-ALL4BIT"
    )
    if tag not in cleaned:
        cleaned = f"{cleaned}-{tag}" if cleaned else tag
    return cleaned


def rewrite_gguf_kv_header(
    kv_entries: Sequence[Tuple[str, int, Any, Optional[int]]],
    *,
    n_tensors: int,
    layer_qtype: str,
    embed_qtype: str,
    norm_qtype: str,
    max_weight_bits: int,
    default_kv_precision: str = "gsq_q4_0",
    max_kv_context_tokens: int = 32768,
) -> Tuple[bytes, int, str]:
    """Build a fresh GGUF v3 KV header without copying stale Q8_0/F16 template file_type or imatrix tags."""
    if norm_qtype not in ALLOWED_NORM_QTYPES:
        raise ValueError(f"Unsupported norm_qtype '{norm_qtype}'; allowed={ALLOWED_NORM_QTYPES}")
    all_matrix_le_4 = QTYPE_MAX_BITS.get(layer_qtype, 8) <= 4 and QTYPE_MAX_BITS.get(embed_qtype, 8) <= 4 and max_weight_bits <= 4
    all_tensors_le_4 = all_matrix_le_4 and norm_qtype in ("q4_0", "mxfp4")
    file_type = GGUF_FILE_TYPE_MOSTLY_Q4_0 if all_matrix_le_4 else GGUF_FILE_TYPE_MOSTLY_Q8_0
    file_type_name = "MOSTLY_Q4_0" if file_type == GGUF_FILE_TYPE_MOSTLY_Q4_0 else "MOSTLY_Q8_0"

    filtered: List[Tuple[str, int, Any, Optional[int]]] = []
    seen_name = False
    drop_keys = {
        "general.file_type",
        "general.quantization_version",
        "selfware.quant.scheme",
        "selfware.quant.layer_qtype",
        "selfware.quant.embed_qtype",
        "selfware.quant.norm_qtype",
        "selfware.quant.max_weight_bits",
        "selfware.quant.all_matrix_tensors_le_4bit",
        "selfware.quant.all_tensors_le_4bit",
        "selfware.kv.default_precision",
        "selfware.kv.max_context_tokens",
    }
    for key, vtype, val, elem_type in kv_entries:
        if key.startswith("quantize.imatrix.") or key in drop_keys:
            continue
        if key == "general.name" and vtype == GGUF_KV_TYPE_STRING:
            seen_name = True
            val = _rewrite_model_name_for_quant(str(val), layer_qtype, embed_qtype, norm_qtype)
        filtered.append((key, vtype, val, elem_type))

    if not seen_name:
        filtered.append(
            (
                "general.name",
                GGUF_KV_TYPE_STRING,
                _rewrite_model_name_for_quant("Selfware-FunctionGemma-270M", layer_qtype, embed_qtype, norm_qtype),
                None,
            )
        )

    filtered.extend(
        [
            ("general.file_type", GGUF_KV_TYPE_UINT32, int(file_type), None),
            ("general.quantization_version", GGUF_KV_TYPE_UINT32, 2, None),
            ("selfware.quant.scheme", GGUF_KV_TYPE_STRING, f"awq_rco_gsq_{layer_qtype}", None),
            ("selfware.quant.layer_qtype", GGUF_KV_TYPE_STRING, str(layer_qtype), None),
            ("selfware.quant.embed_qtype", GGUF_KV_TYPE_STRING, str(embed_qtype), None),
            ("selfware.quant.norm_qtype", GGUF_KV_TYPE_STRING, str(norm_qtype), None),
            ("selfware.quant.max_weight_bits", GGUF_KV_TYPE_UINT32, int(max_weight_bits), None),
            ("selfware.quant.all_matrix_tensors_le_4bit", GGUF_KV_TYPE_BOOL, bool(all_matrix_le_4), None),
            ("selfware.quant.all_tensors_le_4bit", GGUF_KV_TYPE_BOOL, bool(all_tensors_le_4), None),
            ("selfware.kv.default_precision", GGUF_KV_TYPE_STRING, str(default_kv_precision), None),
            ("selfware.kv.max_context_tokens", GGUF_KV_TYPE_UINT32, int(max_kv_context_tokens), None),
        ]
    )

    hdr = bytearray(struct.pack("<4sIQQ", b"GGUF", 3, int(n_tensors), len(filtered)))
    for key, vtype, val, elem_type in filtered:
        hdr += _pack_gguf_str(key) + struct.pack("<I", int(vtype)) + _pack_gguf_kv_value(int(vtype), val, elem_type)
    return bytes(hdr), file_type, file_type_name


def resolve_fallback_qtype(target_q: str, max_weight_bits: int = MAX_DEFAULT_WEIGHT_BITS) -> Optional[str]:
    """Return the highest-precision fallback quant type allowed within `max_weight_bits`.

    Under the universal Selfware max-4-bit default (`max_weight_bits <= 4`), an outlier-sensitive
    `mxfp4` (E2M1+E8M0, 4.25 bpw) tensor falls back to `q4_0` (4-bit symmetric w/ FP16 scale,
    4.50 bpw) — NEVER silently promoting to `q8_0` (> 4-bit).
    """
    if max_weight_bits < 3:
        raise ValueError(f"max_weight_bits must be >= 3, got {max_weight_bits}")
    if QTYPE_MAX_BITS.get(target_q, 8) > max_weight_bits:
        raise ValueError(
            f"Requested qtype '{target_q}' ({QTYPE_MAX_BITS.get(target_q)} bits) exceeds "
            f"--max-weight-bits={max_weight_bits}"
        )
    if max_weight_bits >= 8 and target_q != "q8_0":
        return "q8_0"
    if max_weight_bits >= 4 and target_q == "mxfp4":
        return "q4_0"
    return None


def _gguf_to_hf_name_gemma3(gguf_name: str) -> Tuple[str, bool]:
    """Map Gemma 3 GGUF tensor names to HF safetensors keys and `(name, is_rmsnorm)`."""
    if gguf_name == "token_embd.weight":
        return "model.embed_tokens.weight", False
    if gguf_name == "output_norm.weight":
        return "model.norm.weight", True
    if gguf_name.startswith("blk."):
        parts = gguf_name.split(".")
        li = parts[1]
        rest = ".".join(parts[2:])
        mapping = {
            "attn_norm.weight": (f"model.layers.{li}.input_layernorm.weight", True),
            "attn_q_norm.weight": (f"model.layers.{li}.self_attn.q_norm.weight", True),
            "attn_k_norm.weight": (f"model.layers.{li}.self_attn.k_norm.weight", True),
            "post_attention_norm.weight": (f"model.layers.{li}.post_attention_layernorm.weight", True),
            "ffn_norm.weight": (f"model.layers.{li}.pre_feedforward_layernorm.weight", True),
            "post_ffw_norm.weight": (f"model.layers.{li}.post_feedforward_layernorm.weight", True),
            "attn_q.weight": (f"model.layers.{li}.self_attn.q_proj.weight", False),
            "attn_k.weight": (f"model.layers.{li}.self_attn.k_proj.weight", False),
            "attn_v.weight": (f"model.layers.{li}.self_attn.v_proj.weight", False),
            "attn_output.weight": (f"model.layers.{li}.self_attn.o_proj.weight", False),
            "ffn_gate.weight": (f"model.layers.{li}.mlp.gate_proj.weight", False),
            "ffn_up.weight": (f"model.layers.{li}.mlp.up_proj.weight", False),
            "ffn_down.weight": (f"model.layers.{li}.mlp.down_proj.weight", False),
        }
        if rest in mapping:
            return mapping[rest]
    raise KeyError(f"Unsupported Gemma 3 GGUF tensor name: {gguf_name}")


def weighted_cosine_similarity(orig: Any, deq: Any, sal: Any = None) -> float:
    """Compute salience-weighted cosine similarity; fail closed (0.0) on any near-zero norm."""
    if hasattr(orig, "shape") and hasattr(deq, "shape"):
        import numpy as np  # type: ignore[import-not-found]

        a = orig * sal[None, :] if (sal is not None and sal.shape[0] == orig.shape[1]) else orig
        b = deq * sal[None, :] if (sal is not None and sal.shape[0] == orig.shape[1]) else deq
        dot = float(np.sum(a * b, dtype=np.float64))
        na = float(np.sqrt(np.sum(a * a, dtype=np.float64)))
        nb = float(np.sqrt(np.sum(b * b, dtype=np.float64)))
    else:
        a_vals = [float(x) for x in orig]
        b_vals = [float(x) for x in deq]
        if sal is not None and len(sal) == len(a_vals):
            w_vals = [float(w) for w in sal]
            a_vals = [x * w for x, w in zip(a_vals, w_vals)]
            b_vals = [x * w for x, w in zip(b_vals, w_vals)]
        dot = sum(x * y for x, y in zip(a_vals, b_vals))
        na = math.sqrt(sum(x * x for x in a_vals))
        nb = math.sqrt(sum(y * y for y in b_vals))
    if not (math.isfinite(dot) and math.isfinite(na) and math.isfinite(nb)):
        return 0.0
    if na < 1e-12 or nb < 1e-12:
        return 0.0
    cos = dot / (na * nb)
    return cos if math.isfinite(cos) else 0.0


def export_awq_rco_mxfp4_gguf(
    base_model_path: str,
    adapter_dir: Optional[Path],
    calib_jsonl: Optional[Path],
    template_gguf: Path,
    out_gguf: Path,
    *,
    layer_qtype: str = "mxfp4",
    embed_qtype: str = "q4_0",
    norm_qtype: str = "f32",
    max_weight_bits: int = MAX_DEFAULT_WEIGHT_BITS,
    min_tensor_cosine: float = 0.992,
    enable_awq: bool = True,
    enable_rco_vo: bool = True,
    max_calib_prompts: int = 48,
) -> dict[str, Any]:
    """Self-contained AWQ + RCO Sylvester-Hadamard + max-4-bit OCP MXFP4/Q4_0 GGUF exporter.

    Rewrites the GGUF v3 KV header (`general.file_type = MOSTLY_Q4_0`, stripping stale
    template `Q8_0`/`imatrix` tags) rather than copying template metadata verbatim.
    All 2D linear & embedding tensors stay strictly within `max_weight_bits` (default 4);
    1D RMSNorm tensors follow explicit `norm_qtype` (`f32` default for GGUF/llama.cpp
    `MOSTLY_Q4_0` compatibility, or `q4_0`/`mxfp4` for strict all-tensor <= 4-bit GGUF).
    """
    if norm_qtype not in ALLOWED_NORM_QTYPES:
        raise ValueError(f"Unsupported norm_qtype '{norm_qtype}'; allowed={ALLOWED_NORM_QTYPES}")
    resolve_fallback_qtype(layer_qtype, max_weight_bits=max_weight_bits)
    resolve_fallback_qtype(embed_qtype, max_weight_bits=max_weight_bits)
    if norm_qtype != "f32":
        resolve_fallback_qtype(norm_qtype, max_weight_bits=max_weight_bits)

    import numpy as np  # type: ignore[import-not-found]
    import mlx.core as mx  # type: ignore[import-not-found]
    import mlx.nn as nn  # type: ignore[import-not-found]
    from mlx.utils import tree_flatten, tree_unflatten  # type: ignore[import-not-found]
    from mlx_lm import load as mlx_load  # type: ignore[import-not-found]
    from mlx_lm.tuner.utils import linear_to_lora_layers  # type: ignore[import-not-found]

    e2m1_vals = np.array(
        [0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0,
         -0.0, -0.5, -1.0, -1.5, -2.0, -3.0, -4.0, -6.0],
        dtype=np.float32,
    )
    e2m1_bounds = np.array(E2M1_BOUNDS, dtype=np.float32)

    def _sylvester_np(n: int) -> Any:
        h = np.array([[1.0]], dtype=np.float32)
        while h.shape[0] < n:
            h = np.block([[h, h], [h, -h]])
        return (h / math.sqrt(n)).astype(np.float32)

    def _e8m0_half_np(e_u8: Any) -> Any:
        x = e_u8.astype(np.uint32)
        bits = np.where(x < 2, np.uint32(0x00200000) << x, (x - np.uint32(1)) << np.uint32(23))
        return bits.view(np.float32)

    def _quant_mxfp4_np(mat_f32: Any) -> Tuple[bytes, Any]:
        rows, cols = mat_f32.shape
        blocks = np.ascontiguousarray(mat_f32, dtype=np.float32).reshape(-1, 32)
        amax = np.max(np.abs(blocks), axis=1)
        exp_f = np.ceil(np.log2(np.maximum(amax, 1e-38) / 6.0)) + 127.0
        e_u8 = np.where(amax > 0.0, np.clip(exp_f, 0.0, 254.0), 0.0).astype(np.uint8)
        scale = 2.0 * _e8m0_half_np(e_u8)
        inv_scale = np.where(amax > 0.0, 1.0 / np.maximum(scale, 1e-38), 0.0)
        scaled = blocks * inv_scale[:, None]
        sign_bit = (scaled < 0.0).astype(np.uint8) << 3
        code_mag = np.searchsorted(e2m1_bounds, np.abs(scaled), side="right").astype(np.uint8)
        codes = np.where(code_mag == 0, np.uint8(0), sign_bit | code_mag)
        qs = codes[:, :16] | (codes[:, 16:] << 4)
        packed = np.concatenate([e_u8[:, None], qs], axis=1)
        deq = (e2m1_vals[codes] * scale[:, None]).reshape(rows, cols)
        return packed.tobytes(), deq

    def _quant_q4_0_np(mat_f32: Any) -> Tuple[bytes, Any]:
        rows, cols = mat_f32.shape
        blocks = np.ascontiguousarray(mat_f32, dtype=np.float32).reshape(-1, 32)
        idx = np.argmax(np.abs(blocks), axis=1)
        max_v = blocks[np.arange(blocks.shape[0]), idx]
        d_base = max_v / -8.0

        def _eval_scale(d_cand: Any) -> Tuple[Any, Any, Any, Any]:
            d_cur = d_cand
            for _ in range(2):
                safe_d = np.where(d_cur != 0.0, d_cur, 1.0)
                inv_d = np.where(d_cur != 0.0, 1.0 / safe_d, 0.0)
                q_c = np.clip(np.rint(blocks * inv_d[:, None] + 8.0), 0, 15).astype(np.uint8)
                q_s = q_c.astype(np.float32) - 8.0
                # Closed-form L2-optimal block scale for fixed 4-bit codes q_s
                denom = np.sum(q_s * q_s, axis=1)
                safe_den = np.where(denom > 0.0, denom, 1.0)
                d_cur = np.where(denom > 0.0, np.sum(blocks * q_s, axis=1) / safe_den, d_cur)
            d_f16_c = d_cur.astype(np.float16)
            d_f32_c = d_f16_c.astype(np.float32)
            safe_d = np.where(d_f32_c != 0.0, d_f32_c, 1.0)
            inv_d = np.where(d_f32_c != 0.0, 1.0 / safe_d, 0.0)
            q_c = np.clip(np.rint(blocks * inv_d[:, None] + 8.0), 0, 15).astype(np.uint8)
            deq_c = (q_c.astype(np.float32) - 8.0) * d_f32_c[:, None]
            mse_c = np.sum((blocks - deq_c) ** 2, axis=1)
            return q_c, d_f16_c, deq_c, mse_c

        best_q, best_d_f16, best_deq, best_mse = _eval_scale(d_base)
        for shrink in (0.95, 0.90, 0.84, 0.78, 0.70, 0.62):
            q_c, d_f16_c, deq_c, mse_c = _eval_scale(d_base * shrink)
            better = mse_c < best_mse
            if np.any(better):
                best_mse = np.where(better, mse_c, best_mse)
                best_d_f16 = np.where(better, d_f16_c, best_d_f16)
                best_q = np.where(better[:, None], q_c, best_q)
                best_deq = np.where(better[:, None], deq_c, best_deq)

        qs = best_q[:, :16] | (best_q[:, 16:] << 4)
        raw = np.concatenate([best_d_f16.view(np.uint8).reshape(-1, 2), qs], axis=1).tobytes()
        return raw, best_deq.reshape(rows, cols)

    iq4nl_vals = np.array(
        [-127.0, -104.0, -83.0, -65.0, -49.0, -35.0, -22.0, -10.0, 1.0, 13.0, 25.0, 38.0, 53.0, 69.0, 89.0, 113.0],
        dtype=np.float32,
    )
    iq4nl_bounds = (iq4nl_vals[:-1] + iq4nl_vals[1:]) * 0.5

    def _quant_iq4_nl_np(mat_f32: Any) -> Tuple[bytes, Any]:
        """Exact GGML IQ4_NL (type 20, 4-bit non-linear Gaussian codebook, 18 bytes / 32 elements)."""
        rows, cols = mat_f32.shape
        blocks = np.ascontiguousarray(mat_f32, dtype=np.float32).reshape(-1, 32)
        amax = np.max(np.abs(blocks), axis=1)
        d_base = amax / 127.0

        def _eval_iq4(d_cand: Any) -> Tuple[Any, Any, Any, Any]:
            d_cur = d_cand
            for _ in range(2):
                safe_d = np.where(d_cur != 0.0, d_cur, 1.0)
                inv_d = np.where(d_cur != 0.0, 1.0 / safe_d, 0.0)
                scaled = blocks * inv_d[:, None]
                q_c = np.searchsorted(iq4nl_bounds, scaled, side="right").astype(np.uint8)
                vals_c = iq4nl_vals[q_c]
                denom = np.sum(vals_c * vals_c, axis=1)
                safe_den = np.where(denom > 0.0, denom, 1.0)
                d_cur = np.where(denom > 0.0, np.sum(blocks * vals_c, axis=1) / safe_den, d_cur)
            d_f16_c = d_cur.astype(np.float16)
            d_f32_c = d_f16_c.astype(np.float32)
            safe_d = np.where(d_f32_c != 0.0, d_f32_c, 1.0)
            inv_d = np.where(d_f32_c != 0.0, 1.0 / safe_d, 0.0)
            q_c = np.searchsorted(iq4nl_bounds, blocks * inv_d[:, None], side="right").astype(np.uint8)
            deq_c = iq4nl_vals[q_c] * d_f32_c[:, None]
            mse_c = np.sum((blocks - deq_c) ** 2, axis=1)
            return q_c, d_f16_c, deq_c, mse_c

        best_q, best_d_f16, best_deq, best_mse = _eval_iq4(d_base)
        for shrink in (0.94, 0.86, 0.78, 0.70, 0.62, -1.0, -0.88):
            q_c, d_f16_c, deq_c, mse_c = _eval_iq4(d_base * shrink)
            better = mse_c < best_mse
            if np.any(better):
                best_mse = np.where(better, mse_c, best_mse)
                best_d_f16 = np.where(better, d_f16_c, best_d_f16)
                best_q = np.where(better[:, None], q_c, best_q)
                best_deq = np.where(better[:, None], deq_c, best_deq)

        qs = best_q[:, :16] | (best_q[:, 16:] << 4)
        raw = np.concatenate([best_d_f16.view(np.uint8).reshape(-1, 2), qs], axis=1).tobytes()
        return raw, best_deq.reshape(rows, cols)

    def _quant_q8_0_np(mat_f32: Any) -> Tuple[bytes, Any]:
        rows, cols = mat_f32.shape
        blocks = np.ascontiguousarray(mat_f32, dtype=np.float32).reshape(-1, 32)
        amax = np.max(np.abs(blocks), axis=1)
        d = amax / 127.0
        inv_d = np.where(d != 0.0, 1.0 / d, 0.0)
        q = np.clip(np.rint(blocks * inv_d[:, None]), -127, 127).astype(np.int8)
        d_f16 = d.astype(np.float16)
        deq = (q.astype(np.float32) * d_f16.astype(np.float32)[:, None]).reshape(rows, cols)
        raw = np.concatenate([d_f16.view(np.uint8).reshape(-1, 2), q.view(np.uint8)], axis=1).tobytes()
        return raw, deq

    def _weighted_cos(orig: Any, deq: Any, sal: Any) -> float:
        return weighted_cosine_similarity(orig, deq, sal)

    def _search_awq(mats: List[Any], sal: Any, qfn: Any) -> Tuple[Any, float]:
        s_raw = np.maximum(sal.astype(np.float32), 1e-6)
        s_norm = s_raw / np.maximum(np.mean(s_raw), 1e-6)
        best_alpha, best_sc, best_mse = 0.0, np.ones_like(s_norm, dtype=np.float32), float("inf")
        for alpha in (0.0, 0.25, 0.5, 0.65, 0.8):
            if alpha == 0.0:
                sc = np.ones_like(s_norm, dtype=np.float32)
            else:
                sc = np.power(s_norm, alpha)
                sc = np.clip(sc / np.maximum(np.sqrt(np.max(sc) * np.min(sc)), 1e-6), 0.25, 4.0).astype(np.float32)
            inv_sc = 1.0 / sc
            mse = 0.0
            for m in mats:
                _, deq = qfn(m * sc[None, :])
                err = (m - deq * inv_sc[None, :]) * s_raw[None, :]
                mse += float(np.mean(err * err, dtype=np.float64))
            if mse < best_mse:
                best_mse, best_alpha, best_sc = mse, alpha, sc
        return best_sc, best_alpha

    t0 = time.perf_counter()
    model, tokenizer = mlx_load(base_model_path)
    if adapter_dir is not None and (adapter_dir / "adapters.safetensors").exists():
        cfg = json.loads((adapter_dir / "adapter_config.json").read_text(encoding="utf-8"))
        lp = cfg.get("lora_parameters", cfg)
        linear_to_lora_layers(
            model,
            cfg["num_layers"],
            {"rank": lp["rank"], "dropout": 0.0, "scale": lp["scale"], **({"keys": lp["keys"]} if "keys" in lp else {})},
        )
        model.load_weights(str(adapter_dir / "adapters.safetensors"), strict=False)
        fused_mods = []
        for k, m in model.named_modules():
            if hasattr(m, "fuse"):
                try:
                    fused_mods.append((k, m.fuse(dequantize=True)))
                except TypeError:
                    fused_mods.append((k, m.fuse()))
        if fused_mods:
            model.update_modules(tree_unflatten(fused_mods))
        mx.eval(model.parameters())

    import mlx_lm.utils as mlx_utils
    dequantize_fn = getattr(mlx_utils, "dequantize_model", None)
    if callable(dequantize_fn):
        try:
            dequantize_fn(model)
            mx.eval(model.parameters())
        except Exception:
            pass
    deq_mods = []
    for k, m in model.named_modules():
        if hasattr(m, "to_linear") and hasattr(m, "scales"):
            deq_mods.append((k, m.to_linear()))
    if deq_mods:
        model.update_modules(tree_unflatten(deq_mods))
        mx.eval(model.parameters())

    calib_prompts: List[str] = []
    if calib_jsonl is not None and calib_jsonl.exists():
        for line in calib_jsonl.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            p = row.get("prompt") or (row.get("unified_mlx") or {}).get("prompt") or row.get("user_text")
            if p:
                calib_prompts.append(str(p))
            if len(calib_prompts) >= max_calib_prompts:
                break

    salience: dict[str, Any] = {}
    if calib_prompts and hasattr(model, "model"):
        sums: dict[str, Any] = {}
        counts: dict[str, int] = {}

        def _acc(key: str, arr_mx: Any) -> None:
            flat = np.abs(np.array(arr_mx.astype(mx.float32))).reshape(-1, arr_mx.shape[-1])
            s = flat.sum(axis=0, dtype=np.float64)
            sums[key] = sums[key] + s if key in sums else s
            counts[key] = counts.get(key, 0) + flat.shape[0]

        inner = model.model
        embed_scale = math.sqrt(inner.args.hidden_size)
        for prompt in calib_prompts:
            toks = tokenizer.encode(prompt, add_special_tokens=False)[:256]
            if len(toks) < 4:
                continue
            h = inner.embed_tokens(mx.array([toks])) * mx.array(embed_scale, dtype=mx.bfloat16)
            mask = nn.MultiHeadAttention.create_additive_causal_mask(h.shape[1]).astype(h.dtype)
            for li, layer in enumerate(inner.layers):
                normed = layer.input_layernorm(h)
                _acc(f"L{li}.attn_in", normed)
                _acc(f"L{li}.vo_head", layer.self_attn.v_proj(normed))
                h = h + layer.post_attention_layernorm(layer.self_attn(normed, mask=mask))
                mlp_in = layer.pre_feedforward_layernorm(h)
                _acc(f"L{li}.mlp_in", mlp_in)
                mid = nn.gelu_approx(layer.mlp.gate_proj(mlp_in)) * layer.mlp.up_proj(mlp_in)
                _acc(f"L{li}.ffn_mid", mid)
                h = h + layer.post_feedforward_layernorm(layer.mlp.down_proj(mid))
            mx.eval(h)
        salience = {k: (sums[k] / max(1, counts[k])).astype(np.float32) for k in sums}

    weights_f32: dict[str, Any] = {}
    for k, v in tree_flatten(model.parameters()):
        clean_k = k[len("language_model."):] if k.startswith("language_model.") else k
        weights_f32[clean_k] = np.array(v.astype(mx.float32))

    q_fn_map = {
        "mxfp4": (39, _quant_mxfp4_np),
        "q4_0": (2, _quant_q4_0_np),
        "iq4_nl": (20, _quant_iq4_nl_np),
        "q8_0": (8, _quant_q8_0_np),
    }
    _, layer_qfn = q_fn_map[layer_qtype]

    num_layers = len(getattr(getattr(model, "model", None), "layers", ())) or 18
    folds: List[dict[str, Any]] = []
    h_cache: dict[int, Any] = {}
    for li in range(num_layers):
        pfx = f"model.layers.{li}"
        st: dict[str, Any] = {"layer": li}
        if enable_awq and f"L{li}.attn_in" in salience:
            wq, wk, wv = weights_f32[f"{pfx}.self_attn.q_proj.weight"], weights_f32[f"{pfx}.self_attn.k_proj.weight"], weights_f32[f"{pfx}.self_attn.v_proj.weight"]
            sc, alpha = _search_awq([wq, wk, wv], salience[f"L{li}.attn_in"], layer_qfn)
            if alpha > 0.0:
                ln_k = f"{pfx}.input_layernorm.weight"
                weights_f32[ln_k] = (weights_f32[ln_k] + 1.0) / sc - 1.0
                weights_f32[f"{pfx}.self_attn.q_proj.weight"] = wq * sc[None, :]
                weights_f32[f"{pfx}.self_attn.k_proj.weight"] = wk * sc[None, :]
                weights_f32[f"{pfx}.self_attn.v_proj.weight"] = wv * sc[None, :]
            st["awq_attn_alpha"] = alpha
        if enable_rco_vo and f"{pfx}.self_attn.v_proj.weight" in weights_f32:
            wv, wo = weights_f32[f"{pfx}.self_attn.v_proj.weight"], weights_f32[f"{pfx}.self_attn.o_proj.weight"]
            head_dim = wv.shape[0]
            if head_dim > 0 and (head_dim & (head_dim - 1)) == 0 and wo.shape[1] % head_dim == 0:
                h_mat = h_cache.setdefault(head_dim, _sylvester_np(head_dim))
                wv_rot = (h_mat @ wv).astype(np.float32)
                wo_rot = wo.copy()
                for h_idx in range(wo.shape[1] // head_dim):
                    c0, c1 = h_idx * head_dim, (h_idx + 1) * head_dim
                    wo_rot[:, c0:c1] = (wo[:, c0:c1] @ h_mat.T).astype(np.float32)
                # Accept RCO-VO orthogonal rotation only when it does not degrade worst-case 4-bit cosine
                _, wv_deq_orig = layer_qfn(wv)
                _, wo_deq_orig = layer_qfn(wo)
                _, wv_deq_rot = layer_qfn(wv_rot)
                _, wo_deq_rot = layer_qfn(wo_rot)
                orig_min_cos = min(_weighted_cos(wv, wv_deq_orig, None), _weighted_cos(wo, wo_deq_orig, None))
                rot_min_cos = min(_weighted_cos(wv_rot, wv_deq_rot, None), _weighted_cos(wo_rot, wo_deq_rot, None))
                if rot_min_cos >= orig_min_cos:
                    weights_f32[f"{pfx}.self_attn.v_proj.weight"] = wv_rot
                    weights_f32[f"{pfx}.self_attn.o_proj.weight"] = wo_rot
                    st["rco_vo"] = True
                else:
                    st["rco_vo"] = False
        if enable_awq and f"L{li}.mlp_in" in salience:
            wg, wu = weights_f32[f"{pfx}.mlp.gate_proj.weight"], weights_f32[f"{pfx}.mlp.up_proj.weight"]
            sc, alpha = _search_awq([wg, wu], salience[f"L{li}.mlp_in"], layer_qfn)
            if alpha > 0.0:
                ln_k = f"{pfx}.pre_feedforward_layernorm.weight"
                weights_f32[ln_k] = (weights_f32[ln_k] + 1.0) / sc - 1.0
                weights_f32[f"{pfx}.mlp.gate_proj.weight"] = wg * sc[None, :]
                weights_f32[f"{pfx}.mlp.up_proj.weight"] = wu * sc[None, :]
            st["awq_mlp_alpha"] = alpha
        if enable_awq and f"L{li}.ffn_mid" in salience:
            wu, wd = weights_f32[f"{pfx}.mlp.up_proj.weight"], weights_f32[f"{pfx}.mlp.down_proj.weight"]
            sc, alpha = _search_awq([wd], salience[f"L{li}.ffn_mid"], layer_qfn)
            if alpha > 0.0:
                weights_f32[f"{pfx}.mlp.up_proj.weight"] = wu / sc[:, None]
                weights_f32[f"{pfx}.mlp.down_proj.weight"] = wd * sc[None, :]
            st["awq_down_alpha"] = alpha
        folds.append(st)

    with template_gguf.open("rb") as f:
        magic, ver, n_tensors, n_kv = struct.unpack("<4sIQQ", f.read(24))
        if magic != b"GGUF" or ver != 3:
            raise ValueError(f"Expected GGUF v3 template, got magic={magic!r} ver={ver}")

        def _rstr() -> str:
            return f.read(struct.unpack("<Q", f.read(8))[0]).decode("utf-8", errors="replace")

        kv_entries: List[Tuple[str, int, Any, Optional[int]]] = []
        for _ in range(n_kv):
            k_name = _rstr()
            vtype = struct.unpack("<I", f.read(4))[0]
            val, elem_type = _read_gguf_kv_value(f, vtype)
            kv_entries.append((k_name, vtype, val, elem_type))
        tensors = []
        for _ in range(n_tensors):
            name = _rstr()
            nd = struct.unpack("<I", f.read(4))[0]
            dims = struct.unpack(f"<{nd}Q", f.read(8 * nd))
            tt, _off = struct.unpack("<IQ", f.read(12))
            tensors.append((name, dims, tt))

    kv_header_bytes, gguf_file_type, gguf_file_type_name = rewrite_gguf_kv_header(
        kv_entries,
        n_tensors=len(tensors),
        layer_qtype=layer_qtype,
        embed_qtype=embed_qtype,
        norm_qtype=norm_qtype,
        max_weight_bits=max_weight_bits,
    )

    payloads: List[Tuple[str, Tuple[int, ...], int, int, bytes]] = []
    cur_off = 0
    promoted: List[dict[str, Any]] = []
    fallback_missed_gate: List[dict[str, Any]] = []
    cosine_gate_failures: List[dict[str, Any]] = []
    tensor_cosines: dict[str, float] = {}
    final_tensor_cosines: dict[str, float] = {}
    qtype_counts: dict[str, int] = {}
    norm_tensor_count = 0
    norm_bytes_total = 0
    matrix_bytes_total = 0

    for name, dims, _orig_tt in tensors:
        hf_name, is_norm = _gguf_to_hf_name_gemma3(name)
        arr_f32 = weights_f32[hf_name]
        if is_norm:
            arr_f32 = arr_f32 + 1.0
            norm_tensor_count += 1
            if norm_qtype == "f32":
                new_tt = 0
                payload = arr_f32.astype("<f4").tobytes()
                qt_label = "f32"
            else:
                norm_mat = arr_f32.reshape(1, -1)
                new_tt, n_qfn = q_fn_map[norm_qtype]
                payload, deq_norm = n_qfn(norm_mat)
                cos = _weighted_cos(norm_mat, deq_norm, None)
                tensor_cosines[name] = round(cos, 6)
                final_cos = cos
                qt_label = norm_qtype
                fallback_q = resolve_fallback_qtype(norm_qtype, max_weight_bits=max_weight_bits)
                if fallback_q is not None and cos < min_tensor_cosine:
                    fb_tt, fb_qfn = q_fn_map[fallback_q]
                    payload_fb, deq_fb = fb_qfn(norm_mat)
                    cos_fb = _weighted_cos(norm_mat, deq_fb, None)
                    if cos_fb > cos:
                        payload, new_tt, qt_label, final_cos = payload_fb, fb_tt, fallback_q, cos_fb
                        rec = {
                            "tensor": name,
                            "from_qtype": norm_qtype,
                            "to_qtype": fallback_q,
                            "from_cosine": round(cos, 6),
                            "to_cosine": round(cos_fb, 6),
                            "met_gate_after_fallback": bool(cos_fb >= min_tensor_cosine),
                        }
                        if cos_fb >= min_tensor_cosine:
                            promoted.append(rec)
                        else:
                            fallback_missed_gate.append(rec)
                final_tensor_cosines[name] = round(final_cos, 6)
                if final_cos < min_tensor_cosine:
                    cosine_gate_failures.append({
                        "tensor": name,
                        "tensor_kind": "1d_norm",
                        "qtype": qt_label,
                        "raw_cosine": round(cos, 6),
                        "final_cosine": round(final_cos, 6),
                        "min_tensor_cosine_gate": float(min_tensor_cosine),
                        "fallback_attempted": bool(fallback_q is not None and cos < min_tensor_cosine),
                    })
            norm_bytes_total += len(payload)
        else:
            target_q = embed_qtype if name == "token_embd.weight" else layer_qtype
            new_tt, qfn = q_fn_map[target_q]
            payload, deq = qfn(arr_f32)
            sal_vec = None
            if name.startswith("blk."):
                li = name.split(".")[1]
                if any(k in name for k in ("attn_q.", "attn_k.", "attn_v.")):
                    sal_vec = salience.get(f"L{li}.attn_in")
                elif "ffn_gate." in name or "ffn_up." in name:
                    sal_vec = salience.get(f"L{li}.mlp_in")
                elif "ffn_down." in name:
                    sal_vec = salience.get(f"L{li}.ffn_mid")
            cos = _weighted_cos(arr_f32, deq, sal_vec)
            tensor_cosines[name] = round(cos, 6)
            final_cos = cos
            qt_label = target_q
            fallback_q = resolve_fallback_qtype(target_q, max_weight_bits=max_weight_bits)
            fallback_candidates: List[str] = []
            if fallback_q is not None:
                fallback_candidates.append(fallback_q)
            if max_weight_bits >= 4 and target_q != "iq4_nl" and "iq4_nl" not in fallback_candidates:
                fallback_candidates.append("iq4_nl")
            if name != "token_embd.weight" and fallback_candidates and cos < min_tensor_cosine:
                best_fb_cos = final_cos
                best_fb_tuple: Optional[Tuple[bytes, int, str, float]] = None
                for fb_name in fallback_candidates:
                    fb_tt, fb_qfn = q_fn_map[fb_name]
                    payload_fb, deq_fb = fb_qfn(arr_f32)
                    cos_fb = _weighted_cos(arr_f32, deq_fb, sal_vec)
                    if cos_fb > best_fb_cos:
                        best_fb_cos = cos_fb
                        best_fb_tuple = (payload_fb, fb_tt, fb_name, cos_fb)
                if best_fb_tuple is not None:
                    payload, new_tt, qt_label, final_cos = best_fb_tuple
                    rec = {
                        "tensor": name,
                        "from_qtype": target_q,
                        "to_qtype": qt_label,
                        "from_cosine": round(cos, 6),
                        "to_cosine": round(final_cos, 6),
                        "met_gate_after_fallback": bool(final_cos >= min_tensor_cosine),
                    }
                    if final_cos >= min_tensor_cosine:
                        promoted.append(rec)
                    else:
                        fallback_missed_gate.append(rec)
            final_tensor_cosines[name] = round(final_cos, 6)
            if final_cos < min_tensor_cosine:
                cosine_gate_failures.append({
                    "tensor": name,
                    "tensor_kind": "matrix",
                    "qtype": qt_label,
                    "raw_cosine": round(cos, 6),
                    "final_cosine": round(final_cos, 6),
                    "min_tensor_cosine_gate": float(min_tensor_cosine),
                    "fallback_attempted": bool(
                        name != "token_embd.weight" and fallback_q is not None and cos < min_tensor_cosine
                    ),
                })
            matrix_bytes_total += len(payload)

        qtype_counts[qt_label] = qtype_counts.get(qt_label, 0) + 1
        cur_off = ((cur_off + 31) // 32) * 32
        # Emit canonical GGUF tensor rank (1D norms, 2D matrices) instead of 4D trailing-1 padded dims from llama-quantize
        canonical_dims = tuple(int(d) for d in reversed(arr_f32.shape))
        payloads.append((name, canonical_dims, new_tt, cur_off, payload))
        cur_off += len(payload)

    cosine_gate_passed = len(final_tensor_cosines) > 0 and len(cosine_gate_failures) == 0
    size_bytes = 0
    out_sha256: Optional[str] = None
    if cosine_gate_passed:
        tinfo = bytearray()
        for name, dims, new_tt, off, _ in payloads:
            nb = name.encode("utf-8")
            tinfo += struct.pack("<Q", len(nb)) + nb + struct.pack("<I", len(dims))
            tinfo += struct.pack(f"<{len(dims)}Q", *dims) + struct.pack("<IQ", new_tt, off)
        header_len = len(kv_header_bytes) + len(tinfo)
        data_start = ((header_len + 31) // 32) * 32
        out_gguf.parent.mkdir(parents=True, exist_ok=True)
        with out_gguf.open("wb") as out:
            out.write(kv_header_bytes)
            out.write(tinfo)
            if data_start > header_len:
                out.write(b"\x00" * (data_start - header_len))
            for _name, _dims, _tt, off, payload in payloads:
                target_pos = data_start + off
                if out.tell() < target_pos:
                    out.write(b"\x00" * (target_pos - out.tell()))
                out.write(payload)
        size_bytes = out_gguf.stat().st_size
        out_sha256 = hashlib.sha256(out_gguf.read_bytes()).hexdigest()

    all_matrix_le_4 = all(
        QTYPE_MAX_BITS.get(q, 8) <= 4 for q in qtype_counts if q != "f32"
    ) and max_weight_bits <= 4
    all_tensors_le_4 = all_matrix_le_4 and "f32" not in qtype_counts and "f16" not in qtype_counts
    return {
        "ok": cosine_gate_passed,
        "cosine_gate_passed": cosine_gate_passed,
        "cosine_gate_failure_count": len(cosine_gate_failures),
        "cosine_gate_failures": cosine_gate_failures,
        "out_gguf": str(out_gguf) if cosine_gate_passed else None,
        "size_bytes": size_bytes,
        "size_mib": round(size_bytes / 1048576.0, 2),
        "sha256": out_sha256,
        "gguf_file_type": gguf_file_type,
        "gguf_file_type_name": gguf_file_type_name,
        "max_weight_bits": max_weight_bits,
        "matrix_weight_max_bits": max_weight_bits,
        "layer_qtype": layer_qtype,
        "embed_qtype": embed_qtype,
        "norm_qtype": norm_qtype,
        "all_matrix_tensors_le_4bit": all_matrix_le_4,
        "all_tensors_le_4bit": all_tensors_le_4,
        "unquantized_1d_norm_tensors": norm_tensor_count if norm_qtype == "f32" else 0,
        "unquantized_1d_norm_bytes": norm_bytes_total if norm_qtype == "f32" else 0,
        "quantized_matrix_bytes": matrix_bytes_total,
        "quantized_matrix_byte_share": round(
            matrix_bytes_total / max(1, matrix_bytes_total + norm_bytes_total), 6
        ),
        "enable_awq": enable_awq,
        "enable_rco_vo": enable_rco_vo,
        "min_tensor_cosine_gate": min_tensor_cosine,
        "qtype_counts": qtype_counts,
        "promoted_count": len(promoted),
        "promoted": promoted,
        "fallback_missed_gate_count": len(fallback_missed_gate),
        "fallback_missed_gate": fallback_missed_gate,
        "min_raw_tensor_cosine": round(min(tensor_cosines.values()) if tensor_cosines else 0.0, 6),
        "mean_raw_tensor_cosine": round(sum(tensor_cosines.values()) / max(1, len(tensor_cosines)), 6),
        "min_final_tensor_cosine": round(min(final_tensor_cosines.values()) if final_tensor_cosines else 0.0, 6),
        "elapsed_s": round(time.perf_counter() - t0, 2),
        "folds": folds,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="Selfware AWQ + RCO + OCP MXFP4 (GGML type 39) Max-4-Bit Small-Model Quantizer"
    )
    ap.add_argument("--selftest", action="store_true", help="Run pure-stdlib MXFP4/RCO parity self-test")
    ap.add_argument("--base-model", default="unsloth/functiongemma-270m-it")
    ap.add_argument("--adapter-dir", default="")
    ap.add_argument("--calib-jsonl", default="")
    ap.add_argument("--template-gguf", default="")
    ap.add_argument("--out-gguf", default="")
    ap.add_argument("--layer-qtype", default="mxfp4", choices=("mxfp4", "q4_0", "q8_0"))
    ap.add_argument("--embed-qtype", default="q4_0", choices=("mxfp4", "q4_0", "q8_0"))
    ap.add_argument(
        "--norm-qtype",
        default="f32",
        choices=ALLOWED_NORM_QTYPES,
        help="1D RMSNorm tensor storage: 'f32' (GGUF MOSTLY_Q4_0 / llama.cpp compatible default) or 'q4_0'/'mxfp4' (strict all-tensor <=4-bit Selfware-native).",
    )
    ap.add_argument("--max-weight-bits", type=int, default=MAX_DEFAULT_WEIGHT_BITS, help="Strict weight bit ceiling (default: 4).")
    ap.add_argument("--min-tensor-cosine", type=float, default=0.994)
    ap.add_argument("--no-awq", action="store_true")
    ap.add_argument("--no-rco-vo", action="store_true")
    ap.add_argument("--report-json", default="")
    args = ap.parse_args(argv)

    if args.selftest:
        vec = [math.sin(i * 0.27) * 1.5 for i in range(32)]
        raw = quantize_mxfp4_block_py(vec)
        deq = dequantize_mxfp4_block_py(raw)
        dot = sum(a * b for a, b in zip(vec, deq))
        na = math.sqrt(sum(a * a for a in vec))
        nb = math.sqrt(sum(b * b for b in deq))
        cos = dot / (na * nb)
        if cos < 0.985:
            raise AssertionError(f"MXFP4 self-test cosine too low: {cos:.6f}")
        h8 = sylvester_hadamard_py(8)
        for i in range(8):
            for j in range(8):
                ip = sum(h8[i][k] * h8[j][k] for k in range(8))
                exp = 1.0 if i == j else 0.0
                if abs(ip - exp) > 1e-6:
                    raise AssertionError(f"H_8 orthogonality failed at ({i},{j}): {ip}")
        if resolve_fallback_qtype("mxfp4", max_weight_bits=4) != "q4_0":
            raise AssertionError("max_weight_bits=4 fallback for mxfp4 must stay <= 4-bit (q4_0)")
        print(f"OK: MXFP4+RCO selftest passed (cosine={cos:.6f}, max_weight_bits=4)")
        return 0

    if not args.template_gguf or not args.out_gguf:
        print("Provide --template-gguf and --out-gguf (or run --selftest).", file=sys.stderr)
        return 1

    rep = export_awq_rco_mxfp4_gguf(
        args.base_model,
        Path(args.adapter_dir) if args.adapter_dir else None,
        Path(args.calib_jsonl) if args.calib_jsonl else None,
        Path(args.template_gguf),
        Path(args.out_gguf),
        layer_qtype=args.layer_qtype,
        embed_qtype=args.embed_qtype,
        norm_qtype=args.norm_qtype,
        max_weight_bits=int(args.max_weight_bits),
        min_tensor_cosine=float(args.min_tensor_cosine),
        enable_awq=not bool(args.no_awq),
        enable_rco_vo=not bool(args.no_rco_vo),
    )
    if args.report_json:
        Path(args.report_json).write_text(json.dumps(rep, indent=2), encoding="utf-8")
    if rep.get("cosine_gate_passed") is not True:
        failures_preview = (rep.get("cosine_gate_failures") or [])[:5]
        print(
            f"[quantize_awq_rco_fp4_gsq] FAILED tensor cosine gate "
            f"(cosine_gate_passed={rep.get('cosine_gate_passed')!r}, "
            f"failures={rep.get('cosine_gate_failure_count')} < {args.min_tensor_cosine}): "
            f"{failures_preview}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
