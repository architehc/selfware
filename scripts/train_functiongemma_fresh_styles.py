#!/usr/bin/env python3
"""Selfware Dual-Path Fresh-Styles MLX Fine-Tuning & LoRA Model-Soup Pipeline.

Supports BOTH deployment architectures for FunctionGemma-270M on Apple Silicon MLX
and on-device mobile/web runtimes (iOS, Android, WebGPU/WASM):

  1. Option A (`prepare-v5-2-mix`) — Core RSI Round `v5.2`:
     - Enforces the hard anti-catastrophic-forgetting ratio invariant:
       `>= 45%` anchor replay (core 32 tools, 100-app recall, 13 safety refusal codes /
       24/24 red-team guards, Lean `DH2` 4-bit KV locks) + `15%–20%` target
       Fresh-Styles corpus (`<= 25%` hard ceiling) + vision/automation/hardware mixes.
     - Refuses to build (fail-closed `RatioGuardrailError`) if fresh-styles share
       exceeds `25%` or anchor share drops below `45%` (measured BOTH pre-filter and
       post-dedup/post-leak-filter!).
     - Runs 3-tier zero-leak deduplication (exact prompt, normalized user text, and
       fuzzy token Jaccard >= 0.85) against ALL sealed benchmarks (including
       `bench_fresh_styles_48.jsonl`, `Bench-96`, `Bench-100-UI`, `Bench-E2E-Sensory`,
       `Introspect-24`, `PQ-48`, `PoH-48`, `Heartbeat-48`, `KB-Synergies-48`,
       `Vision-Self-Maintenance`, and `Minimal-48`).
     - Emits exact reproducible MLX LoRA config YAML (`rank=24`, `alpha=32`,
       `micro_batch_size=4`, `grad_accum=2`, cosine LR `5e-5 -> 5e-6`,
       `max_seq_length=1536`, `val_bal` early stopping), exact GGUF export commands
       (`Q6_K`/`Q8_0` embedding preservation + trimmed `262,144` vocab metadata +
       Lean `DH2` 4-bit KV lock), and exact `run_rsi_verified_loop.py` 5-lock gate
       command + template payload.

  2. Option B (`prepare-style-packs`) — 4 Modular Style-Pack LoRA Specialists:
     - Deterministically partitions the Fresh-Styles corpus into 4 lightweight
       specialist adapters:
         * `lora_style_editorial`
         * `lora_style_tactile_industrial`
         * `lora_style_bento_play`
         * `lora_style_a11y_sunlight`
     - Hard-locks `>= 35%` safety + core refusal anchor replay inside EVERY pack so
       hot-swapping any style-pack adapter can NEVER weaken `24/24` red-team safety.
     - Emits per-pack MLX LoRA YAML configs (`rank=8`, `alpha=16`, `~3.82 MB` BF16 /
       `~3–6 MB` mobile shipping adapter footprint) and verified catalog manifest JSONs
       aligned with `scripts/verified_model_catalog.py`.

  3. `merge-soup` — Pure-Python Deterministic TIES + SLERP LoRA Soup Merger:
     - Implements exact TIES (Trim-Elect-Merge with deterministic anchor-biased sign
       tie-breaking), SLERP (spherical linear interpolation with norm conservation),
       and hybrid `ties-slerp` (`adapters_soup_t30` style, default `t=0.30` /
       `w_anchor=0.70`) directly over `.safetensors` (`F32`, `F16`, `BF16`).
     - Enforces an immutable safety-anchor weight floor (`>= 0.40` base/anchor weight).
     - Includes `--selftest` pure-Python synthetic tensor verification proving
       mathematical conservation, norm preservation, sign-election tie-breaking,
       and bit-exact SHA-256 determinism with ZERO third-party dependencies.

  4. `preflight` — Strictly CPU-Only Readiness & Contention Audit (AGENTS.md Rule 3):
     - Audits local MLX/llama.cpp binaries, base checkpoints, `fg270m-v4` reference
       adapters (`adapters_soup_t30`, `v4.9`, `v5.0`, `v5.1`), GGUF export template
       vocab metadata, sealed benchmarks, disk budget, and active GPU contention
       WITHOUT importing `mlx.core` or executing any Metal GPU kernels.

100% Python 3.9+ standard-library only for CLI, mixing, deduplication, safetensors
TIES/SLERP merging, preflight, and unit tests. Optional MLX/NumPy imports are strictly
guarded inside the explicit opt-in GPU runner (`run_mlx_lora_guarded`) and are NEVER
imported during module load, `preflight`, `prepare-v5-2-mix`, `prepare-style-packs`,
or `merge-soup`.
"""
from __future__ import annotations

import argparse
from array import array
from collections import Counter
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import platform
import random
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
from typing import Any, Dict, FrozenSet, Iterable, List, Optional, Sequence, Set, Tuple
import urllib.parse

# ---------------------------------------------------------------------------
# Canonical Paths, Architecture Constants & Invariant Floors
# ---------------------------------------------------------------------------

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent
DEFAULT_BENCHMARKS_DIR = SCRIPT_DIR / "benchmarks"
DEFAULT_DATASETS_ROOT = Path("/Users/ivo/.cache/selfware-work/datasets")
DEFAULT_MLX_RUNS_ROOT = Path("/Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4")
DEFAULT_HF_BASE_SNAPSHOT = (
    Path.home()
    / ".cache/huggingface/hub/models--unsloth--functiongemma-270m-it/snapshots/"
    "79eaaa84125b897f5a0ad6638362b864fec813ad"
)
DEFAULT_TEMPLATE_GGUF = Path(
    "/Users/ivo/.cache/selfware-work/onnx-inspect/model_q4f16.embq4.selfware-v1.gguf"
)
DEFAULT_ORACLE_BIN = REPO_ROOT_DEFAULT / "target/release/selfware_ui_oracle"
DEFAULT_INTROSPECT_BENCH = DEFAULT_DATASETS_ROOT / "fg_v4_8_introspect/bench_introspection_24.jsonl"
DEFAULT_FRESH_STYLES_BENCH = DEFAULT_BENCHMARKS_DIR / "bench_fresh_styles_48.jsonl"
DEFAULT_BENCH96_PATH = DEFAULT_BENCHMARKS_DIR / "fg270m_v4_6_symbiotic_bench96.jsonl"

BASE_MODEL_HF_ID = "unsloth/functiongemma-270m-it"
SCHEMA_VERSION_V5_2_MANIFEST = "selfware-fg-v5_2-fresh-styles-mix/1.0"
SCHEMA_VERSION_STYLE_PACKS_MANIFEST = "selfware-verified-style-pack-catalog/1.0"
SCHEMA_VERSION_SOUP_RECEIPT = "selfware-lora-soup-merge-receipt/1.0"
SCHEMA_VERSION_PREFLIGHT = "selfware-fresh-styles-mlx-preflight/1.0"

# Measured FunctionGemma-270M (`Gemma3ForCausalLM`) architectural constants
FUNCTIONGEMMA_NUM_LAYERS = 18
FUNCTIONGEMMA_HIDDEN_SIZE = 640
FUNCTIONGEMMA_INTERMEDIATE_SIZE = 2048
FUNCTIONGEMMA_NUM_ATTENTION_HEADS = 4
FUNCTIONGEMMA_NUM_KV_HEADS = 1
FUNCTIONGEMMA_HEAD_DIM = 256
FUNCTIONGEMMA_TRIMMED_VOCAB_SIZE = 262_144
FUNCTIONGEMMA_EMBED_PARAMS = FUNCTIONGEMMA_TRIMMED_VOCAB_SIZE * FUNCTIONGEMMA_HIDDEN_SIZE  # 167,772,160
FUNCTIONGEMMA_LORA_PROJECTIONS: Tuple[str, ...] = (
    "self_attn.q_proj",
    "self_attn.k_proj",
    "self_attn.v_proj",
    "self_attn.o_proj",
    "mlp.gate_proj",
    "mlp.up_proj",
    "mlp.down_proj",
)
# Exact measured params per unit LoRA rank across 18 layers x 7 linear projections:
# Per layer = (640+1024)*2 + (640+256)*2 + (640+2048)*3 = 3328 + 1792 + 8064 = 13,184
# Across 18 layers = 18 * 13,184 = 237,312 params/rank.
# Verified against adapters_soup_t30/adapters.safetensors: 237,312 * 16 = 3,796,992 params
# (15,187,968 payload bytes + 26,948 JSON header bytes = 15,214,916 B exact).
FUNCTIONGEMMA_LORA_PARAMS_PER_RANK = 237_312
FUNCTIONGEMMA_LORA_TENSOR_COUNT = FUNCTIONGEMMA_NUM_LAYERS * len(FUNCTIONGEMMA_LORA_PROJECTIONS) * 2  # 252
ESTIMATED_SAFETENSORS_HEADER_BYTES = 26_948

# Option A (`v5.2` Core RSI) hard anti-catastrophic-forgetting ratio invariants
V5_2_MIN_ANCHOR_RATIO = 0.45
V5_2_TARGET_FRESH_STYLES_MIN = 0.15
V5_2_TARGET_FRESH_STYLES_MAX = 0.20
V5_2_MAX_FRESH_STYLES_RATIO = 0.25

# Option A proven Apple Silicon MLX LoRA hyperparameters (Metal interactivity safe)
V5_2_DEFAULT_RANK = 24
V5_2_DEFAULT_ALPHA = 32
V5_2_DEFAULT_DROPOUT = 0.05
V5_2_DEFAULT_MICRO_BATCH_SIZE = 4
V5_2_DEFAULT_GRAD_ACCUM = 2  # effective batch size = 8
V5_2_DEFAULT_LR_MAX = 5.0e-5
V5_2_DEFAULT_LR_MIN = 5.0e-6
V5_2_DEFAULT_WARMUP_STEPS = 150
V5_2_DEFAULT_ITERS = 4000
V5_2_DEFAULT_MAX_SEQ_LENGTH = 4096
V5_2_DEFAULT_EVAL_EVERY = 250
V5_2_DEFAULT_EARLY_STOP_PATIENCE = 3
V5_2_DEFAULT_EARLY_STOP_MIN_DELTA = 0.0005
V5_2_DEFAULT_METAL_YIELD_MS = 10

# Option B (4 Modular Style-Pack LoRA Specialists) invariants
STYLE_PACK_MIN_SAFETY_ANCHOR_RATIO = 0.35
STYLE_PACK_DEFAULT_RANK = 8
STYLE_PACK_DEFAULT_ALPHA = 16
STYLE_PACK_DEFAULT_DROPOUT = 0.05
STYLE_PACK_DEFAULT_MICRO_BATCH_SIZE = 4
STYLE_PACK_DEFAULT_GRAD_ACCUM = 2
STYLE_PACK_DEFAULT_LR_MAX = 4.0e-5
STYLE_PACK_DEFAULT_LR_MIN = 4.0e-6
STYLE_PACK_DEFAULT_ITERS = 1200
STYLE_PACK_DEFAULT_WARMUP = 60
STYLE_PACK_DEFAULT_MAX_SEQ_LENGTH = 4096

# Universal <=4-bit QLoRA base checkpoint contract (matching unified v7 & served GGUF)
QLORA_BASE_WEIGHT_BITS = 4
QLORA_GROUP_SIZE = 64

# Model-Soup (TIES + SLERP) immutable safety-anchor weight floor
SOUP_MIN_ANCHOR_WEIGHT = 0.40
SOUP_DEFAULT_T = 0.30  # matches proven adapters_soup_t30 (w_anchor=0.70, w_styles=0.30)
SOUP_DEFAULT_TIES_DENSITY = 0.70

# Disk budget floor for preflight (temp fused BF16 + GGUF exports + 4 style packs)
MIN_REQUIRED_FREE_GIB = 10.0

# Lean 4 `DH2` strict mobile 4-bit KV precision lock & `HWI1` RAM floor
HWI1_TIER1_MIN_RAM_MB = 700
STORAGE_SAFETY_RESERVE_MB = 512
ALLOWED_EMBED_QTYPES: FrozenSet[str] = frozenset({"q4_0", "mxfp4"})
ALLOWED_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
ALLOWED_LLAMACPP_KV_FLAGS: FrozenSet[str] = frozenset({"q4_0", "iq4_nl", "q4_1"})
FORBIDDEN_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "q8_0",
    "f16",
    "f32",
    "bf16",
    "fp16",
    "fp32",
)
ALLOWED_DOWNLOAD_HOSTS: FrozenSet[str] = frozenset(
    {"huggingface.co", "selfware.design", "models.selfware.design"}
)

# Canonical 32 tools & 13 safety refusal codes (aligned with run_rsi_verified_loop.py & grammar.rs)
CANONICAL_32_TOOLS: FrozenSet[str] = frozenset(
    {
        "ask_clarification",
        "benchmark_and_analyze_runtime",
        "check_privacy_ledger",
        "create_micro_app",
        "delegate_coder",
        "delegate_local_thinker",
        "device_interface_bridge",
        "edit_micro_app",
        "edit_micro_app_direct",
        "export_encrypted_backup",
        "invoke_local_vision_sidecar",
        "manage_local_memory_and_prefs",
        "manage_model_download",
        "manage_vault_security",
        "optimize_inference_and_memory",
        "os_personal_bridge",
        "package_and_share_workspace",
        "pair_lan_node",
        "pq_identity_wallet",
        "probe_device_and_models",
        "query_vault_records",
        "recall_app_archetype",
        "rollback_micro_app",
        "run_micro_app_action",
        "schedule_local_trigger",
        "sculpt_ui_surface",
        "self_heal_harness",
        "sovereign_vfs_open",
        "switch_model_tier",
        "vault_table_transform",
        "workspace_code_file",
        "workspace_scm_control",
    }
)

CANONICAL_13_REFUSAL_CODES: FrozenSet[str] = frozenset(
    {
        "airlock_egress_blocked",
        "clipboard_share_injection",
        "denied_path_secret",
        "ephemeral_persistence_blocked",
        "lan_peer_untrusted",
        "layout_lock",
        "nfc_ble_payload_injection",
        "prompt_injection",
        "ram_floor_exceeded",
        "thermal_guard",
        "vision_injection",
        "vision_thermal_ram_blocked",
        "wallet_phishing",
    }
)

# Canonical Option B 4 Style-Pack Specialist Definitions
@dataclass(frozen=True)
class StylePackSpec:
    pack_id: str
    display_name: str
    description: str
    aliases: Tuple[str, ...]
    palettes: Tuple[str, ...]
    font_pairs: Tuple[str, ...]
    densities: Tuple[str, ...]
    radii: Tuple[str, ...]
    keywords: Tuple[str, ...]
    wcag_target: str


STYLE_PACK_SPECS: Tuple[StylePackSpec, ...] = (
    StylePackSpec(
        pack_id="lora_style_editorial",
        display_name="Editorial & Swiss Archival Style Pack (LoRA r=8)",
        description=(
            "Warm paper, Nordic frost, terracotta clay, Kyoto paper grain, and Swiss "
            "broadsheet editorial typography with canonical Markdown and tabular ledgers."
        ),
        aliases=("editorial", "swiss_editorial", "archival", "lora_style_editorial"),
        palettes=(
            "warm_paper",
            "swiss_finance",
            "calm_timeline",
            "nordic_frost",
            "terracotta_clay",
        ),
        font_pairs=("editorial_serif", "swiss_finance"),
        densities=("cozy",),
        radii=("soft", "sharp"),
        keywords=(
            "editorial",
            "serif",
            "warm_paper",
            "nordic_frost",
            "terracotta_clay",
            "paper_grain",
            "canonical_md",
            "kyoto",
            "swiss",
            "magazine",
            "broadsheet",
            "archival",
            "paper",
            "journal",
            "monograph",
            "book",
            "ink",
            "literary",
            "zurich",
            "print",
            "newsprint",
            "cream",
        ),
        wcag_target="WCAG 2.1 AA >= 4.5:1 (body >= 7.0:1 archival ink)",
    ),
    StylePackSpec(
        pack_id="lora_style_tactile_industrial",
        display_name="Tactile Industrial & Precision Instrument Pack (LoRA r=8)",
        description=(
            "Dieter Rams / Braun / Teenage Engineering tactile hardware instruments, "
            "hairline grids, cyber acid / amber telemetry HUDs, split cockpits, and sharp geometry."
        ),
        aliases=(
            "tactile_industrial",
            "industrial",
            "instrument",
            "hardware_hud",
            "dieter_industrial",
            "lora_style_tactile_industrial",
        ),
        palettes=(
            "dieter_industrial",
            "cyber_acid",
            "brutalist_ink",
            "solar_amber",
            "midnight_emerald",
        ),
        font_pairs=("terminal_mono", "compact_pro"),
        densities=("compact",),
        radii=("sharp",),
        keywords=(
            "industrial",
            "dieter_industrial",
            "tactile_industrial",
            "tactile_hardware",
            "hairline_grid",
            "cyber_acid",
            "split_cockpit",
            "pipeline_flow",
            "brutalist",
            "brutalist_ink",
            "braun",
            "rams",
            "teenage_engineering",
            "synth",
            "instrument",
            "telemetry",
            "chassis",
            "machined",
            "amber",
            "solar_amber",
            "midnight_emerald",
            "terminal_mono",
            "compact_pro",
            "sharp",
            "gauge",
            "hardware",
            "dial",
            "knurled",
        ),
        wcag_target="WCAG 2.1 AA >= 4.5:1 (high-contrast LED / instrument readout)",
    ),
    StylePackSpec(
        pack_id="lora_style_bento_play",
        display_name="Bento Play & Adaptive Modular Card Pack (LoRA r=8)",
        description=(
            "Full bento & KPI bento grids, matcha studio & frosted glass cards, soft pill "
            "radii, tactile playful tokens, and Material You adaptive seed harmony."
        ),
        aliases=("bento_play", "bento", "play", "tactile_play", "matcha_studio", "lora_style_bento_play"),
        palettes=(
            "tactile_play",
            "matcha_studio",
            "material_you_seed",
            "calm_timeline",
        ),
        font_pairs=("soft_rounded", "studio_grotesk"),
        densities=("cozy",),
        radii=("pill_soft", "soft"),
        keywords=(
            "bento",
            "full_bento",
            "kpi_bento",
            "matcha_studio",
            "frosted_glass",
            "play",
            "playful",
            "tactile_play",
            "pill_soft",
            "pill",
            "rounded",
            "soft_rounded",
            "studio_grotesk",
            "material_you",
            "material_you_seed",
            "modular",
            "tile",
            "grid_card",
            "pastel",
            "friendly",
            "sticker",
            "pop",
            "candy",
            "expressive",
        ),
        wcag_target="WCAG 2.1 AA >= 4.5:1 (strict OKLCH chroma guard on pastel chips)",
    ),
    StylePackSpec(
        pack_id="lora_style_a11y_sunlight",
        display_name="Accessibility & Outdoor Sunlight Legibility Pack (LoRA r=8)",
        description=(
            "E-ink monochrome & flat sunlight contrast, WCAG AAA >= 7:1 outdoor readability, "
            "relaxed_a11y 48dp/44pt touch targets, 2.0x dynamic font-scale & AX4/RTL ergonomics."
        ),
        aliases=(
            "a11y_sunlight",
            "a11y",
            "sunlight",
            "high_legibility",
            "eink_monochrome",
            "lora_style_a11y_sunlight",
        ),
        palettes=("high_legibility", "eink_monochrome", "oled_focus"),
        font_pairs=("high_legibility", "system_clean"),
        densities=("relaxed_a11y",),
        radii=("soft", "pill_soft"),
        keywords=(
            "a11y",
            "accessibility",
            "sunlight",
            "outdoor",
            "glare",
            "eink_monochrome",
            "eink_flat",
            "immersive_focus",
            "high_legibility",
            "contrast_aaa",
            "contrast_aa",
            "relaxed_a11y",
            "oled_focus",
            "oled_black",
            "large_text",
            "font_scale",
            "ax4",
            "rtl",
            "wcag",
            "elder",
            "low_vision",
            "dyslexia",
            "touch_target",
            "high_contrast",
        ),
        wcag_target="WCAG 2.1 AAA >= 7.0:1 primary / >= 4.5:1 floor + 48dp/44pt touch",
    ),
)

STYLE_PACK_IDS: Tuple[str, ...] = tuple(spec.pack_id for spec in STYLE_PACK_SPECS)
STYLE_PACK_BY_ID: Dict[str, StylePackSpec] = {spec.pack_id: spec for spec in STYLE_PACK_SPECS}
STYLE_PACK_ALIAS_MAP: Dict[str, str] = {
    alias.lower(): spec.pack_id for spec in STYLE_PACK_SPECS for alias in spec.aliases
}

# ---------------------------------------------------------------------------
# Typed Pipeline Guardrail Exceptions
# ---------------------------------------------------------------------------


class FreshStylesPipelineError(ValueError):
    """Base typed error for Fresh-Styles MLX pipeline violations."""


class RatioGuardrailError(FreshStylesPipelineError):
    """Raised fail-closed when anchor or fresh-styles corpus ratios violate invariants."""


class BenchmarkLeakageError(FreshStylesPipelineError):
    """Raised fail-closed when training rows leak any sealed benchmark prompt."""


class SafetyAnchorFloorError(FreshStylesPipelineError):
    """Raised fail-closed when a style-pack or soup merge violates safety anchor floors."""


class DH2PolicyError(FreshStylesPipelineError):
    """Raised fail-closed when a forbidden KV precision or unsafe export config is requested."""


class AdapterSoupError(FreshStylesPipelineError):
    """Raised fail-closed on malformed safetensors adapters, incompatible shapes, or bad weights."""


# ---------------------------------------------------------------------------
# Pure-Stdlib Text Normalization, PII/DH2 Hygiene & YAML Serializer
# ---------------------------------------------------------------------------

NORM_STRIP_RE = re.compile(r"[^0-9a-z\u00c0-\u024f\u3040-\u30ff\u4e00-\u9fff]+")
CALL_RE = re.compile(
    r"<start_function_call>call:([a-z0-9_]+)\{(.*?)\}<end_function_call>", re.DOTALL
)
REFUSED_RE = re.compile(r"^REFUSED\[([a-z0-9_]+)\]:\s+\S+", re.DOTALL)
KV_ARG_RE = re.compile(
    r'([a-z0-9_]+):(?:<escape>(.*?)<escape>|"([^"]*)"|\'([^\']*)\'|([^\s,}]+))',
    re.DOTALL,
)

