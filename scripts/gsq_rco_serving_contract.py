#!/usr/bin/env python3
"""Device-default weight and KV contract for the FunctionGemma training stack.

Finetuned Gemma ships everywhere Selfware runs as one shared GSQ-RCO weight
section at no more than 4 bits. Extra instances attach to that same mapping.
Each instance keeps its own KV cache. That cache is native GSQ-RCO at 3 or 4
bits and is sized up to 32_768 tokens.

Training is QLoRA. The base weights stay frozen at 4 bits. Only the LoRA
adapters are updated. MLX still records ``fine_tune_type: lora`` because that
is the adapter flag; the base it attaches to is the 4-bit GSQ-RCO model, not
a fresh FP16 copy.

This module is stdlib-only so recipe planning can import it in a bare venv.
"""

from __future__ import annotations

from typing import Any, Dict, Mapping, Sequence

MAX_WEIGHT_BITS = 4
KV_BITS_MIN = 3
KV_BITS_MAX = 4
KV_MAX_CONTEXT_TOKENS = 32768
DEFAULT_KV_PRECISION = "gsq_q4_0"
SERVED_LAYER_QTYPE = "mxfp4"
SERVED_EMBED_QTYPE = "q4_0"
SERVED_NORM_1D_QTYPE = "f32"  # GGUF MOSTLY_Q4_0 standard: 109 tiny 1D RMSNorm vectors (~0.12% of file bytes) kept F32 for llama.cpp + Selfware compatibility; optional q4_0 for strict all-tensor <=4-bit.
SERVED_GGUF_FILE_TYPE = 2  # MOSTLY_Q4_0 (never MOSTLY_Q8_0 = 7)
SERVED_GGUF_FILE_TYPE_NAME = "MOSTLY_Q4_0"
TRAINING_METHOD = "qlora_4bit"
QLORA_BASE_GROUP_SIZE = 64

# 4-bit GSQ-RCO is the default. The 3-bit TurboQuant end and 4-bit rotated
# FWHT stay inside the same ceiling. 8-bit and float KV are not device defaults.
ALLOWED_KV_PRECISIONS = ("gsq_q4_0", "turboquant_k3v2", "rotated_q4_0")
FORBIDDEN_KV_PRECISIONS = ("f16", "f32", "bf16", "q8_0")
FORBIDDEN_SERVED_QTYPES = ("q8_0", "q6_k", "f16", "f32", "bf16")


def build_serving_contract(
    *,
    served_gguf: str,
    quantize_script: str,
    adapter_dir: str,
    base_model: str,
    quantize_command: Sequence[str],
    qlora_4bit_base_path: str = "",
    quantize_base_command: Sequence[str] = (),
    norm_1d_qtype: str = SERVED_NORM_1D_QTYPE,
) -> Dict[str, Any]:
    """Return the recipe block trainers embed. Paths are filled by the caller."""
    command = [str(part) for part in quantize_command]
    resolved_qlora_base = str(qlora_4bit_base_path or base_model)
    if (
        quantize_script not in command
        or resolved_qlora_base not in command
        or adapter_dir not in command
        or served_gguf not in command
    ):
        raise ValueError("quantize command must name the script, 4-bit base, adapter, and served GGUF")
    all_tensors_le_4bit = norm_1d_qtype in ("q4_0", "mxfp4")
    contract: Dict[str, Any] = {
        "model_family": "functiongemma",
        "scope": "every_device_every_runtime",
        "training": {
            "method": TRAINING_METHOD,
            "base_weight_bits": MAX_WEIGHT_BITS,
            "base_group_size": QLORA_BASE_GROUP_SIZE,
            "base_frozen": True,
            "trainable": "lora_adapters_only",
            "mlx_fine_tune_type": "lora",
            "source_hf_model": str(base_model),
            "qlora_4bit_base_path": resolved_qlora_base,
            "quantize_base_command": [str(part) for part in quantize_base_command],
            "note": (
                "QLoRA: Stage 0 converts/verifies a frozen 4-bit MLX base checkpoint "
                "(mlx_lm.convert -q --q-bits 4 --q-group-size 64) and Stages 1-2 train "
                "LoRA adapters exclusively against that frozen 4-bit base."
            ),
        },
        "weights": {
            "format": "gsq_rco",
            "max_bits": MAX_WEIGHT_BITS,
            "matrix_weights_max_bits": MAX_WEIGHT_BITS,
            "layer_qtype": SERVED_LAYER_QTYPE,
            "embed_qtype": SERVED_EMBED_QTYPE,
            "norm_1d_qtype": str(norm_1d_qtype),
            "all_matrix_tensors_le_4bit": True,
            "all_tensors_le_4bit": all_tensors_le_4bit,
            "gguf_file_type": SERVED_GGUF_FILE_TYPE,
            "gguf_file_type_name": SERVED_GGUF_FILE_TYPE_NAME,
            "forbidden_qtypes": list(FORBIDDEN_SERVED_QTYPES),
            "share_across_instances": True,
            "residency": "one_mmap_weight_section",
            "copies_per_device": 1,
            "served_gguf": served_gguf,
            "quantize_script": quantize_script,
            "quantize_command": command,
        },
        "kv_cache": {
            "format": "gsq_rco",
            "default_precision": DEFAULT_KV_PRECISION,
            "codebook_bits_max": KV_BITS_MAX,
            "default_stored_bits": 5.25,
            "native_bits_min": KV_BITS_MIN,
            "native_bits_max": KV_BITS_MAX,
            "max_context_tokens": KV_MAX_CONTEXT_TOKENS,
            "per_instance": True,
            "allowed_precisions": list(ALLOWED_KV_PRECISIONS),
            "forbidden_precisions": list(FORBIDDEN_KV_PRECISIONS),
        },
    }
    assert_serving_contract(contract)
    return contract