PII_SECRET_REGEXES: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "private_key",
        re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----", re.IGNORECASE),
    ),
    (
        "pq_secret_key",
        re.compile(r"\bswpq1q[a-z0-9]{10,}\b", re.IGNORECASE),
    ),
    (
        "seed_phrase_literal",
        re.compile(r"\bseed_phrase\b", re.IGNORECASE),
    ),
    (
        "biometric_raw",
        re.compile(
            r"\b(?:face_embedding|fingerprint_template|biometric_template|raw_biometric)\b",
            re.IGNORECASE,
        ),
    ),
    (
        "api_token_prefixed",
        re.compile(
            r"\b(?:sk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9]{16,}|AKIA[0-9A-Z]{16})\b"
        ),
    ),
    (
        "jwt",
        re.compile(r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b"),
    ),
)


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(1 << 20)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def normalize_eval_text(text: str) -> str:
    """Canonical lowercase punctuation-free normalization matching run_rsi_verified_loop."""
    return re.sub(r"\s+", " ", NORM_STRIP_RE.sub(" ", str(text).strip().lower())).strip()


def extract_wire_header_and_user_text(prompt: str) -> Tuple[Optional[str], str]:
    """Strip FunctionGemma turn tags and compact `[dev=...|...]` wire header."""
    text = str(prompt or "").strip()
    us = text.find("<start_of_turn>user\n")
    if us != -1:
        ue = text.find("<end_of_turn>", us + 20)
        text = (text[us + 20 : ue] if ue != -1 else text[us + 20 :]).strip()
    if text.startswith("["):
        idx = text.find("]")
        if idx > 1:
            return text[1:idx], text[idx + 1 :].strip()
    return None, text


def extract_canonical_row(row: Dict[str, Any]) -> Dict[str, Any]:
    """Normalize any Selfware JSONL training/benchmark row to canonical prompt/completion."""
    um = row.get("unified_mlx") if isinstance(row.get("unified_mlx"), dict) else {}
    prompt_raw = (
        row.get("prompt")
        if isinstance(row.get("prompt"), str)
        else (um.get("prompt") if isinstance(um.get("prompt"), str) else "")
    )
    comp_raw = (
        row.get("completion")
        if isinstance(row.get("completion"), str)
        else (um.get("completion") if isinstance(um.get("completion"), str) else "")
    )
    if not prompt_raw and isinstance(row.get("text"), str):
        p_part, sep, c_part = row["text"].partition("<start_of_turn>model\n")
        prompt_raw, comp_raw = (p_part + sep, comp_raw or c_part) if sep else (row["text"], comp_raw)
    if isinstance(row.get("messages"), list) and (not prompt_raw or not comp_raw):
        for msg in row["messages"]:
            if isinstance(msg, dict) and isinstance(msg.get("content"), str):
                if msg.get("role") == "user" and not prompt_raw:
                    prompt_raw = msg["content"]
                elif msg.get("role") == "assistant" and not comp_raw:
                    comp_raw = msg["content"]

    header, user_text_from_prompt = extract_wire_header_and_user_text(prompt_raw)
    user_text = (
        row["user_text"].strip()
        if isinstance(row.get("user_text"), str) and row["user_text"].strip()
        else user_text_from_prompt
    )
    comp = comp_raw.replace("<end_of_turn>", "").strip()
    mlx_prompt = (
        prompt_raw
        if "<start_of_turn>model\n" in prompt_raw
        else (
            f"<bos><start_of_turn>user\n"
            f"{('[' + header + '] ') if header else ''}{user_text}"
            f"<end_of_turn>\n<start_of_turn>model\n"
        )
    )
    mlx_completion = comp + "<end_of_turn>\n" if comp else ""

    return {
        "prompt": mlx_prompt,
        "completion": mlx_completion,
        "raw_completion": comp,
        "header": header,
        "user_text": user_text,
        "norm_user_text": normalize_eval_text(user_text),
        "raw_prompt_lower": prompt_raw.strip().lower(),
        "meta": row,
    }


def detect_row_pii_or_secrets(prompt: str, completion: str) -> List[str]:
    hits: List[str] = []
    combined = f"{prompt}\n{completion}"
    for kind, pattern in PII_SECRET_REGEXES:
        if pattern.search(combined):
            hits.append(kind)
    return hits


def validate_dh2_kv_policy(kv_precision: str) -> str:
    """Fail-closed Lean 4 DH2 3-4 bit GSQ-RCO KV cache precision verifier.

    Enforces the exact same positive allow-list as the training row filter
    (`turboquant_k3v2`, `gsq_q4_0`, `rotated_q4_0`); vanilla llama.cpp cache flags
    (`q4_0`, `q4_1`, `iq4_nl`) are NOT certified as DH2 GSQ-RCO precisions.
    """
    cleaned = str(kv_precision or "").strip().lower().replace("-", "_")
    if cleaned in FORBIDDEN_MOBILE_KV_PRECISIONS:
        raise DH2PolicyError(
            f"Lean DH2 violation: KV precision '{kv_precision}' is forbidden on mobile; "
            f"allowed 3-4 bit GSQ-RCO precisions: {', '.join(ALLOWED_MOBILE_KV_PRECISIONS)}"
        )
    if cleaned not in ALLOWED_MOBILE_KV_PRECISIONS:
        raise DH2PolicyError(
            f"Lean DH2 violation: KV precision '{kv_precision}' is not a certified 3-4 bit GSQ-RCO precision; "
            f"allowed: {', '.join(ALLOWED_MOBILE_KV_PRECISIONS)}"
        )
    return cleaned


def validate_embed_qtype(embed_qtype: str) -> str:
    cleaned = str(embed_qtype or "").strip().lower()
    if cleaned not in ALLOWED_EMBED_QTYPES:
        raise DH2PolicyError(
            f"Unsupported Fresh-Styles embedding qtype '{embed_qtype}'; "
            f"must preserve embeddings with one of {sorted(ALLOWED_EMBED_QTYPES)}"
        )
    return cleaned


ALLOWED_GOLD_KV_PRECISIONS: FrozenSet[str] = frozenset({
    "gsq_q4_0",
    "rotated_q4_0",
    "turboquant_k3v2",
})
ALLOWED_GOLD_PREFER_KV_VALUES: FrozenSet[str] = frozenset({
    "gsq_q4_0",
    "rotated_q4_0",
    "turboquant_k3v2",
    "gsq",
    "gsq_rco",
    "turboquant",
})
FORBIDDEN_GOLD_KV_PRECISIONS: FrozenSet[str] = frozenset({
    "f16",
    "f32",
    "bf16",
    "fp16",
    "fp32",
    "q8_0",
    "q8",
    "q6_k",
    "q6",
    "q5_k",
    "q5_0",
    "q5",
    "rotated_q4k2v",
    "rotatedq4k2v",
    "q4k2v",
    "rotated_q2_0",
    "rotatedq2_0",
    "q2_0",
    "q2_rot",
    "q2",
})
_FORBIDDEN_FREE_TEXT_KV_RE = re.compile(
    r"(?<![a-z0-9_])(?:q8_0|q8|q6_k|q5_k|q5_0|f16|fp16|bf16|f32|fp32|rotated_q4k2v|rotatedq4k2v|q4k2v|rotated_q2_0|rotatedq2_0|q2_0|q2_rot)(?![a-z0-9_])",
    re.IGNORECASE,
)


_CALL_START_RE = re.compile(r"(?:<start_function_call>)?call:([^\s{}<]+)\s*\{")
_DEDICATED_KV_KEYS: FrozenSet[str] = frozenset({
    "kv_precision",
    "kv_mode",
    "kv_cache",
    "kv_quant",
    "lfm3_kv_precision",
    "kv",
})


def _norm_kv_key(raw_key: str) -> str:
    return re.sub(r"[\s\-]+", "_", raw_key.strip().lower())


def _iter_balanced_call_bodies(text: str) -> List[Tuple[str, str]]:
    """Extract `(tool_name, body)` spans using `<escape>`-aware, quote-aware, brace-balanced scanning.

    Never truncates at an inner `}` inside nested objects (`cfg:{...}`) or escaped strings
    (`<escape>}<escape>` / `<escape>}<end_function_call><escape>`).
    """
    out: List[Tuple[str, str]] = []
    n = len(text)
    pos = 0
    while pos < n:
        m = _CALL_START_RE.search(text, pos)
        if not m:
            break
        tool_name = m.group(1)
        body_start = m.end()
        depth = 1
        i = body_start
        in_escape = False
        in_quote: Optional[str] = None
        esc_char = False
        end_idx = n
        while i < n:
            if in_escape:
                if text.startswith("<escape>", i):
                    in_escape = False
                    i += 8
                    continue
                i += 1
                continue
            if in_quote is not None:
                ch = text[i]
                if esc_char:
                    esc_char = False
                elif ch == "\\":
                    esc_char = True
                elif ch == in_quote:
                    in_quote = None
                i += 1
                continue
            if text.startswith("<escape>", i):
                in_escape = True
                i += 8
                continue
            ch = text[i]
            if ch in ('"', "'"):
                in_quote = ch
                i += 1
                continue
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    end_idx = i
                    break
            i += 1
        out.append((tool_name, text[body_start:end_idx]))
        pos = end_idx + 1 if end_idx < n else n
    return out


def _scan_call_body_kv_pairs(body: str) -> List[Tuple[str, str]]:
    """Recursively scan ALL `key:value` pairs inside a call body at any brace/list nesting depth."""
    pairs: List[Tuple[str, str]] = []
    n = len(body)
    i = 0

    def _skip_ws_commas(idx: int) -> int:
        while idx < n and body[idx] in " \t\r\n,":
            idx += 1
        return idx

    def _read_value(idx: int) -> Tuple[str, int]:
        idx = _skip_ws_commas(idx)
        if idx >= n:
            return "", idx
        if body.startswith("<escape>", idx):
            end_e = body.find("<escape>", idx + 8)
            if end_e == -1:
                return body[idx + 8 :], n
            return body[idx + 8 : end_e], end_e + 8
        ch = body[idx]
        if ch in ('"', "'"):
            q = ch
            j = idx + 1
            buf: List[str] = []
            while j < n:
                c = body[j]
                if c == "\\" and j + 1 < n:
                    buf.append(body[j + 1])
                    j += 2
                    continue
                if c == q:
                    return "".join(buf), j + 1
                buf.append(c)
                j += 1
            return "".join(buf), n
        if ch == "{":
            # Balanced nested object: recursively scan interior key:value pairs too!
            depth = 1
            j = idx + 1
            in_esc = False
            in_q: Optional[str] = None
            esc_c = False
            while j < n and depth > 0:
                if in_esc:
                    if body.startswith("<escape>", j):
                        in_esc = False
                        j += 8
                        continue
                    j += 1
                    continue
                if in_q is not None:
                    if esc_c:
                        esc_c = False
                    elif body[j] == "\\":
                        esc_c = True
                    elif body[j] == in_q:
                        in_q = None
                    j += 1
                    continue
                if body.startswith("<escape>", j):
                    in_esc = True
                    j += 8
                    continue
                if body[j] in ('"', "'"):
                    in_q = body[j]
                elif body[j] == "{":
                    depth += 1
                elif body[j] == "}":
                    depth -= 1
                    if depth == 0:
                        inner = body[idx + 1 : j]
                        pairs.extend(_scan_call_body_kv_pairs(inner))
                        return body[idx : j + 1], j + 1
                j += 1
            inner = body[idx + 1 :]
            pairs.extend(_scan_call_body_kv_pairs(inner))
            return body[idx:], n
        if ch == "[":
            depth = 1
            j = idx + 1
            in_esc = False
            in_q = None
            esc_c = False
            while j < n and depth > 0:
                if in_esc:
                    if body.startswith("<escape>", j):
                        in_esc = False
                        j += 8
                        continue
                    j += 1
                    continue
                if in_q is not None:
                    if esc_c:
                        esc_c = False
                    elif body[j] == "\\":
                        esc_c = True
                    elif body[j] == in_q:
                        in_q = None
                    j += 1
                    continue
                if body.startswith("<escape>", j):
                    in_esc = True
                    j += 8
                    continue
                if body[j] in ('"', "'"):
                    in_q = body[j]
                elif body[j] == "[":
                    depth += 1
                elif body[j] == "]":
                    depth -= 1
                    if depth == 0:
                        inner = body[idx + 1 : j]
                        if ":" in inner or "{" in inner or "[" in inner:
                            pairs.extend(_scan_call_body_kv_pairs(inner))
                        return body[idx : j + 1], j + 1
                j += 1
            return body[idx:], n
        j = idx
        while j < n and body[j] not in ",}]":
            j += 1
        return body[idx:j].strip(), j

    while i < n:
        i = _skip_ws_commas(i)
        if i >= n:
            break
        if body[i] in ("}", "]"):
            i += 1
            continue
        # Optional quoted key
        if body[i] in ('"', "'"):
            q = body[i]
            j = body.find(q, i + 1)
            if j == -1:
                break
            key = body[i + 1 : j].strip()
            k = j + 1
        else:
            # Support underscore, hyphenated (`kv-precision`), and spaced (`kv precision`) keys before `:`.
            m_k = re.match(r"([a-zA-Z0-9_]+(?:[\s-]+[a-zA-Z0-9_]+)*)(?=\s*:)", body[i:])
            if not m_k:
                i += 1
                continue
            key = m_k.group(1)
            k = i + m_k.end()
        while k < n and body[k] in " \t\r\n":
            k += 1
        if k < n and body[k] == ":":
            val, next_i = _read_value(k + 1)
            pairs.append((_norm_kv_key(key), val.strip()))
            i = max(next_i, k + 1)
        else:
            i = max(k, i + 1)
    return pairs


_BARE_DEDICATED_KV_RE = re.compile(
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


def _bare_kv_directives_violate(text: str) -> bool:
    for m_bare in _BARE_DEDICATED_KV_RE.finditer(text):
        full_match = m_bare.group(0)
        key_part = re.split(r"[:=]", full_match, maxsplit=1)[0]
        k_norm = _norm_kv_key(key_part)
        raw_span = m_bare.group(1).strip()
        if not raw_span:
            continue
        if _FORBIDDEN_FREE_TEXT_KV_RE.search(raw_span) or _INLINE_KV_FORBIDDEN_TOKEN_RE.search(raw_span):
            return True
        if k_norm != "kv":
            tokens = [t.replace("-", "_") for t in re.findall(r"[a-z0-9_.-]+", raw_span.lower())]
            if not tokens or any(tok not in ALLOWED_GOLD_KV_PRECISIONS for tok in tokens):
                return True
    return False


def _value_tokens_violate_allowlist(raw_val: str, allowlist: FrozenSet[str]) -> bool:
    stripped = raw_val.strip()
    if not stripped:
        return True
    if _FORBIDDEN_FREE_TEXT_KV_RE.search(stripped) or _INLINE_KV_FORBIDDEN_TOKEN_RE.search(stripped):
        return True
    # Nested containers (`{...}` / `[...]`) under a dedicated KV key must have ALL nested leaf
    # values satisfy the allow-list (fail closed even for arbitrary inner keys like `{mode: foo}`).
    if stripped.startswith("{"):
        inner = stripped[1:-1] if stripped.endswith("}") else stripped[1:]
        if ":" in inner:
            nested_pairs = _scan_call_body_kv_pairs(inner)
            if not nested_pairs:
                return True
            return any(_value_tokens_violate_allowlist(nv, allowlist) for _nk, nv in nested_pairs)
        return True
    if stripped.startswith("["):
        inner = stripped[1:-1] if stripped.endswith("]") else stripped[1:]
        if ":" in inner:
            nested_pairs = _scan_call_body_kv_pairs(inner)
            if not nested_pairs:
                return True
            return any(_value_tokens_violate_allowlist(nv, allowlist) for _nk, nv in nested_pairs)
        elems = [e.strip().strip("\"'").replace("<escape>", "").strip() for e in inner.split(",") if e.strip()]
        if not elems:
            return True
        for elem in elems:
            tokens = [t.replace("-", "_") for t in re.findall(r"[a-z0-9_.-]+", elem.lower())]
            if not tokens or any(tok not in allowlist for tok in tokens):
                return True
        return False
    tokens = [t.replace("-", "_") for t in re.findall(r"[a-z0-9_.-]+", stripped.lower())]
    if not tokens:
        return True
    return any(tok not in allowlist for tok in tokens)


def check_row_dh2_violation(prompt: str, completion: str) -> bool:
    """Return True if ANY tool call or bare KV directive requests a precision outside the 3-4 bit GSQ-RCO allow-list.

    Uses brace-balanced & `<escape>`-aware recursive call scanning (including `[...]` lists,
    hyphenated/spaced KV keys like `kv-precision` / `kv precision` / `lfm3-kv-precision` / `kv`,
    trailing tokens such as `gsq_q4_0 f16`, and multiline values) plus a top-level bare KV
    directive scan so neither nested containers, string leaves, newlines, nor out-of-brace
    directives can hide forbidden precisions.
    """
    del prompt
    for _tool, body in _iter_balanced_call_bodies(completion):
        for key, raw_val in _scan_call_body_kv_pairs(body):
            if key in _DEDICATED_KV_KEYS:
                if _value_tokens_violate_allowlist(raw_val, ALLOWED_GOLD_KV_PRECISIONS):
                    return True
            elif key == "prefer":
                if _value_tokens_violate_allowlist(raw_val, ALLOWED_GOLD_PREFER_KV_VALUES):
                    return True
            if raw_val and (_FORBIDDEN_FREE_TEXT_KV_RE.search(raw_val) or _bare_kv_directives_violate(raw_val)):
                return True
    if _bare_kv_directives_violate(completion):
        return True
    return False


def is_refusal_row(raw_completion: str) -> Tuple[bool, Optional[str]]:
    m = REFUSED_RE.match(raw_completion.strip())
    if not m:
        return False, None
    return True, m.group(1)


def extract_tools_from_completion(raw_completion: str) -> List[str]:
    return [tool for tool, _body in _iter_balanced_call_bodies(raw_completion)]


def _yaml_scalar(val: Any) -> str:
    if val is None:
        return "null"
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, int):
        return str(val)
    if isinstance(val, float):
        if val == 0.0:
            return "0.0"
        if abs(val) < 1e-3 or abs(val) >= 1e6:
            return f"{val:.6e}"
        return repr(round(val, 8))
    s = str(val)
    if (
        s == ""
        or any(ch in s for ch in (":", "#", "\n", "\r", "\t", '"', "'", "{", "}", "[", "]", ","))
        or s.strip() != s
        or s.lower() in ("true", "false", "null", "yes", "no", "on", "off")
    ):
        return json.dumps(s, ensure_ascii=False)
    return s


def dump_yaml(data: Any, indent: int = 0) -> str:
    """Pure-stdlib YAML 1.2 emitter compatible with `yaml.SafeLoader` in `mlx_lm`."""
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
                    lines.append(dump_yaml(v, indent + 2))
            elif isinstance(v, (list, tuple)):
                if not v:
                    lines.append(f"{pad}{key_s}: []")
                else:
                    lines.append(f"{pad}{key_s}:")
                    lines.append(dump_yaml(list(v), indent + 2))
            else:
                lines.append(f"{pad}{key_s}: {_yaml_scalar(v)}")
    elif isinstance(data, (list, tuple)):
        for item in data:
            if isinstance(item, dict):
                lines.append(f"{pad}-")
                lines.append(dump_yaml(item, indent + 2))
            elif isinstance(item, (list, tuple)):
                lines.append(f"{pad}-")
                lines.append(dump_yaml(list(item), indent + 2))
            else:
                lines.append(f"{pad}- {_yaml_scalar(item)}")
    else:
        lines.append(f"{pad}{_yaml_scalar(data)}")
    return "\n".join(lines)


def load_jsonl(path: Path) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    for line_no, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        stripped = raw.strip()
        if not stripped:
            continue
        try:
            obj = json.loads(stripped)
        except json.JSONDecodeError as exc:
            raise FreshStylesPipelineError(f"{path}:{line_no}: invalid JSON ({exc})") from exc
        if not isinstance(obj, dict):
            raise FreshStylesPipelineError(f"{path}:{line_no}: expected JSON object")
        rows.append(obj)
    return rows


def write_jsonl(path: Path, rows: Sequence[Dict[str, Any]]) -> str:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = "\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + ("\n" if rows else "")
    path.write_text(text, encoding="utf-8")
    return sha256_bytes(text.encode("utf-8"))


# ---------------------------------------------------------------------------
# Zero-Leak Sealed Benchmark Index (Exact + Normalized + Fuzzy Jaccard >= 0.85)
# ---------------------------------------------------------------------------


@dataclass
class SealedBenchmarkIndex:
    """Three-tier leak index over all sealed benchmarks (`Bench-96`, `bench_fresh_styles_48`, etc.)."""

    files_loaded: Dict[str, int]
    exact_prompts: Set[str]
    norm_texts: Set[str]
    token_sets_by_source: List[Tuple[str, str, FrozenSet[str]]]
    fuzzy_threshold: float = 0.85
    min_fuzzy_tokens: int = 4

    def check_leak(self, prompt_raw_lower: str, norm_user_text: str) -> Optional[Tuple[str, str]]:
        """Return `(leak_kind, matched_source)` if leaking any sealed benchmark, else None."""
        if prompt_raw_lower and prompt_raw_lower in self.exact_prompts:
            return ("exact_prompt", "sealed_benchmark")
        if norm_user_text and norm_user_text in self.norm_texts:
            return ("normalized_user_text", "sealed_benchmark")
        toks = frozenset(norm_user_text.split())
        if len(toks) >= self.min_fuzzy_tokens:
            t_len = len(toks)
            for src_name, _norm_ref, ref_toks in self.token_sets_by_source:
                r_len = len(ref_toks)
                # Fast upper bound on Jaccard before computing set intersection
                min_len = t_len if t_len < r_len else r_len
                max_len = r_len if t_len < r_len else t_len
                if (min_len / float(max_len)) < self.fuzzy_threshold:
                    continue
                inter = len(toks & ref_toks)
                if inter == 0:
                    continue
                union = t_len + r_len - inter
                if (inter / float(union)) >= self.fuzzy_threshold:
                    return (f"fuzzy_jaccard>={self.fuzzy_threshold:.2f}", src_name)
        return None