def assert_serving_contract(contract: Mapping[str, Any]) -> None:
    """Fail closed when a recipe would serve a wider weight or KV than this plan."""
    weights = contract.get("weights")
    kv = contract.get("kv_cache")
    training = contract.get("training")
    if not isinstance(weights, Mapping) or not isinstance(kv, Mapping):
        raise ValueError("serving contract is missing weights or kv_cache")
    if not isinstance(training, Mapping):
        raise ValueError("serving contract is missing training")
    if int(weights.get("max_bits", 0)) != MAX_WEIGHT_BITS:
        raise ValueError(f"weight max_bits must be {MAX_WEIGHT_BITS}")
    if weights.get("format") != "gsq_rco" or kv.get("format") != "gsq_rco":
        raise ValueError("weights and kv_cache must both be gsq_rco")
    if weights.get("layer_qtype") != SERVED_LAYER_QTYPE:
        raise ValueError(f"served layer qtype must be {SERVED_LAYER_QTYPE}")
    if weights.get("embed_qtype") != SERVED_EMBED_QTYPE:
        raise ValueError(f"served embed qtype must be {SERVED_EMBED_QTYPE}")
    if not weights.get("share_across_instances"):
        raise ValueError("instances must share one weight section")
    if weights.get("residency") != "one_mmap_weight_section":
        raise ValueError("weight residency must be one mmap section")
    if int(weights.get("copies_per_device", 0)) != 1:
        raise ValueError("a device keeps one copy of the weights")
    forbidden = set(weights.get("forbidden_qtypes") or [])
    if not set(FORBIDDEN_SERVED_QTYPES).issubset(forbidden):
        raise ValueError("served artifact must forbid qtypes above 4 bits")
    command = weights.get("quantize_command")
    if not isinstance(command, Sequence) or "--layer-qtype" not in command:
        raise ValueError("quantize command must name the layer qtype")
    layer_idx = list(command).index("--layer-qtype")
    embed_idx = list(command).index("--embed-qtype")
    if command[layer_idx + 1] != SERVED_LAYER_QTYPE or command[embed_idx + 1] != SERVED_EMBED_QTYPE:
        raise ValueError("quantize command must stay at mxfp4 layers and q4_0 embeddings")
    if kv.get("default_precision") != DEFAULT_KV_PRECISION:
        raise ValueError(f"default KV precision must be {DEFAULT_KV_PRECISION}")
    if int(kv.get("native_bits_min", 0)) != KV_BITS_MIN or int(kv.get("native_bits_max", 0)) != KV_BITS_MAX:
        raise ValueError("KV native width must be 3-4 bits")
    if int(kv.get("max_context_tokens", 0)) != KV_MAX_CONTEXT_TOKENS:
        raise ValueError(f"KV context ceiling must be {KV_MAX_CONTEXT_TOKENS}")
    if not kv.get("per_instance"):
        raise ValueError("KV stays per instance so shared weights do not alias context")
    allowed = set(kv.get("allowed_precisions") or [])
    if DEFAULT_KV_PRECISION not in allowed or not allowed.issubset(set(ALLOWED_KV_PRECISIONS)):
        raise ValueError("KV allow-list left the 3-4 bit GSQ-RCO set")
    banned = set(kv.get("forbidden_precisions") or [])
    if not set(FORBIDDEN_KV_PRECISIONS).issubset(banned):
        raise ValueError("float and q8 KV must stay off the device default")
    if training.get("method") != TRAINING_METHOD or int(training.get("base_weight_bits", 0)) != MAX_WEIGHT_BITS:
        raise ValueError("training must be 4-bit QLoRA")
    if training.get("base_frozen") is not True or training.get("trainable") != "lora_adapters_only":
        raise ValueError("QLoRA trains adapters on a frozen 4-bit base")
    qlora_base = str(training.get("qlora_4bit_base_path") or "").strip()
    if not qlora_base or qlora_base in ("unsloth/functiongemma-270m-it", "google/functiongemma-270m-it"):
        raise ValueError("QLoRA training must target a quantized 4-bit MLX base path, not a full-precision HF repo")
    if weights.get("gguf_file_type") != SERVED_GGUF_FILE_TYPE or weights.get("gguf_file_type_name") != SERVED_GGUF_FILE_TYPE_NAME:
        raise ValueError("served GGUF header must declare MOSTLY_Q4_0 (file_type=2), never MOSTLY_Q8_0")
    if weights.get("norm_1d_qtype") not in ("f32", "q4_0", "mxfp4"):
        raise ValueError("served weights must explicitly declare norm_1d_qtype (f32, q4_0, or mxfp4)")
    if contract.get("scope") != "every_device_every_runtime":
        raise ValueError("this contract is the default on every device")