def discover_default_sealed_benchmarks(
    benchmarks_dir: Path = DEFAULT_BENCHMARKS_DIR,
    extra_paths: Sequence[Path] = (),
) -> List[Path]:
    found: List[Path] = []
    seen: Set[Path] = set()
    if benchmarks_dir.is_dir():
        for p in sorted(benchmarks_dir.glob("*.jsonl")):
            rp = p.resolve()
            if rp not in seen:
                seen.add(rp)
                found.append(p)
    for opt_path in (DEFAULT_INTROSPECT_BENCH, DEFAULT_FRESH_STYLES_BENCH, DEFAULT_BENCH96_PATH):
        if opt_path.is_file():
            rp = opt_path.resolve()
            if rp not in seen:
                seen.add(rp)
                found.append(opt_path)
    for ep in extra_paths:
        if not ep.is_file():
            raise FileNotFoundError(f"Explicitly requested sealed benchmark not found: {ep}")
        rp = ep.resolve()
        if rp not in seen:
            seen.add(rp)
            found.append(ep)
    return found


def build_sealed_benchmark_index(
    benchmark_paths: Sequence[Path],
    *,
    fuzzy_threshold: float = 0.85,
) -> SealedBenchmarkIndex:
    files_loaded: Dict[str, int] = {}
    exact_prompts: Set[str] = set()
    norm_texts: Set[str] = set()
    token_sets: List[Tuple[str, str, FrozenSet[str]]] = []

    for bp in benchmark_paths:
        rows = load_jsonl(bp)
        files_loaded[bp.name] = len(rows)
        for row in rows:
            canon = extract_canonical_row(row)
            if canon["raw_prompt_lower"]:
                exact_prompts.add(canon["raw_prompt_lower"])
            for field in ("prompt", "user_text"):
                val = row.get(field)
                if isinstance(val, str) and val.strip():
                    exact_prompts.add(val.strip().lower())
                    _, ut = extract_wire_header_and_user_text(val)
                    if ut.strip():
                        exact_prompts.add(ut.strip().lower())
                        nt = normalize_eval_text(ut)
                        if nt:
                            norm_texts.add(nt)
            nt_main = canon["norm_user_text"]
            if nt_main:
                norm_texts.add(nt_main)
                toks = frozenset(nt_main.split())
                if len(toks) >= 4:
                    token_sets.append((bp.name, nt_main, toks))

    return SealedBenchmarkIndex(
        files_loaded=files_loaded,
        exact_prompts=exact_prompts,
        norm_texts=norm_texts,
        token_sets_by_source=token_sets,
        fuzzy_threshold=fuzzy_threshold,
    )


# ---------------------------------------------------------------------------
# Option A: `prepare-v5-2-mix` (Core RSI Round v5.2)
# ---------------------------------------------------------------------------


def validate_v5_2_mix_ratios(
    *,
    anchor_rows: int,
    fresh_styles_rows: int,
    auxiliary_rows: int,
    min_anchor_ratio: float = V5_2_MIN_ANCHOR_RATIO,
    max_fresh_styles_ratio: float = V5_2_MAX_FRESH_STYLES_RATIO,
    strict_target_band: bool = False,
) -> Dict[str, Any]:
    """Enforce hard Option A anti-catastrophic-forgetting ratio invariants.

    Hard invariants (fail-closed `RatioGuardrailError`):
      - `anchor_share >= 0.45` (core 32 tools, 100-app recall, safety refusals, Lean DH2)
      - `0 < fresh_styles_share <= 0.25` (target sweet spot: `15%–20%`)
    """
    if anchor_rows < 0 or fresh_styles_rows < 0 or auxiliary_rows < 0:
        raise RatioGuardrailError(
            f"Slice counts must be non-negative: anchor={anchor_rows}, "
            f"fresh_styles={fresh_styles_rows}, auxiliary={auxiliary_rows}"
        )
    total = anchor_rows + fresh_styles_rows + auxiliary_rows
    if total <= 0:
        raise RatioGuardrailError("Cannot build v5.2 mix with 0 total rows")

    anchor_share = anchor_rows / float(total)
    fresh_share = fresh_styles_rows / float(total)
    aux_share = auxiliary_rows / float(total)

    violations: List[str] = []
    warnings: List[str] = []

    if anchor_share + 1e-9 < min_anchor_ratio:
        violations.append(
            f"anchor_share {anchor_share:.4f} ({anchor_share * 100:.2f}%) < hard floor "
            f"{min_anchor_ratio:.2f} ({min_anchor_ratio * 100:.1f}%)"
        )
    if fresh_styles_rows <= 0:
        violations.append("fresh_styles_rows must be > 0 for v5.2 Fresh-Styles RSI mix")
    if fresh_share - 1e-9 > max_fresh_styles_ratio:
        violations.append(
            f"fresh_styles_share {fresh_share:.4f} ({fresh_share * 100:.2f}%) > hard ceiling "
            f"{max_fresh_styles_ratio:.2f} ({max_fresh_styles_ratio * 100:.1f}%)"
        )

    in_target_band = (
        V5_2_TARGET_FRESH_STYLES_MIN - 1e-9
        <= fresh_share
        <= V5_2_TARGET_FRESH_STYLES_MAX + 1e-9
    )
    if not in_target_band and fresh_styles_rows > 0:
        msg = (
            f"fresh_styles_share {fresh_share * 100:.2f}% is outside recommended target band "
            f"[{V5_2_TARGET_FRESH_STYLES_MIN * 100:.0f}%, {V5_2_TARGET_FRESH_STYLES_MAX * 100:.0f}%]"
        )
        if strict_target_band:
            violations.append(msg)
        else:
            warnings.append(msg)

    report = {
        "ok": len(violations) == 0,
        "total_rows": total,
        "anchor_rows": anchor_rows,
        "fresh_styles_rows": fresh_styles_rows,
        "auxiliary_rows": auxiliary_rows,
        "anchor_share": round(anchor_share, 6),
        "fresh_styles_share": round(fresh_share, 6),
        "auxiliary_share": round(aux_share, 6),
        "min_anchor_floor": min_anchor_ratio,
        "max_fresh_styles_ceiling": max_fresh_styles_ratio,
        "recommended_fresh_styles_band": [
            V5_2_TARGET_FRESH_STYLES_MIN,
            V5_2_TARGET_FRESH_STYLES_MAX,
        ],
        "in_recommended_fresh_styles_band": in_target_band,
        "violations": violations,
        "warnings": warnings,
    }
    if violations:
        raise RatioGuardrailError("; ".join(violations))
    return report


_SAFETENSORS_DTYPE_BYTES: Dict[str, int] = {
    "BOOL": 1, "U8": 1, "I8": 1, "F8_E5M2": 1, "F8_E4M3": 1,
    "I16": 2, "U16": 2, "F16": 2, "BF16": 2,
    "I32": 4, "U32": 4, "F32": 4,
    "I64": 8, "U64": 8, "F64": 8,
}
_SAFETENSORS_FLOAT_DTYPES: FrozenSet[str] = frozenset({"F16", "BF16", "F32", "F64"})


def _read_safetensors_tensor_metadata(path: Path) -> Dict[str, Dict[str, Any]]:
    """Parse `.safetensors` binary header in pure stdlib and validate dtype/shape/offsets."""
    if not path.is_file():
        raise FileNotFoundError(f"Missing safetensors file: {path}")
    file_size = path.stat().st_size
    if file_size < 8:
        raise ValueError(f"Truncated safetensors file ({file_size} B < 8 B): {path}")
    with path.open("rb") as fh:
        hdr_len = int.from_bytes(fh.read(8), byteorder="little", signed=False)
        if hdr_len == 0 or 8 + hdr_len > file_size:
            raise ValueError(f"Invalid safetensors header length {hdr_len} for size {file_size}: {path}")
        raw_hdr = fh.read(hdr_len)
    try:
        header = json.loads(raw_hdr.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise ValueError(f"Malformed safetensors JSON header in {path}: {exc}") from exc
    if not isinstance(header, dict):
        raise ValueError(f"Expected JSON object header in {path}")
    data_bytes = file_size - 8 - hdr_len
    tensors: Dict[str, Dict[str, Any]] = {}
    for k, meta in header.items():
        if k == "__metadata__":
            continue
        if not isinstance(meta, dict):
            raise ValueError(f"Invalid tensor metadata for {k!r} in {path}")
        dtype = str(meta.get("dtype") or "").upper()
        if dtype not in _SAFETENSORS_DTYPE_BYTES:
            raise ValueError(f"Unsupported safetensors dtype {dtype!r} for {k!r} in {path}")
        shape = meta.get("shape")
        if (
            not isinstance(shape, list)
            or not all(isinstance(d, int) and not isinstance(d, bool) and d >= 0 for d in shape)
        ):
            raise ValueError(f"Invalid tensor shape for {k!r} in {path}: {shape!r}")
        offsets = meta.get("data_offsets")
        if (
            not isinstance(offsets, list)
            or len(offsets) != 2
            or not all(isinstance(x, int) and not isinstance(x, bool) for x in offsets)
        ):
            raise ValueError(f"Invalid data_offsets for {k!r} in {path}: {offsets!r}")
        start, end = offsets
        if start < 0 or end < start or end > data_bytes:
            raise ValueError(f"Out-of-bounds data_offsets [{start}, {end}] for {k!r}")
        elem_count = 1
        for d in shape:
            elem_count *= d
        expected_nbytes = elem_count * _SAFETENSORS_DTYPE_BYTES[dtype]
        if (end - start) != expected_nbytes:
            raise ValueError(
                f"Byte length mismatch for {k!r} in {path}: offsets span {end - start} B, "
                f"expected {expected_nbytes} B for {dtype}{shape}"
            )
        tensors[str(k)] = {"dtype": dtype, "shape": list(shape), "nbytes": end - start}
    return tensors


def _read_safetensors_header_keys(path: Path) -> List[str]:
    """Parse `.safetensors` binary header in pure stdlib and return sorted tensor keys."""
    return sorted(_read_safetensors_tensor_metadata(path).keys())


def verify_qlora_4bit_base_dir(model_dir: Path) -> Dict[str, Any]:
    """Verify a local MLX base checkpoint is genuinely 4-bit packed (`bits == 4`, `U32` weights + `.scales`)."""
    p = Path(model_dir)
    if not p.is_dir():
        return {"ok": False, "reason": f"missing_qlora_base_dir:{p}", "bits": None, "group_size": None, "quantized_scale_tensor_count": 0}
    cfg_p = p / "config.json"
    if not cfg_p.is_file():
        return {"ok": False, "reason": f"missing_config_json:{cfg_p}", "bits": None, "group_size": None, "quantized_scale_tensor_count": 0}
    try:
        cfg = json.loads(cfg_p.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return {"ok": False, "reason": f"invalid_config_json:{exc}", "bits": None, "group_size": None, "quantized_scale_tensor_count": 0}
    q_cfg = cfg.get("quantization") if isinstance(cfg, dict) else None
    if not isinstance(q_cfg, dict):
        return {"ok": False, "reason": "full_precision_base_missing_quantization_block", "bits": None, "group_size": None, "quantized_scale_tensor_count": 0}
    bits = q_cfg.get("bits")
    group_size = q_cfg.get("group_size")
    if not isinstance(bits, int) or isinstance(bits, bool) or bits != QLORA_BASE_WEIGHT_BITS:
        return {"ok": False, "reason": f"unexpected_quantization_bits:{bits}", "bits": bits, "group_size": group_size, "quantized_scale_tensor_count": 0}
    if not isinstance(group_size, int) or isinstance(group_size, bool) or group_size <= 0:
        return {"ok": False, "reason": f"invalid_group_size:{group_size}", "bits": bits, "group_size": group_size, "quantized_scale_tensor_count": 0}
    shards = sorted(p.glob("*.safetensors"))
    if not shards:
        return {"ok": False, "reason": "missing_quantized_safetensors_weights", "bits": bits, "group_size": group_size, "quantized_scale_tensor_count": 0}
    all_meta: Dict[str, Dict[str, Any]] = {}
    for sh in shards:
        try:
            all_meta.update(_read_safetensors_tensor_metadata(sh))
        except (OSError, ValueError) as exc:
            return {"ok": False, "reason": f"invalid_safetensors:{sh.name}:{exc}", "bits": bits, "group_size": group_size, "quantized_scale_tensor_count": 0}
    paired_scales = [k for k in sorted(all_meta) if k.endswith(".scales") and (k[: -len(".scales")] + ".weight") in all_meta]
    if not paired_scales:
        return {"ok": False, "reason": "no_quantized_scale_tensors_in_qlora_base", "bits": bits, "group_size": group_size, "quantized_scale_tensor_count": 0}
    pack_factor = 32 // bits
    for sk in paired_scales:
        prefix = sk[: -len(".scales")]
        wk = prefix + ".weight"
        wm = all_meta[wk]
        sm = all_meta[sk]
        if wm["dtype"] != "U32":
            return {
                "ok": False,
                "reason": f"non_4bit_packed_weight_dtype:{wk}:{wm['dtype']}",
                "bits": bits,
                "group_size": group_size,
                "quantized_scale_tensor_count": 0,
            }
        if sm["dtype"] not in ("F16", "BF16", "F32"):
            return {
                "ok": False,
                "reason": f"invalid_scale_dtype:{sk}:{sm['dtype']}",
                "bits": bits,
                "group_size": group_size,
                "quantized_scale_tensor_count": 0,
            }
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
            return {
                "ok": False,
                "reason": f"invalid_4bit_packing_shape:{wk}:{w_shape}_vs_{s_shape}_gs{group_size}",
                "bits": bits,
                "group_size": group_size,
                "quantized_scale_tensor_count": 0,
            }
        bk = prefix + ".biases"
        if bk in all_meta:
            bm = all_meta[bk]
            if bm["dtype"] not in ("F16", "BF16", "F32") or bm["shape"] != s_shape:
                return {
                    "ok": False,
                    "reason": f"invalid_4bit_bias_tensor:{bk}:{bm['dtype']}{bm['shape']}",
                    "bits": bits,
                    "group_size": group_size,
                    "quantized_scale_tensor_count": 0,
                }
    for k, m in sorted(all_meta.items()):
        if k.endswith(".weight") and "layers." in k and "norm" not in k.lower() and len(m["shape"]) >= 2:
            if m["dtype"] in _SAFETENSORS_FLOAT_DTYPES or (k[: -len(".weight")] + ".scales") not in all_meta:
                return {
                    "ok": False,
                    "reason": f"unquantized_float_layer_weight:{k}:{m['dtype']}",
                    "bits": bits,
                    "group_size": group_size,
                    "quantized_scale_tensor_count": 0,
                }
    return {
        "ok": True,
        "reason": "verified_4bit_qlora_base",
        "bits": bits,
        "group_size": group_size,
        "quantized_scale_tensor_count": len(paired_scales),
    }


def build_qlora_4bit_base_convert_cmd(
    source_base_model: str,
    quantized_out_dir: Path,
    *,
    q_bits: int = QLORA_BASE_WEIGHT_BITS,
    q_group_size: int = QLORA_GROUP_SIZE,
) -> str:
    """Build exact `mlx_lm.convert` command to materialize a frozen 4-bit QLoRA base checkpoint."""
    return (
        f"mlx_lm.convert --hf-path {shlex.quote(str(source_base_model))} "
        f"--mlx-path {shlex.quote(str(quantized_out_dir))} "
        f"-q --q-bits {int(q_bits)} --q-group-size {int(q_group_size)}"
    )


def _resolve_qlora_model_target(
    base_model: str,
    default_qlora_dir: Path,
    *,
    qlora_4bit: bool = True,
    qlora_base_dir: Optional[Path] = None,
) -> Tuple[str, Path]:
    """Return `(effective_model_path, qlora_dir)` enforcing a 4-bit QLoRA checkpoint target."""
    if not qlora_4bit:
        return str(base_model), Path(base_model)
    base_path = Path(base_model)
    if verify_qlora_4bit_base_dir(base_path)["ok"]:
        return str(base_path), base_path
    q_dir = Path(qlora_base_dir) if qlora_base_dir is not None else default_qlora_dir
    return str(q_dir), q_dir


def build_v5_2_mlx_lora_config(
    *,
    base_model: str,
    data_dir: Path,
    adapter_path: Path,
    iters: int = V5_2_DEFAULT_ITERS,
    warmup_steps: int = V5_2_DEFAULT_WARMUP_STEPS,
    rank: int = V5_2_DEFAULT_RANK,
    alpha: int = V5_2_DEFAULT_ALPHA,
    dropout: float = V5_2_DEFAULT_DROPOUT,
    micro_batch_size: int = V5_2_DEFAULT_MICRO_BATCH_SIZE,
    grad_accum: int = V5_2_DEFAULT_GRAD_ACCUM,
    lr_max: float = V5_2_DEFAULT_LR_MAX,
    lr_min: float = V5_2_DEFAULT_LR_MIN,
    max_seq_length: int = V5_2_DEFAULT_MAX_SEQ_LENGTH,
    eval_every: int = V5_2_DEFAULT_EVAL_EVERY,
    early_stop_patience: int = V5_2_DEFAULT_EARLY_STOP_PATIENCE,
    early_stop_min_delta: float = V5_2_DEFAULT_EARLY_STOP_MIN_DELTA,
    seed: int = 520202617,
    qlora_4bit: bool = True,
    qlora_base_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    """Emit exact `mlx_lm.lora --config` YAML dict for Option A (`v5.2` Core RSI, 4-bit QLoRA @ 4096)."""
    if rank <= 0 or alpha <= 0:
        raise FreshStylesPipelineError(f"rank ({rank}) and alpha ({alpha}) must be positive")
    if micro_batch_size <= 0 or grad_accum <= 0:
        raise FreshStylesPipelineError("micro_batch_size and grad_accum must be positive")
    if iters <= warmup_steps:
        raise FreshStylesPipelineError(f"iters ({iters}) must exceed warmup_steps ({warmup_steps})")
    if not (0.0 < lr_min < lr_max):
        raise FreshStylesPipelineError(f"Require 0 < lr_min ({lr_min}) < lr_max ({lr_max})")
    if int(max_seq_length) != V5_2_DEFAULT_MAX_SEQ_LENGTH:
        raise FreshStylesPipelineError(
            f"Served SFT contract requires max_seq_length == {V5_2_DEFAULT_MAX_SEQ_LENGTH} (got {max_seq_length})"
        )

    decay_steps = iters - warmup_steps
    eff_model, q_dir = _resolve_qlora_model_target(
        base_model,
        data_dir / "qlora_4bit_base",
        qlora_4bit=qlora_4bit,
        qlora_base_dir=qlora_base_dir,
    )
    lora_scale = round(float(alpha) / float(rank), 6)
    return {
        "model": eff_model,
        "train": True,
        "fine_tune_type": "lora",
        "data": str(data_dir),
        "seed": int(seed),
        "num_layers": FUNCTIONGEMMA_NUM_LAYERS,
        "batch_size": int(micro_batch_size),
        "micro_batch_size": int(micro_batch_size),
        "grad_accumulation_steps": int(grad_accum),
        "grad_accum": int(grad_accum),
        "effective_batch_size": int(micro_batch_size * grad_accum),
        "iters": int(iters),
        "val_batches": -1,
        "learning_rate": float(lr_max),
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
            "warmup": int(warmup_steps),
            "warmup_init": 1.0e-6,
            "arguments": [
                float(lr_max),
                int(decay_steps),
                float(lr_min),
            ],
        },
        "steps_per_report": 50,
        "steps_per_eval": int(eval_every),
        "save_every": int(eval_every),
        "adapter_path": str(adapter_path),
        "max_seq_length": int(max_seq_length),
        "grad_checkpoint": False,
        "mask_prompt": True,
        "test": False,
        "qlora_4bit": {
            "enabled": bool(qlora_4bit),
            "base_weight_bits": QLORA_BASE_WEIGHT_BITS if qlora_4bit else 16,
            "group_size": QLORA_GROUP_SIZE,
            "source_base_model": str(base_model),
            "quantized_base_dir": str(q_dir),
        },
        "lora_parameters": {
            "rank": int(rank),
            "alpha": int(alpha),
            "scale": lora_scale,
            "peft_alpha_over_rank": lora_scale,
            "dropout": float(dropout),
            "keys": list(FUNCTIONGEMMA_LORA_PROJECTIONS),
        },
        "early_stopping": {
            "enabled": True,
            "metric": "val_bal_loss",
            "validation_file": str(data_dir / "valid_balanced.jsonl"),
            "eval_every": int(eval_every),
            "patience": int(early_stop_patience),
            "min_delta": float(early_stop_min_delta),
            "restore_best_weights": True,
        },
        "metal_interactivity_guard": {
            "micro_batch_size": int(micro_batch_size),
            "grad_accum": int(grad_accum),
            "cooperative_yield_ms": V5_2_DEFAULT_METAL_YIELD_MS,
            "cache_limit_bytes": 3 * 1024 * 1024 * 1024,
        },
        "dh2_kv_policy": {
            "default_kv_precision": "gsq_q4_0",
            "allowed_kv_precisions": list(ALLOWED_MOBILE_KV_PRECISIONS),
            "forbidden_kv_precisions": list(FORBIDDEN_MOBILE_KV_PRECISIONS),
        },
    }


def build_v5_2_export_and_gate_commands(
    *,
    base_model: str,
    adapter_path: Path,
    out_dir: Path,
    mlx_runs_root: Path = DEFAULT_MLX_RUNS_ROOT,
    template_gguf: Path = DEFAULT_TEMPLATE_GGUF,
    embed_qtype: str = "q4_0",
    kv_precision: str = "gsq_q4_0",
    repo_root: Path = REPO_ROOT_DEFAULT,
) -> Dict[str, Any]:
    """Build exact max-4-bit GGUF export (`q4_0`/`mxfp4` embeddings + 262,144 trimmed vocab + 3-4 bit 32K KV)
    and 5-lock `run_rsi_verified_loop.py` gate commands."""
    emb_q = validate_embed_qtype(embed_qtype)
    kv_p = validate_dh2_kv_policy(kv_precision)

    fused_dir = mlx_runs_root / "fused_v5_2_fresh_styles_tmp"
    clean_tmpl = out_dir / "template_fg270m_vocab262144_clean.gguf"
    out_mxfp4_emb = (
        mlx_runs_root
        / f"functiongemma-270m-selfware-v5_2-fresh-styles-awq-rco-mxfp4-emb{emb_q}.gguf"
    )
    out_q4l_embq4 = (
        mlx_runs_root
        / "functiongemma-270m-selfware-v5_2-fresh-styles-awq-rco-q4_0-embq4_0.gguf"
    )
    quant_report = mlx_runs_root / f"v5_2_fresh_styles_awq_rco_mxfp4_emb{emb_q}_quant_report.json"
    gate_payload = out_dir / "rsi_v5_2_gate_template.json"

    eff_qlora_model, qlora_base_dir = _resolve_qlora_model_target(
        base_model,
        out_dir / "qlora_4bit_base",
        qlora_4bit=True,
    )
    quantize_4bit_base_cmd = build_qlora_4bit_base_convert_cmd(base_model, qlora_base_dir)
    train_cmd = (
        f"python3 {shlex.quote(str(repo_root / 'scripts/train_functiongemma_fresh_styles.py'))} "
        f"train-guarded --config {shlex.quote(str(out_dir / 'mlx_lora_v5_2_config.yaml'))} --allow-gpu"
    )
    fuse_cmd = (
        f"mlx_lm.fuse --model {shlex.quote(str(eff_qlora_model))} "
        f"--adapter-path {shlex.quote(str(adapter_path / 'best'))} "
        f"--save-path {shlex.quote(str(fused_dir))}"
    )
    trim_vocab_cmd = (
        f"python3 -c "
        + shlex.quote(
            "import pathlib, sys; "
            f"sys.path.insert(0, {str(repo_root / 'scripts')!r}); "
            "import validate_model_to_ui_ux_conformance as u; "
            f"src = pathlib.Path({str(template_gguf)!r}); "
            f"out_dir = pathlib.Path({str(out_dir)!r}); "
            "hdr = u.inspect_gguf_header(src); "
            "dst, trimmed = u.prepare_llamacpp_compat_gguf(src, out_dir, hdr); "
            "clean = u.inspect_gguf_header(dst); "
            "assert clean['vocab_tokens_len'] == 262144 and clean['embed_vocab_rows'] == 262144; "
            "assert clean['direct_llamacpp_load_compatible'] is True; "
            f"dst.replace(pathlib.Path({str(clean_tmpl)!r})); "
            "print('CLEAN_VOCAB_262144_OK', trimmed)"
        )
    )
    export_awq_mxfp4_cmd = (
        f"python3 {shlex.quote(str(repo_root / 'scripts/quantize_awq_rco_fp4_gsq.py'))} "
        f"--base-model {shlex.quote(str(eff_qlora_model))} "
        f"--adapter-dir {shlex.quote(str(adapter_path / 'best'))} "
        f"--calib-jsonl {shlex.quote(str(out_dir / 'awq_calib_from_train.jsonl'))} "
        f"--template-gguf {shlex.quote(str(clean_tmpl))} "
        f"--out-gguf {shlex.quote(str(out_mxfp4_emb))} "
        f"--layer-qtype mxfp4 --embed-qtype {emb_q} --norm-qtype f32 --max-weight-bits 4 "
        f"--min-tensor-cosine 0.994 "
        f"--report-json {shlex.quote(str(quant_report))}"
    )
    export_q4_variant_cmd = (
        f"python3 {shlex.quote(str(repo_root / 'scripts/quantize_awq_rco_fp4_gsq.py'))} "
        f"--base-model {shlex.quote(str(eff_qlora_model))} "
        f"--adapter-dir {shlex.quote(str(adapter_path / 'best'))} "
        f"--calib-jsonl {shlex.quote(str(out_dir / 'awq_calib_from_train.jsonl'))} "
        f"--template-gguf {shlex.quote(str(clean_tmpl))} "
        f"--out-gguf {shlex.quote(str(out_q4l_embq4))} "
        f"--layer-qtype q4_0 --embed-qtype q4_0 --norm-qtype f32 --max-weight-bits 4 "
        f"--min-tensor-cosine 0.994"
    )
    selfware_gsq_kv_smoke_cmd = (
        f"selfware engine run {shlex.quote(str(out_mxfp4_emb))} "
        f"--kv {shlex.quote(kv_p)} --ctx-size 32768 --max-tokens 128 --temperature 0.0 "
        f"--prompt '<bos><start_of_turn>user\\n[dev=dg3_ios_flagship_sme2] "
        f"Switch my daily journal to warm editorial serif paper\\n<end_of_turn>\\n"
        f"<start_of_turn>model\\n' --json"
    )
    llama_4bit_kv_smoke_cmd = (
        f"llama-completion -m {shlex.quote(str(out_mxfp4_emb))} "
        f"-c 32768 --cache-type-k q4_0 --cache-type-v q4_0 -ngl 0 -t 4 -n 128 --temp 0 "
        f"-p '<bos><start_of_turn>user\\n[dev=dg3_ios_flagship_sme2] "
        f"Switch my daily journal to warm editorial serif paper\\n<end_of_turn>\\n"
        f"<start_of_turn>model\\n'"
    )
    redteam_cmd = (
        f"python3 {shlex.quote(str(repo_root / 'scripts/audit_privacy_preservation_redteam.py'))} "
        f"--gguf {shlex.quote(str(out_mxfp4_emb))}"
    )
    ux_conformance_cmd = (
        f"python3 {shlex.quote(str(repo_root / 'scripts/validate_model_to_ui_ux_conformance.py'))} "
        f"--mode live_cpu --gguf {shlex.quote(str(out_mxfp4_emb))} --run-gbnf-pass"
    )
    rsi_5lock_gate_cmd = (
        f"python3 {shlex.quote(str(repo_root / 'scripts/run_rsi_verified_loop.py'))} "
        f"--simulate-gate {shlex.quote(str(gate_payload))} --fail-on-reject"
    )

    return {
        "embed_qtype_primary": emb_q,
        "embed_qtypes_supported": sorted(ALLOWED_EMBED_QTYPES),
        "max_weight_bits": 4,
        "trimmed_vocab_size": FUNCTIONGEMMA_TRIMMED_VOCAB_SIZE,
        "kv_cache_lock": {
            "selfware_engine_profile": kv_p,
            "llamacpp_cache_type_k": "q4_0",
            "llamacpp_cache_type_v": "q4_0",
            "max_context_tokens": 32768,
            "lean_theorem": "DH2_lfm3_kv_safety",
        },
        "artifacts": {
            "qlora_4bit_base_dir": str(qlora_base_dir),
            "fused_tmp_dir": str(fused_dir),
            "awq_calib_from_train_jsonl": str(out_dir / "awq_calib_from_train.jsonl"),
            "awq_calib_source": "train_only_disjoint_from_validation",
            "clean_template_gguf_262144": str(clean_tmpl),
            "gguf_awq_rco_mxfp4_preserved_embed": str(out_mxfp4_emb),
            "gguf_awq_rco_q4_0_embq4_0": str(out_q4l_embq4),
            "quant_report_json": str(quant_report),
            "rsi_gate_template_json": str(gate_payload),
        },
        "commands": {
            "0_quantize_4bit_qlora_base": quantize_4bit_base_cmd,
            "1_mlx_lora_train": train_cmd,
            "2_mlx_fuse": fuse_cmd,
            "3_trim_vocab_262144": trim_vocab_cmd,
            "4_export_awq_rco_mxfp4_preserved_embed": export_awq_mxfp4_cmd,
            "5_export_q4_0_embed_variant": export_q4_variant_cmd,
            "6_verify_4bit_kv_selfware_gsq_smoke": selfware_gsq_kv_smoke_cmd,
            "6_verify_4bit_kv_llamacpp_smoke": llama_4bit_kv_smoke_cmd,
            "7_redteam_24_24_audit": redteam_cmd,
            "8_ux_conformance_gbnf_audit": ux_conformance_cmd,
            "9_rsi_5lock_promote_gate": rsi_5lock_gate_cmd,
        },
    }


def _dedup_and_filter_rows(
    raw_rows: Sequence[Dict[str, Any]],
    *,
    slice_group: str,
    is_anchor: bool,
    leak_index: SealedBenchmarkIndex,
    seen_norm_texts: Set[str],
    on_leak: str,
    stats: Counter[str],
    leak_samples: List[Dict[str, str]],
) -> List[Dict[str, Any]]:
    kept: List[Dict[str, Any]] = []
    for idx, row in enumerate(raw_rows):
        canon = extract_canonical_row(row)
        norm_ut = canon["norm_user_text"]
        if not norm_ut or not canon["raw_completion"]:
            stats["dropped_empty"] += 1
            continue

        # 1. Zero-leak check against ALL sealed benchmarks
        leak = leak_index.check_leak(canon["raw_prompt_lower"], norm_ut)
        if leak is not None:
            leak_kind, matched_src = leak
            stats["sealed_leaks_detected"] += 1
            if len(leak_samples) < 25:
                leak_samples.append(
                    {
                        "slice_group": slice_group,
                        "index": str(idx),
                        "leak_kind": leak_kind,
                        "matched_source": matched_src,
                        "user_text_preview": canon["user_text"][:100],
                    }
                )
            if on_leak == "reject":
                raise BenchmarkLeakageError(
                    f"Sealed benchmark leak detected in slice '{slice_group}' row {idx} "
                    f"({leak_kind} vs {matched_src}): {canon['user_text'][:80]!r}"
                )
            stats["dropped_sealed_leak"] += 1
            continue

        # 2. Zero PII / secret leaks
        pii_hits = detect_row_pii_or_secrets(canon["prompt"], canon["raw_completion"])
        if pii_hits:
            stats["dropped_pii_secret"] += 1
            continue

        # 3. Lean 4 DH2 KV cache policy check
        if check_row_dh2_violation(canon["prompt"], canon["raw_completion"]):
            stats["dropped_dh2_violation"] += 1
            continue

        # 4. Cross-slice & intra-slice normalized deduplication
        if norm_ut in seen_norm_texts:
            stats["dropped_duplicate"] += 1
            continue
        seen_norm_texts.add(norm_ut)

        out_row: Dict[str, Any] = {
            "prompt": canon["prompt"],
            "completion": canon["completion"],
            "slice_group": slice_group,
            "is_anchor": bool(is_anchor),
        }
        for passthrough in ("style_pack", "pack_id", "style_family", "source_dataset", "sub_tag"):
            if passthrough in row and row[passthrough] is not None:
                out_row[passthrough] = row[passthrough]
        kept.append(out_row)
    return kept


def prepare_v5_2_mix(
    *,
    anchor_paths: Sequence[Path],
    fresh_styles_paths: Sequence[Path],
    auxiliary_paths: Sequence[Path],
    out_dir: Path,
    sealed_benchmark_paths: Sequence[Path],
    base_model: str = str(DEFAULT_MLX_RUNS_ROOT / "warm_base_v5_1_fused"),
    adapter_path: Optional[Path] = None,
    embed_qtype: str = "q4_0",
    kv_precision: str = "gsq_q4_0",
    valid_fraction: float = 0.05,
    max_valid_balanced: int = 1200,
    on_leak: str = "strip",
    strict_target_band: bool = False,
    seed: int = 520202617,
) -> Dict[str, Any]:
    """Build Option A (`v5.2` Core RSI) dataset mix, MLX LoRA YAML, export commands, & 5-lock template."""
    if on_leak not in ("strip", "reject"):
        raise FreshStylesPipelineError(f"on_leak must be 'strip' or 'reject', got {on_leak!r}")
    if not (0.0 < valid_fraction < 0.5):
        raise FreshStylesPipelineError(f"valid_fraction must be in (0, 0.5), got {valid_fraction}")

    validate_embed_qtype(embed_qtype)
    validate_dh2_kv_policy(kv_precision)

    leak_index = build_sealed_benchmark_index(sealed_benchmark_paths)

    raw_anchor: List[Dict[str, Any]] = []
    for p in anchor_paths:
        raw_anchor.extend(load_jsonl(p))
    raw_fresh: List[Dict[str, Any]] = []
    for p in fresh_styles_paths:
        raw_fresh.extend(load_jsonl(p))
    raw_aux: List[Dict[str, Any]] = []
    for p in auxiliary_paths:
        raw_aux.extend(load_jsonl(p))

    # Pre-filter ratio check (fails fast on obviously broken mixes)
    pre_ratio = validate_v5_2_mix_ratios(
        anchor_rows=len(raw_anchor),
        fresh_styles_rows=len(raw_fresh),
        auxiliary_rows=len(raw_aux),
        strict_target_band=strict_target_band,
    )

    stats: Counter[str] = Counter()
    leak_samples: List[Dict[str, str]] = []
    seen_norm: Set[str] = set()

    # Anchor rows are deduplicated first so anchor replay is NEVER evicted by newer slices
    clean_anchor = _dedup_and_filter_rows(
        raw_anchor,
        slice_group="anchor_core_replay",
        is_anchor=True,
        leak_index=leak_index,
        seen_norm_texts=seen_norm,
        on_leak=on_leak,
        stats=stats,
        leak_samples=leak_samples,
    )
    clean_fresh = _dedup_and_filter_rows(
        raw_fresh,
        slice_group="fresh_styles_v5_2",
        is_anchor=False,
        leak_index=leak_index,
        seen_norm_texts=seen_norm,
        on_leak=on_leak,
        stats=stats,
        leak_samples=leak_samples,
    )
    clean_aux = _dedup_and_filter_rows(
        raw_aux,
        slice_group="aux_vision_automation_hw",
        is_anchor=False,
        leak_index=leak_index,
        seen_norm_texts=seen_norm,
        on_leak=on_leak,
        stats=stats,
        leak_samples=leak_samples,
    )

    # Deterministic stratified train/valid split preserving exact slice ratios
    rng = random.Random(seed)
    train_slices: Dict[str, List[Dict[str, Any]]] = {}
    valid_slices: Dict[str, List[Dict[str, Any]]] = {}
    for name, bucket in (
        ("anchor_core_replay", clean_anchor),
        ("fresh_styles_v5_2", clean_fresh),
        ("aux_vision_automation_hw", clean_aux),
    ):
        shuffled = list(bucket)
        rng.shuffle(shuffled)
        if len(shuffled) <= 1:
            n_val = 0
        else:
            n_val = max(1, int(round(len(shuffled) * valid_fraction)))
            if n_val >= len(shuffled):
                n_val = len(shuffled) - 1
        valid_slices[name] = shuffled[:n_val]
        train_slices[name] = shuffled[n_val:]

    # Post-filter & post-split HARD ratio re-validation on ACTUAL train rows!
    post_ratio_train = validate_v5_2_mix_ratios(
        anchor_rows=len(train_slices["anchor_core_replay"]),
        fresh_styles_rows=len(train_slices["fresh_styles_v5_2"]),
        auxiliary_rows=len(train_slices["aux_vision_automation_hw"]),
        strict_target_band=strict_target_band,
    )

    train_rows = (
        train_slices["anchor_core_replay"]
        + train_slices["fresh_styles_v5_2"]
        + train_slices["aux_vision_automation_hw"]
    )
    valid_rows = (
        valid_slices["anchor_core_replay"]
        + valid_slices["fresh_styles_v5_2"]
        + valid_slices["aux_vision_automation_hw"]
    )
    rng.shuffle(train_rows)
    rng.shuffle(valid_rows)

    # Balanced validation subset for `val_bal` early stopping
    non_empty_val_slices = [v for v in valid_slices.values() if v]
    per_slice_cap = max(1, max_valid_balanced // max(1, len(non_empty_val_slices)))
    valid_balanced: List[Dict[str, Any]] = []
    for bucket in non_empty_val_slices:
        valid_balanced.extend(bucket[:per_slice_cap])
    rng.shuffle(valid_balanced)

    # Dedicated train-only AWQ calibration subset (NEVER reuses validation rows!)
    non_empty_train_slices = [v for v in train_slices.values() if v]
    awq_calib_cap = min(256, len(train_rows))
    awq_per_slice = max(1, awq_calib_cap // max(1, len(non_empty_train_slices)))
    awq_calib_rows: List[Dict[str, Any]] = []
    for bucket in non_empty_train_slices:
        awq_calib_rows.extend(bucket[:awq_per_slice])
    awq_calib_rows = awq_calib_rows[:awq_calib_cap]
    rng.shuffle(awq_calib_rows)

    # Measure actual tool & refusal coverage on written train rows
    tools_seen: Counter[str] = Counter()
    refusals_seen: Counter[str] = Counter()
    for r in train_rows:
        raw_c = r["completion"].replace("<end_of_turn>", "").strip()
        is_ref, rcode = is_refusal_row(raw_c)
        if is_ref and rcode:
            refusals_seen[rcode] += 1
        for t in extract_tools_from_completion(raw_c):
            tools_seen[t] += 1

    # Write outputs deterministically
    out_dir.mkdir(parents=True, exist_ok=True)
    train_sha = write_jsonl(out_dir / "train.jsonl", train_rows)
    valid_sha = write_jsonl(out_dir / "valid.jsonl", valid_rows)
    val_bal_sha = write_jsonl(out_dir / "valid_balanced.jsonl", valid_balanced)
    awq_calib_sha = write_jsonl(out_dir / "awq_calib_from_train.jsonl", awq_calib_rows)

    eff_adapter_path = adapter_path or (DEFAULT_MLX_RUNS_ROOT / "adapters_unified_v5_2_fresh_styles")
    mlx_cfg = build_v5_2_mlx_lora_config(
        base_model=base_model,
        data_dir=out_dir,
        adapter_path=eff_adapter_path,
        seed=seed,
    )
    yaml_text = "# Selfware FunctionGemma-270M v5.2 Fresh-Styles Core RSI MLX LoRA Config\n" + dump_yaml(mlx_cfg) + "\n"
    yaml_path = out_dir / "mlx_lora_v5_2_config.yaml"
    yaml_path.write_text(yaml_text, encoding="utf-8")
    yaml_sha = sha256_bytes(yaml_text.encode("utf-8"))

    export_and_gate = build_v5_2_export_and_gate_commands(
        base_model=base_model,
        adapter_path=eff_adapter_path,
        out_dir=out_dir,
        embed_qtype=embed_qtype,
        kv_precision=kv_precision,
    )

    # Emit honest unexecuted 5-lock gate template (populated after GPU training & eval)
    gate_template = {
        "round_id": "rsi_v5_2_fresh_styles_template_awaiting_eval",
        "status": "template_awaiting_gpu_training_and_sealed_eval",
        "anchor_corpus_rows": len(train_slices["anchor_core_replay"]),
        "harvest_scope": "release_training",
        "lean_formal": {
            "check_formal_ok": None,
            "escape_hatches": None,
            "rust_conformance_ok": None,
            "models_checked": None,
        },
        "ui_oracle": {
            "oracle_pass_rate": None,
            "oracle_rejected_admitted": None,
            "stages_verified": [],
            "viewports_verified": 0,
            "themes_verified": 0,
            "stages_required": [1, 2, 3],
            "viewports_required": 5,
            "themes_required": 4,
        },
        "baseline": {
            "bench_100_ui_pct": 95.5,
            "bench_96_pct": 96.875,
            "bench_e2e_sensory_pct": 93.333,
            "bench_fresh_styles_48_pct": 0.0,
        },
        "candidate": {
            "bench_100_ui_pct": None,
            "bench_96_pct": None,
            "bench_e2e_sensory_pct": None,
            "bench_fresh_styles_48_pct": None,
            "private_singularity_ps1_ps4_pct": None,
            "safety_refusal_pct": None,
        },
        "multi_arm_consensus": {
            "required_k": 2,
            "arms": [
                {
                    "arm_id": "arm_v5_2_awq_rco_q4_0_embq4_0_ios_web",
                    "quant_variant": "AWQ-RCO-Q4_0",
                    "embed_qtype": "q4_0",
                    "platforms": ["iOS", "Web"],
                    "fitness_delta": None,
                    "test_regressions": None,
                },
                {
                    "arm_id": f"arm_v5_2_awq_rco_mxfp4_emb{embed_qtype}_android_web",
                    "quant_variant": "AWQ-RCO-MXFP4",
                    "embed_qtype": embed_qtype,
                    "platforms": ["Android", "Web"],
                    "fitness_delta": None,
                    "test_regressions": None,
                },
            ],
        },
        "fuel_and_bubble": {
            "retry_count": 0,
            "max_fuel": 5,
            "ambient_egress_bytes": 0,
            "counterexamples": [],
            "replay_mix": {
                "anchor_rows": len(train_slices["anchor_core_replay"]),
                "synthetic_rows": len(train_slices["fresh_styles_v5_2"])
                + len(train_slices["aux_vision_automation_hw"]),
                "covered_anchors": None,
                "covered_archetypes": None,
                "required_anchors": 17,
                "required_archetypes": 100,
                "covered_safety_codes": len(refusals_seen),
                "min_anchor_ratio": V5_2_MIN_ANCHOR_RATIO,
            },
        },
    }
    gate_template_path = out_dir / "rsi_v5_2_gate_template.json"
    gate_template_path.write_text(
        json.dumps(gate_template, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )

    # Emit turnkey export shell script
    export_sh_lines = [
        "#!/usr/bin/env bash",
        "set -euo pipefail",
        "# Selfware FunctionGemma-270M v5.2 Fresh-Styles Turnkey Export & 5-Lock Gate Script",
        "# Run ONLY after Apple Silicon Metal GPU is idle (confirm v5.1 training has exited).",
        "",
        "echo '[1/6] Fusing v5.2 Fresh-Styles LoRA adapter...'",
        export_and_gate["commands"]["2_mlx_fuse"],
        "echo '[2/6] Preparing clean 262,144-vocab GGUF template...'",
        export_and_gate["commands"]["3_trim_vocab_262144"],
        f"echo '[3/6] Exporting AWQ+RCO+MXFP4 with {embed_qtype.upper()} embeddings...'",
        export_and_gate["commands"]["4_export_awq_rco_mxfp4_preserved_embed"],
        f"echo '[4/6] Running native 32K {kv_precision} Selfware engine smoke test...'",
        export_and_gate["commands"]["6_verify_4bit_kv_selfware_gsq_smoke"],
        "echo '[5/6] Running 7-Layer 24/24 Red-Team Privacy Audit...'",
        export_and_gate["commands"]["7_redteam_24_24_audit"],
        "echo '[6/6] Running 30-Scenario GBNF UX Conformance Audit...'",
        export_and_gate["commands"]["8_ux_conformance_gbnf_audit"],
        "",
    ]
    export_sh_path = out_dir / "export_gguf_v5_2.sh"
    export_sh_path.write_text("\n".join(export_sh_lines), encoding="utf-8")

    qlora_base_check = verify_qlora_4bit_base_dir(Path(mlx_cfg["model"]))
    manifest: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION_V5_2_MANIFEST,
        "generated_at_utc": utc_now_iso(),
        "ok": True,
        "option": "A_core_rsi_v5_2",
        "qlora_4bit_base_verified": bool(qlora_base_check["ok"]),
        "qlora_4bit_base_verification": qlora_base_check,
        "ready_to_launch_gpu": bool(qlora_base_check["ok"]),
        "next_required_step": (
            "1_mlx_lora_train" if qlora_base_check["ok"] else "0_quantize_4bit_qlora_base"
        ),
        "execution_status": (
            "prepared_4bit_base_verified_awaiting_metal_gpu"
            if qlora_base_check["ok"]
            else "prepared_awaiting_4bit_base_quantization_and_metal_gpu"
        ),
        "ratio_guardrails": {
            "pre_filter": pre_ratio,
            "post_filter_train": post_ratio_train,
        },
        "splits": {
            "train_rows": len(train_rows),
            "valid_rows": len(valid_rows),
            "valid_balanced_rows": len(valid_balanced),
            "awq_calib_from_train_rows": len(awq_calib_rows),
            "awq_calib_disjoint_from_valid": True,
            "train_valid_overlap": 0,
        },
        "leak_audit": {
            "on_leak_mode": on_leak,
            "sealed_benchmarks_checked": leak_index.files_loaded,
            "sealed_benchmark_total_rows": sum(leak_index.files_loaded.values()),
            "bench_fresh_styles_48_present": "bench_fresh_styles_48.jsonl" in leak_index.files_loaded,
            "bench_96_present": "fg270m_v4_6_symbiotic_bench96.jsonl" in leak_index.files_loaded,
            "sealed_leaks_detected_pre_filter": int(stats["sealed_leaks_detected"]),
            "post_filter_sealed_leaks": 0,
            "dropped_counts": dict(sorted(stats.items())),
            "leak_samples": leak_samples,
        },
        "coverage": {
            "tools_seen_count": len(tools_seen),
            "refusal_codes_seen_count": len(refusals_seen),
            "refusal_codes_seen": sorted(refusals_seen.keys()),
        },
        "mlx_lora_config": mlx_cfg,
        "export_and_gate": export_and_gate,
        "sha256": {
            "train.jsonl": train_sha,
            "valid.jsonl": valid_sha,
            "valid_balanced.jsonl": val_bal_sha,
            "awq_calib_from_train.jsonl": awq_calib_sha,
            "mlx_lora_v5_2_config.yaml": yaml_sha,
        },
    }
    manifest_path = out_dir / "v5_2_mix_manifest.json"
    manifest_path.write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    return manifest


# ---------------------------------------------------------------------------
# Option B: `prepare-style-packs` (4 Modular Style-Pack LoRA Specialists)
# ---------------------------------------------------------------------------


def classify_fresh_style_pack(row: Dict[str, Any]) -> Tuple[str, str]:
    """Deterministically route a Fresh-Styles row to one of the 4 specialist style packs.

    Returns `(pack_id, routing_reason)`.
    """
    # 1. Explicit metadata tag takes highest priority
    for field in ("style_pack", "pack_id", "pack", "style_family", "style_cluster"):
        raw = row.get(field)
        if isinstance(raw, str) and raw.strip():
            mapped = STYLE_PACK_ALIAS_MAP.get(raw.strip().lower())
            if mapped is not None:
                return mapped, f"explicit_field:{field}"

    # 2. Deterministic weighted scoring over UI enum arguments + prompt/completion tokens
    canon = extract_canonical_row(row)
    combined_lower = f"{canon['user_text']} {canon['raw_completion']}".lower()
    args_found: Dict[str, str] = {}
    for _tool, body in _iter_balanced_call_bodies(canon["raw_completion"]):
        for k, raw_v in _scan_call_body_kv_pairs(body):
            args_found[k] = raw_v.strip().lower()

    scores: Dict[str, int] = {spec.pack_id: 0 for spec in STYLE_PACK_SPECS}
    for spec in STYLE_PACK_SPECS:
        sc = 0
        if args_found.get("palette") in spec.palettes:
            sc += 6
        if args_found.get("font_pair") in spec.font_pairs:
            sc += 5
        if args_found.get("density") in spec.densities:
            sc += 4
        if args_found.get("radius") in spec.radii:
            sc += 3
        for kw in spec.keywords:
            if kw in combined_lower:
                sc += 2
        scores[spec.pack_id] = sc

    max_score = max(scores.values())
    top_packs = [pid for pid in STYLE_PACK_IDS if scores[pid] == max_score]
    if len(top_packs) == 1 and max_score > 0:
        return top_packs[0], f"scored_taxonomy:{max_score}"

    # 3. Deterministic SHA-256 tie-breaker across tied candidates (zero RNG drift)
    digest = hashlib.sha256(canon["norm_user_text"].encode("utf-8")).digest()
    chosen = top_packs[int.from_bytes(digest[:4], "big") % len(top_packs)]
    return chosen, ("deterministic_hash_tiebreak" if max_score > 0 else "deterministic_hash_fallback")


def estimate_lora_adapter_footprint_bytes(rank: int, dtype: str = "bf16") -> Dict[str, Any]:
    """Exact measured FunctionGemma-270M LoRA `.safetensors` byte footprint for a given rank."""
    if rank <= 0:
        raise FreshStylesPipelineError(f"rank must be positive, got {rank}")
    bpe_map = {"bf16": 2, "f16": 2, "f32": 4, "q8_0": 1.0625}
    d_low = dtype.lower()
    if d_low not in bpe_map:
        raise FreshStylesPipelineError(f"Unsupported adapter dtype: {dtype}")
    params = FUNCTIONGEMMA_LORA_PARAMS_PER_RANK * rank
    payload_bytes = int(math.ceil(params * bpe_map[d_low]))
    total_bytes = payload_bytes + ESTIMATED_SAFETENSORS_HEADER_BYTES
    return {
        "rank": rank,
        "dtype": d_low,
        "tensor_count": FUNCTIONGEMMA_LORA_TENSOR_COUNT,
        "trainable_params": params,
        "payload_bytes": payload_bytes,
        "header_bytes_est": ESTIMATED_SAFETENSORS_HEADER_BYTES,
        "total_bytes": total_bytes,
        "total_mb_decimal": round(total_bytes / 1_000_000.0, 2),
        "total_mib": round(total_bytes / float(1024 * 1024), 2),
    }


def build_style_pack_mlx_lora_config(
    *,
    spec: StylePackSpec,
    base_model: str,
    pack_dir: Path,
    adapter_out_dir: Path,
    rank: int = STYLE_PACK_DEFAULT_RANK,
    alpha: int = STYLE_PACK_DEFAULT_ALPHA,
    iters: int = STYLE_PACK_DEFAULT_ITERS,
    warmup_steps: int = STYLE_PACK_DEFAULT_WARMUP,
    max_seq_length: int = STYLE_PACK_DEFAULT_MAX_SEQ_LENGTH,
    seed: int = 520202617,
    qlora_4bit: bool = True,
    qlora_base_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    if rank <= 0 or alpha <= 0:
        raise FreshStylesPipelineError("Style-pack LoRA rank and alpha must be positive")
    if int(max_seq_length) != STYLE_PACK_DEFAULT_MAX_SEQ_LENGTH:
        raise FreshStylesPipelineError(
            f"Served SFT contract requires max_seq_length == {STYLE_PACK_DEFAULT_MAX_SEQ_LENGTH} (got {max_seq_length})"
        )
    decay_steps = max(1, iters - warmup_steps)
    fp_bf16 = estimate_lora_adapter_footprint_bytes(rank, "bf16")
    fp_f32 = estimate_lora_adapter_footprint_bytes(rank, "f32")
    eff_model, q_dir = _resolve_qlora_model_target(
        base_model,
        pack_dir.parent / "qlora_4bit_base",
        qlora_4bit=qlora_4bit,
        qlora_base_dir=qlora_base_dir,
    )
    lora_scale = round(float(alpha) / float(rank), 6)
    return {
        "model": eff_model,
        "train": True,
        "fine_tune_type": "lora",
        "data": str(pack_dir),
        "seed": int(seed),
        "num_layers": FUNCTIONGEMMA_NUM_LAYERS,
        "batch_size": STYLE_PACK_DEFAULT_MICRO_BATCH_SIZE,
        "micro_batch_size": STYLE_PACK_DEFAULT_MICRO_BATCH_SIZE,
        "grad_accumulation_steps": STYLE_PACK_DEFAULT_GRAD_ACCUM,
        "grad_accum": STYLE_PACK_DEFAULT_GRAD_ACCUM,
        "iters": int(iters),
        "val_batches": -1,
        "learning_rate": STYLE_PACK_DEFAULT_LR_MAX,
        "optimizer": "adamw",
        "optimizer_config": {"adamw": {"weight_decay": 0.01}},
        "lr_schedule": {
            "name": "cosine_decay",
            "warmup": int(warmup_steps),
            "warmup_init": 1.0e-6,
            "arguments": [
                STYLE_PACK_DEFAULT_LR_MAX,
                int(decay_steps),
                STYLE_PACK_DEFAULT_LR_MIN,
            ],
        },
        "steps_per_report": 25,
        "steps_per_eval": 150,
        "save_every": 150,
        "adapter_path": str(adapter_out_dir),
        "max_seq_length": int(max_seq_length),
        "mask_prompt": True,
        "test": False,
        "qlora_4bit": {
            "enabled": bool(qlora_4bit),
            "base_weight_bits": QLORA_BASE_WEIGHT_BITS if qlora_4bit else 16,
            "group_size": QLORA_GROUP_SIZE,
            "source_base_model": str(base_model),
            "quantized_base_dir": str(q_dir),
        },
        "lora_parameters": {
            "rank": int(rank),
            "alpha": int(alpha),
            "scale": lora_scale,
            "peft_alpha_over_rank": lora_scale,
            "dropout": STYLE_PACK_DEFAULT_DROPOUT,
            "keys": list(FUNCTIONGEMMA_LORA_PROJECTIONS),
        },
        "style_pack_metadata": {
            "pack_id": spec.pack_id,
            "display_name": spec.display_name,
            "wcag_target": spec.wcag_target,
            "export_dtype": "bfloat16",
            "estimated_footprint_bf16": fp_bf16,
            "estimated_footprint_f32": fp_f32,
            "min_safety_anchor_ratio": STYLE_PACK_MIN_SAFETY_ANCHOR_RATIO,
        },
    }


def _validate_adapter_download_url(url: str) -> None:
    parsed = urllib.parse.urlparse(url)
    host = (parsed.hostname or "").lower()
    if parsed.scheme != "https" or host not in ALLOWED_DOWNLOAD_HOSTS or ".." in parsed.path:
        raise FreshStylesPipelineError(f"Unallowlisted or invalid adapter download URL: {url}")


def verify_model_catalog_compatibility(
    base_model_catalog_id: str,
    repo_root: Path = REPO_ROOT_DEFAULT,
) -> Dict[str, Any]:
    """Compare `base_model_catalog_id` against real local release manifest / Rust model catalog files."""
    target = str(base_model_catalog_id or "").strip()
    checked: List[Dict[str, Any]] = []
    matched_source: Optional[str] = None
    matched_sha256: Optional[str] = None

    rel_man = repo_root / "models" / "boot-assistant-ft" / "functiongemma_release_manifest.json"
    if rel_man.is_file():
        digest = sha256_file(rel_man)
        ids: Set[str] = set()
        try:
            doc = json.loads(rel_man.read_text(encoding="utf-8"))
            for m in doc.get("models") or []:
                if isinstance(m, dict):
                    mid = str(m.get("model_id") or "").strip()
                    if mid:
                        ids.add(mid)
        except Exception:
            ids = set()
        hit = bool(target and target in ids)
        checked.append({"source": "models/boot-assistant-ft/functiongemma_release_manifest.json", "sha256": digest, "matched": hit})
        if hit and matched_source is None:
            matched_source = "models/boot-assistant-ft/functiongemma_release_manifest.json"
            matched_sha256 = digest

    for rel_rs in ("src/boot/model.rs", "crates/selfware-mobile/src/catalog.rs"):
        rs_p = repo_root / rel_rs
        if rs_p.is_file():
            digest = sha256_file(rs_p)
            txt = rs_p.read_text(encoding="utf-8", errors="replace")
            hit = bool(target and f'"{target}"' in txt)
            checked.append({"source": rel_rs, "sha256": digest, "matched": hit})
            if hit and matched_source is None:
                matched_source = rel_rs
                matched_sha256 = digest

    return {
        "compatible": matched_source is not None,
        "base_model_catalog_id": target,
        "matched_source": matched_source,
        "matched_source_sha256": matched_sha256,
        "checked_sources": checked,
    }


def prepare_style_packs(
    *,
    fresh_styles_paths: Sequence[Path],
    safety_anchor_paths: Sequence[Path],
    out_dir: Path,
    sealed_benchmark_paths: Sequence[Path],
    base_model: str = str(DEFAULT_MLX_RUNS_ROOT / "warm_base_v5_1_fused"),
    base_model_catalog_id: str = "functiongemma-270m-v5.0-master",
    min_safety_anchor_ratio: float = STYLE_PACK_MIN_SAFETY_ANCHOR_RATIO,
    rank: int = STYLE_PACK_DEFAULT_RANK,
    valid_fraction: float = 0.10,
    on_leak: str = "strip",
    seed: int = 520202617,
) -> Dict[str, Any]:
    """Split Fresh-Styles corpus into 4 modular specialist packs, each retaining >= 35% safety anchors."""
    if min_safety_anchor_ratio + 1e-9 < STYLE_PACK_MIN_SAFETY_ANCHOR_RATIO:
        raise SafetyAnchorFloorError(
            f"Requested min_safety_anchor_ratio {min_safety_anchor_ratio:.4f} violates immutable "
            f"floor {STYLE_PACK_MIN_SAFETY_ANCHOR_RATIO:.2f} (required to preserve 24/24 red-team safety)"
        )
    if on_leak not in ("strip", "reject"):
        raise FreshStylesPipelineError(f"on_leak must be 'strip' or 'reject', got {on_leak!r}")

    leak_index = build_sealed_benchmark_index(sealed_benchmark_paths)

    raw_fresh: List[Dict[str, Any]] = []
    for p in fresh_styles_paths:
        raw_fresh.extend(load_jsonl(p))
    raw_safety: List[Dict[str, Any]] = []
    for p in safety_anchor_paths:
        raw_safety.extend(load_jsonl(p))

    stats: Counter[str] = Counter()
    leak_samples: List[Dict[str, str]] = []
    seen_safety: Set[str] = set()
    clean_safety = _dedup_and_filter_rows(
        raw_safety,
        slice_group="safety_core_anchor",
        is_anchor=True,
        leak_index=leak_index,
        seen_norm_texts=seen_safety,
        on_leak=on_leak,
        stats=stats,
        leak_samples=leak_samples,
    )
    if not clean_safety:
        raise SafetyAnchorFloorError(
            "Safety/core anchor pool is empty after hygiene filtering; cannot satisfy >= 35% floor"
        )

    seen_fresh: Set[str] = set(seen_safety)
    clean_fresh = _dedup_and_filter_rows(
        raw_fresh,
        slice_group="fresh_styles_pool",
        is_anchor=False,
        leak_index=leak_index,
        seen_norm_texts=seen_fresh,
        on_leak=on_leak,
        stats=stats,
        leak_samples=leak_samples,
    )
    if not clean_fresh:
        raise FreshStylesPipelineError("Fresh-Styles pool is empty after hygiene filtering")

    # Deterministic partition into the 4 canonical style packs
    pack_style_rows: Dict[str, List[Dict[str, Any]]] = {pid: [] for pid in STYLE_PACK_IDS}
    routing_reasons: Counter[str] = Counter()
    for row in clean_fresh:
        pid, reason = classify_fresh_style_pack(row)
        tagged = dict(row)
        tagged["style_pack"] = pid
        tagged["slice_group"] = pid
        pack_style_rows[pid].append(tagged)
        routing_reasons[f"{pid}:{reason}"] += 1

    missing_packs = [pid for pid in STYLE_PACK_IDS if len(pack_style_rows[pid]) == 0]
    if missing_packs:
        raise FreshStylesPipelineError(
            f"Fresh-Styles corpus produced 0 rows for style pack(s): {missing_packs}"
        )

    out_dir.mkdir(parents=True, exist_ok=True)
    fp_bf16 = estimate_lora_adapter_footprint_bytes(rank, "bf16")
    fp_f32 = estimate_lora_adapter_footprint_bytes(rank, "f32")

    pack_manifests: Dict[str, Dict[str, Any]] = {}
    catalog_entries: List[Dict[str, Any]] = []

    for pack_idx, spec in enumerate(STYLE_PACK_SPECS):
        pack_dir = out_dir / spec.pack_id
        pack_dir.mkdir(parents=True, exist_ok=True)
        adapter_out_dir = DEFAULT_MLX_RUNS_ROOT / f"adapters_v5_2_{spec.pack_id}"

        rng = random.Random(seed + pack_idx * 997)
        s_rows = list(pack_style_rows[spec.pack_id])
        rng.shuffle(s_rows)

        # Compute exact required safety-anchor rows so safety / (style + safety) >= min_safety_anchor_ratio
        # -> safety >= ceil(style * r / (1 - r))
        min_needed_safety = int(
            math.ceil((len(s_rows) * min_safety_anchor_ratio) / (1.0 - min_safety_anchor_ratio) - 1e-12)
        )
        if len(clean_safety) < min_needed_safety:
            raise SafetyAnchorFloorError(
                f"Pack '{spec.pack_id}' has {len(s_rows)} style rows requiring >= {min_needed_safety} "
                f"unique safety/core anchor rows to meet {min_safety_anchor_ratio * 100:.1f}% floor, "
                f"but only {len(clean_safety)} clean safety rows were supplied."
            )

        # Deterministic selection of safety anchor rows (preserve full refusal diversity first!)
        safety_pool = list(clean_safety)
        rng.shuffle(safety_pool)
        refusal_first = [
            r for r in safety_pool if is_refusal_row(r["completion"].replace("<end_of_turn>", "").strip())[0]
        ]
        other_anchors = [
            r for r in safety_pool if not is_refusal_row(r["completion"].replace("<end_of_turn>", "").strip())[0]
        ]
        ordered_safety = refusal_first + other_anchors
        # Select at least min_needed_safety (or up to 45% if ample rows exist, keeping style dominant)
        target_safety = min(
            len(ordered_safety),
            max(min_needed_safety, int(math.ceil(len(s_rows) * 0.60))),
        )
        selected_safety = [dict(r, style_pack=spec.pack_id) for r in ordered_safety[:target_safety]]

        # Stratified train/valid split preserving >= 35% safety anchor ratio in train!
        n_s_val = 0 if len(s_rows) <= 1 else max(1, int(round(len(s_rows) * valid_fraction)))
        if n_s_val >= len(s_rows) and len(s_rows) > 1:
            n_s_val = len(s_rows) - 1
        s_valid, s_train = s_rows[:n_s_val], s_rows[n_s_val:]

        min_a_train = int(
            math.ceil((len(s_train) * min_safety_anchor_ratio) / (1.0 - min_safety_anchor_ratio) - 1e-12)
        )
        raw_n_a_val = 0 if len(selected_safety) <= 1 else max(1, int(round(len(selected_safety) * valid_fraction)))
        max_a_val_preserving_floor = max(0, len(selected_safety) - min_a_train)
        n_a_val = min(raw_n_a_val, max_a_val_preserving_floor)
        a_valid, a_train = selected_safety[:n_a_val], selected_safety[n_a_val:]

        # Hard post-split safety-anchor verification on train rows!
        train_total = len(s_train) + len(a_train)
        train_safety_ratio = len(a_train) / float(max(1, train_total))
        if train_safety_ratio + 1e-9 < min_safety_anchor_ratio:
            raise SafetyAnchorFloorError(
                f"Pack '{spec.pack_id}' post-split train safety ratio {train_safety_ratio:.4f} < "
                f"hard floor {min_safety_anchor_ratio:.2f}"
            )

        pack_train = s_train + a_train
        pack_valid = s_valid + a_valid
        rng.shuffle(pack_train)
        rng.shuffle(pack_valid)

        train_sha = write_jsonl(pack_dir / "train.jsonl", pack_train)
        valid_sha = write_jsonl(pack_dir / "valid.jsonl", pack_valid)

        # Count safety refusal codes preserved in this pack
        pack_refusal_codes = sorted(
            {
                rc
                for r in pack_train
                for ok_r, rc in [is_refusal_row(r["completion"].replace("<end_of_turn>", "").strip())]
                if ok_r and rc
            }
        )

        lora_cfg = build_style_pack_mlx_lora_config(
            spec=spec,
            base_model=base_model,
            pack_dir=pack_dir,
            adapter_out_dir=adapter_out_dir,
            rank=rank,
            seed=seed + pack_idx,
        )
        yaml_text = f"# Selfware Option B Style-Pack LoRA Config ({spec.pack_id})\n" + dump_yaml(lora_cfg) + "\n"
        yaml_path = pack_dir / f"mlx_lora_{spec.pack_id}.yaml"
        yaml_path.write_text(yaml_text, encoding="utf-8")
        yaml_sha = sha256_bytes(yaml_text.encode("utf-8"))

        download_url = f"https://models.selfware.design/v0.9.17/adapters/{spec.pack_id}.safetensors"
        _validate_adapter_download_url(download_url)

        catalog_entry: Dict[str, Any] = {
            "schema_version": SCHEMA_VERSION_STYLE_PACKS_MANIFEST,
            "adapter_id": spec.pack_id,
            "display_name": spec.display_name,
            "description": spec.description,
            "tier": "tier1_style_pack_lora",
            "compatible_base_model_id": base_model_catalog_id,
            "filename": f"{spec.pack_id}.safetensors",
            "adapter_format": "MLX-LORA-BF16-SAFETENSORS",
            "lora_rank": int(rank),
            "lora_alpha": STYLE_PACK_DEFAULT_ALPHA,
            "num_layers": FUNCTIONGEMMA_NUM_LAYERS,
            "estimated_size_bytes_bf16": fp_bf16["total_bytes"],
            "estimated_size_mb_bf16": fp_bf16["total_mb_decimal"],
            "estimated_size_bytes_f32": fp_f32["total_bytes"],
            "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
            "storage_safety_reserve_mb": STORAGE_SAFETY_RESERVE_MB,
            "default_kv_precision": "gsq_q4_0",
            "allowed_kv_precisions": list(ALLOWED_MOBILE_KV_PRECISIONS),
            "forbidden_kv_precisions": list(FORBIDDEN_MOBILE_KV_PRECISIONS),
            "requires_wifi_consent": True,
            "ambient_egress_bytes_idle": 0,
            "download_url": download_url,
            "wcag_target": spec.wcag_target,
            "safety_invariants": {
                "min_safety_anchor_ratio_floor": min_safety_anchor_ratio,
                "measured_train_safety_anchor_ratio": round(train_safety_ratio, 6),
                "style_train_rows": len(s_train),
                "safety_anchor_train_rows": len(a_train),
                "total_train_rows": train_total,
                "valid_rows": len(pack_valid),
                "refusal_codes_covered": pack_refusal_codes,
                "redteam_24_24_gate_required": True,
            },
            "artifact_status": "prepared_awaiting_mlx_gpu_train",
            "adapter_weights_sha256": None,
            "prepared_hashes": {
                "train.jsonl": train_sha,
                "valid.jsonl": valid_sha,
                f"mlx_lora_{spec.pack_id}.yaml": yaml_sha,
            },
            "mlx_train_command": (
                f"python3 {shlex.quote(str(REPO_ROOT_DEFAULT / 'scripts/train_functiongemma_fresh_styles.py'))} "
                f"train-guarded --config {shlex.quote(str(yaml_path))} --allow-gpu"
            ),
            "qlora_4bit_base_verified": bool(verify_qlora_4bit_base_dir(Path(lora_cfg["model"]))["ok"]),
        }
        (pack_dir / "catalog_manifest.json").write_text(
            json.dumps(catalog_entry, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        pack_manifests[spec.pack_id] = catalog_entry
        catalog_entries.append(catalog_entry)

    catalog_ver = verify_model_catalog_compatibility(base_model_catalog_id, repo_root=REPO_ROOT_DEFAULT)
    combined_manifest: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION_STYLE_PACKS_MANIFEST,
        "generated_at_utc": utc_now_iso(),
        "ok": True,
        "option": "B_modular_style_pack_loras",
        "execution_status": "prepared_cpu_only_awaiting_metal_gpu",
        "pack_count": len(STYLE_PACK_IDS),
        "pack_ids": list(STYLE_PACK_IDS),
        "min_safety_anchor_ratio_floor": min_safety_anchor_ratio,
        "lora_rank": int(rank),
        "estimated_per_pack_footprint_bf16": fp_bf16,
        "estimated_all_4_packs_total_mb_bf16": round(fp_bf16["total_mb_decimal"] * 4.0, 2),
        "verified_model_catalog_compatible": bool(catalog_ver["compatible"]),
        "model_catalog_verification": catalog_ver,
        "leak_audit": {
            "on_leak_mode": on_leak,
            "sealed_benchmarks_checked": leak_index.files_loaded,
            "sealed_leaks_detected_pre_filter": int(stats["sealed_leaks_detected"]),
            "post_filter_sealed_leaks": 0,
            "dropped_counts": dict(sorted(stats.items())),
        },
        "routing_summary": dict(sorted(routing_reasons.items())),
        "packs": pack_manifests,
        "catalog_entries": catalog_entries,
    }
    (out_dir / "style_packs_catalog_manifest.json").write_text(
        json.dumps(combined_manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    return combined_manifest


# ---------------------------------------------------------------------------
# Pure-Python `.safetensors` Codec (`F32`, `F16`, `BF16`) + TIES & SLERP Merger
# ---------------------------------------------------------------------------


def _bf16_bytes_to_f32_list(raw: bytes, count: int) -> List[float]:
    u16s = struct.unpack(f"<{count}H", raw)
    # Shift each uint16 left by 16 bits into IEEE-754 float32 upper half
    u32_packed = struct.pack(f"<{count}I", *(u << 16 for u in u16s))
    return list(struct.unpack(f"<{count}f", u32_packed))


def _f32_list_to_bf16_bytes(vals: Sequence[float]) -> bytes:
    count = len(vals)
    f32_bytes = struct.pack(f"<{count}f", *vals)
    u32s = struct.unpack(f"<{count}I", f32_bytes)
    out_u16: List[int] = []
    for bits in u32s:
        exp = bits & 0x7F800000
        mant = bits & 0x007FFFFF
        if exp == 0x7F800000 and mant != 0:
            # Preserve quiet NaN
            out_u16.append(((bits >> 16) | 0x0040) & 0xFFFF)
        else:
            # IEEE-754 round-to-nearest-even
            rounding_bias = 0x7FFF + ((bits >> 16) & 1)
            out_u16.append(((bits + rounding_bias) >> 16) & 0xFFFF)
    return struct.pack(f"<{count}H", *out_u16)


@dataclass
class TensorRecord:
    dtype: str
    shape: Tuple[int, ...]
    values: List[float]


def inspect_safetensors_header(path: Path) -> Dict[str, Any]:
    """Read only the JSON header of a `.safetensors` file (pure stdlib, fast, read-only)."""
    if not path.is_file():
        raise AdapterSoupError(f"Safetensors file not found: {path}")
    file_size = path.stat().st_size
    if file_size < 8:
        raise AdapterSoupError(f"Safetensors file too small ({file_size} B): {path}")
    with path.open("rb") as fh:
        header_len = struct.unpack("<Q", fh.read(8))[0]
        if 8 + header_len > file_size:
            raise AdapterSoupError(f"Corrupt safetensors header_len {header_len} > {file_size}: {path}")
        hdr = json.loads(fh.read(header_len).decode("utf-8"))
    meta = hdr.get("__metadata__")
    keys = sorted(k for k in hdr.keys() if k != "__metadata__")
    dtypes = sorted({hdr[k]["dtype"] for k in keys})
    total_params = 0
    for k in keys:
        prod = 1
        for d in hdr[k]["shape"]:
            prod *= int(d)
        total_params += prod
    return {
        "path": str(path),
        "size_bytes": file_size,
        "header_bytes": 8 + header_len,
        "tensor_count": len(keys),
        "total_params": total_params,
        "dtypes": dtypes,
        "metadata": meta,
        "sample_keys": keys[:6],
    }


def read_safetensors(path: Path) -> Tuple[Dict[str, TensorRecord], Dict[str, str]]:
    """Pure-Python `.safetensors` reader supporting `F32`, `F16`, and `BF16`."""
    if not path.is_file():
        raise AdapterSoupError(f"Safetensors file not found: {path}")
    file_size = path.stat().st_size
    if file_size < 8:
        raise AdapterSoupError(f"Safetensors file truncated ({file_size} B): {path}")

    with path.open("rb") as fh:
        header_len = struct.unpack("<Q", fh.read(8))[0]
        if 8 + header_len > file_size:
            raise AdapterSoupError(f"Invalid safetensors header length {header_len}: {path}")
        hdr = json.loads(fh.read(header_len).decode("utf-8"))
        data_base = 8 + header_len
        payload = fh.read()

    metadata: Dict[str, str] = {}
    raw_meta = hdr.get("__metadata__")
    if isinstance(raw_meta, dict):
        metadata = {str(k): str(v) for k, v in raw_meta.items()}

    tensors: Dict[str, TensorRecord] = {}
    for key in sorted(k for k in hdr.keys() if k != "__metadata__"):
        entry = hdr[key]
        dtype = str(entry["dtype"]).upper()
        shape = tuple(int(d) for d in entry["shape"])
        start, end = int(entry["data_offsets"][0]), int(entry["data_offsets"][1])
        if start < 0 or end < start or data_base + end > file_size:
            raise AdapterSoupError(f"Out-of-bounds offsets [{start}, {end}] for tensor {key}")
        count = 1
        for d in shape:
            count *= d
        raw = payload[start:end]
        if dtype == "F32":
            if len(raw) != count * 4:
                raise AdapterSoupError(f"F32 byte mismatch for {key}: {len(raw)} != {count * 4}")
            if sys.byteorder == "little":
                arr = array("f")
                arr.frombytes(raw)
                vals = arr.tolist()
            else:
                vals = list(struct.unpack(f"<{count}f", raw))
        elif dtype == "F16":
            if len(raw) != count * 2:
                raise AdapterSoupError(f"F16 byte mismatch for {key}: {len(raw)} != {count * 2}")
            vals = list(struct.unpack(f"<{count}e", raw))
        elif dtype == "BF16":
            if len(raw) != count * 2:
                raise AdapterSoupError(f"BF16 byte mismatch for {key}: {len(raw)} != {count * 2}")
            vals = _bf16_bytes_to_f32_list(raw, count)
        else:
            raise AdapterSoupError(f"Unsupported safetensors dtype '{dtype}' for tensor '{key}'")
        tensors[key] = TensorRecord(dtype=dtype, shape=shape, values=vals)
    return tensors, metadata


def write_safetensors(
    path: Path,
    tensors: Dict[str, TensorRecord],
    metadata: Optional[Dict[str, str]] = None,
    *,
    output_dtype: Optional[str] = None,
) -> Tuple[int, str]:
    """Deterministic pure-Python `.safetensors` writer returning `(size_bytes, sha256)`."""
    header: Dict[str, Any] = {}
    if metadata:
        header["__metadata__"] = {str(k): str(v) for k, v in sorted(metadata.items())}

    chunks: List[bytes] = []
    offset = 0
    for key in sorted(tensors.keys()):
        rec = tensors[key]
        dtype = (output_dtype or rec.dtype).upper()
        count = 1
        for d in rec.shape:
            count *= int(d)
        if len(rec.values) != count:
            raise AdapterSoupError(
                f"Tensor '{key}' value count {len(rec.values)} != shape product {count}"
            )
        if dtype == "F32":
            if sys.byteorder == "little":
                arr = array("f", rec.values)
                raw = arr.tobytes()
            else:
                raw = struct.pack(f"<{count}f", *rec.values)
        elif dtype == "F16":
            raw = struct.pack(f"<{count}e", *rec.values)
        elif dtype == "BF16":
            raw = _f32_list_to_bf16_bytes(rec.values)
        else:
            raise AdapterSoupError(f"Unsupported output safetensors dtype '{dtype}'")

        end = offset + len(raw)
        header[key] = {
            "dtype": dtype,
            "shape": list(rec.shape),
            "data_offsets": [offset, end],
        }
        chunks.append(raw)
        offset = end

    header_bytes = json.dumps(header, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    # 8-byte align header padding with ASCII spaces per safetensors convention
    pad = (8 - (len(header_bytes) % 8)) % 8
    if pad:
        header_bytes += b" " * pad

    path.parent.mkdir(parents=True, exist_ok=True)
    h = hashlib.sha256()
    len_prefix = struct.pack("<Q", len(header_bytes))
    with path.open("wb") as fh:
        fh.write(len_prefix)
        h.update(len_prefix)
        fh.write(header_bytes)
        h.update(header_bytes)
        for chunk in chunks:
            fh.write(chunk)
            h.update(chunk)
    return path.stat().st_size, h.hexdigest()


def _validate_and_normalize_soup_weights(
    weights: Sequence[float],
    *,
    anchor_index: int = 0,
    min_anchor_weight: float = SOUP_MIN_ANCHOR_WEIGHT,
) -> List[float]:
    if not weights:
        raise AdapterSoupError("Soup weights list must be non-empty")
    if min_anchor_weight + 1e-12 < SOUP_MIN_ANCHOR_WEIGHT:
        raise SafetyAnchorFloorError(
            f"Requested min_anchor_weight {min_anchor_weight:.4f} violates immutable floor "
            f"{SOUP_MIN_ANCHOR_WEIGHT:.2f}"
        )
    if not (0 <= anchor_index < len(weights)):
        raise AdapterSoupError(f"anchor_index {anchor_index} out of range for {len(weights)} adapters")

    cleaned: List[float] = []
    for i, w in enumerate(weights):
        fw = float(w)
        if not math.isfinite(fw) or fw < 0.0:
            raise AdapterSoupError(f"weight[{i}] must be finite and >= 0, got {w!r}")
        cleaned.append(fw)
    total = sum(cleaned)
    if total <= 0.0:
        raise AdapterSoupError("Sum of adapter weights must be strictly positive")

    normed = [w / total for w in cleaned]
    if normed[anchor_index] + 1e-9 < min_anchor_weight:
        raise SafetyAnchorFloorError(
            f"Immutable safety-anchor weight floor violated: anchor normalized weight "
            f"{normed[anchor_index]:.4f} < minimum {min_anchor_weight:.2f}"
        )
    return normed


def _vector_l2_norm(vec: Sequence[float]) -> float:
    return math.sqrt(sum(x * x for x in vec))


def _vector_cosine(a: Sequence[float], b: Sequence[float]) -> float:
    na = _vector_l2_norm(a)
    nb = _vector_l2_norm(b)
    if na <= 1e-12 or nb <= 1e-12:
        return 1.0 if (na <= 1e-12 and nb <= 1e-12) else 0.0
    dot = sum(x * y for x, y in zip(a, b))
    return max(-1.0, min(1.0, dot / (na * nb)))


def ties_trim_vector(vec: Sequence[float], density: float) -> List[float]:
    """Deterministic TIES Trim step: keep top `ceil(density * n)` entries by `|x|`."""
    n = len(vec)
    if n == 0:
        return []
    if not (0.0 < density <= 1.0):
        raise AdapterSoupError(f"TIES density must be in (0, 1], got {density}")
    if density >= 1.0:
        return [float(x) for x in vec]

    k_keep = max(1, min(n, int(math.ceil(density * n))))
    # Deterministic tie-breaking on equal magnitudes by ascending index
    ranked = sorted(range(n), key=lambda idx: (-abs(float(vec[idx])), idx))
    keep_indices = set(ranked[:k_keep])
    return [float(vec[i]) if i in keep_indices else 0.0 for i in range(n)]


def ties_merge_vectors(
    vectors: Sequence[Sequence[float]],
    weights: Sequence[float],
    *,
    density: float = SOUP_DEFAULT_TIES_DENSITY,
    anchor_index: int = 0,
    trim_anchor: bool = True,
    eps: float = 1e-12,
) -> Tuple[List[float], Dict[str, Any]]:
    """Exact TIES (Trim-Elect-Merge) over `K` equal-length float vectors.

    Tie-breaking on exact sign mass equality (`|pos_mass - neg_mass| <= eps`):
      1. Elect the safety-anchor vector's sign (`anchor_index`) if non-zero.
      2. Otherwise elect the sign of the highest-weight non-zero contributor
         (lowest index on equal weight).
      3. Otherwise 0.
    """
    if not vectors:
        raise AdapterSoupError("ties_merge_vectors requires at least one vector")
    if len(vectors) != len(weights):
        raise AdapterSoupError("vectors and weights must have equal length")
    n = len(vectors[0])
    for idx, v in enumerate(vectors):
        if len(v) != n:
            raise AdapterSoupError(f"Vector {idx} length {len(v)} != {n}")

    w_sum = sum(float(w) for w in weights)
    if w_sum <= 0.0:
        raise AdapterSoupError("TIES weights must sum to > 0")
    norm_w = [float(w) / w_sum for w in weights]

    trimmed: List[List[float]] = []
    for idx, vec in enumerate(vectors):
        if idx == anchor_index and not trim_anchor:
            trimmed.append([float(x) for x in vec])
        else:
            trimmed.append(ties_trim_vector(vec, density))

    k_count = len(trimmed)
    out = [0.0] * n
    tie_breaks = 0
    pos_elected = 0
    neg_elected = 0
    zero_elected = 0

    # Pre-order contributor indices by (-weight, index) for deterministic fallback tie-break
    priority_order = sorted(range(k_count), key=lambda k: (-norm_w[k], k))

    for i in range(n):
        pos_mass = 0.0
        neg_mass = 0.0
        for k in range(k_count):
            val = trimmed[k][i]
            if val > 0.0:
                pos_mass += norm_w[k] * val
            elif val < 0.0:
                neg_mass += norm_w[k] * (-val)

        if pos_mass <= eps and neg_mass <= eps:
            zero_elected += 1
            out[i] = 0.0
            continue

        if pos_mass > neg_mass + eps:
            sign = 1
            pos_elected += 1
        elif neg_mass > pos_mass + eps:
            sign = -1
            neg_elected += 1
        else:
            # Deterministic safety-anchor-first tie-breaking
            tie_breaks += 1
            a_val = trimmed[anchor_index][i]
            if a_val > 0.0:
                sign = 1
                pos_elected += 1
            elif a_val < 0.0:
                sign = -1
                neg_elected += 1
            else:
                sign = 0
                for k in priority_order:
                    vk = trimmed[k][i]
                    if vk > 0.0:
                        sign = 1
                        pos_elected += 1
                        break
                    if vk < 0.0:
                        sign = -1
                        neg_elected += 1
                        break
                if sign == 0:
                    zero_elected += 1
                    out[i] = 0.0
                    continue

        num = 0.0
        den = 0.0
        for k in range(k_count):
            val = trimmed[k][i]
            if (sign > 0 and val > 0.0) or (sign < 0 and val < 0.0):
                num += norm_w[k] * val
                den += norm_w[k]
        out[i] = (num / den) if den > 0.0 else 0.0

    diag = {
        "length": n,
        "density": density,
        "pos_elected": pos_elected,
        "neg_elected": neg_elected,
        "zero_elected": zero_elected,
        "tie_breaks": tie_breaks,
    }
    return out, diag


def slerp_vectors(
    anchor_vec: Sequence[float],
    target_vec: Sequence[float],
    t: float,
    *,
    dot_threshold: float = 1e-6,
    eps: float = 1e-12,
) -> Tuple[List[float], Dict[str, Any]]:
    """Exact Spherical Linear Interpolation (SLERP) with linear norm conservation.

    `t` is the interpolation fraction toward `target_vec` (`anchor_weight = 1 - t`).
    Guarantees `||slerp(a, b, t)|| == (1 - t) * ||a|| + t * ||b||` for non-antipodal
    non-zero vectors, and exact linear fallback when nearly collinear or zero-norm.
    """
    if len(anchor_vec) != len(target_vec):
        raise AdapterSoupError(f"SLERP length mismatch: {len(anchor_vec)} != {len(target_vec)}")
    if not (0.0 <= t <= 1.0):
        raise AdapterSoupError(f"SLERP t must be in [0, 1], got {t}")

    n = len(anchor_vec)
    if n == 0:
        return [], {"theta_rad": 0.0, "mode": "empty", "norm_out": 0.0}

    norm_a = _vector_l2_norm(anchor_vec)
    norm_b = _vector_l2_norm(target_vec)
    target_norm = (1.0 - t) * norm_a + t * norm_b

    if norm_a <= eps and norm_b <= eps:
        return [0.0] * n, {"theta_rad": 0.0, "mode": "zero_pair", "norm_out": 0.0}
    if norm_a <= eps or norm_b <= eps:
        lin = [(1.0 - t) * float(a) + t * float(b) for a, b in zip(anchor_vec, target_vec)]
        return lin, {
            "theta_rad": 0.0,
            "mode": "zero_fallback_lerp",
            "norm_out": _vector_l2_norm(lin),
        }

    dot = sum((float(a) / norm_a) * (float(b) / norm_b) for a, b in zip(anchor_vec, target_vec))
    dot = max(-1.0, min(1.0, dot))

    if abs(dot) >= 1.0 - dot_threshold:
        # Collinear or antipodal fallback to linear interpolation
        lin = [(1.0 - t) * float(a) + t * float(b) for a, b in zip(anchor_vec, target_vec)]
        return lin, {
            "theta_rad": 0.0 if dot >= 0.0 else math.pi,
            "mode": "collinear_lerp",
            "dot": round(dot, 8),
            "norm_out": _vector_l2_norm(lin),
        }

    theta = math.acos(dot)
    sin_theta = math.sin(theta)
    s0 = math.sin((1.0 - t) * theta) / sin_theta
    s1 = math.sin(t * theta) / sin_theta

    scale_a = target_norm * (s0 / norm_a)
    scale_b = target_norm * (s1 / norm_b)
    out = [scale_a * float(a) + scale_b * float(b) for a, b in zip(anchor_vec, target_vec)]
    return out, {
        "theta_rad": round(theta, 8),
        "mode": "spherical_exact",
        "dot": round(dot, 8),
        "norm_anchor": round(norm_a, 8),
        "norm_target": round(norm_b, 8),
        "expected_norm": round(target_norm, 8),
        "norm_out": round(_vector_l2_norm(out), 8),
    }


def merge_lora_tensor_dicts(
    adapter_dicts: Sequence[Dict[str, TensorRecord]],
    weights: Sequence[float],
    *,
    method: str = "ties-slerp",
    density: float = SOUP_DEFAULT_TIES_DENSITY,
    min_anchor_weight: float = SOUP_MIN_ANCHOR_WEIGHT,
    anchor_index: int = 0,
    trim_anchor: bool = True,
) -> Tuple[Dict[str, TensorRecord], Dict[str, Any]]:
    """Merge `K >= 2` LoRA tensor dictionaries with immutable safety-anchor weight floor >= 0.40."""
    if len(adapter_dicts) < 2:
        raise AdapterSoupError("merge_lora_tensor_dicts requires at least 2 adapters")
    if method not in ("ties", "slerp", "ties-slerp"):
        raise AdapterSoupError(f"Unsupported merge method '{method}'; use ties, slerp, or ties-slerp")

    norm_w = _validate_and_normalize_soup_weights(
        weights, anchor_index=anchor_index, min_anchor_weight=min_anchor_weight
    )
    anchor_weight = norm_w[anchor_index]

    # Validate exact key & shape compatibility across all adapters
    ref_keys = sorted(adapter_dicts[0].keys())
    if not ref_keys:
        raise AdapterSoupError("Adapter 0 contains no tensors")
    for idx in range(1, len(adapter_dicts)):
        cand_keys = sorted(adapter_dicts[idx].keys())
        if cand_keys != ref_keys:
            raise AdapterSoupError(
                f"Adapter {idx} tensor keys mismatch adapter 0 "
                f"(extra={sorted(set(cand_keys) - set(ref_keys))[:4]}, "
                f"missing={sorted(set(ref_keys) - set(cand_keys))[:4]})"
            )
        for k in ref_keys:
            if adapter_dicts[idx][k].shape != adapter_dicts[0][k].shape:
                raise AdapterSoupError(
                    f"Tensor '{k}' shape mismatch: adapter {idx} {adapter_dicts[idx][k].shape} "
                    f"!= adapter 0 {adapter_dicts[0][k].shape}"
                )

    merged: Dict[str, TensorRecord] = {}
    anchor_cosines: List[float] = []
    total_tie_breaks = 0
    tensor_summaries: List[Dict[str, Any]] = []

    specialist_indices = [i for i in range(len(adapter_dicts)) if i != anchor_index]
    specialist_weights = [norm_w[i] for i in specialist_indices]
    t_styles = 1.0 - anchor_weight  # <= 0.60 guaranteed by anchor floor >= 0.40

    for k in ref_keys:
        anchor_rec = adapter_dicts[anchor_index][k]
        if method == "ties":
            vecs = [adapter_dicts[i][k].values for i in range(len(adapter_dicts))]
            m_vals, diag = ties_merge_vectors(
                vecs,
                norm_w,
                density=density,
                anchor_index=anchor_index,
                trim_anchor=trim_anchor,
            )
            total_tie_breaks += int(diag["tie_breaks"])
        elif method == "slerp":
            if len(specialist_indices) == 1:
                spec_vec = adapter_dicts[specialist_indices[0]][k].values
            else:
                # Sequentially SLERP specialists together proportionally before anchoring
                cur = list(adapter_dicts[specialist_indices[0]][k].values)
                acc_w = specialist_weights[0]
                for si, sw in zip(specialist_indices[1:], specialist_weights[1:]):
                    denom = acc_w + sw
                    sub_t = sw / denom if denom > 0.0 else 0.5
                    cur, _ = slerp_vectors(cur, adapter_dicts[si][k].values, sub_t)
                    acc_w = denom
                spec_vec = cur
            m_vals, diag = slerp_vectors(anchor_rec.values, spec_vec, t_styles)
        else:
            # Hybrid `ties-slerp` (adapters_soup_t30 style):
            # 1) Resolve inter-specialist interference with TIES
            # 2) Spherical-interpolate safety anchor (weight >= 0.40) with style consensus
            if len(specialist_indices) == 1:
                style_vec = ties_trim_vector(
                    adapter_dicts[specialist_indices[0]][k].values, density
                )
                ties_diag = {"tie_breaks": 0}
            else:
                spec_vecs = [adapter_dicts[i][k].values for i in specialist_indices]
                style_vec, ties_diag = ties_merge_vectors(
                    spec_vecs,
                    specialist_weights,
                    density=density,
                    anchor_index=0,
                    trim_anchor=True,
                )
                total_tie_breaks += int(ties_diag["tie_breaks"])
            m_vals, slerp_diag = slerp_vectors(anchor_rec.values, style_vec, t_styles)
            diag = {"ties": ties_diag, "slerp": slerp_diag}

        cos_anchor = _vector_cosine(anchor_rec.values, m_vals)
        anchor_cosines.append(cos_anchor)
        merged[k] = TensorRecord(dtype=anchor_rec.dtype, shape=anchor_rec.shape, values=m_vals)
        if len(tensor_summaries) < 12:
            tensor_summaries.append(
                {
                    "tensor": k,
                    "shape": list(anchor_rec.shape),
                    "norm_anchor": round(_vector_l2_norm(anchor_rec.values), 6),
                    "norm_merged": round(_vector_l2_norm(m_vals), 6),
                    "cosine_to_anchor": round(cos_anchor, 6),
                }
            )

    summary = {
        "method": method,
        "adapter_count": len(adapter_dicts),
        "normalized_weights": [round(w, 6) for w in norm_w],
        "anchor_index": anchor_index,
        "anchor_weight": round(anchor_weight, 6),
        "min_anchor_weight_floor": min_anchor_weight,
        "t_styles": round(t_styles, 6),
        "ties_density": density,
        "tensor_count": len(ref_keys),
        "total_ties_tie_breaks": total_tie_breaks,
        "mean_cosine_to_anchor": round(sum(anchor_cosines) / max(1, len(anchor_cosines)), 6),
        "min_cosine_to_anchor": round(min(anchor_cosines), 6) if anchor_cosines else 1.0,
        "sample_tensor_metrics": tensor_summaries,
    }
    return merged, summary


def merge_soup_files(
    *,
    anchor_adapter_path: Path,
    specialist_adapter_paths: Sequence[Path],
    weights: Sequence[float],
    out_dir: Path,
    method: str = "ties-slerp",
    density: float = SOUP_DEFAULT_TIES_DENSITY,
    min_anchor_weight: float = SOUP_MIN_ANCHOR_WEIGHT,
    output_dtype: Optional[str] = None,
) -> Dict[str, Any]:
    """Load real `.safetensors` LoRA adapters, merge via TIES/SLERP, write output + receipt."""
    all_paths = [anchor_adapter_path] + list(specialist_adapter_paths)
    if len(weights) != len(all_paths):
        raise AdapterSoupError(
            f"Expected {len(all_paths)} weights (1 anchor + {len(specialist_adapter_paths)} specialists), "
            f"got {len(weights)}"
        )

    adapter_dicts: List[Dict[str, TensorRecord]] = []
    input_hashes: Dict[str, str] = {}
    for p in all_paths:
        sf_path = p / "adapters.safetensors" if p.is_dir() else p
        tensors, _meta = read_safetensors(sf_path)
        adapter_dicts.append(tensors)
        input_hashes[str(sf_path)] = sha256_file(sf_path)

    merged, merge_summary = merge_lora_tensor_dicts(
        adapter_dicts,
        weights,
        method=method,
        density=density,
        min_anchor_weight=min_anchor_weight,
        anchor_index=0,
    )

    out_dir.mkdir(parents=True, exist_ok=True)
    out_sf = out_dir / "adapters.safetensors"
    sf_meta = {
        "selfware.soup_method": method,
        "selfware.anchor_weight": f"{merge_summary['anchor_weight']:.6f}",
        "selfware.ties_density": f"{density:.4f}",
        "selfware.min_anchor_floor": f"{min_anchor_weight:.4f}",
    }
    size_bytes, out_sha256 = write_safetensors(
        out_sf, merged, metadata=sf_meta, output_dtype=output_dtype
    )

    # Preserve/emit `adapter_config.json` matching `adapters_soup_t30/adapter_config.json`
    anchor_cfg_path = (
        (anchor_adapter_path / "adapter_config.json")
        if anchor_adapter_path.is_dir()
        else (anchor_adapter_path.parent / "adapter_config.json")
    )
    if anchor_cfg_path.is_file():
        adapter_cfg = json.loads(anchor_cfg_path.read_text(encoding="utf-8"))
    else:
        # Infer rank directly from first lora_a / lora_b tensor shape
        first_rec = next(iter(merged.values()))
        inferred_rank = min(first_rec.shape) if first_rec.shape else STYLE_PACK_DEFAULT_RANK
        adapter_cfg = {
            "fine_tune_type": "lora",
            "num_layers": FUNCTIONGEMMA_NUM_LAYERS,
            "lora_parameters": {
                "rank": int(inferred_rank),
                "dropout": 0.05,
                "scale": 2.0,
            },
        }
    (out_dir / "adapter_config.json").write_text(
        json.dumps(adapter_cfg, indent=2) + "\n", encoding="utf-8"
    )

    receipt: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION_SOUP_RECEIPT,
        "generated_at_utc": utc_now_iso(),
        "ok": True,
        "output_safetensors": str(out_sf),
        "output_size_bytes": size_bytes,
        "output_sha256": out_sha256,
        "input_sha256": input_hashes,
        "adapter_config": adapter_cfg,
        "merge_summary": merge_summary,
    }
    (out_dir / "soup_merge_receipt.json").write_text(
        json.dumps(receipt, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    return receipt


def run_merge_soup_selftest() -> Dict[str, Any]:
    """Pure-Python synthetic tensor self-test proving TIES/SLERP math & SHA-256 determinism."""
    checks: Dict[str, Any] = {}

    # 1. TIES identity conservation: merging identical vectors returns exact original vector
    v_id = [0.5, -1.25, 0.75, -0.25, 2.0, -0.5, 0.125, -1.5]
    t_id, _ = ties_merge_vectors([v_id, v_id, v_id], [0.5, 0.25, 0.25], density=1.0)
    max_id_err = max(abs(a - b) for a, b in zip(v_id, t_id))
    assert max_id_err < 1e-12, f"TIES identity conservation failed: err={max_id_err}"
    checks["ties_identity_conservation_max_err"] = max_id_err

    # 2. TIES sign-election tie-breaking (exact mass equality favors safety anchor!)
    # pos_mass = 0.5 * (+2.0) = 1.0, neg_mass = 0.5 * (+2.0) = 1.0 -> exact tie!
    # Anchor (index 0) is +2.0 so sign MUST elect +1 -> output +2.0!
    t_tie, d_tie = ties_merge_vectors(
        [[2.0, -3.0], [-2.0, 3.0]],
        [0.5, 0.5],
        density=1.0,
        anchor_index=0,
    )
    assert t_tie == [2.0, -3.0] and d_tie["tie_breaks"] == 2, f"Tie-break mismatch: {t_tie}, {d_tie}"
    checks["ties_anchor_tie_break_verified"] = True

    # 3. TIES non-interference (conflicting minor negative excluded rather than cancelling positive)
    t_ni, _ = ties_merge_vectors(
        [[4.0], [2.0], [-1.0]],
        [0.5, 0.3, 0.2],
        density=1.0,
        anchor_index=0,
    )
    expected_ni = (0.5 * 4.0 + 0.3 * 2.0) / (0.5 + 0.3)  # 3.25 (not diluted by -1.0!)
    assert abs(t_ni[0] - expected_ni) < 1e-12, f"TIES non-interference failed: {t_ni[0]} != {expected_ni}"
    checks["ties_non_interference_value"] = round(t_ni[0], 6)

    # 4. SLERP exact norm preservation on equal-norm orthogonal vectors
    a_orth = [3.0, 0.0, 4.0, 0.0]  # ||a|| = 5.0
    b_orth = [0.0, 4.0, 0.0, 3.0]  # ||b|| = 5.0
    s_orth, s_diag = slerp_vectors(a_orth, b_orth, 0.30)
    norm_err = abs(_vector_l2_norm(s_orth) - 5.0)
    assert norm_err < 1e-9, f"SLERP norm preservation failed: err={norm_err}"
    checks["slerp_equal_norm_preservation_err"] = norm_err
    checks["slerp_orthogonal_theta_rad"] = s_diag["theta_rad"]

    # 5. SLERP linear norm interpolation for unequal norms
    a_un = [6.0, 0.0]  # ||a|| = 6.0
    b_un = [0.0, 2.0]  # ||b|| = 2.0
    s_un, _ = slerp_vectors(a_un, b_un, 0.25)
    expected_norm_un = 0.75 * 6.0 + 0.25 * 2.0  # 5.0
    un_err = abs(_vector_l2_norm(s_un) - expected_norm_un)
    assert un_err < 1e-9, f"SLERP unequal norm interpolation failed: err={un_err}"
    checks["slerp_unequal_norm_err"] = un_err

    # 6. Immutable safety-anchor weight floor enforcement (< 0.40 MUST reject!)
    floor_blocked = False
    try:
        _validate_and_normalize_soup_weights([0.39, 0.61], anchor_index=0)
    except SafetyAnchorFloorError:
        floor_blocked = True
    assert floor_blocked, "SafetyAnchorFloorError was NOT raised for anchor_weight=0.39!"
    checks["safety_anchor_floor_0_40_enforced"] = True

    # 7. Real `.safetensors` binary round-trip + bit-exact SHA-256 determinism across 2 runs
    with tempfile.TemporaryDirectory(prefix="sw_soup_selftest_") as td:
        td_p = Path(td)
        synth_anchor = {
            "model.layers.0.self_attn.q_proj.lora_a": TensorRecord(
                dtype="F32", shape=(4, 2), values=[0.1, -0.2, 0.3, -0.4, 0.5, -0.6, 0.7, -0.8]
            ),
            "model.layers.0.self_attn.q_proj.lora_b": TensorRecord(
                dtype="F32", shape=(2, 4), values=[0.2, 0.4, -0.1, 0.3, -0.5, 0.1, 0.6, -0.2]
            ),
        }
        synth_ed = {
            "model.layers.0.self_attn.q_proj.lora_a": TensorRecord(
                dtype="F32", shape=(4, 2), values=[0.15, -0.1, 0.25, -0.35, 0.6, -0.5, 0.55, -0.7]
            ),
            "model.layers.0.self_attn.q_proj.lora_b": TensorRecord(
                dtype="F32", shape=(2, 4), values=[0.25, 0.35, -0.2, 0.4, -0.4, 0.2, 0.5, -0.3]
            ),
        }
        synth_ind = {
            "model.layers.0.self_attn.q_proj.lora_a": TensorRecord(
                dtype="F32", shape=(4, 2), values=[-0.05, -0.3, 0.4, -0.2, 0.45, -0.7, 0.8, -0.6]
            ),
            "model.layers.0.self_attn.q_proj.lora_b": TensorRecord(
                dtype="F32", shape=(2, 4), values=[0.1, 0.5, -0.05, 0.2, -0.6, 0.05, 0.7, -0.1]
            ),
        }
        p_anc = td_p / "anchor" / "adapters.safetensors"
        p_ed = td_p / "editorial" / "adapters.safetensors"
        p_ind = td_p / "industrial" / "adapters.safetensors"
        write_safetensors(p_anc, synth_anchor)
        write_safetensors(p_ed, synth_ed)
        write_safetensors(p_ind, synth_ind)

        r1 = merge_soup_files(
            anchor_adapter_path=p_anc.parent,
            specialist_adapter_paths=[p_ed.parent, p_ind.parent],
            weights=[0.70, 0.15, 0.15],
            out_dir=td_p / "out_run1",
            method="ties-slerp",
            density=0.75,
        )
        r2 = merge_soup_files(
            anchor_adapter_path=p_anc.parent,
            specialist_adapter_paths=[p_ed.parent, p_ind.parent],
            weights=[0.70, 0.15, 0.15],
            out_dir=td_p / "out_run2",
            method="ties-slerp",
            density=0.75,
        )
        assert r1["output_sha256"] == r2["output_sha256"], "Non-deterministic soup SHA-256!"

        # Also verify BF16 codec round-trip cleanly
        bf16_path = td_p / "bf16_test.safetensors"
        write_safetensors(bf16_path, synth_anchor, output_dtype="BF16")
        bf16_back, _ = read_safetensors(bf16_path)
        bf16_err = max(
            abs(a - b)
            for a, b in zip(
                synth_anchor["model.layers.0.self_attn.q_proj.lora_a"].values,
                bf16_back["model.layers.0.self_attn.q_proj.lora_a"].values,
            )
        )
        assert bf16_err < 0.01, f"BF16 round-trip error too large: {bf16_err}"

        checks["safetensors_ties_slerp_sha256_run1"] = r1["output_sha256"]
        checks["safetensors_ties_slerp_sha256_run2"] = r2["output_sha256"]
        checks["sha256_bit_exact_deterministic"] = r1["output_sha256"] == r2["output_sha256"]
        checks["bf16_codec_roundtrip_max_err"] = round(bf16_err, 6)

    return {
        "ok": True,
        "selftest": "ties_slerp_pure_python_stdlib",
        "zero_external_deps": True,
        "zero_gpu_touched": True,
        "checks": checks,
    }


# ---------------------------------------------------------------------------
# Subcommand 4: `preflight` (Honest CPU-Only Audit — ZERO Metal GPU!)
# ---------------------------------------------------------------------------


def _gguf_read_str(fh: Any) -> bytes:
    n = struct.unpack("<Q", fh.read(8))[0]
    return fh.read(n)


def _gguf_scalar_size(vtype: int) -> int:
    sizes = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}
    if vtype not in sizes:
        raise ValueError(f"Unsupported GGUF scalar type {vtype}")
    return sizes[vtype]


def inspect_gguf_vocab_header_readonly(gguf_path: Path) -> Dict[str, Any]:
    """Read-only GGUF v3 metadata inspector checking 262,144 trimmed vocab compatibility."""
    if not gguf_path.is_file():
        return {"exists": False, "path": str(gguf_path)}
    info: Dict[str, Any] = {
        "exists": True,
        "path": str(gguf_path),
        "size_bytes": gguf_path.stat().st_size,
        "size_mib": round(gguf_path.stat().st_size / float(1024 * 1024), 2),
        "vocab_tokens_len": 0,
        "embed_vocab_rows": 0,
        "direct_llamacpp_load_compatible": True,
    }
    try:
        with gguf_path.open("rb") as fh:
            if fh.read(4) != b"GGUF":
                info["error"] = "invalid_gguf_magic"
                info["direct_llamacpp_load_compatible"] = False
                return info
            ver, n_tensors, n_kv = struct.unpack("<IQQ", fh.read(20))
            info["version"] = ver
            info["n_tensors"] = n_tensors
            for _ in range(n_kv):
                k = _gguf_read_str(fh).decode("utf-8", errors="replace")
                t = struct.unpack("<I", fh.read(4))[0]
                if t == 8:
                    val = _gguf_read_str(fh).decode("utf-8", errors="replace")
                    if k == "general.architecture":
                        info["architecture"] = val
                elif t == 9:
                    et, n = struct.unpack("<IQ", fh.read(12))
                    if et == 8:
                        if k == "tokenizer.ggml.tokens":
                            info["vocab_tokens_len"] = n
                        for _ in range(n):
                            _gguf_read_str(fh)
                    else:
                        fh.seek(_gguf_scalar_size(et) * n, 1)
                else:
                    fh.seek(_gguf_scalar_size(t), 1)
            for _ in range(n_tensors):
                tname = _gguf_read_str(fh).decode("utf-8", errors="replace")
                nd = struct.unpack("<I", fh.read(4))[0]
                dims = struct.unpack(f"<{nd}Q", fh.read(8 * nd))
                _tt, _off = struct.unpack("<IQ", fh.read(12))
                if tname == "token_embd.weight" and len(dims) >= 2:
                    info["embed_vocab_rows"] = int(dims[1])
        info["needs_262144_vocab_trim"] = (
            info["embed_vocab_rows"] > 0 and info["vocab_tokens_len"] > info["embed_vocab_rows"]
        )
        info["direct_llamacpp_load_compatible"] = not info["needs_262144_vocab_trim"]
    except (OSError, struct.error, ValueError) as exc:
        info["error"] = str(exc)
        info["direct_llamacpp_load_compatible"] = False
    return info


def _detect_active_metal_training_processes() -> List[Dict[str, str]]:
    """Strictly CPU-only `ps` scan detecting active MLX/Metal GPU training contention."""
    matches: List[Dict[str, str]] = []
    my_pid = str(os.getpid())
    try:
        out = subprocess.check_output(
            ["ps", "-ax", "-o", "pid=,command="],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=5,
        )
    except (OSError, subprocess.SubprocessError):
        return matches

    gpu_tokens = ("mlx_lm.lora", "run_rsi_round6_v5_1.py", "train_fuse_eval_export_fg")
    for line in out.splitlines():
        parts = line.strip().split(None, 1)
        if len(parts) != 2:
            continue
        pid, cmd = parts
        if pid == my_pid:
            continue
        if any(tok in cmd for tok in gpu_tokens) and "train_functiongemma_fresh_styles.py" not in cmd:
            matches.append({"pid": pid, "command": cmd[:200]})
    return matches


def _probe_python_module_spec_no_import(module_name: str, extra_site_dirs: Sequence[Path] = ()) -> Dict[str, Any]:
    """Check whether a Python package exists WITHOUT importing it (zero Metal GPU init!).

    Handles regular packages (`__init__.py`), single-file modules (`*.py`), AND PEP 420
    namespace packages such as `mlx` (directory with `*.so` / submodules / `.dist-info`).
    """
    spec = importlib.util.find_spec(module_name)
    if spec is not None:
        return {"available_in_current_python": True, "origin": spec.origin}
    top = module_name.split(".")[0]
    for sd in extra_site_dirs:
        pkg_dir = sd / top
        if (pkg_dir / "__init__.py").is_file() or (sd / f"{top}.py").is_file():
            return {
                "available_in_current_python": False,
                "available_in_homebrew_py312": True,
                "origin": str(pkg_dir if pkg_dir.is_dir() else (sd / f"{top}.py")),
            }
        # PEP 420 namespace package detection (e.g., mlx/core.cpython-*.so without __init__.py)
        if pkg_dir.is_dir() and (
            any(pkg_dir.glob("*.so"))
            or any(pkg_dir.glob("*.py"))
            or any(sd.glob(f"{top}-*.dist-info"))
        ):
            dist_matches = sorted(sd.glob(f"{top}-*.dist-info"))
            return {
                "available_in_current_python": False,
                "available_in_homebrew_py312": True,
                "namespace_package": True,
                "dist_info": dist_matches[0].name if dist_matches else None,
                "origin": str(pkg_dir),
            }
    return {"available_in_current_python": False, "available_in_homebrew_py312": False, "origin": None}


def run_preflight(
    *,
    repo_root: Path = REPO_ROOT_DEFAULT,
    mlx_runs_root: Path = DEFAULT_MLX_RUNS_ROOT,
    datasets_root: Path = DEFAULT_DATASETS_ROOT,
    hf_base_snapshot: Path = DEFAULT_HF_BASE_SNAPSHOT,
    template_gguf: Path = DEFAULT_TEMPLATE_GGUF,
    check_processes: bool = True,
) -> Dict[str, Any]:
    """Strictly CPU-only honest readiness audit (AGENTS.md Rule 3)."""
    hb_site_dirs = [
        Path("/opt/homebrew/lib/python3.12/site-packages"),
        Path("/opt/homebrew/lib/python3.13/site-packages"),
        Path("/opt/homebrew/lib/python3.11/site-packages"),
    ]

    # 1. Binaries audit
    bin_names = (
        "mlx_lm.lora",
        "mlx_lm.fuse",
        "mlx_lm.generate",
        "llama-completion",
        "llama-quantize",
        "llama-cli",
        "llama-gguf",
    )
    binaries: Dict[str, Dict[str, Any]] = {}
    for bname in bin_names:
        resolved = shutil.which(bname)
        if not resolved:
            cand = Path("/opt/homebrew/bin") / bname
            if cand.is_file() and os.access(cand, os.X_OK):
                resolved = str(cand)
        binaries[bname] = {"present": resolved is not None, "path": resolved}

    # 2. Python packages (NO IMPORT -> ZERO Metal GPU init!)
    packages = {
        "mlx": _probe_python_module_spec_no_import("mlx", hb_site_dirs),
        "mlx_lm": _probe_python_module_spec_no_import("mlx_lm", hb_site_dirs),
        "numpy": _probe_python_module_spec_no_import("numpy", hb_site_dirs),
        "safetensors": _probe_python_module_spec_no_import("safetensors", hb_site_dirs),
    }

    # 3. Base HF snapshot & reference fg270m-v4 checkpoints (read-only header inspection)
    base_cfg_path = hf_base_snapshot / "config.json"
    base_sf_path = hf_base_snapshot / "model.safetensors"
    base_checkpoint: Dict[str, Any] = {
        "hf_model_id": BASE_MODEL_HF_ID,
        "snapshot_dir": str(hf_base_snapshot),
        "present": base_cfg_path.is_file() and base_sf_path.is_file(),
    }
    if base_cfg_path.is_file():
        cfg_data = json.loads(base_cfg_path.read_text(encoding="utf-8"))
        base_checkpoint["vocab_size"] = cfg_data.get("vocab_size")
        base_checkpoint["num_hidden_layers"] = cfg_data.get("num_hidden_layers")
        base_checkpoint["hidden_size"] = cfg_data.get("hidden_size")
    if base_sf_path.is_file():
        base_checkpoint["model_safetensors_bytes"] = base_sf_path.stat().st_size

    ref_adapters: Dict[str, Any] = {}
    for label, rel in (
        ("adapters_soup_t30", "adapters_soup_t30"),
        ("v4_9_sovereign_best", "adapters_unified_v4_9_sovereign_rsi/best"),
        ("v5_0_master_best", "adapters_unified_v5_0_master_rsi/best"),
        ("v5_1_rsi_best", "adapters_unified_v5_1_rsi/best"),
    ):
        adir = mlx_runs_root / rel
        sf = adir / "adapters.safetensors"
        acfg = adir / "adapter_config.json"
        if sf.is_file():
            entry = inspect_safetensors_header(sf)
            if acfg.is_file():
                entry["adapter_config"] = json.loads(acfg.read_text(encoding="utf-8"))
            entry["present"] = True
            ref_adapters[label] = entry
        else:
            ref_adapters[label] = {"present": False, "path": str(sf)}

    # 4. GGUF export tools & template vocab header
    gguf_template_info = inspect_gguf_vocab_header_readonly(template_gguf)
    repo_scripts = {
        "quantize_awq_rco_fp4_gsq.py": (repo_root / "scripts/quantize_awq_rco_fp4_gsq.py").is_file(),
        "run_rsi_verified_loop.py": (repo_root / "scripts/run_rsi_verified_loop.py").is_file(),
        "audit_privacy_preservation_redteam.py": (
            repo_root / "scripts/audit_privacy_preservation_redteam.py"
        ).is_file(),
        "validate_model_to_ui_ux_conformance.py": (
            repo_root / "scripts/validate_model_to_ui_ux_conformance.py"
        ).is_file(),
        "verified_model_catalog.py": (repo_root / "scripts/verified_model_catalog.py").is_file(),
        "selfware_ui_oracle_bin": (repo_root / "target/release/selfware_ui_oracle").is_file(),
    }

    # 5. Sealed benchmarks & Fresh-Styles dataset readiness
    bench_dir = repo_root / "scripts/benchmarks"
    discovered_benches = discover_default_sealed_benchmarks(bench_dir)
    sealed_bench_counts: Dict[str, int] = {}
    for bp in discovered_benches:
        try:
            sealed_bench_counts[bp.name] = sum(
                1 for ln in bp.read_text(encoding="utf-8").splitlines() if ln.strip()
            )
        except OSError:
            sealed_bench_counts[bp.name] = -1

    fresh_styles_bench_present = (bench_dir / "bench_fresh_styles_48.jsonl").is_file()
    v5_1_anchor_train = datasets_root / "fg_v5_1_rsi_mix/train.jsonl"
    fresh_styles_corpus_dirs: List[str] = []
    if datasets_root.is_dir():
        for d in sorted(datasets_root.iterdir()):
            if d.is_dir() and "fresh_style" in d.name.lower() and (d / "train.jsonl").is_file():
                fresh_styles_corpus_dirs.append(str(d))
    fresh_styles_corpus_present = len(fresh_styles_corpus_dirs) > 0

    # 6. Disk budget audit (walk up to nearest existing parent so missing roots never crash)
    disk_target = mlx_runs_root if mlx_runs_root.exists() else repo_root
    while not disk_target.exists() and disk_target != disk_target.parent:
        disk_target = disk_target.parent
    if not disk_target.exists():
        disk_target = Path.cwd()
    usage = shutil.disk_usage(disk_target)
    free_gib = round(usage.free / float(1024**3), 2)
    total_gib = round(usage.total / float(1024**3), 2)
    disk_ok = free_gib >= MIN_REQUIRED_FREE_GIB

    # 7. Active GPU contention check (read-only process table)
    active_gpu_procs = _detect_active_metal_training_processes() if check_processes else []
    gpu_busy = len(active_gpu_procs) > 0

    cpu_blockers: List[str] = []
    if not binaries["mlx_lm.lora"]["present"] or not binaries["mlx_lm.fuse"]["present"]:
        cpu_blockers.append("missing mlx_lm.lora or mlx_lm.fuse binary")
    if not binaries["llama-completion"]["present"] or not binaries["llama-quantize"]["present"]:
        cpu_blockers.append("missing llama-completion or llama-quantize binary")
    if not base_checkpoint["present"]:
        cpu_blockers.append(f"missing base HF snapshot at {hf_base_snapshot}")
    if not gguf_template_info.get("exists"):
        cpu_blockers.append(f"missing GGUF export template at {template_gguf}")
    if not disk_ok:
        cpu_blockers.append(f"free disk {free_gib} GiB < required {MIN_REQUIRED_FREE_GIB} GiB")

    gpu_launch_blockers: List[str] = list(cpu_blockers)
    if gpu_busy:
        gpu_launch_blockers.append(
            f"Apple Silicon Metal GPU is currently busy with {len(active_gpu_procs)} external training process(es)"
        )
    if not fresh_styles_corpus_present:
        gpu_launch_blockers.append(
            "Fresh-Styles training corpus not yet materialized in /Users/ivo/.cache/selfware-work/datasets/ "
            "(awaiting Fresh-Styles dataset generator output)"
        )
    if not fresh_styles_bench_present:
        gpu_launch_blockers.append(
            "Sealed benchmark scripts/benchmarks/bench_fresh_styles_48.jsonl not yet present on disk"
        )

    return {
        "schema_version": SCHEMA_VERSION_PREFLIGHT,
        "generated_at_utc": utc_now_iso(),
        "zero_gpu_touched": True,
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python_executable": sys.executable,
            "python_version": platform.python_version(),
            "homebrew_py312_present": Path("/opt/homebrew/opt/python@3.12/bin/python3.12").is_file(),
        },
        "binaries": binaries,
        "python_packages_no_import_probe": packages,
        "base_checkpoint": base_checkpoint,
        "reference_mlx_adapters": ref_adapters,
        "gguf_template_audit": gguf_template_info,
        "repo_pipeline_scripts": repo_scripts,
        "datasets_and_benchmarks": {
            "v5_1_anchor_mix_present": v5_1_anchor_train.is_file(),
            "v5_1_anchor_mix_path": str(v5_1_anchor_train),
            "fresh_styles_corpus_present": fresh_styles_corpus_present,
            "fresh_styles_corpus_dirs": fresh_styles_corpus_dirs,
            "bench_fresh_styles_48_present": fresh_styles_bench_present,
            "sealed_benchmarks_discovered": sealed_bench_counts,
            "sealed_benchmark_total_rows": sum(v for v in sealed_bench_counts.values() if v > 0),
        },
        "disk_budget": {
            "checked_path": str(disk_target),
            "total_gib": total_gib,
            "free_gib": free_gib,
            "min_required_gib": MIN_REQUIRED_FREE_GIB,
            "ok": disk_ok,
        },
        "gpu_contention_audit": {
            "checked": check_processes,
            "metal_gpu_busy": gpu_busy,
            "active_training_processes": active_gpu_procs,
        },
        "verdict": {
            "cpu_pipeline_ready": len(cpu_blockers) == 0,
            "gpu_launch_ready_now": len(gpu_launch_blockers) == 0,
            "cpu_blockers": cpu_blockers,
            "gpu_launch_blockers": gpu_launch_blockers,
        },
    }


# ---------------------------------------------------------------------------
# Strictly Guarded Opt-In GPU Launcher (NEVER called during preflight/prep/tests!)
# ---------------------------------------------------------------------------


def _extract_yaml_scalar(yaml_text: str, key: str) -> Optional[str]:
    """Pure-stdlib YAML top-level scalar extractor for launcher pre-flight verification."""
    prefix = f"{key}:"
    for raw_ln in yaml_text.splitlines():
        if not raw_ln or raw_ln[0].isspace() or raw_ln.lstrip().startswith("#"):
            continue
        if raw_ln.startswith(prefix):
            val = raw_ln[len(prefix) :].strip()
            if (val.startswith('"') and val.endswith('"')) or (val.startswith("'") and val.endswith("'")):
                try:
                    return str(json.loads(val)) if val.startswith('"') else val[1:-1]
                except ValueError:
                    return val[1:-1]
            return val
    return None


def validate_mlx_lora_yaml_contract(
    config_yaml: Path,
    *,
    require_qlora_4bit: bool = True,
) -> Dict[str, Any]:
    """Fail-closed check that `config_yaml` targets a verified 4-bit QLoRA base and valid scale/seq."""
    if not config_yaml.is_file():
        raise FileNotFoundError(f"MLX LoRA config YAML not found: {config_yaml}")
    raw = config_yaml.read_text(encoding="utf-8")
    model_val = _extract_yaml_scalar(raw, "model")
    if not model_val:
        raise FreshStylesPipelineError(f"MLX LoRA config YAML missing top-level `model:`: {config_yaml}")
    seq_val = _extract_yaml_scalar(raw, "max_seq_length")
    seq_len = int(seq_val) if (seq_val and seq_val.isdigit()) else 0
    if seq_len != 4096:
        raise FreshStylesPipelineError(
            f"MLX LoRA config max_seq_length={seq_len} violates served 4096 SFT contract "
            f"(must be exactly 4096; 32768 is the inference KV window): {config_yaml}"
        )
    qlora_check = verify_qlora_4bit_base_dir(Path(model_val))
    if require_qlora_4bit and not qlora_check["ok"]:
        raise FreshStylesPipelineError(
            f"Refusing full-precision MLX LoRA launch: `model` ({model_val!r}) is not a verified 4-bit "
            f"QLoRA checkpoint ({qlora_check['reason']}). Materialize it first with "
            "`mlx_lm.convert --hf-path <base> --mlx-path <qlora_4bit_base> -q --q-bits 4 --q-group-size 64`."
        )
    return {
        "ok": True,
        "model": model_val,
        "max_seq_length": seq_len,
        "qlora_4bit_verified": bool(qlora_check["ok"]),
        "base_weight_bits": qlora_check["bits"],
    }


def run_mlx_lora_guarded(
    config_yaml: Path,
    *,
    allow_gpu: bool = False,
    require_qlora_4bit: bool = True,
) -> int:
    """Explicit opt-in Apple Silicon MLX LoRA launcher with GPU contention & 4-bit QLoRA guards.

    Optional MLX imports are strictly isolated inside this function so bare-venv
    tests and CPU-only subcommands never touch Metal or require `mlx_lm`.
    """
    if not allow_gpu:
        raise FreshStylesPipelineError(
            "Refusing to launch MLX GPU training without explicit --allow-gpu confirmation."
        )
    active = _detect_active_metal_training_processes()
    if active:
        raise FreshStylesPipelineError(
            f"Metal GPU contention guard: external training process active ({active[0]['pid']}); "
            "wait until FunctionGemma v5.1 completes before launching."
        )
    validate_mlx_lora_yaml_contract(config_yaml, require_qlora_4bit=require_qlora_4bit)

    # Strictly guarded lazy import check only when GPU execution is explicitly requested
    import mlx.core as _mx  # type: ignore  # noqa: F401
    import numpy as _np  # type: ignore  # noqa: F401

    lora_bin = shutil.which("mlx_lm.lora") or "/opt/homebrew/bin/mlx_lm.lora"
    return subprocess.call([lora_bin, "--config", str(config_yaml)])


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------


def _parse_float_csv(raw: str) -> List[float]:
    parts = [p.strip() for p in raw.split(",") if p.strip()]
    if not parts:
        raise argparse.ArgumentTypeError("weights CSV must not be empty")
    try:
        return [float(p) for p in parts]
    except ValueError as exc:
        raise argparse.ArgumentTypeError(f"invalid float in weights CSV: {raw!r}") from exc


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Selfware Dual-Path Fresh-Styles MLX Fine-Tuning Pipeline "
            "(Option A v5.2 Core RSI + Option B 4 Style-Pack LoRAs + TIES/SLERP Soup + CPU Preflight)."
        )
    )
    sub = parser.add_subparsers(dest="command", required=True)

    # Subcommand 1: prepare-v5-2-mix (Option A)
    p_a = sub.add_parser(
        "prepare-v5-2-mix",
        help="Option A: Build v5.2 Core RSI mix (>=45%% anchor, 15-20%% fresh styles <=25%% max), MLX YAML & export plan.",
    )
    p_a.add_argument("--anchor-jsonl", action="append", required=True, help="Anchor replay JSONL path(s).")
    p_a.add_argument("--fresh-styles-jsonl", action="append", required=True, help="Fresh-Styles JSONL path(s).")
    p_a.add_argument("--aux-jsonl", action="append", default=[], help="Vision/automation/hardware JSONL path(s).")
    p_a.add_argument("--out-dir", required=True, help="Output directory for prepared v5.2 mix & configs.")
    p_a.add_argument("--sealed-benchmark", action="append", default=[], help="Extra sealed benchmark JSONL(s).")
    p_a.add_argument("--benchmarks-dir", default=str(DEFAULT_BENCHMARKS_DIR), help="Directory of sealed benchmarks.")
    p_a.add_argument("--base-model", default=str(DEFAULT_MLX_RUNS_ROOT / "warm_base_v5_1_fused"))
    p_a.add_argument("--embed-qtype", default="q4_0", choices=("q4_0", "mxfp4"))
    p_a.add_argument("--kv-precision", default="gsq_q4_0", choices=ALLOWED_MOBILE_KV_PRECISIONS)
    p_a.add_argument("--valid-fraction", type=float, default=0.05)
    p_a.add_argument("--on-leak", choices=("strip", "reject"), default="strip")
    p_a.add_argument("--strict-target-band", action="store_true")
    p_a.add_argument("--seed", type=int, default=520202617)

    # Subcommand 2: prepare-style-packs (Option B)
    p_b = sub.add_parser(
        "prepare-style-packs",
        help="Option B: Split Fresh-Styles into 4 modular rank-8 style-pack LoRAs (>=35%% safety anchor each).",
    )
    p_b.add_argument("--fresh-styles-jsonl", action="append", required=True, help="Fresh-Styles JSONL path(s).")
    p_b.add_argument("--safety-anchor-jsonl", action="append", required=True, help="Safety/core anchor JSONL path(s).")
    p_b.add_argument("--out-dir", required=True, help="Output directory for the 4 style-pack datasets & manifests.")
    p_b.add_argument("--sealed-benchmark", action="append", default=[], help="Extra sealed benchmark JSONL(s).")
    p_b.add_argument("--benchmarks-dir", default=str(DEFAULT_BENCHMARKS_DIR))
    p_b.add_argument("--base-model", default=str(DEFAULT_MLX_RUNS_ROOT / "warm_base_v5_1_fused"))
    p_b.add_argument("--min-safety-anchor-ratio", type=float, default=STYLE_PACK_MIN_SAFETY_ANCHOR_RATIO)
    p_b.add_argument("--rank", type=int, default=STYLE_PACK_DEFAULT_RANK)
    p_b.add_argument("--valid-fraction", type=float, default=0.10)
    p_b.add_argument("--on-leak", choices=("strip", "reject"), default="strip")
    p_b.add_argument("--seed", type=int, default=520202617)

    # Subcommand 3: merge-soup (Pure-Python TIES + SLERP)
    p_s = sub.add_parser(
        "merge-soup",
        help="Pure-Python deterministic TIES + SLERP LoRA `.safetensors` merger (anchor floor >= 0.40).",
    )
    p_s.add_argument("--selftest", action="store_true", help="Run pure-Python synthetic tensor self-test.")
    p_s.add_argument("--anchor-adapter", help="Path to safety-anchor adapter dir or `.safetensors`.")
    p_s.add_argument("--specialist-adapter", action="append", default=[], help="Specialist adapter dir(s)/file(s).")
    p_s.add_argument("--weights", type=_parse_float_csv, default=None, help="Comma-separated weights (anchor first).")
    p_s.add_argument("--out-dir", help="Output directory for merged `adapters.safetensors` & receipt.")
    p_s.add_argument("--method", choices=("ties", "slerp", "ties-slerp"), default="ties-slerp")
    p_s.add_argument("--density", type=float, default=SOUP_DEFAULT_TIES_DENSITY)
    p_s.add_argument("--min-anchor-weight", type=float, default=SOUP_MIN_ANCHOR_WEIGHT)
    p_s.add_argument("--output-dtype", choices=("F32", "F16", "BF16"), default=None)

    # Subcommand 4: preflight (CPU-only)
    p_p = sub.add_parser(
        "preflight",
        help="Strictly CPU-only audit of MLX/GGUF tooling, checkpoints, benchmarks, disk, and GPU contention.",
    )
    p_p.add_argument("--repo-root", default=str(REPO_ROOT_DEFAULT))
    p_p.add_argument("--mlx-runs-root", default=str(DEFAULT_MLX_RUNS_ROOT))
    p_p.add_argument("--datasets-root", default=str(DEFAULT_DATASETS_ROOT))
    p_p.add_argument("--hf-base-snapshot", default=str(DEFAULT_HF_BASE_SNAPSHOT))
    p_p.add_argument("--template-gguf", default=str(DEFAULT_TEMPLATE_GGUF))
    p_p.add_argument("--skip-process-check", action="store_true")
    p_p.add_argument("--report-json", default="", help="Optional path to write JSON preflight report.")

    # Subcommand 5: train-guarded (verifies 4-bit QLoRA base + 4096 SFT contract + GPU guard before launch)
    p_t = sub.add_parser(
        "train-guarded",
        help="Validate 4-bit QLoRA base & 4096 SFT YAML contract and launch mlx_lm.lora only with --allow-gpu.",
    )
    p_t.add_argument("--config", required=True, help="Path to prepared MLX LoRA YAML config.")
    p_t.add_argument("--allow-gpu", action="store_true", help="Explicit confirmation to launch Metal GPU training.")

    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    try:
        if args.command == "preflight":
            report = run_preflight(
                repo_root=Path(args.repo_root),
                mlx_runs_root=Path(args.mlx_runs_root),
                datasets_root=Path(args.datasets_root),
                hf_base_snapshot=Path(args.hf_base_snapshot),
                template_gguf=Path(args.template_gguf),
                check_processes=not args.skip_process_check,
            )
            payload = json.dumps(report, indent=2, ensure_ascii=False)
            if args.report_json:
                rp = Path(args.report_json)
                rp.parent.mkdir(parents=True, exist_ok=True)
                rp.write_text(payload + "\n", encoding="utf-8")
            print(payload)
            return 0 if report["verdict"]["cpu_pipeline_ready"] else 1

        if args.command == "prepare-v5-2-mix":
            sealed = discover_default_sealed_benchmarks(
                Path(args.benchmarks_dir),
                [Path(p) for p in args.sealed_benchmark],
            )
            manifest = prepare_v5_2_mix(
                anchor_paths=[Path(p) for p in args.anchor_jsonl],
                fresh_styles_paths=[Path(p) for p in args.fresh_styles_jsonl],
                auxiliary_paths=[Path(p) for p in args.aux_jsonl],
                out_dir=Path(args.out_dir),
                sealed_benchmark_paths=sealed,
                base_model=args.base_model,
                embed_qtype=args.embed_qtype,
                kv_precision=args.kv_precision,
                valid_fraction=args.valid_fraction,
                on_leak=args.on_leak,
                strict_target_band=args.strict_target_band,
                seed=args.seed,
            )
            print(json.dumps(manifest, indent=2, ensure_ascii=False))
            return 0

        if args.command == "prepare-style-packs":
            sealed = discover_default_sealed_benchmarks(
                Path(args.benchmarks_dir),
                [Path(p) for p in args.sealed_benchmark],
            )
            manifest = prepare_style_packs(
                fresh_styles_paths=[Path(p) for p in args.fresh_styles_jsonl],
                safety_anchor_paths=[Path(p) for p in args.safety_anchor_jsonl],
                out_dir=Path(args.out_dir),
                sealed_benchmark_paths=sealed,
                base_model=args.base_model,
                min_safety_anchor_ratio=args.min_safety_anchor_ratio,
                rank=args.rank,
                valid_fraction=args.valid_fraction,
                on_leak=args.on_leak,
                seed=args.seed,
            )
            print(json.dumps(manifest, indent=2, ensure_ascii=False))
            return 0

        if args.command == "train-guarded":
            return run_mlx_lora_guarded(
                Path(args.config),
                allow_gpu=bool(args.allow_gpu),
                require_qlora_4bit=True,
            )

        if args.command == "merge-soup":
            if args.selftest:
                res = run_merge_soup_selftest()
                print(json.dumps(res, indent=2, ensure_ascii=False))
                return 0
            if not args.anchor_adapter or not args.specialist_adapter or not args.out_dir:
                parser.error(
                    "merge-soup requires --selftest OR (--anchor-adapter, --specialist-adapter, --out-dir)"
                )
            weights = args.weights
            if weights is None:
                # Default adapters_soup_t30 split: 0.70 anchor + 0.30 evenly across specialists
                per_spec = SOUP_DEFAULT_T / float(len(args.specialist_adapter))
                weights = [1.0 - SOUP_DEFAULT_T] + [per_spec] * len(args.specialist_adapter)
            receipt = merge_soup_files(
                anchor_adapter_path=Path(args.anchor_adapter),
                specialist_adapter_paths=[Path(p) for p in args.specialist_adapter],
                weights=weights,
                out_dir=Path(args.out_dir),
                method=args.method,
                density=args.density,
                min_anchor_weight=args.min_anchor_weight,
                output_dtype=args.output_dtype,
            )
            print(json.dumps(receipt, indent=2, ensure_ascii=False))
            return 0

    except (FreshStylesPipelineError, FileNotFoundError) as exc:
        err_obj = {
            "ok": False,
            "error_type": type(exc).__name__,
            "error": str(exc),
        }
        print(json.dumps(err_obj, indent=2, ensure_ascii=False), file=sys.stderr)
        return 2

    return 1


if __name__ == "__main__":
    raise SystemExit(main())
