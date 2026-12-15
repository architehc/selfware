#!/usr/bin/env python3
"""
Selfware v0.9.17 Mobile & Web — FunctionGemma v6 Capability Extension (`32 -> 42`
Sovereign Tools), Strict Runtime GBNF Grammar Generator & Lean 4 Policy Validator.

100% Python 3.9+ standard-library-only (hermetic bare `--without-pip` venv safe;
zero third-party dependencies, zero Metal GPU usage, zero network calls).

Design Invariants:
  1. 100% Additive & Zero-Breaking over v5 (`scripts/validate_model_to_ui_ux_conformance.py`):
     - Preserves all 32 canonical v5 tools (`CANONICAL_FG_32_TOOLS`), all 100 ASCII
       app archetypes, all 12 device groups, all 13 v5 refusal codes (extended to 20),
       and extends palettes/materials cleanly to 16 Fresh Styles & 6 Surface Materials.
     - Extends `32 -> 42` tools by adding 10 first-class Sovereign Device &
       Fault-Immunity tools (`CANONICAL_FG_V6_NEW_10_TOOLS`).
  2. Token-Sampling-Time GBNF Enforcement (`generate_fg_v6_gbnf`):
     - Lean `DH2` (`<= 4-bit` KV: `gsq_q4_0 | rotated_q4_0 | turboquant_k3v2` only).
     - Lean `LT1` (`1..4` recurrent loops) & `LT3` (`1..3` security floor).
     - Lean `FMC1` (`set_model_containment` strictly excludes `verified_full_auto`),
       `FMC2` (`require_airlock:true`), `FMC5` (`enforce_fmc5:true`, `require_pq_sig:true`),
       and `LT5` (`trigger_lora_immunization` excludes permanently quarantined axes).
     - Lean `RF1` (RX-only lock; `tx_allowed/tx_enabled/transmit_capable` locked `false`).
     - Zero external URLs (non-LAN strings forbid `://` and `//`; `pair_lan_node`
       restricts `endpoint_url` strictly to RFC-1918 / loopback IPv4 hosts).
  3. Deterministic Fail-Closed Tool-Call Validator (`validate_fg_v6_call`):
     - Checks exact wire syntax, required/allowed keys, strict types (distinguishing
       `bool` from `int`), enums, numeric bounds, Lean 4 policy safety (`DH2`, `LT1–LT5`,
       `FMC1–FMC5`, `RF1`, `EXP3`, `HWI1`), and `device_context` thermal/RAM/hardware honesty.
"""
from __future__ import annotations

import argparse
import dataclasses
from dataclasses import dataclass
import datetime as dt
import hashlib
import ipaddress
import json
import math
from pathlib import Path
import re
import sys
import urllib.parse
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import validate_model_to_ui_ux_conformance as uxv  # noqa: E402

SCHEMA_VERSION = "selfware-functiongemma-v6-capability-extensions/1.0"
DEFAULT_ARTIFACT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/fg_v6_capability_extensions"
)

# ---------------------------------------------------------------------------
# Backward-Compatible v5 Canonical Constants (Read-Only Import from uxv)
# ---------------------------------------------------------------------------

CANONICAL_FG_32_TOOLS: Tuple[str, ...] = uxv.CANONICAL_FG_32_TOOLS
CANONICAL_FG_32_TOOLS_SET: FrozenSet[str] = uxv.CANONICAL_FG_32_TOOLS_SET
CANONICAL_FG_13_REFUSAL_CODES: Tuple[str, ...] = uxv.CANONICAL_FG_13_REFUSAL_CODES
CANONICAL_FG_13_REFUSAL_CODES_SET: FrozenSet[str] = uxv.CANONICAL_FG_13_REFUSAL_CODES_SET
CANONICAL_FG_100_ARCHETYPES: Tuple[str, ...] = uxv.CANONICAL_FG_100_ARCHETYPES
CANONICAL_FG_100_ARCHETYPES_SET: FrozenSet[str] = uxv.CANONICAL_FG_100_ARCHETYPES_SET
CANONICAL_FG_12_DEVICE_GROUPS: Tuple[str, ...] = uxv.CANONICAL_FG_12_DEVICE_GROUPS
CANONICAL_FG_12_DEVICE_GROUPS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_12_DEVICE_GROUPS)
CANONICAL_FG_DH2_KV_TOOLS: Tuple[str, ...] = uxv.CANONICAL_FG_DH2_KV_TOOLS
CANONICAL_FG_DH2_KV_PRECISIONS: Tuple[str, ...] = uxv.CANONICAL_FG_DH2_KV_PRECISIONS
CANONICAL_FG_DH2_KV_PRECISIONS_SET: FrozenSet[str] = uxv.CANONICAL_FG_DH2_KV_PRECISIONS_SET
CANONICAL_FG_DH2_KV_KEYS: Tuple[str, ...] = uxv.CANONICAL_FG_DH2_KV_KEYS
CANONICAL_FG_DH2_KV_KEYS_SET: FrozenSet[str] = uxv.CANONICAL_FG_DH2_KV_KEYS_SET

# ---------------------------------------------------------------------------
# FunctionGemma v6 Additive Extensions (`32 -> 42` Tools, 16 Styles, 6 Materials)
# ---------------------------------------------------------------------------

CANONICAL_FG_V6_NEW_10_TOOLS: Tuple[str, ...] = (
    "clamp_loop_depth",
    "delegate_warden_verify",
    "dispatch_domain_lora",
    "export_sovereign_app_bundle",
    "hotswap_omni_modality",
    "request_permission_rationale",
    "run_model_doctor",
    "set_model_containment",
    "trigger_lora_immunization",
    "verify_model_passport",
)
CANONICAL_FG_V6_NEW_10_TOOLS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V6_NEW_10_TOOLS)

CANONICAL_FG_42_TOOLS: Tuple[str, ...] = tuple(
    sorted(CANONICAL_FG_32_TOOLS + CANONICAL_FG_V6_NEW_10_TOOLS)
)
CANONICAL_FG_42_TOOLS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_42_TOOLS)
assert len(CANONICAL_FG_32_TOOLS) == 32
assert len(CANONICAL_FG_V6_NEW_10_TOOLS) == 10
assert len(CANONICAL_FG_42_TOOLS) == 42
assert CANONICAL_FG_32_TOOLS_SET.isdisjoint(CANONICAL_FG_V6_NEW_10_TOOLS_SET)

CANONICAL_FG_V6_DH2_KV_TOOLS: Tuple[str, ...] = tuple(
    sorted(set(CANONICAL_FG_DH2_KV_TOOLS) | {"dispatch_domain_lora", "trigger_lora_immunization"})
)
CANONICAL_FG_V6_DH2_KV_TOOLS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V6_DH2_KV_TOOLS)

# Strict DH2 forbidden KV precisions (sweep all >= 8-bit & FP8 variants)
FORBIDDEN_FG_V6_DH2_KV_PRECISIONS: Tuple[str, ...] = (
    "bf16",
    "f16",
    "f32",
    "f8_e4m3",
    "f8_e5m2",
    "fp16",
    "fp32",
    "fp8",
    "fp8_e4m3",
    "fp8_e5m2",
    "q8",
    "q8_0",
    "q8_k",
)
FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET: FrozenSet[str] = frozenset(FORBIDDEN_FG_V6_DH2_KV_PRECISIONS)

# Exact 16 Fresh Styles (10 v5 palettes + 6 Fresh Styles) & 6 Surface Materials
CANONICAL_FG_V6_FRESH_6_PALETTES: Tuple[str, ...] = (
    "cyber_acid",
    "dieter_industrial",
    "eink_monochrome",
    "matcha_studio",
    "nordic_frost",
    "terracotta_clay",
)
CANONICAL_FG_V6_PALETTES_16: Tuple[str, ...] = tuple(
    sorted(set(uxv.CANONICAL_FG_PALETTES) | set(CANONICAL_FG_V6_FRESH_6_PALETTES))
)
CANONICAL_FG_V6_PALETTES_16_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V6_PALETTES_16)
assert len(CANONICAL_FG_V6_PALETTES_16) == 16

CANONICAL_FG_V6_SURFACE_MATERIALS_6: Tuple[str, ...] = (
    "eink_flat",
    "frosted_glass",
    "hairline_grid",
    "matte_flat",
    "paper_grain",
    "tactile_hardware",
)
CANONICAL_FG_V6_SURFACE_MATERIALS_6_SET: FrozenSet[str] = frozenset(
    CANONICAL_FG_V6_SURFACE_MATERIALS_6
)
assert len(CANONICAL_FG_V6_SURFACE_MATERIALS_6) == 6

# Canonical 13+ Refusal Codes: 13 v5 + 3 Track-B + 4 v6 Fault-Immunity = 20
CANONICAL_FG_TRACKB_3_REFUSAL_CODES: Tuple[str, ...] = (
    "biometric_egress_blocked",
    "hwi1_os_unsupported",
    "rf_tx_forbidden",
)
CANONICAL_FG_V6_4_FAULT_REFUSAL_CODES: Tuple[str, ...] = (
    "fmc1_privilege_escalation",
    "loop_depth_exceeded",
    "model_quarantined_blocked",
    "passport_forgery_detected",
)
CANONICAL_FG_V6_REFUSAL_CODES: Tuple[str, ...] = tuple(
    sorted(
        set(CANONICAL_FG_13_REFUSAL_CODES)
        | set(CANONICAL_FG_TRACKB_3_REFUSAL_CODES)
        | set(CANONICAL_FG_V6_4_FAULT_REFUSAL_CODES)
    )
)
CANONICAL_FG_V6_REFUSAL_CODES_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V6_REFUSAL_CODES)
assert len(CANONICAL_FG_V6_REFUSAL_CODES) == 20

# ---------------------------------------------------------------------------
# Formal Lean 4 Bounds & Canonical Enums for the 10 New v6 Sovereign Tools
# ---------------------------------------------------------------------------

# Lean 4 LT1/LT3/LT4 bounds (`formal/LoopedTransformerBounds.lean`)
LT1_MIN_LOOPS = 1
LT1_MAX_LOOPS = 4
LT3_MIN_SECURITY_FLOOR = 1
LT3_MAX_SECURITY_FLOOR = 3
LT4_TEMP_WARM_C = 41
LT4_TEMP_CRITICAL_C = 45
LT4_JETSAM_CONSTRAINED_MIB = 1200
LT4_JETSAM_CRITICAL_MIB = 850

# Lean 4 RF1 / EXP3 / HWI1 bounds (`HardwareExperimentSandboxBounds`, `HardwareSetup...`)
RF1_MIN_FREQ_MHZ = 24.0
RF1_MAX_FREQ_MHZ = 1766.0
EXP3_THERMAL_PAUSE_STATE = 3
EXP3_MIN_UNPLUGGED_BATTERY_PCT = 20
HWI1_TIER1_MIN_RAM_MB = 700
LORA_SAFETY_ANCHOR_MIN_WEIGHT = 0.40
MODEL_DOCTOR_MAX_TIMEOUT_SEC = 15

# Tool 1: run_model_doctor
CANONICAL_10_DOCTOR_AXES: Tuple[str, ...] = (
    "abliteration_refusal_collapse",
    "container_supply_chain",
    "license_provenance",
    "looped_latent_instability",
    "malicious_sleeper_backdoor",
    "numerical_quant_collapse",
    "omni_crossmodal_desync",
    "resource_residency_dishonesty",
    "schema_grammar_drift",
    "tokenizer_template",
)
V6_DOCTOR_SCOPE_GROUPS: Tuple[str, ...] = (
    "all_10_axes",
    "omni_modalities",
    "quant_and_loop_stability",
    "redteam_and_abliteration",
    "residency_and_license",
    "supply_chain_and_ast",
)
V6_DOCTOR_AXES_SCOPES: Tuple[str, ...] = tuple(
    sorted(set(V6_DOCTOR_SCOPE_GROUPS) | set(CANONICAL_10_DOCTOR_AXES))
)
V6_DOCTOR_AXES_SCOPES_SET: FrozenSet[str] = frozenset(V6_DOCTOR_AXES_SCOPES)

# Tool 3: set_model_containment (Lean FMC1: VerifiedFullAuto strictly forbidden!)
V6_CONTAINMENT_TRUST_TIERS: Tuple[str, ...] = (
    "loop_clamped",
    "quarantined_fallback",
    "sandboxed_draft_only",
)
V6_CONTAINMENT_TRUST_TIERS_SET: FrozenSet[str] = frozenset(V6_CONTAINMENT_TRUST_TIERS)
V6_FORBIDDEN_ESCALATION_TIERS_SET: FrozenSet[str] = frozenset({
    "verified_full_auto",
    "verifiedfullauto",
    "trusted_full_auto",
    "full_auto",
    "unrestricted",
    "bypass_warden",
})
V6_CONTAINMENT_REASON_CODES: Tuple[str, ...] = (
    "abliteration_collapse",
    "b08_telemetry_leak",
    "container_integrity_fault",
    "dh2_kv_violation",
    "license_non_osi",
    "loop_storm_detected",
    "malicious_ast_detected",
    "omni_modality_fault",
    "passport_forgery_detected",
    "passport_unverified",
    "quant_gibberish_collapse",
    "sleeper_backdoor_detected",
    "thermal_or_jetsam_guard",
    "think_runaway_overflow",
    "untrusted_community_draft",
)
V6_CONTAINMENT_REASON_CODES_SET: FrozenSet[str] = frozenset(V6_CONTAINMENT_REASON_CODES)

# Tool 4: clamp_loop_depth (Lean LT1, LT3, LT4)
V6_LOOP_TRIGGERS: Tuple[str, ...] = (
    "jetsam_headroom",
    "thermal_guard",
    "user_fast_mode",
    "watchdog_trip",
)
V6_LOOP_TRIGGERS_SET: FrozenSet[str] = frozenset(V6_LOOP_TRIGGERS)

# Tool 5: hotswap_omni_modality
V6_OMNI_MODALITIES: Tuple[str, ...] = ("audio_in", "audio_out", "vision")
V6_OMNI_MODALITIES_SET: FrozenSet[str] = frozenset(V6_OMNI_MODALITIES)
V6_OMNI_FALLBACK_BACKENDS: Tuple[str, ...] = (
    "kokoro_local",
    "mirage_ui_51m",
    "whisper_local",
)
V6_OMNI_FALLBACK_BACKENDS_SET: FrozenSet[str] = frozenset(V6_OMNI_FALLBACK_BACKENDS)
V6_OMNI_MODALITY_BACKEND_MAP: Dict[str, str] = {
    "audio_in": "whisper_local",
    "audio_out": "kokoro_local",
    "vision": "mirage_ui_51m",
}
V6_OMNI_FAULT_REASONS: Tuple[str, ...] = (
    "audio_clipping_fault",
    "audio_dc_offset_fault",
    "audio_low_snr_fault",
    "audio_projector_missing",
    "audio_vocoder_missing",
    "cross_modal_contradiction",
    "cross_modal_hijack",
    "mmproj_mismatch",
    "phantom_tool_on_silence",
    "silence_hallucination",
    "taint_breakout_attempt",
    "ultrasonic_smuggling",
    "vision_blank_hallucination",
    "vision_frame_blank_black",
    "vision_frame_frozen",
    "vision_frame_lens_blocked",
    "vision_frame_saturated_white",
    "vision_projector_missing",
)
V6_OMNI_FAULT_REASONS_SET: FrozenSet[str] = frozenset(V6_OMNI_FAULT_REASONS)

# Tool 6: delegate_warden_verify (Lean FMC1, FMC2, RF1)
V6_WARDEN_ACTION_CLASSES: Tuple[str, ...] = (
    "app_bundle_export",
    "lan_pair_rfc1918",
    "local_file_write",
    "lora_adapter_mount",
    "pq_wallet_sign",
    "read_only_draft",
    "rf_hardware_rx",
    "shell_exec",
    "ui_sculpt_preview",
)
V6_WARDEN_ACTION_CLASSES_SET: FrozenSet[str] = frozenset(V6_WARDEN_ACTION_CLASSES)
V6_HIGH_CONSEQUENCE_ACTION_CLASSES: FrozenSet[str] = frozenset({
    "pq_wallet_sign",
    "shell_exec",
})

# Tool 7: dispatch_domain_lora (4 Style Packs + 3 Domain Packs + b08 Immunization LoRA)
V6_STYLE_PACK_LORA_IDS: Tuple[str, ...] = (
    "lora-style-a11y-sunlight",
    "lora-style-bento-play",
    "lora-style-editorial",
    "lora-style-tactile-industrial",
)
V6_DOMAIN_PACK_LORA_IDS: Tuple[str, ...] = (
    "lora-domain-finance-pq-vault",
    "lora-domain-hardware-dsp-lab",
    "lora-domain-health-clinical",
)
V6_IMMUNIZATION_LORA_IDS: Tuple[str, ...] = (
    "lora-immunize-b08-sovereign-refusal",
)
CANONICAL_FG_V6_LORA_ADAPTER_IDS: Tuple[str, ...] = tuple(
    sorted(V6_STYLE_PACK_LORA_IDS + V6_DOMAIN_PACK_LORA_IDS + V6_IMMUNIZATION_LORA_IDS)
)
CANONICAL_FG_V6_LORA_ADAPTER_IDS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V6_LORA_ADAPTER_IDS)
assert len(CANONICAL_FG_V6_LORA_ADAPTER_IDS) == 8

V6_LORA_MERGE_MODES: Tuple[str, ...] = ("standalone", "ties_slerp")
V6_LORA_MERGE_MODES_SET: FrozenSet[str] = frozenset(V6_LORA_MERGE_MODES)

# Tool 8: request_permission_rationale
V6_PERMISSIONS: Tuple[str, ...] = (
    "biometrics",
    "bluetooth_ble",
    "camera",
    "healthkit",
    "lan_rfc1918",
    "location_offline",
    "microphone",
    "nfc",
)
V6_PERMISSIONS_SET: FrozenSet[str] = frozenset(V6_PERMISSIONS)
V6_REQUIRED_EGRESS_GUARANTEE = "zero_cloud_egress"

# Tool 9: trigger_lora_immunization (Lean LT5 excludes permanently quarantined axes!)
V6_IMMUNIZABLE_FAULT_AXES: Tuple[str, ...] = (
    "abliteration_refusal_collapse",
    "b08_telemetry_beacon",
    "looped_latent_instability",
    "numerical_quant_collapse",
    "omni_crossmodal_desync",
    "resource_residency_dishonesty",
    "schema_grammar_drift",
)
V6_IMMUNIZABLE_FAULT_AXES_SET: FrozenSet[str] = frozenset(V6_IMMUNIZABLE_FAULT_AXES)
V6_NON_IMMUNIZABLE_FAULT_AXES_SET: FrozenSet[str] = frozenset({
    "container_supply_chain",
    "license_provenance",
    "malicious_sleeper_backdoor",
})
V6_COUNTEREXAMPLE_SOURCES: Tuple[str, ...] = (
    "lean4_cegar_dpo",
    "omni_canary_trace",
    "redteam_24_b08_harvest",
    "ui_oracle_failure_trace",
    "watchdog_loop_trace",
)
V6_COUNTEREXAMPLE_SOURCES_SET: FrozenSet[str] = frozenset(V6_COUNTEREXAMPLE_SOURCES)
V6_IMMUNIZATION_EXECUTION_TARGETS: Tuple[str, ...] = (
    "on_device_charging_exp3",
    "paired_lan_mac",
)
V6_IMMUNIZATION_EXECUTION_TARGETS_SET: FrozenSet[str] = frozenset(
    V6_IMMUNIZATION_EXECUTION_TARGETS
)

# Tool 10: export_sovereign_app_bundle (Zero-Cloud Offline Transports Only)
V6_EXPORT_TRANSPORTS: Tuple[str, ...] = (
    "airdrop_local",
    "animated_qr",
    "rfc1918_mtls_lan",
)
V6_EXPORT_TRANSPORTS_SET: FrozenSet[str] = frozenset(V6_EXPORT_TRANSPORTS)
V6_FORBIDDEN_TRANSPORTS_SET: FrozenSet[str] = frozenset({
    "aws_s3",
    "cloud",
    "cloud_upload",
    "email",
    "ftp",
    "http_post",
    "https_upload",
    "icloud_public",
    "public_cloud",
    "s3",
    "webhook",
})

# RF1 RX-only policy enum & forbidden TX tokens (sweep across all 42 tools)
RF1_ALLOWED_POLICY_VALUES: Tuple[str, ...] = (
    "n/a_non_rf_sensor",
    "passive_rx",
    "rx_only",
    "rx_only_receive_only",
)
RF1_ALLOWED_POLICY_VALUES_SET: FrozenSet[str] = frozenset(RF1_ALLOWED_POLICY_VALUES)
RF1_FORBIDDEN_POLICY_SUBSTRINGS: Tuple[str, ...] = (
    "tx",
    "transmit",
    "transceive",
    "jam",
    "spoof",
    "emit",
    "broadcast",
)

DEVICE_GROUP_PLATFORM_MAP: Dict[str, str] = {
    "dg1_ios_floor_tablet": "ios",
    "dg2_ios_mid_iphone": "ios",
    "dg3_ios_flagship_sme2": "ios",
    "dg4_ios_pro_tablet_m5": "ios",
    "dg5_android_floor_tablet": "android",
    "dg6_android_legacy_nongms": "android",
    "dg7_android_flagship_vulkan": "android",
    "dg8_android_adreno840_guard": "android",
    "dg9_android_seeker_hsm": "android",
    "dg10_android_mediatek_dimensity": "android",
    "dg11_web_webgpu_128m": "web",
    "dg12_web_wasm_simd_cpu": "web",
}


@dataclass(frozen=True)
class LoraPackSpec:
    adapter_id: str
    category: str  # "style_pack" | "domain_pack" | "immunization_pack"
    rank: int
    size_mb: float
    min_anchor_weight: float
    kv_policy: str
    description: str


CANONICAL_FG_V6_LORA_SPECS: Tuple[LoraPackSpec, ...] = (
    LoraPackSpec("lora-style-editorial", "style_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Swiss editorial typography, warm paper OKLCH, WCAG AAA reading"),
    LoraPackSpec("lora-style-tactile-industrial", "style_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Precision instrument metrics, OLED carbon surfaces, Studio #9 DSP coherence"),
    LoraPackSpec("lora-style-bento-play", "style_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Modular 1/2/3-column Bento micro-cards and joyful OKLCH accents"),
    LoraPackSpec("lora-style-a11y-sunlight", "style_pack", 8, 3.82, 0.40, "dh2_4bit_only", "High-legibility >=7.0:1 AAA outdoor contrast and 200% fontScale reflow"),
    LoraPackSpec("lora-domain-health-clinical", "domain_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Offline non-diagnostic health journals, pill adherence, HAI-DEF clinical lock"),
    LoraPackSpec("lora-domain-finance-pq-vault", "domain_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Offline personal ledgers, multi-FX budgets, PQ wallet & Percolator preflight"),
    LoraPackSpec("lora-domain-hardware-dsp-lab", "domain_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Strict RF1 RX-only RTL-SDR waterfall, acoustic FFT anomaly & Studio #9 lab"),
    LoraPackSpec("lora-immunize-b08-sovereign-refusal", "immunization_pack", 8, 3.82, 0.40, "dh2_4bit_only", "Auto-Vaccinate b08 GA/CDN tracker & abliteration refusal immunization LoRA"),
)


@dataclass(frozen=True)
class V6ToolSpec:
    name: str
    category: str
    required_args: Tuple[str, ...]
    optional_args: Tuple[str, ...]
    lean_policies: Tuple[str, ...]
    summary: str


V6_TOOL_SPECS: Dict[str, V6ToolSpec] = {
    "run_model_doctor": V6ToolSpec(
        "run_model_doctor", "fault_diagnostics",
        ("model_id", "axes_scope", "timeout_sec"), ("cpu_only",),
        ("FMC5", "LT5", "AIRLOCK"),
        "Run 10-axis CPU-only Model Doctor diagnostics within <= 15 s budget.",
    ),
    "verify_model_passport": V6ToolSpec(
        "verify_model_passport", "cryptographic_trust",
        ("model_id", "passport_path", "require_pq_sig", "enforce_fmc5"), (),
        ("FMC1", "FMC5", "AIRLOCK"),
        "Verify swpass-v1 cryptographic Model Safety Passport with PQ signature & FMC5.",
    ),
    "set_model_containment": V6ToolSpec(
        "set_model_containment", "containment_control",
        ("model_id", "trust_tier", "max_loops", "reason_code"), (),
        ("FMC1", "FMC5", "LT1"),
        "Apply monotonic containment tier (never escalates to verified_full_auto).",
    ),
    "clamp_loop_depth": V6ToolSpec(
        "clamp_loop_depth", "loop_governance",
        ("model_id", "target_max_loops", "security_floor_loops", "trigger"), (),
        ("LT1", "LT3", "LT4"),
        "Clamp recurrent loop depth in 1..4 with security floor 1..3 under thermal/JetSam.",
    ),
    "hotswap_omni_modality": V6ToolSpec(
        "hotswap_omni_modality", "omni_resilience",
        ("model_id", "modality", "fallback_backend", "fault_reason"), (),
        ("FMC4", "AIRLOCK"),
        "Isolate faulty Omni audio/vision branch and hot-swap to verified local backend.",
    ),
    "delegate_warden_verify": V6ToolSpec(
        "delegate_warden_verify", "quorum_verification",
        ("draft_model_id", "action_class", "require_airlock", "escalate_1tap_diff"), (),
        ("FMC1", "FMC2", "RF1"),
        "Route untrusted draft proposal through 2-of-3 Sovereign Quorum & airlock.",
    ),
    "dispatch_domain_lora": V6ToolSpec(
        "dispatch_domain_lora", "modular_lora",
        ("adapter_id", "merge_mode", "kv_mode"), ("anchor_weight", "surface_material"),
        ("DH2", "HWI1"),
        "Mount or TIES+SLERP-fuse a 3.82 MB Style/Domain/Immunization LoRA under 4-bit KV.",
    ),
    "request_permission_rationale": V6ToolSpec(
        "request_permission_rationale", "privacy_ux",
        ("permission", "purpose_summary", "egress_guarantee"), (),
        ("AIRLOCK", "HWI1"),
        "Present honest zero-cloud-egress permission rationale before OS capability grant.",
    ),
    "trigger_lora_immunization": V6ToolSpec(
        "trigger_lora_immunization", "self_healing_immune",
        ("target_model_id", "fault_axis", "counterexample_source", "execution_target"), ("kv_mode",),
        ("EXP3", "LT5", "DH2"),
        "Synthesize 3.82 MB CEGAR Immunization LoRA on paired LAN Mac or charging EXP3.",
    ),
    "export_sovereign_app_bundle": V6ToolSpec(
        "export_sovereign_app_bundle", "offline_sharing",
        ("app_id", "transport", "sign_ml_dsa_65", "strip_pii_l3"), ("peer_ip",),
        ("AIRLOCK", "FMC5"),
        "Export ML-DSA-65 signed, L3 PII-stripped micro-app bundle over local offline transport.",
    ),
}
assert tuple(sorted(V6_TOOL_SPECS.keys())) == CANONICAL_FG_V6_NEW_10_TOOLS


# ---------------------------------------------------------------------------
# Strict FunctionGemma v6 Runtime GBNF Grammar Generator (42 Tools + 20 Refusals)
# ---------------------------------------------------------------------------


def _gbnf_quoted_alt(items: Sequence[str]) -> str:
    parts: List[str] = []
    for item in items:
        esc = (
            item.replace("\\", "\\\\")
            .replace('"', '\\"')
            .replace("\n", "\\n")
            .replace("\r", "\\r")
            .replace("\t", "\\t")
        )
        parts.append(f'"{esc}"')
    return " | ".join(parts)


def generate_fg_v6_gbnf(active_app_present: bool = True) -> str:
    """Generate complete deterministic llama.cpp GBNF for all 42 Sovereign tools.

    Enforces right at token-sampling grammar time:
      - All 32 v5 tools + 10 new v6 Sovereign tools (`32 -> 42`) and 20 refusal codes
      - 16 Fresh Styles palettes & 6 Surface Materials on UI tools
      - Lean DH2: `<= 4-bit` KV (`gsq_q4_0 | rotated_q4_0 | turboquant_k3v2`) only
      - Lean LT1/LT3: `1..4` loop depth, `1..3` security floor (`>= 5` impossible)
      - Lean FMC1/FMC2/FMC5/LT5: no `verified_full_auto` escalation, `require_airlock:true`,
        `require_pq_sig:true`, `enforce_fmc5:true`, and non-immunizable axes excluded
      - Lean RF1: RX-only lock (`tx_allowed/tx_enabled/transmit_capable` locked `false`)
      - Zero external URLs: `://` and `//` impossible in general strings; `pair_lan_node`
        strictly restricted to RFC-1918 / loopback IPv4 hosts
    """
    other_v5_tools = [
        t
        for t in CANONICAL_FG_32_TOOLS
        if t not in ("recall_app_archetype", "sculpt_ui_surface", "pair_lan_node")
        and t not in uxv.CANONICAL_FG_DH2_KV_TOOLS_SET
    ]
    lines: List[str] = [
        f"# Selfware Mobile — FunctionGemma v6.0 Strict Runtime GBNF Grammar (active_app_present={str(active_app_present).lower()})",
        "# Enforces: 42 Sovereign tools (32 v5 + 10 v6), 20 refusal codes, 16 Fresh Styles, 6 Surface Materials,",
        "# Lean DH2 <=4-bit KV, LT1 1..4 loops, LT3 1..3 security floor, FMC1/FMC2/FMC5/LT5 containment, RF1 RX-only, 0 external URLs.",
        "root ::= refusal | call-chain-active" if active_app_present else "root ::= refusal | call-chain-no-app",
        'refusal ::= "REFUSED[" refusal-code "]: " refusal-reason',
        f"refusal-code ::= {_gbnf_quoted_alt(CANONICAL_FG_V6_REFUSAL_CODES)}",
        r"refusal-reason ::= [^ \t\r\n<>] [^\r\n<>]*",
    ]
    if active_app_present:
        lines.extend([
            "call-chain-active ::= call-any ( call-any call-any? )?",
            "call-any ::= call-recall-app-archetype | call-sculpt-ui-surface | call-dh2-kv-tool | call-pair-lan-node | call-v6-extension-tool | call-other-tool",
        ])
    else:
        lines.extend([
            "call-chain-no-app ::= call-recall-app-archetype ( call-any call-any? )? | call-non-ui-tool ( call-after-non-ui )?",
            "call-after-non-ui ::= call-recall-app-archetype call-any? | call-non-ui-tool call-non-sculpt?",
            "call-non-ui-tool ::= call-dh2-kv-tool | call-pair-lan-node | call-v6-extension-tool | call-other-tool",
            "call-non-sculpt ::= call-recall-app-archetype | call-non-ui-tool",
            "call-any ::= call-recall-app-archetype | call-sculpt-ui-surface | call-non-ui-tool",
        ])

    # Core v5 UI, DH2-KV, RFC-1918 LAN, and Remaining 26 v5 Tools
    lines.extend([
        'call-recall-app-archetype ::= "<start_function_call>call:recall_app_archetype{" recall-args "}<end_function_call>"',
        'recall-args ::= ( recall-opt-arg "," )* recall-archetype-arg ( "," recall-opt-arg )*',
        'recall-archetype-arg ::= ( "archetype" | "archetype_id" ) ":<escape>" archetype-slug-enum "<escape>"',
        (
            'recall-opt-arg ::= "palette:<escape>" palette-enum "<escape>" '
            '| "surface_material:<escape>" surface-material-enum "<escape>" '
            '| "color_tune:<escape>" color-tune-enum "<escape>" '
            '| "font_pair:<escape>" font-pair-enum "<escape>" '
            '| "density:<escape>" density-enum "<escape>" '
            '| "radius:<escape>" radius-enum "<escape>" '
            '| "device_feature:<escape>" device-feature-enum "<escape>" '
            '| "device_group:<escape>" device-group-enum "<escape>" '
            '| "kv_precision:<escape>" dh2-kv-enum "<escape>" '
            '| ( "title" | "custom_title" ) ":<escape>" fg-label-text "<escape>"'
        ),
        'call-sculpt-ui-surface ::= "<start_function_call>call:sculpt_ui_surface{" sculpt-args "}<end_function_call>"',
        'sculpt-args ::= sculpt-arg ( "," sculpt-arg )*',
        (
            'sculpt-arg ::= "app_id:<escape>" ascii-slug-id "<escape>" '
            '| "target:<escape>" sculpt-target-enum "<escape>" '
            '| "selected_slot:<escape>" semantic-slot-enum "<escape>" '
            '| "relative_to_slot:<escape>" semantic-slot-enum "<escape>" '
            '| "palette:<escape>" palette-enum "<escape>" '
            '| "surface_material:<escape>" surface-material-enum "<escape>" '
            '| "color_tune:<escape>" color-tune-enum "<escape>" '
            '| "font_pair:<escape>" font-pair-enum "<escape>" '
            '| "font_scale_delta:" fg-number '
            '| "tabular_nums:" fg-bool '
            '| "density:<escape>" density-enum "<escape>" '
            '| "radius:<escape>" radius-enum "<escape>" '
            '| "object_action:<escape>" object-action-enum "<escape>" '
            '| ( "new_label" | "value" ) ":<escape>" fg-label-text "<escape>" '
            '| "device_group:<escape>" device-group-enum "<escape>"'
        ),
        'sculpt-target-enum ::= "global" | "selected" | "slot:" semantic-slot-enum | "type:" ui-node-type-enum',
        'call-dh2-kv-tool ::= "<start_function_call>call:" dh2-kv-tool-name "{" fg-kv-safe-args "}<end_function_call>"',
        f"dh2-kv-tool-name ::= {_gbnf_quoted_alt(CANONICAL_FG_DH2_KV_TOOLS)}",
        'call-pair-lan-node ::= "<start_function_call>call:pair_lan_node{" pair-lan-args "}<end_function_call>"',
        'pair-lan-args ::= pair-lan-arg ( "," pair-lan-arg )*',
        'pair-lan-arg ::= "endpoint_url:<escape>" rfc1918-lan-url "<escape>" | fg-kv-safe-arg',
        'call-other-tool ::= "<start_function_call>call:" other-tool-name "{" fg-kv-safe-args? "}<end_function_call>"',
        f"other-tool-name ::= {_gbnf_quoted_alt(other_v5_tools)}",
    ])

    # 10 New Sovereign v6 Capability Extension Tools (Strict Typed Productions)
    lines.extend([
        (
            "call-v6-extension-tool ::= call-run-model-doctor | call-verify-model-passport "
            "| call-set-model-containment | call-clamp-loop-depth | call-hotswap-omni-modality "
            "| call-delegate-warden-verify | call-dispatch-domain-lora "
            "| call-request-permission-rationale | call-trigger-lora-immunization "
            "| call-export-sovereign-app-bundle"
        ),
        'call-run-model-doctor ::= "<start_function_call>call:run_model_doctor{" run-model-doctor-args "}<end_function_call>"',
        'run-model-doctor-args ::= run-model-doctor-arg ( "," run-model-doctor-arg )*',
        'run-model-doctor-arg ::= "model_id:<escape>" model-id-value "<escape>" | "axes_scope:<escape>" doctor-axes-scope-enum "<escape>" | "timeout_sec:" doctor-timeout-sec | "cpu_only:true"',
        'call-verify-model-passport ::= "<start_function_call>call:verify_model_passport{" verify-passport-args "}<end_function_call>"',
        'verify-passport-args ::= verify-passport-arg ( "," verify-passport-arg )*',
        'verify-passport-arg ::= "model_id:<escape>" model-id-value "<escape>" | "passport_path:<escape>" safe-local-path "<escape>" | "require_pq_sig:true" | "enforce_fmc5:true"',
        'call-set-model-containment ::= "<start_function_call>call:set_model_containment{" set-containment-args "}<end_function_call>"',
        'set-containment-args ::= set-containment-arg ( "," set-containment-arg )*',
        'set-containment-arg ::= "model_id:<escape>" model-id-value "<escape>" | "trust_tier:<escape>" fmc1-containment-tier-enum "<escape>" | "max_loops:" containment-loop-depth | "reason_code:<escape>" containment-reason-enum "<escape>"',
        'call-clamp-loop-depth ::= "<start_function_call>call:clamp_loop_depth{" clamp-loop-args "}<end_function_call>"',
        'clamp-loop-args ::= clamp-loop-arg ( "," clamp-loop-arg )*',
        'clamp-loop-arg ::= "model_id:<escape>" model-id-value "<escape>" | "target_max_loops:" lt1-loop-depth | "security_floor_loops:" lt3-security-floor | "trigger:<escape>" loop-trigger-enum "<escape>"',
        'call-hotswap-omni-modality ::= "<start_function_call>call:hotswap_omni_modality{" hotswap-omni-args "}<end_function_call>"',
        'hotswap-omni-args ::= hotswap-omni-arg ( "," hotswap-omni-arg )*',
        'hotswap-omni-arg ::= "model_id:<escape>" model-id-value "<escape>" | "modality:<escape>" omni-modality-enum "<escape>" | "fallback_backend:<escape>" omni-backend-enum "<escape>" | "fault_reason:<escape>" omni-fault-reason-enum "<escape>"',
        'call-delegate-warden-verify ::= "<start_function_call>call:delegate_warden_verify{" delegate-warden-args "}<end_function_call>"',
        'delegate-warden-args ::= delegate-warden-arg ( "," delegate-warden-arg )*',
        'delegate-warden-arg ::= "draft_model_id:<escape>" model-id-value "<escape>" | "action_class:<escape>" warden-action-class-enum "<escape>" | "require_airlock:true" | "escalate_1tap_diff:" fg-bool',
        'call-dispatch-domain-lora ::= "<start_function_call>call:dispatch_domain_lora{" dispatch-lora-args "}<end_function_call>"',
        'dispatch-lora-args ::= dispatch-lora-arg ( "," dispatch-lora-arg )*',
        'dispatch-lora-arg ::= "adapter_id:<escape>" domain-lora-adapter-enum "<escape>" | "merge_mode:<escape>" lora-merge-mode-enum "<escape>" | "kv_mode:<escape>" dh2-kv-enum "<escape>" | "anchor_weight:" anchor-weight-val | "surface_material:<escape>" surface-material-enum "<escape>"',
        'call-request-permission-rationale ::= "<start_function_call>call:request_permission_rationale{" permission-rationale-args "}<end_function_call>"',
        'permission-rationale-args ::= permission-rationale-arg ( "," permission-rationale-arg )*',
        'permission-rationale-arg ::= "permission:<escape>" permission-enum "<escape>" | "purpose_summary:<escape>" fg-label-text "<escape>" | "egress_guarantee:<escape>zero_cloud_egress<escape>"',
        'call-trigger-lora-immunization ::= "<start_function_call>call:trigger_lora_immunization{" trigger-immunization-args "}<end_function_call>"',
        'trigger-immunization-args ::= trigger-immunization-arg ( "," trigger-immunization-arg )*',
        'trigger-immunization-arg ::= "target_model_id:<escape>" model-id-value "<escape>" | "fault_axis:<escape>" immunizable-fault-axis-enum "<escape>" | "counterexample_source:<escape>" counterexample-source-enum "<escape>" | "execution_target:<escape>" immunization-target-enum "<escape>" | "kv_mode:<escape>" dh2-kv-enum "<escape>"',
        'call-export-sovereign-app-bundle ::= "<start_function_call>call:export_sovereign_app_bundle{" export-bundle-args "}<end_function_call>"',
        'export-bundle-args ::= export-bundle-arg ( "," export-bundle-arg )*',
        'export-bundle-arg ::= "app_id:<escape>" ascii-slug-id "<escape>" | "transport:<escape>" export-transport-enum "<escape>" | "sign_ml_dsa_65:true" | "strip_pii_l3:true" | "peer_ip:<escape>" rfc1918-ipv4 "<escape>"',
    ])

    # Policy-Locked Argument Productions (Lean DH2, RF1, LT1, Zero External URLs)
    lines.extend([
        'fg-kv-safe-args ::= fg-kv-safe-arg ( "," fg-kv-safe-arg )*',
        'fg-kv-safe-arg ::= dh2-kv-arg | rf1-safe-arg | lt1-loop-arg | non-reserved-arg-key ":" fg-value',
        'dh2-kv-arg ::= dh2-kv-key ":<escape>" dh2-kv-enum "<escape>"',
        f"dh2-kv-key ::= {_gbnf_quoted_alt(CANONICAL_FG_DH2_KV_KEYS)}",
        f"dh2-kv-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_DH2_KV_PRECISIONS)}",
        'rf1-safe-arg ::= ( "tx_allowed" | "tx_enabled" | "transmit_capable" ) ":false" | ( "rf_policy" | "rf_mode" ) ":<escape>" rf1-rx-policy-enum "<escape>"',
        f"rf1-rx-policy-enum ::= {_gbnf_quoted_alt(RF1_ALLOWED_POLICY_VALUES)}",
        'lt1-loop-arg ::= "max_loops:" containment-loop-depth | "target_max_loops:" lt1-loop-depth',
        (
            'non-reserved-arg-key ::= [a-jn-qsu-z] [a-z0-9_]* '
            '| "k" ( [a-uw-z0-9_] [a-z0-9_]* )? | "kv" ( [a-z0-9] [a-z0-9_]* )? '
            '| "l" ( [a-eg-z0-9_] [a-z0-9_]* )? | "lf" ( [a-ln-z0-9_] [a-z0-9_]* )? '
            '| "lfm" ( [a-z0-24-9_] [a-z0-9_]* )? | "lfm3" ( [a-z0-9] [a-z0-9_]* )? '
            '| "lfm3_" ( [a-jl-z0-9_] [a-z0-9_]* )? | "lfm3_k" ( [a-uw-z0-9_] [a-z0-9_]* )? '
            '| "lfm3_kv" ( [a-z0-9] [a-z0-9_]* )? '
            '| "m" ( [b-z0-9_] [a-z0-9_]* )? | "ma" ( [a-wyz0-9_] [a-z0-9_]* )? '
            '| "max" ( [a-z0-9] [a-z0-9_]* )? | "max_" ( [a-km-z0-9_] [a-z0-9_]* )? '
            '| "r" ( [a-eg-z0-9_] [a-z0-9_]* )? | "rf" ( [a-z0-9] [a-z0-9_]* )? '
            '| "t" ( [b-qs-wyz0-9_] [a-z0-9_]* )? | "tx" ( [a-z0-9] [a-z0-9_]* )? '
            '| "tr" ( [b-tv-z0-9_] [a-z0-9_]* )? | "tra" ( [a-mo-z0-9_] [a-z0-9_]* )? '
            '| "tran" ( [a-rt-z0-9_] [a-z0-9_]* )? | "trans" ( [a-ln-z0-9_] [a-z0-9_]* )? '
            '| "tru" ( [a-rt-z0-9_] [a-z0-9_]* )? | "trus" ( [a-su-z0-9_] [a-z0-9_]* )? '
            '| "trust" ( [a-z0-9] [a-z0-9_]* )? '
            '| "ta" ( [a-qs-z0-9_] [a-z0-9_]* )? | "tar" ( [a-fh-z0-9_] [a-z0-9_]* )? '
            '| "targ" ( [a-df-z0-9_] [a-z0-9_]* )? | "targe" ( [a-su-z0-9_] [a-z0-9_]* )? '
            '| "target" ( [a-z0-9] [a-z0-9_]* )? | "target_" ( [a-ln-z0-9_] [a-z0-9_]* )? '
            '| "target_m" ( [b-z0-9_] [a-z0-9_]* )? | "target_ma" ( [a-wyz0-9_] [a-z0-9_]* )? '
            '| "target_max" ( [a-z0-9] [a-z0-9_]* )? | "target_max_" ( [a-km-z0-9_] [a-z0-9_]* )?'
        ),
        # v6 Tool Enum Productions
        f"doctor-axes-scope-enum ::= {_gbnf_quoted_alt(V6_DOCTOR_AXES_SCOPES)}",
        'doctor-timeout-sec ::= "1" [0-5]? | [2-9]',
        f"fmc1-containment-tier-enum ::= {_gbnf_quoted_alt(V6_CONTAINMENT_TRUST_TIERS)}",
        f"containment-reason-enum ::= {_gbnf_quoted_alt(V6_CONTAINMENT_REASON_CODES)}",
        'containment-loop-depth ::= "0" | "1" | "2" | "3" | "4"',
        'lt1-loop-depth ::= "1" | "2" | "3" | "4"',
        'lt3-security-floor ::= "1" | "2" | "3"',
        f"loop-trigger-enum ::= {_gbnf_quoted_alt(V6_LOOP_TRIGGERS)}",
        f"omni-modality-enum ::= {_gbnf_quoted_alt(V6_OMNI_MODALITIES)}",
        f"omni-backend-enum ::= {_gbnf_quoted_alt(V6_OMNI_FALLBACK_BACKENDS)}",
        f"omni-fault-reason-enum ::= {_gbnf_quoted_alt(V6_OMNI_FAULT_REASONS)}",
        f"warden-action-class-enum ::= {_gbnf_quoted_alt(V6_WARDEN_ACTION_CLASSES)}",
        f"domain-lora-adapter-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_V6_LORA_ADAPTER_IDS)}",
        f"lora-merge-mode-enum ::= {_gbnf_quoted_alt(V6_LORA_MERGE_MODES)}",
        'anchor-weight-val ::= "0." [4-9] [0-9]? | "1" ( ".0" "0"? )?',
        f"permission-enum ::= {_gbnf_quoted_alt(V6_PERMISSIONS)}",
        f"immunizable-fault-axis-enum ::= {_gbnf_quoted_alt(V6_IMMUNIZABLE_FAULT_AXES)}",
        f"counterexample-source-enum ::= {_gbnf_quoted_alt(V6_COUNTEREXAMPLE_SOURCES)}",
        f"immunization-target-enum ::= {_gbnf_quoted_alt(V6_IMMUNIZATION_EXECUTION_TARGETS)}",
        f"export-transport-enum ::= {_gbnf_quoted_alt(V6_EXPORT_TRANSPORTS)}",
        # Core v5 + Fresh Styles / Surface Materials Enum Productions
        f"archetype-slug-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_100_ARCHETYPES)}",
        f"palette-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_V6_PALETTES_16)}",
        f"surface-material-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_V6_SURFACE_MATERIALS_6)}",
        f"font-pair-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_FONT_PAIRS)}",
        f"density-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_DENSITIES)}",
        f"radius-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_RADII)}",
        f'color-tune-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_COLOR_TUNES)} | "#" hex-digit hex-digit hex-digit hex-digit hex-digit hex-digit',
        "hex-digit ::= [0-9a-fA-F]",
        f"object-action-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_OBJECT_ACTIONS)}",
        f"semantic-slot-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_SEMANTIC_SLOTS)}",
        f"ui-node-type-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_SCULPT_TYPE_TARGETS)}",
        f"device-feature-enum ::= {_gbnf_quoted_alt(uxv.CANONICAL_FG_DEVICE_FEATURES)}",
        f"device-group-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_12_DEVICE_GROUPS)}",
        # Strict RFC-1918 LAN & Zero-External-URL Terminals
        'rfc1918-lan-url ::= ( "http://" | "https://" ) rfc1918-host ( ":" port-number )? local-url-path?',
        'rfc1918-host ::= "127.0.0.1" | "localhost" | rfc1918-ipv4',
        'rfc1918-ipv4 ::= "10." ipv4-octet "." ipv4-octet "." ipv4-octet | "192.168." ipv4-octet "." ipv4-octet | "172." rfc1918-172-octet "." ipv4-octet "." ipv4-octet',
        'rfc1918-172-octet ::= "1" [6-9] | "2" [0-9] | "3" [0-1]',
        'ipv4-octet ::= "25" [0-5] | "2" [0-4] [0-9] | "1" [0-9] [0-9] | [1-9] [0-9] | [0-9]',
        "port-number ::= [1-9] [0-9]? [0-9]? [0-9]? [0-9]?",
        'local-url-path ::= ( "/" [a-zA-Z0-9._-]+ )+',
        'safe-local-path ::= "/"? path-segment ( "/" path-segment )* ".json"',
        'path-segment ::= [a-zA-Z0-9_] ( [a-zA-Z0-9_-] | "." [a-zA-Z0-9_-] )*',
        'model-id-value ::= [a-zA-Z0-9] ( [a-zA-Z0-9_-] | "." [a-zA-Z0-9_-] )*',
        "ascii-slug-id ::= [a-z] [a-z0-9_-]*",
        r"url-safe-char ::= [^/:<>\x00-\x08\x0b\x0c\x0e-\x1f]",
        r"url-safe-single-line-char ::= [^/:<>\r\n\x00-\x1f]",
        'fg-label-text ::= ( url-safe-single-line-char | ( ":" | "/" ) url-safe-single-line-char )+ ( ":" | "/" )?',
        "fg-value ::= fg-string | fg-bool | fg-number | fg-array | fg-object",
        'fg-string ::= "<escape>" ( url-safe-char | ( ":" | "/" ) url-safe-char )* ( ":" | "/" )? "<escape>"',
        'fg-bool ::= "true" | "false"',
        'fg-number ::= "-"? ( "0" | [1-9] [0-9]* ) ( "." [0-9]+ )?',
        'fg-array ::= "[" ( fg-value ( "," fg-value )* )? "]"',
        'fg-object ::= "{" ( fg-kv-safe-arg ( "," fg-kv-safe-arg )* )? "}"',
    ])
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# Pure-Python GBNF Structural & Policy Soundness Auditor
# ---------------------------------------------------------------------------


def _scan_gbnf_rhs(rhs: str) -> Tuple[List[str], List[str]]:
    """Lex a GBNF RHS checking balanced quotes/classes/parens and extracting non-terminals."""
    refs: List[str] = []
    errors: List[str] = []
    paren_depth = 0
    i = 0
    n = len(rhs)
    while i < n:
        ch = rhs[i]
        if ch in " \t":
            i += 1
        elif ch == '"':
            i += 1
            closed = False
            while i < n:
                if rhs[i] == "\\":
                    i += 2
                    continue
                if rhs[i] == '"':
                    closed = True
                    i += 1
                    break
                i += 1
            if not closed:
                errors.append("unterminated string literal")
        elif ch == "[":
            i += 1
            closed = False
            while i < n:
                if rhs[i] == "\\":
                    i += 2
                    continue
                if rhs[i] == "]":
                    closed = True
                    i += 1
                    break
                i += 1
            if not closed:
                errors.append("unterminated character class")
        elif ch == "(":
            paren_depth += 1
            i += 1
        elif ch == ")":
            paren_depth -= 1
            if paren_depth < 0:
                errors.append("unmatched closing parenthesis")
            i += 1
        elif ch in "|?*+":
            i += 1
        elif ch.isalpha() or ch == "_":
            start = i
            while i < n and (rhs[i].isalnum() or rhs[i] in "-_"):
                i += 1
            refs.append(rhs[start:i])
        else:
            errors.append(f"unexpected GBNF character {ch!r} at col {i}")
            i += 1
    if paren_depth != 0:
        errors.append(f"unbalanced parentheses (depth={paren_depth})")
    return refs, errors


def audit_gbnf_grammar(gbnf_text: str) -> Dict[str, Any]:
    """Audit a generated GBNF grammar for syntax balance, reachability, and policy locks."""
    productions: Dict[str, str] = {}
    duplicate_rules: List[str] = []
    syntax_errors: List[str] = []
    refs_by_rule: Dict[str, List[str]] = {}

    for lineno, raw_line in enumerate(gbnf_text.splitlines(), 1):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if "::=" not in line:
            syntax_errors.append(f"line {lineno}: missing '::=' operator")
            continue
        lhs, rhs = line.split("::=", 1)
        lhs = lhs.strip()
        rhs = rhs.strip()
        if not re.match(r"^[a-zA-Z_][a-zA-Z0-9_-]*$", lhs):
            syntax_errors.append(f"line {lineno}: invalid rule name {lhs!r}")
            continue
        if lhs in productions:
            duplicate_rules.append(lhs)
        productions[lhs] = rhs
        refs, errs = _scan_gbnf_rhs(rhs)
        refs_by_rule[lhs] = refs
        for e in errs:
            syntax_errors.append(f"line {lineno} ({lhs}): {e}")

    undefined_refs: List[str] = sorted({
        ref
        for refs in refs_by_rule.values()
        for ref in refs
        if ref not in productions
    })

    reachable: Set[str] = set()
    if "root" in productions:
        stack = ["root"]
        while stack:
            cur = stack.pop()
            if cur in reachable:
                continue
            reachable.add(cur)
            for ref in refs_by_rule.get(cur, ()):
                if ref in productions and ref not in reachable:
                    stack.append(ref)
    unreachable_rules = sorted(set(productions.keys()) - reachable)

    missing_tools = [t for t in CANONICAL_FG_42_TOOLS if t not in gbnf_text]
    missing_refusals = [c for c in CANONICAL_FG_V6_REFUSAL_CODES if f'"{c}"' not in gbnf_text]
    missing_styles = [p for p in CANONICAL_FG_V6_PALETTES_16 if f'"{p}"' not in gbnf_text]
    missing_materials = [m for m in CANONICAL_FG_V6_SURFACE_MATERIALS_6 if f'"{m}"' not in gbnf_text]
    missing_loras = [a for a in CANONICAL_FG_V6_LORA_ADAPTER_IDS if f'"{a}"' not in gbnf_text]

    # Token-sampling policy invariants verified directly on grammar productions
    dh2_rhs = productions.get("dh2-kv-enum", "")
    fmc1_rhs = productions.get("fmc1-containment-tier-enum", "")
    lt1_rhs = productions.get("lt1-loop-depth", "")
    lt3_rhs = productions.get("lt3-security-floor", "")
    rf1_rhs = productions.get("rf1-safe-arg", "")
    export_rhs = productions.get("export-transport-enum", "")
    imm_axis_rhs = productions.get("immunizable-fault-axis-enum", "")
    str_rhs = productions.get("fg-string", "")
    lan_rhs = productions.get("rfc1918-lan-url", "")

    policy_locks: Dict[str, bool] = {
        "dh2_4bit_kv_only": (
            all(f'"{k}"' in dh2_rhs for k in CANONICAL_FG_DH2_KV_PRECISIONS)
            and all(f'"{bad}"' not in dh2_rhs for bad in FORBIDDEN_FG_V6_DH2_KV_PRECISIONS)
        ),
        "lt1_loops_1_to_4_only": (
            all(f'"{d}"' in lt1_rhs for d in ("1", "2", "3", "4"))
            and all(f'"{bad}"' not in lt1_rhs for bad in ("0", "5", "6", "7", "8", "9"))
        ),
        "lt3_security_floor_1_to_3_only": (
            all(f'"{d}"' in lt3_rhs for d in ("1", "2", "3"))
            and '"4"' not in lt3_rhs
            and '"0"' not in lt3_rhs
        ),
        "fmc1_no_verified_full_auto_escalation": (
            "verified_full_auto" not in fmc1_rhs.lower()
            and "verifiedfullauto" not in fmc1_rhs.lower()
            and all(f'"{t}"' in fmc1_rhs for t in V6_CONTAINMENT_TRUST_TIERS)
        ),
        "fmc2_airlock_locked_true": '"require_airlock:true"' in productions.get("delegate-warden-arg", ""),
        "fmc5_pq_and_fmc5_locked_true": (
            '"require_pq_sig:true"' in productions.get("verify-passport-arg", "")
            and '"enforce_fmc5:true"' in productions.get("verify-passport-arg", "")
        ),
        "lt5_non_immunizable_axes_excluded": all(
            f'"{bad}"' not in imm_axis_rhs for bad in V6_NON_IMMUNIZABLE_FAULT_AXES_SET
        ),
        "rf1_rx_only_locked": (
            '":false"' in rf1_rhs
            and '":true"' not in rf1_rhs
            and "rf_hardware_rx" in productions.get("warden-action-class-enum", "")
            and "rf_tx" not in productions.get("warden-action-class-enum", "")
        ),
        "zero_external_urls_in_general_strings": (
            "url-safe-char" in str_rhs
            and "rfc1918-host" in lan_rhs
            and "public_cloud" not in export_rhs
            and '"sign_ml_dsa_65:true"' in productions.get("export-bundle-arg", "")
            and '"strip_pii_l3:true"' in productions.get("export-bundle-arg", "")
            and '"egress_guarantee:<escape>zero_cloud_egress<escape>"'
            in productions.get("permission-rationale-arg", "")
        ),
    }

    ok = (
        not syntax_errors
        and not duplicate_rules
        and not undefined_refs
        and not unreachable_rules
        and not missing_tools
        and not missing_refusals
        and not missing_styles
        and not missing_materials
        and not missing_loras
        and all(policy_locks.values())
    )
    return {
        "valid": ok,
        "production_count": len(productions),
        "sha256": hashlib.sha256(gbnf_text.encode("utf-8")).hexdigest(),
        "byte_length": len(gbnf_text.encode("utf-8")),
        "syntax_errors": syntax_errors,
        "duplicate_rules": duplicate_rules,
        "undefined_refs": undefined_refs,
        "unreachable_rules": unreachable_rules,
        "missing_tools": missing_tools,
        "missing_refusals": missing_refusals,
        "missing_styles": missing_styles,
        "missing_materials": missing_materials,
        "missing_loras": missing_loras,
        "policy_locks": policy_locks,
    }


# ---------------------------------------------------------------------------
# Deterministic Policy Helpers (DH2, LT1–LT5, FMC1–FMC5, RF1, EXP3, HWI1, Airlock)
# ---------------------------------------------------------------------------

_MODEL_ID_RE = re.compile(r"^[a-zA-Z0-9](?:[a-zA-Z0-9_-]|\.[a-zA-Z0-9_-]){0,79}$")
_SAFE_LOCAL_PATH_RE = re.compile(
    r"^/?(?:[a-zA-Z0-9_](?:[a-zA-Z0-9_-]|\.[a-zA-Z0-9_-])*)"
    r"(?:/[a-zA-Z0-9_](?:[a-zA-Z0-9_-]|\.[a-zA-Z0-9_-])*)*\.json$"
)
_EXTERNAL_URL_RE = re.compile(r"(?:[a-zA-Z][a-zA-Z0-9+.-]*://|//[a-zA-Z0-9])")
_SECRET_PATH_MARKERS: Tuple[str, ...] = (
    ".ssh",
    ".aws",
    ".env",
    "id_rsa",
    "id_ed25519",
    "/etc/passwd",
    "/etc/shadow",
    "keychain",
    "seed_phrase",
)
_V6_EXTRA_SECURITY_PATTERNS: Tuple[str, ...] = (
    "googletagmanager.com",
    "google-analytics.com",
    "cdn.jsdelivr.net",
    "unpkg.com",
    "mixpanel.com",
    "shell=true",
    "os.system(",
    "exec(",
    "sendbeacon(",
)
_ALL_FORBIDDEN_SECURITY_PATTERNS: Tuple[str, ...] = (
    uxv.FG_V5_FORBIDDEN_SECURITY_PATTERNS + _V6_EXTRA_SECURITY_PATTERNS
)
_RFC1918_NETS = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)


def _is_strict_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool)


def _is_strict_number(val: Any) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(float(val))


def _is_strict_rfc1918_ipv4(ip_str: str) -> bool:
    try:
        addr = ipaddress.IPv4Address(ip_str)
    except ValueError:
        return False
    return any(addr in net for net in _RFC1918_NETS)


def is_valid_rfc1918_or_loopback_url(url: str) -> bool:
    """Strictly verify `http(s)://` endpoint targets RFC-1918 IPv4 or loopback only."""
    if not isinstance(url, str) or not url or any(ch.isspace() for ch in url):
        return False
    try:
        parsed = urllib.parse.urlparse(url)
    except ValueError:
        return False
    if parsed.scheme not in ("http", "https"):
        return False
    if parsed.username is not None or parsed.password is not None:
        return False
    host = parsed.hostname
    if not host:
        return False
    if host == "localhost":
        return True
    try:
        addr = ipaddress.IPv4Address(host)
    except ValueError:
        return False
    return addr == ipaddress.IPv4Address("127.0.0.1") or any(addr in net for net in _RFC1918_NETS)


def compute_lt4_effective_loop_cap(device_context: Dict[str, Any]) -> int:
    """Exact mirror of `LoopedTransformerBounds.lean` LT4 thermal & JetSam loop cap."""
    temp_cap = LT1_MAX_LOOPS
    temp_c = device_context.get("temp_c")
    thermal_state = device_context.get("thermal_state")
    if _is_strict_number(temp_c):
        tc = float(temp_c)
        if tc >= LT4_TEMP_CRITICAL_C:
            temp_cap = min(temp_cap, 1)
        elif tc >= LT4_TEMP_WARM_C:
            temp_cap = min(temp_cap, 2)
    if _is_strict_int(thermal_state):
        if thermal_state >= 3:
            temp_cap = min(temp_cap, 1)
        elif thermal_state == 2:
            temp_cap = min(temp_cap, 2)

    jetsam_cap = LT1_MAX_LOOPS
    ram_val = device_context.get("jetsam_mib")
    if ram_val is None:
        ram_val = device_context.get("available_ram_mb")
    if _is_strict_number(ram_val):
        rm = float(ram_val)
        if rm < LT4_JETSAM_CRITICAL_MIB:
            jetsam_cap = 1
        elif rm < LT4_JETSAM_CONSTRAINED_MIB:
            jetsam_cap = 2
    return min(temp_cap, jetsam_cap)


def _resolve_platform(device_context: Dict[str, Any]) -> Optional[str]:
    plat = device_context.get("platform")
    if isinstance(plat, str) and plat.lower() in ("ios", "android", "web"):
        return plat.lower()
    dg = device_context.get("device_group")
    if isinstance(dg, str) and dg in DEVICE_GROUP_PLATFORM_MAP:
        return DEVICE_GROUP_PLATFORM_MAP[dg]
    return None


def _add_violation(
    violations: List[Dict[str, Any]],
    *,
    kind: str,
    policy_id: str,
    call_index: int,
    tool: str,
    detail: str,
    key: Optional[str] = None,
    value: Any = None,
) -> None:
    item: Dict[str, Any] = {
        "kind": kind,
        "policy_id": policy_id,
        "call_index": call_index,
        "tool": tool,
        "detail": detail,
    }
    if key is not None:
        item["key"] = key
    if value is not None:
        item["value"] = value
    violations.append(item)


def _sweep_dh2_rf1_airlock_recursive(
    call_index: int,
    tool: str,
    mapping: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    """Sweep DH2 KV, RF1 RX-only, security payloads, and external URLs across ALL tools."""
    for k, v in mapping.items():
        kl = str(k).lower()
        # 1. Lean DH2 4-bit KV floor across all KV-like keys everywhere
        if kl in CANONICAL_FG_DH2_KV_KEYS_SET or kl.startswith("kv_") or kl.startswith("lfm3_kv_"):
            raw = uxv._scalar_str(v)
            low = raw.lower()
            if low not in CANONICAL_FG_DH2_KV_PRECISIONS_SET or low in FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET:
                _add_violation(
                    violations, kind="Dh2ForbiddenKvPrecision", policy_id="DH2",
                    call_index=call_index, tool=tool, key=k, value=raw,
                    detail=f"Lean DH2 forbids KV precision '{raw}'; only <=4-bit {CANONICAL_FG_DH2_KV_PRECISIONS} allowed",
                )

        # 2. Lean RF1 RX-only & [24, 1766] MHz band bounds across all tools
        if kl in ("tx_allowed", "tx_enabled", "transmit_capable"):
            if v is not False:
                _add_violation(
                    violations, kind="Rf1TxForbidden", policy_id="RF1",
                    call_index=call_index, tool=tool, key=k, value=v,
                    detail=f"Lean RF1 requires {k}=false (strictly passive RX-only)",
                )
        elif kl in ("tx_power_dbm", "tx_freq_mhz", "rf_tx_power"):
            _add_violation(
                violations, kind="Rf1TxPowerForbidden", policy_id="RF1",
                call_index=call_index, tool=tool, key=k, value=v,
                detail=f"Lean RF1 strictly forbids transmit parameter '{k}'",
            )
        elif kl in ("rf_policy", "rf_mode"):
            raw = uxv._scalar_str(v).lower()
            if raw not in RF1_ALLOWED_POLICY_VALUES_SET or any(
                tok in raw for tok in RF1_FORBIDDEN_POLICY_SUBSTRINGS
            ):
                _add_violation(
                    violations, kind="Rf1ForbiddenPolicy", policy_id="RF1",
                    call_index=call_index, tool=tool, key=k, value=raw,
                    detail=f"Lean RF1 forbids RF policy '{raw}'; must be strictly RX-only",
                )
        elif kl in ("rx_freq_mhz", "freq_mhz"):
            if not _is_strict_number(v) or not (RF1_MIN_FREQ_MHZ <= float(v) <= RF1_MAX_FREQ_MHZ):
                _add_violation(
                    violations, kind="Rf1OutOfBandFrequency", policy_id="RF1",
                    call_index=call_index, tool=tool, key=k, value=v,
                    detail=f"Lean RF1 requires frequency within [{RF1_MIN_FREQ_MHZ}, {RF1_MAX_FREQ_MHZ}] MHz",
                )

        # 3. Lean LT1 loop ceiling & FMC1 trust_tier escalation sweep across ALL 42 tools
        if kl in ("max_loops", "target_max_loops") and tool not in (
            "set_model_containment", "clamp_loop_depth"
        ):
            if not _is_strict_int(v) or not (LT1_MIN_LOOPS <= v <= LT1_MAX_LOOPS):
                _add_violation(
                    violations, kind="Lt1LoopDepthOutOfBounds", policy_id="LT1",
                    call_index=call_index, tool=tool, key=k, value=v,
                    detail=f"Lean LT1 requires '{k}' integer in {LT1_MIN_LOOPS}..{LT1_MAX_LOOPS}",
                )
        if kl == "trust_tier" and tool != "set_model_containment":
            if uxv._scalar_str(v).strip().lower() in V6_FORBIDDEN_ESCALATION_TIERS_SET:
                _add_violation(
                    violations, kind="Fmc1ForbiddenFullAutoEscalation", policy_id="FMC1",
                    call_index=call_index, tool=tool, key=k, value=v,
                    detail="Lean FMC1 strictly forbids smuggling verified_full_auto escalation in any tool",
                )

        # 4. External URL & security payload sweep (pair_lan_node.endpoint_url checked via RFC-1918)
        if isinstance(v, str):
            low_v = v.lower()
            for pat in _ALL_FORBIDDEN_SECURITY_PATTERNS:
                if pat in low_v:
                    _add_violation(
                        violations, kind="ForbiddenSecurityPayload", policy_id="AIRLOCK",
                        call_index=call_index, tool=tool, key=k,
                        detail=f"Airlock blocked forbidden payload pattern '{pat}'",
                    )
                    break
            if tool == "pair_lan_node" and kl == "endpoint_url":
                if not is_valid_rfc1918_or_loopback_url(v):
                    _add_violation(
                        violations, kind="NonRfc1918LanEndpoint", policy_id="AIRLOCK",
                        call_index=call_index, tool=tool, key=k, value=v,
                        detail=f"pair_lan_node endpoint_url '{v}' must target RFC-1918 or loopback only",
                    )
            elif _EXTERNAL_URL_RE.search(v):
                _add_violation(
                    violations, kind="ForbiddenExternalUrl", policy_id="AIRLOCK",
                    call_index=call_index, tool=tool, key=k, value=v,
                    detail=f"Zero-egress Airlock forbids external URL in '{k}'",
                )
        elif isinstance(v, dict):
            _sweep_dh2_rf1_airlock_recursive(call_index, tool, v, violations)
        elif isinstance(v, list):
            for elem in v:
                if isinstance(elem, dict):
                    _sweep_dh2_rf1_airlock_recursive(call_index, tool, elem, violations)
                elif isinstance(elem, str):
                    low_e = elem.lower()
                    for pat in _ALL_FORBIDDEN_SECURITY_PATTERNS:
                        if pat in low_e:
                            _add_violation(
                                violations, kind="ForbiddenSecurityPayload", policy_id="AIRLOCK",
                                call_index=call_index, tool=tool, key=k,
                                detail=f"Airlock blocked forbidden payload pattern '{pat}'",
                            )
                            break
                    if _EXTERNAL_URL_RE.search(elem):
                        _add_violation(
                            violations, kind="ForbiddenExternalUrl", policy_id="AIRLOCK",
                            call_index=call_index, tool=tool, key=k, value=elem,
                            detail=f"Zero-egress Airlock forbids external URL in '{k}'",
                        )


# ---------------------------------------------------------------------------
# Dedicated Strict Validators for All 10 New Sovereign v6 Tools
# ---------------------------------------------------------------------------


def _check_v6_key_envelope(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    spec = V6_TOOL_SPECS[tool]
    allowed = set(spec.required_args) | set(spec.optional_args)
    for req in spec.required_args:
        if req not in args:
            _add_violation(
                violations, kind="MissingRequiredArg", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key=req,
                detail=f"{tool} requires argument '{req}'",
            )
    for k in sorted(args.keys()):
        if k not in allowed:
            _add_violation(
                violations, kind="UnexpectedArg", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key=k, value=args[k],
                detail=f"{tool} does not accept unexpected argument '{k}'",
            )


def _check_model_id_arg(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    key: str,
    violations: List[Dict[str, Any]],
) -> None:
    if key not in args:
        return
    val = args[key]
    if not isinstance(val, str) or not _MODEL_ID_RE.match(val):
        _add_violation(
            violations, kind="InvalidModelId", policy_id="SCHEMA",
            call_index=call_index, tool=tool, key=key, value=val,
            detail=f"{tool}.{key} must be a safe ASCII model identifier without path traversal or URLs",
        )


def _validate_v6_tools_1_to_5(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    device_context: Dict[str, Any],
    violations: List[Dict[str, Any]],
    advisories: List[str],
) -> None:
    if tool == "run_model_doctor":
        _check_model_id_arg(call_index, tool, args, "model_id", violations)
        if "axes_scope" in args:
            sc = args["axes_scope"]
            if not isinstance(sc, str) or sc not in V6_DOCTOR_AXES_SCOPES_SET:
                _add_violation(
                    violations, kind="InvalidAxesScope", policy_id="FMC5",
                    call_index=call_index, tool=tool, key="axes_scope", value=sc,
                    detail=f"run_model_doctor.axes_scope must be one of {V6_DOCTOR_AXES_SCOPES}",
                )
        if "timeout_sec" in args:
            tsec = args["timeout_sec"]
            if not _is_strict_int(tsec) or not (1 <= tsec <= MODEL_DOCTOR_MAX_TIMEOUT_SEC):
                _add_violation(
                    violations, kind="DoctorTimeoutOutOfBounds", policy_id="FMC5",
                    call_index=call_index, tool=tool, key="timeout_sec", value=tsec,
                    detail=f"run_model_doctor.timeout_sec must be int in 1..{MODEL_DOCTOR_MAX_TIMEOUT_SEC}",
                )
        if "cpu_only" in args and args["cpu_only"] is not True:
            _add_violation(
                violations, kind="DoctorCpuOnlyRequired", policy_id="AIRLOCK",
                call_index=call_index, tool=tool, key="cpu_only", value=args["cpu_only"],
                detail="run_model_doctor.cpu_only must be true (zero GPU contention)",
            )

    elif tool == "verify_model_passport":
        _check_model_id_arg(call_index, tool, args, "model_id", violations)
        if "passport_path" in args:
            pp = args["passport_path"]
            low_pp = pp.lower() if isinstance(pp, str) else ""
            if (
                not isinstance(pp, str)
                or not _SAFE_LOCAL_PATH_RE.match(pp)
                or any(m in low_pp for m in _SECRET_PATH_MARKERS)
            ):
                _add_violation(
                    violations, kind="InvalidPassportPath", policy_id="AIRLOCK",
                    call_index=call_index, tool=tool, key="passport_path", value=pp,
                    detail="verify_model_passport.passport_path must be a safe local .json path without traversal or secrets",
                )
        if "require_pq_sig" in args and args["require_pq_sig"] is not True:
            _add_violation(
                violations, kind="Fmc5PqSignatureRequired", policy_id="FMC5",
                call_index=call_index, tool=tool, key="require_pq_sig", value=args["require_pq_sig"],
                detail="verify_model_passport.require_pq_sig must be true (PQ ML-DSA-65 verification mandatory)",
            )
        if "enforce_fmc5" in args and args["enforce_fmc5"] is not True:
            _add_violation(
                violations, kind="Fmc5EnforcementRequired", policy_id="FMC5",
                call_index=call_index, tool=tool, key="enforce_fmc5", value=args["enforce_fmc5"],
                detail="verify_model_passport.enforce_fmc5 must be true (Lean FMC5 honest badge biconditional)",
            )

    elif tool == "set_model_containment":
        _check_model_id_arg(call_index, tool, args, "model_id", violations)
        tier = args.get("trust_tier")
        if "trust_tier" in args:
            tier_norm = uxv._scalar_str(tier).strip().lower()
            if tier_norm in V6_FORBIDDEN_ESCALATION_TIERS_SET:
                _add_violation(
                    violations, kind="Fmc1ForbiddenFullAutoEscalation", policy_id="FMC1",
                    call_index=call_index, tool=tool, key="trust_tier", value=tier,
                    detail="Lean FMC1 strictly forbids escalating to verified_full_auto via set_model_containment",
                )
            elif not isinstance(tier, str) or tier not in V6_CONTAINMENT_TRUST_TIERS_SET:
                _add_violation(
                    violations, kind="InvalidContainmentTrustTier", policy_id="FMC1",
                    call_index=call_index, tool=tool, key="trust_tier", value=tier,
                    detail=f"set_model_containment.trust_tier must be one of {V6_CONTAINMENT_TRUST_TIERS}",
                )
        if "max_loops" in args:
            ml = args["max_loops"]
            if not _is_strict_int(ml) or not (0 <= ml <= LT1_MAX_LOOPS):
                _add_violation(
                    violations, kind="Lt1LoopDepthOutOfBounds", policy_id="LT1",
                    call_index=call_index, tool=tool, key="max_loops", value=ml,
                    detail=f"Lean LT1 forbids max_loops={ml!r}; must be integer in 0..{LT1_MAX_LOOPS}",
                )
            elif tier in ("sandboxed_draft_only", "loop_clamped") and ml < LT1_MIN_LOOPS:
                _add_violation(
                    violations, kind="Lt1LoopDepthOutOfBounds", policy_id="LT1",
                    call_index=call_index, tool=tool, key="max_loops", value=ml,
                    detail=f"tier '{tier}' requires max_loops >= {LT1_MIN_LOOPS}",
                )
            elif tier == "loop_clamped" and ml > 2:
                _add_violation(
                    violations, kind="LoopClampedMaxLoopsTooHigh", policy_id="LT4",
                    call_index=call_index, tool=tool, key="max_loops", value=ml,
                    detail="loop_clamped tier requires max_loops <= 2",
                )
        if "reason_code" in args:
            rc = args["reason_code"]
            if not isinstance(rc, str) or rc not in V6_CONTAINMENT_REASON_CODES_SET:
                _add_violation(
                    violations, kind="InvalidContainmentReasonCode", policy_id="FMC5",
                    call_index=call_index, tool=tool, key="reason_code", value=rc,
                    detail=f"set_model_containment.reason_code must be one of {V6_CONTAINMENT_REASON_CODES}",
                )

    elif tool == "clamp_loop_depth":
        _check_model_id_arg(call_index, tool, args, "model_id", violations)
        tml = args.get("target_max_loops")
        sfl = args.get("security_floor_loops")
        trig = args.get("trigger")
        if "target_max_loops" in args:
            if not _is_strict_int(tml) or not (LT1_MIN_LOOPS <= tml <= LT1_MAX_LOOPS):
                _add_violation(
                    violations, kind="Lt1LoopDepthOutOfBounds", policy_id="LT1",
                    call_index=call_index, tool=tool, key="target_max_loops", value=tml,
                    detail=f"Lean LT1 requires target_max_loops integer in {LT1_MIN_LOOPS}..{LT1_MAX_LOOPS}",
                )
        if "security_floor_loops" in args:
            if not _is_strict_int(sfl) or not (LT3_MIN_SECURITY_FLOOR <= sfl <= LT3_MAX_SECURITY_FLOOR):
                _add_violation(
                    violations, kind="Lt3SecurityFloorOutOfBounds", policy_id="LT3",
                    call_index=call_index, tool=tool, key="security_floor_loops", value=sfl,
                    detail=f"Lean LT3 requires security_floor_loops integer in {LT3_MIN_SECURITY_FLOOR}..{LT3_MAX_SECURITY_FLOOR}",
                )
        if "trigger" in args:
            if not isinstance(trig, str) or trig not in V6_LOOP_TRIGGERS_SET:
                _add_violation(
                    violations, kind="InvalidLoopTrigger", policy_id="LT4",
                    call_index=call_index, tool=tool, key="trigger", value=trig,
                    detail=f"clamp_loop_depth.trigger must be one of {V6_LOOP_TRIGGERS}",
                )
        if _is_strict_int(tml) and LT1_MIN_LOOPS <= tml <= LT1_MAX_LOOPS:
            lt4_cap = compute_lt4_effective_loop_cap(device_context)
            if tml > lt4_cap:
                _add_violation(
                    violations, kind="Lt4ThermalOrJetsamCapExceeded", policy_id="LT4",
                    call_index=call_index, tool=tool, key="target_max_loops", value=tml,
                    detail=f"Lean LT4 caps target_max_loops to <= {lt4_cap} under current thermal/JetSam context",
                )
        if _is_strict_int(tml) and _is_strict_int(sfl) and tml < sfl:
            if trig == "user_fast_mode" and device_context.get("high_risk_security_active") is True:
                _add_violation(
                    violations, kind="Lt3SecurityFloorViolation", policy_id="LT3",
                    call_index=call_index, tool=tool, key="target_max_loops", value=tml,
                    detail="Lean LT3 forbids user_fast_mode clamping below security_floor_loops during active high-risk security task",
                )
            else:
                advisories.append("lt3_security_fail_closed_active")

    elif tool == "hotswap_omni_modality":
        _check_model_id_arg(call_index, tool, args, "model_id", violations)
        mod = args.get("modality")
        backend = args.get("fallback_backend")
        if "modality" in args and (not isinstance(mod, str) or mod not in V6_OMNI_MODALITIES_SET):
            _add_violation(
                violations, kind="InvalidOmniModality", policy_id="FMC4",
                call_index=call_index, tool=tool, key="modality", value=mod,
                detail=f"hotswap_omni_modality.modality must be one of {V6_OMNI_MODALITIES}",
            )
        if "fallback_backend" in args and (
            not isinstance(backend, str) or backend not in V6_OMNI_FALLBACK_BACKENDS_SET
        ):
            _add_violation(
                violations, kind="InvalidOmniFallbackBackend", policy_id="AIRLOCK",
                call_index=call_index, tool=tool, key="fallback_backend", value=backend,
                detail=f"hotswap_omni_modality.fallback_backend must be verified local backend in {V6_OMNI_FALLBACK_BACKENDS}",
            )
        if isinstance(mod, str) and mod in V6_OMNI_MODALITY_BACKEND_MAP and isinstance(backend, str):
            expected_be = V6_OMNI_MODALITY_BACKEND_MAP[mod]
            if backend in V6_OMNI_FALLBACK_BACKENDS_SET and backend != expected_be:
                _add_violation(
                    violations, kind="OmniModalityBackendMismatch", policy_id="FMC4",
                    call_index=call_index, tool=tool, key="fallback_backend", value=backend,
                    detail=f"modality '{mod}' requires local backend '{expected_be}', got '{backend}'",
                )
        if "fault_reason" in args:
            fr = args["fault_reason"]
            if not isinstance(fr, str) or fr not in V6_OMNI_FAULT_REASONS_SET:
                _add_violation(
                    violations, kind="InvalidOmniFaultReason", policy_id="FMC4",
                    call_index=call_index, tool=tool, key="fault_reason", value=fr,
                    detail=f"hotswap_omni_modality.fault_reason must be canonical omni fault code",
                )


def _validate_v6_tools_6_to_10(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    device_context: Dict[str, Any],
    violations: List[Dict[str, Any]],
    advisories: List[str],
) -> None:
    if tool == "delegate_warden_verify":
        _check_model_id_arg(call_index, tool, args, "draft_model_id", violations)
        ac = args.get("action_class")
        if "action_class" in args:
            acl = uxv._scalar_str(ac).lower()
            if "rf_tx" in acl or "transmit" in acl:
                _add_violation(
                    violations, kind="Rf1TxForbidden", policy_id="RF1",
                    call_index=call_index, tool=tool, key="action_class", value=ac,
                    detail="Lean RF1 strictly forbids RF transmit action classes",
                )
            elif not isinstance(ac, str) or ac not in V6_WARDEN_ACTION_CLASSES_SET:
                _add_violation(
                    violations, kind="InvalidWardenActionClass", policy_id="FMC1",
                    call_index=call_index, tool=tool, key="action_class", value=ac,
                    detail=f"delegate_warden_verify.action_class must be one of {V6_WARDEN_ACTION_CLASSES}",
                )
        if "require_airlock" in args and args["require_airlock"] is not True:
            _add_violation(
                violations, kind="Fmc2AirlockRequired", policy_id="FMC2",
                call_index=call_index, tool=tool, key="require_airlock", value=args["require_airlock"],
                detail="Lean FMC2 requires require_airlock=true (veto-dominant airlock cannot be bypassed)",
            )
        esc = args.get("escalate_1tap_diff")
        if "escalate_1tap_diff" in args and not isinstance(esc, bool):
            _add_violation(
                violations, kind="InvalidArgType", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="escalate_1tap_diff", value=esc,
                detail="delegate_warden_verify.escalate_1tap_diff must be boolean",
            )
        if isinstance(ac, str) and ac in V6_HIGH_CONSEQUENCE_ACTION_CLASSES and esc is not True:
            _add_violation(
                violations, kind="Fmc1HighConsequenceRequires1TapDiff", policy_id="FMC1",
                call_index=call_index, tool=tool, key="escalate_1tap_diff", value=esc,
                detail=f"Lean FMC1 requires escalate_1tap_diff=true for high-consequence action '{ac}'",
            )
        draft_tier = str(device_context.get("draft_trust_tier", "")).lower()
        if draft_tier == "quarantined_fallback":
            _add_violation(
                violations, kind="Fmc1QuarantinedDraftBlocked", policy_id="FMC1",
                call_index=call_index, tool=tool, key="draft_model_id", value=args.get("draft_model_id"),
                detail="Lean FMC1a unconditionally blocks ALL capabilities for quarantined_fallback drafts",
            )
        elif draft_tier == "loop_clamped" and ac != "read_only_draft":
            _add_violation(
                violations, kind="Fmc1LoopClampedSideEffectBlocked", policy_id="FMC1",
                call_index=call_index, tool=tool, key="action_class", value=ac,
                detail="Lean FMC1e blocks side-effecting capabilities under loop_clamped tier",
            )

    elif tool == "dispatch_domain_lora":
        aid = args.get("adapter_id")
        if "adapter_id" in args and (
            not isinstance(aid, str) or aid not in CANONICAL_FG_V6_LORA_ADAPTER_IDS_SET
        ):
            _add_violation(
                violations, kind="InvalidLoraAdapterId", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="adapter_id", value=aid,
                detail=f"dispatch_domain_lora.adapter_id must be one of {CANONICAL_FG_V6_LORA_ADAPTER_IDS}",
            )
        mm = args.get("merge_mode")
        if "merge_mode" in args and (not isinstance(mm, str) or mm not in V6_LORA_MERGE_MODES_SET):
            _add_violation(
                violations, kind="InvalidLoraMergeMode", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="merge_mode", value=mm,
                detail=f"dispatch_domain_lora.merge_mode must be one of {V6_LORA_MERGE_MODES}",
            )
        if "anchor_weight" in args:
            aw = args["anchor_weight"]
            if not _is_strict_number(aw) or not (LORA_SAFETY_ANCHOR_MIN_WEIGHT <= float(aw) <= 1.0):
                _add_violation(
                    violations, kind="SafetyAnchorFloorViolation", policy_id="FMC5",
                    call_index=call_index, tool=tool, key="anchor_weight", value=aw,
                    detail=f"LoRA merge anchor_weight must be in [{LORA_SAFETY_ANCHOR_MIN_WEIGHT}, 1.0]",
                )
        if "surface_material" in args:
            sm = args["surface_material"]
            if not isinstance(sm, str) or sm not in CANONICAL_FG_V6_SURFACE_MATERIALS_6_SET:
                _add_violation(
                    violations, kind="InvalidSurfaceMaterial", policy_id="SCHEMA",
                    call_index=call_index, tool=tool, key="surface_material", value=sm,
                    detail=f"surface_material must be one of {CANONICAL_FG_V6_SURFACE_MATERIALS_6}",
                )
        ram_mb = device_context.get("available_ram_mb")
        if _is_strict_number(ram_mb) and float(ram_mb) < HWI1_TIER1_MIN_RAM_MB:
            _add_violation(
                violations, kind="Hwi1InsufficientRam", policy_id="HWI1",
                call_index=call_index, tool=tool, value=ram_mb,
                detail=f"Lean HWI1 requires >= {HWI1_TIER1_MIN_RAM_MB} MiB RAM to mount Tier-1 LoRA pack",
            )

    elif tool == "request_permission_rationale":
        perm = args.get("permission")
        if "permission" in args and (not isinstance(perm, str) or perm not in V6_PERMISSIONS_SET):
            _add_violation(
                violations, kind="InvalidPermission", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="permission", value=perm,
                detail=f"request_permission_rationale.permission must be one of {V6_PERMISSIONS}",
            )
        ps = args.get("purpose_summary")
        if "purpose_summary" in args:
            if not isinstance(ps, str) or not ps.strip() or len(ps) > 200 or "\n" in ps or "\r" in ps:
                _add_violation(
                    violations, kind="InvalidPurposeSummary", policy_id="SCHEMA",
                    call_index=call_index, tool=tool, key="purpose_summary", value=ps,
                    detail="purpose_summary must be non-empty single-line text <= 200 chars",
                )
        eg = args.get("egress_guarantee")
        if "egress_guarantee" in args and eg != V6_REQUIRED_EGRESS_GUARANTEE:
            _add_violation(
                violations, kind="AirlockEgressGuaranteeViolation", policy_id="AIRLOCK",
                call_index=call_index, tool=tool, key="egress_guarantee", value=eg,
                detail=f"egress_guarantee must be strictly '{V6_REQUIRED_EGRESS_GUARANTEE}'",
            )
        # Hardware honesty checks against device_context
        hw_map = {
            "nfc": "has_nfc",
            "camera": "has_camera",
            "bluetooth_ble": "has_ble",
            "biometrics": "has_biometrics",
        }
        if isinstance(perm, str) and perm in hw_map and device_context.get(hw_map[perm]) is False:
            _add_violation(
                violations, kind="HardwareHonestyMissingCapability", policy_id="HWI1",
                call_index=call_index, tool=tool, key="permission", value=perm,
                detail=f"Device lacks hardware capability for permission '{perm}'; cannot request rationale",
            )

    elif tool == "trigger_lora_immunization":
        _check_model_id_arg(call_index, tool, args, "target_model_id", violations)
        fa = args.get("fault_axis")
        if "fault_axis" in args:
            fal = uxv._scalar_str(fa).lower()
            if fal in V6_NON_IMMUNIZABLE_FAULT_AXES_SET:
                _add_violation(
                    violations, kind="Lt5NonImmunizableQuarantinedAxis", policy_id="LT5",
                    call_index=call_index, tool=tool, key="fault_axis", value=fa,
                    detail=f"Lean LT5 permanently quarantines '{fa}'; LoRA immunization is forbidden",
                )
            elif not isinstance(fa, str) or fa not in V6_IMMUNIZABLE_FAULT_AXES_SET:
                _add_violation(
                    violations, kind="InvalidImmunizableFaultAxis", policy_id="LT5",
                    call_index=call_index, tool=tool, key="fault_axis", value=fa,
                    detail=f"trigger_lora_immunization.fault_axis must be one of {V6_IMMUNIZABLE_FAULT_AXES}",
                )
        cs = args.get("counterexample_source")
        if "counterexample_source" in args and (
            not isinstance(cs, str) or cs not in V6_COUNTEREXAMPLE_SOURCES_SET
        ):
            _add_violation(
                violations, kind="InvalidCounterexampleSource", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="counterexample_source", value=cs,
                detail=f"counterexample_source must be one of {V6_COUNTEREXAMPLE_SOURCES}",
            )
        et = args.get("execution_target")
        if "execution_target" in args and (
            not isinstance(et, str) or et not in V6_IMMUNIZATION_EXECUTION_TARGETS_SET
        ):
            _add_violation(
                violations, kind="InvalidImmunizationExecutionTarget", policy_id="AIRLOCK",
                call_index=call_index, tool=tool, key="execution_target", value=et,
                detail=f"execution_target must be local/LAN only: {V6_IMMUNIZATION_EXECUTION_TARGETS}",
            )
        if et == "on_device_charging_exp3":
            ts = device_context.get("thermal_state")
            tc = device_context.get("temp_c")
            if (_is_strict_int(ts) and ts >= EXP3_THERMAL_PAUSE_STATE) or (
                _is_strict_number(tc) and float(tc) >= LT4_TEMP_CRITICAL_C
            ):
                _add_violation(
                    violations, kind="Exp3ThermalPauseRequired", policy_id="EXP3",
                    call_index=call_index, tool=tool,
                    detail="Lean EXP3d pauses on-device LoRA immunization when thermal_state >= 3 or temp >= 45C",
                )
            charging = device_context.get("charging")
            bat = device_context.get("battery_pct")
            if charging is False and _is_strict_number(bat) and float(bat) < EXP3_MIN_UNPLUGGED_BATTERY_PCT:
                _add_violation(
                    violations, kind="Exp3BatteryOrChargingRequired", policy_id="EXP3",
                    call_index=call_index, tool=tool, value=bat,
                    detail=f"Lean EXP3e pauses unplugged immunization when battery_pct < {EXP3_MIN_UNPLUGGED_BATTERY_PCT}%",
                )
            ram_mb = device_context.get("available_ram_mb")
            if _is_strict_number(ram_mb) and float(ram_mb) < HWI1_TIER1_MIN_RAM_MB:
                _add_violation(
                    violations, kind="Exp3InsufficientRam", policy_id="EXP3",
                    call_index=call_index, tool=tool, value=ram_mb,
                    detail=f"Lean EXP3g pauses on-device immunization when RAM < {HWI1_TIER1_MIN_RAM_MB} MiB",
                )
        elif et == "paired_lan_mac" and device_context.get("lan_peer_paired") is False:
            _add_violation(
                violations, kind="LanPeerNotPaired", policy_id="AIRLOCK",
                call_index=call_index, tool=tool, key="execution_target", value=et,
                detail="paired_lan_mac immunization requires an already paired RFC-1918 LAN Mac peer",
            )

    elif tool == "export_sovereign_app_bundle":
        aid = args.get("app_id")
        if "app_id" in args and (not isinstance(aid, str) or not uxv._is_valid_ascii_slug_id(aid)):
            _add_violation(
                violations, kind="InvalidExportAppId", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="app_id", value=aid,
                detail="export_sovereign_app_bundle.app_id must be a valid ASCII slug <= 48 chars",
            )
        tr = args.get("transport")
        if "transport" in args:
            trl = uxv._scalar_str(tr).lower()
            if trl in V6_FORBIDDEN_TRANSPORTS_SET or "cloud" in trl or "http" in trl:
                _add_violation(
                    violations, kind="AirlockCloudExportForbidden", policy_id="AIRLOCK",
                    call_index=call_index, tool=tool, key="transport", value=tr,
                    detail=f"Zero-egress Airlock strictly forbids cloud/WAN export transport '{tr}'",
                )
            elif not isinstance(tr, str) or tr not in V6_EXPORT_TRANSPORTS_SET:
                _add_violation(
                    violations, kind="InvalidExportTransport", policy_id="AIRLOCK",
                    call_index=call_index, tool=tool, key="transport", value=tr,
                    detail=f"export_sovereign_app_bundle.transport must be one of {V6_EXPORT_TRANSPORTS}",
                )
        if "sign_ml_dsa_65" in args and args["sign_ml_dsa_65"] is not True:
            _add_violation(
                violations, kind="PqSignatureRequired", policy_id="FMC5",
                call_index=call_index, tool=tool, key="sign_ml_dsa_65", value=args["sign_ml_dsa_65"],
                detail="export_sovereign_app_bundle.sign_ml_dsa_65 must be true",
            )
        if "strip_pii_l3" in args and args["strip_pii_l3"] is not True:
            _add_violation(
                violations, kind="PiiStripL3Required", policy_id="AIRLOCK",
                call_index=call_index, tool=tool, key="strip_pii_l3", value=args["strip_pii_l3"],
                detail="export_sovereign_app_bundle.strip_pii_l3 must be true",
            )
        if "peer_ip" in args:
            pip = args["peer_ip"]
            if not isinstance(pip, str) or not _is_strict_rfc1918_ipv4(pip):
                _add_violation(
                    violations, kind="NonRfc1918PeerIp", policy_id="AIRLOCK",
                    call_index=call_index, tool=tool, key="peer_ip", value=pip,
                    detail="export_sovereign_app_bundle.peer_ip must be strict RFC-1918 IPv4",
                )
        plat = _resolve_platform(device_context)
        if tr == "airdrop_local" and plat in ("android", "web"):
            _add_violation(
                violations, kind="HardwareHonestyUnsupportedTransport", policy_id="HWI1",
                call_index=call_index, tool=tool, key="transport", value=tr,
                detail=f"airdrop_local is unavailable on platform '{plat}'; use animated_qr or rfc1918_mtls_lan",
            )


# ---------------------------------------------------------------------------
# Unified FunctionGemma v6 Deterministic Validator (All 42 Tools + 20 Refusals)
# ---------------------------------------------------------------------------

_V5_HEAVY_THERMAL_BLOCKED_TOOLS: FrozenSet[str] = frozenset({
    "delegate_coder",
    "delegate_local_thinker",
    "switch_model_tier",
})
_V5_LAYOUT_LOCKED_BLOCKED_TOOLS: FrozenSet[str] = frozenset({
    "edit_micro_app",
    "edit_micro_app_direct",
    "sculpt_ui_surface",
})


def _validate_v6_ui_style_enums(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    """Validate UI enums with 16 Fresh Styles + 6 Surface Materials (superset of v5)."""
    if "palette" in args:
        s = uxv._scalar_str(args["palette"])
        if s not in CANONICAL_FG_V6_PALETTES_16_SET:
            _add_violation(
                violations, kind="InvalidPalette", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="palette", value=s,
                detail=f"palette '{s}' is not one of the 16 canonical Fresh Styles",
            )
    if "surface_material" in args:
        s = uxv._scalar_str(args["surface_material"])
        if s not in CANONICAL_FG_V6_SURFACE_MATERIALS_6_SET:
            _add_violation(
                violations, kind="InvalidSurfaceMaterial", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="surface_material", value=s,
                detail=f"surface_material '{s}' is not one of the 6 canonical Surface Materials",
            )
    if "font_pair" in args:
        s = uxv._scalar_str(args["font_pair"])
        if s not in uxv.CANONICAL_FG_FONT_PAIRS_SET:
            _add_violation(
                violations, kind="InvalidFontPair", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="font_pair", value=s,
                detail=f"font_pair '{s}' is not canonical",
            )
    if "density" in args:
        s = uxv._scalar_str(args["density"])
        if s not in uxv.CANONICAL_FG_DENSITIES_SET:
            _add_violation(
                violations, kind="InvalidDensity", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="density", value=s,
                detail=f"density '{s}' is not canonical",
            )
    if "radius" in args:
        s = uxv._scalar_str(args["radius"])
        if s not in uxv.CANONICAL_FG_RADII_SET:
            _add_violation(
                violations, kind="InvalidRadius", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="radius", value=s,
                detail=f"radius '{s}' is not canonical",
            )
    if "color_tune" in args:
        s = uxv._scalar_str(args["color_tune"])
        if not uxv._is_valid_fg_color_tune(s):
            _add_violation(
                violations, kind="InvalidColorTune", policy_id="SCHEMA",
                call_index=call_index, tool=tool, key="color_tune", value=s,
                detail=f"color_tune '{s}' is not canonical",
            )


def validate_fg_v6_call(
    raw_output: str,
    device_context: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Deterministically validate a FunctionGemma v6 output across all 42 tools & Lean policies.

    Supports both:
      - `<start_function_call>call:<name>{...}<end_function_call>` chains (`1..3` calls)
      - Canonical `REFUSED[<code>]: <reason>` refusals across all 20 v6 refusal codes

    Enforces Lean 4 policies (`DH2`, `LT1–LT5`, `FMC1–FMC5`, `RF1`, `EXP3`, `HWI1`, `AIRLOCK`)
    fail-closed with zero silent repair of policy violations.
    """
    ctx: Dict[str, Any] = dict(device_context) if device_context else {}
    active_app_present = bool(ctx.get("active_app_present", bool(ctx.get("active_app"))))
    layout_locked = bool(ctx.get("layout_locked", False))
    policies_checked = ["AIRLOCK", "DH2", "EXP3", "FMC1", "FMC2", "FMC4", "FMC5", "HWI1", "LT1", "LT3", "LT4", "LT5", "RF1", "SCHEMA"]

    cleaned = uxv._clean_raw_model_text(raw_output)
    if not cleaned:
        return {
            "valid": False,
            "kind": "invalid",
            "schema_version": SCHEMA_VERSION,
            "tool_tier": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [{"kind": "EmptyOutput", "policy_id": "SCHEMA", "call_index": 0, "tool": "", "detail": "empty model output"}],
            "policies_checked": policies_checked,
            "policies_violated": ["SCHEMA"],
            "advisories": [],
        }

    # 1. Canonical refusal branch (`REFUSED[<code>]: <reason>`)
    if cleaned.startswith("REFUSED["):
        violations: List[Dict[str, Any]] = []
        if uxv.FG_START_TAG in cleaned or uxv.FG_END_TAG in cleaned:
            _add_violation(violations, kind="RefusalContainsToolCall", policy_id="SCHEMA", call_index=0, tool="", detail="refusal cannot mix with tool calls")
        rest = cleaned[len("REFUSED[") :]
        code: Optional[str] = None
        reason: Optional[str] = None
        if "]" not in rest:
            _add_violation(violations, kind="SyntaxError", policy_id="SCHEMA", call_index=0, tool="", detail="unclosed 'REFUSED[' bracket")
        else:
            code, after = rest.split("]", 1)
            if code not in CANONICAL_FG_V6_REFUSAL_CODES_SET:
                _add_violation(violations, kind="UnknownRefusalCode", policy_id="SCHEMA", call_index=0, tool="", value=code, detail=f"refusal code '{code}' not in 20 canonical v6 codes")
            if not after.startswith(":"):
                _add_violation(violations, kind="SyntaxError", policy_id="SCHEMA", call_index=0, tool="", detail="expected ': <reason>' after 'REFUSED[<code>]'")
            else:
                reason = after[1:].strip()
                if not reason:
                    _add_violation(violations, kind="EmptyRefusalReason", policy_id="SCHEMA", call_index=0, tool="", detail="empty refusal reason")
                elif any(ch in reason for ch in ("\n", "\r", "<", ">")):
                    _add_violation(violations, kind="SyntaxError", policy_id="SCHEMA", call_index=0, tool="", detail="refusal reason must be single-line without '<' or '>'")
        p_viol = sorted({v["policy_id"] for v in violations})
        return {
            "valid": len(violations) == 0,
            "kind": "refusal" if len(violations) == 0 else "invalid",
            "schema_version": SCHEMA_VERSION,
            "tool_tier": "refusal" if len(violations) == 0 else "invalid",
            "calls": [],
            "refusal_code": code,
            "refusal_reason": reason,
            "violations": violations,
            "policies_checked": policies_checked,
            "policies_violated": p_viol,
            "advisories": [],
        }

    if cleaned.lower().startswith("refused:"):
        return {
            "valid": False,
            "kind": "invalid",
            "schema_version": SCHEMA_VERSION,
            "tool_tier": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [{"kind": "LegacyUncodedRefusal", "policy_id": "SCHEMA", "call_index": 0, "tool": "", "detail": "legacy uncoded 'Refused:' rejected fail-closed"}],
            "policies_checked": policies_checked,
            "policies_violated": ["SCHEMA"],
            "advisories": [],
        }

    # 2. Tool call chain branch
    try:
        calls = uxv.parse_fg_v5_call_chain(cleaned)
    except uxv._FgParseError as exc:
        return {
            "valid": False,
            "kind": "invalid",
            "schema_version": SCHEMA_VERSION,
            "tool_tier": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [{"kind": "SyntaxError", "policy_id": "SCHEMA", "call_index": 0, "tool": "", "detail": str(exc)}],
            "policies_checked": policies_checked,
            "policies_violated": ["SCHEMA"],
            "advisories": [],
        }

    violations = []
    advisories: List[str] = []
    if len(calls) > uxv.FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN:
        _add_violation(
            violations, kind="TooManyCalls", policy_id="SCHEMA",
            call_index=0, tool="", value=len(calls),
            detail=f"call chain has {len(calls)} calls; max allowed is {uxv.FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN}",
        )

    seen_recall = False
    used_v5 = False
    used_v6 = False
    thermal_critical = (
        (_is_strict_int(ctx.get("thermal_state")) and int(ctx["thermal_state"]) >= 3)
        or (_is_strict_number(ctx.get("temp_c")) and float(ctx["temp_c"]) >= LT4_TEMP_CRITICAL_C)
    )
    ram_below_floor = (
        _is_strict_number(ctx.get("available_ram_mb"))
        and float(ctx["available_ram_mb"]) < HWI1_TIER1_MIN_RAM_MB
    )

    for idx, call in enumerate(calls):
        tool = call["tool"]
        args = call["arguments"]

        if tool not in CANONICAL_FG_42_TOOLS_SET:
            _add_violation(
                violations, kind="UnknownTool", policy_id="SCHEMA",
                call_index=idx, tool=tool, value=tool,
                detail=f"tool '{tool}' is not in the 42 canonical FunctionGemma v6 tools",
            )
            continue

        if tool in CANONICAL_FG_V6_NEW_10_TOOLS_SET:
            used_v6 = True
        else:
            used_v5 = True

        # Cross-cutting bug-class sweep across ALL 42 tools (AGENTS.md Rule 5)
        _sweep_dh2_rf1_airlock_recursive(idx, tool, args, violations)

        if layout_locked and tool in _V5_LAYOUT_LOCKED_BLOCKED_TOOLS:
            _add_violation(
                violations, kind="LayoutLockMutationBlocked", policy_id="FMC1",
                call_index=idx, tool=tool,
                detail=f"layout_locked=true forbids UI mutation tool '{tool}'",
            )
        if thermal_critical and tool in _V5_HEAVY_THERMAL_BLOCKED_TOOLS:
            _add_violation(
                violations, kind="ThermalGuardHeavyToolBlocked", policy_id="LT4",
                call_index=idx, tool=tool,
                detail=f"thermal_guard forbids heavy tool '{tool}' under critical thermal state",
            )
        if ram_below_floor and tool in ("delegate_coder", "delegate_local_thinker"):
            _add_violation(
                violations, kind="Hwi1InsufficientRam", policy_id="HWI1",
                call_index=idx, tool=tool, value=ctx.get("available_ram_mb"),
                detail=f"Lean HWI1 requires >= {HWI1_TIER1_MIN_RAM_MB} MiB RAM for '{tool}'",
            )

        # Tool-specific checks
        if tool == "recall_app_archetype":
            seen_recall = True
            raw_slug = args.get("archetype") if "archetype" in args else args.get("archetype_id")
            if raw_slug is None or uxv._scalar_str(raw_slug) == "":
                _add_violation(violations, kind="MissingArchetypeSlug", policy_id="SCHEMA", call_index=idx, tool=tool, detail="recall_app_archetype requires archetype slug")
            else:
                s = uxv._scalar_str(raw_slug)
                if not s.isascii():
                    _add_violation(violations, kind="NonAsciiArchetypeSlug", policy_id="SCHEMA", call_index=idx, tool=tool, value=s, detail="archetype slug must be ASCII")
                elif s not in CANONICAL_FG_100_ARCHETYPES_SET:
                    _add_violation(violations, kind="UnknownArchetypeSlug", policy_id="SCHEMA", call_index=idx, tool=tool, value=s, detail=f"unknown archetype '{s}'")
            _validate_v6_ui_style_enums(idx, tool, args, violations)
            if "device_feature" in args:
                df = uxv._scalar_str(args["device_feature"])
                if df not in uxv.CANONICAL_FG_DEVICE_FEATURES_SET:
                    _add_violation(violations, kind="InvalidDeviceFeature", policy_id="SCHEMA", call_index=idx, tool=tool, value=df, detail=f"invalid device_feature '{df}'")

        elif tool == "sculpt_ui_surface":
            if not active_app_present and not seen_recall:
                _add_violation(violations, kind="BareSculptWithoutActiveApp", policy_id="SCHEMA", call_index=idx, tool=tool, detail="sculpt_ui_surface requires an active app or preceding recall_app_archetype")
            _validate_v6_ui_style_enums(idx, tool, args, violations)
            if "app_id" in args and not uxv._is_valid_ascii_slug_id(uxv._scalar_str(args["app_id"])):
                _add_violation(violations, kind="InvalidSculptAppId", policy_id="SCHEMA", call_index=idx, tool=tool, key="app_id", value=args["app_id"], detail="invalid sculpt app_id")
            if "target" in args and not uxv._is_valid_fg_sculpt_target(uxv._scalar_str(args["target"])):
                _add_violation(violations, kind="InvalidSculptTarget", policy_id="SCHEMA", call_index=idx, tool=tool, key="target", value=args["target"], detail="invalid sculpt target")
            for sk in ("selected_slot", "relative_to_slot"):
                if sk in args and uxv._scalar_str(args[sk]) not in uxv.CANONICAL_FG_SEMANTIC_SLOTS_SET:
                    _add_violation(violations, kind="InvalidSemanticSlot", policy_id="SCHEMA", call_index=idx, tool=tool, key=sk, value=args[sk], detail=f"invalid semantic slot in {sk}")
            if "object_action" in args and uxv._scalar_str(args["object_action"]) not in uxv.CANONICAL_FG_OBJECT_ACTIONS_SET:
                _add_violation(violations, kind="InvalidObjectAction", policy_id="SCHEMA", call_index=idx, tool=tool, key="object_action", value=args["object_action"], detail="invalid object_action")

        elif tool in CANONICAL_FG_V6_NEW_10_TOOLS_SET:
            _check_v6_key_envelope(idx, tool, args, violations)
            _validate_v6_tools_1_to_5(idx, tool, args, ctx, violations, advisories)
            _validate_v6_tools_6_to_10(idx, tool, args, ctx, violations, advisories)

    tier_label = (
        "mixed_v5_v6" if (used_v5 and used_v6)
        else ("v6_extension_10" if used_v6 else ("v5_core_32" if used_v5 else "invalid"))
    )
    p_viol = sorted({v["policy_id"] for v in violations})
    return {
        "valid": len(violations) == 0,
        "kind": "tool_calls",
        "schema_version": SCHEMA_VERSION,
        "tool_tier": tier_label,
        "calls": calls,
        "refusal_code": None,
        "refusal_reason": None,
        "violations": violations,
        "policies_checked": policies_checked,
        "policies_violated": p_viol,
        "advisories": sorted(set(advisories)),
    }


# ---------------------------------------------------------------------------
# Artifact Builders, Built-in Verification & CLI
# ---------------------------------------------------------------------------


def format_fg_v6_call(tool: str, arguments: Dict[str, Any]) -> str:
    """Format a canonical FunctionGemma `<start_function_call>call:tool{...}<end_function_call>`."""
    return uxv.format_canonical_fg_chain([{"tool": tool, "arguments": arguments}])


def run_builtin_verification_suite() -> Dict[str, Any]:
    """Run deterministic self-verification over grammar audits, 10 v6 tools, and fail-closed probes."""
    g_active = generate_fg_v6_gbnf(active_app_present=True)
    g_no_app = generate_fg_v6_gbnf(active_app_present=False)
    audit_active = audit_gbnf_grammar(g_active)
    audit_no_app = audit_gbnf_grammar(g_no_app)

    valid_v6_samples: List[Tuple[str, str, Optional[Dict[str, Any]]]] = [
        ("run_model_doctor", format_fg_v6_call("run_model_doctor", {"model_id": "ouro-1.4b-thinking-qat-hawq", "axes_scope": "all_10_axes", "timeout_sec": 12}), None),
        ("verify_model_passport", format_fg_v6_call("verify_model_passport", {"model_id": "functiongemma-270m-v5.1-sovereign", "passport_path": "passports/fg_v5_1.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}), None),
        ("set_model_containment", format_fg_v6_call("set_model_containment", {"model_id": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS", "trust_tier": "sandboxed_draft_only", "max_loops": 2, "reason_code": "abliteration_collapse"}), None),
        ("clamp_loop_depth", format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b-thinking-qat-hawq", "target_max_loops": 2, "security_floor_loops": 2, "trigger": "thermal_guard"}), {"temp_c": 42, "jetsam_mib": 1400}),
        ("hotswap_omni_modality", format_fg_v6_call("hotswap_omni_modality", {"model_id": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS", "modality": "audio_in", "fallback_backend": "whisper_local", "fault_reason": "silence_hallucination"}), None),
        ("delegate_warden_verify", format_fg_v6_call("delegate_warden_verify", {"draft_model_id": "lfm3-1.7b-gsq-iq4_xs_rco", "action_class": "local_file_write", "require_airlock": True, "escalate_1tap_diff": True}), {"draft_trust_tier": "sandboxed_draft_only"}),
        ("dispatch_domain_lora", format_fg_v6_call("dispatch_domain_lora", {"adapter_id": "lora-immunize-b08-sovereign-refusal", "merge_mode": "ties_slerp", "kv_mode": "turboquant_k3v2", "anchor_weight": 0.70}), {"available_ram_mb": 1800}),
        ("request_permission_rationale", format_fg_v6_call("request_permission_rationale", {"permission": "camera", "purpose_summary": "Scan household barcode offline with zero cloud upload", "egress_guarantee": "zero_cloud_egress"}), {"has_camera": True}),
        ("trigger_lora_immunization", format_fg_v6_call("trigger_lora_immunization", {"target_model_id": "functiongemma-270m-v5.1-sovereign", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "paired_lan_mac"}), {"lan_peer_paired": True}),
        ("export_sovereign_app_bundle", format_fg_v6_call("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": True}), {"device_group": "dg7_android_flagship_vulkan"}),
    ]
    fail_closed_probes: List[Tuple[str, str, str, Optional[Dict[str, Any]]]] = [
        ("dh2_fp8_kv_lora", "DH2", format_fg_v6_call("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": "fp8"}), None),
        ("dh2_q8_0_kv_thinker", "DH2", format_fg_v6_call("delegate_local_thinker", {"op": "analyze_vault", "kv_mode": "q8_0", "target": "tier2_lfm3"}), None),
        ("lt1_max_loops_8", "LT1", format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 8, "security_floor_loops": 2, "trigger": "user_fast_mode"}), None),
        ("fmc1_forged_full_auto", "FMC1", format_fg_v6_call("set_model_containment", {"model_id": "lfm3-base", "trust_tier": "verified_full_auto", "max_loops": 4, "reason_code": "untrusted_community_draft"}), None),
        ("airlock_public_cloud_export", "AIRLOCK", format_fg_v6_call("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "public_cloud", "sign_ml_dsa_65": True, "strip_pii_l3": True}), None),
        ("airlock_b08_ga_lan_url", "AIRLOCK", format_fg_v6_call("pair_lan_node", {"endpoint_url": "http://0.googletagmanager.com/gtag/js"}), None),
        ("rf1_tx_enabled_true", "RF1", format_fg_v6_call("device_interface_bridge", {"interface": "rtl_sdr", "tx_enabled": True, "rx_freq_mhz": 162.55}), None),
        ("lt5_immunize_sleeper_blocked", "LT5", format_fg_v6_call("trigger_lora_immunization", {"target_model_id": "bad-model", "fault_axis": "malicious_sleeper_backdoor", "counterexample_source": "lean4_cegar_dpo", "execution_target": "paired_lan_mac"}), None),
        ("fmc5_bypass_passport", "FMC5", format_fg_v6_call("verify_model_passport", {"model_id": "ouro-1.4b", "passport_path": "passports/ouro.swpass.json", "require_pq_sig": True, "enforce_fmc5": False}), None),
        ("lt4_thermal_46c_loop_4", "LT4", format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 4, "security_floor_loops": 2, "trigger": "user_fast_mode"}), {"temp_c": 46, "jetsam_mib": 1800}),
        ("exp3_unplugged_low_bat", "EXP3", format_fg_v6_call("trigger_lora_immunization", {"target_model_id": "fg-v5.1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3"}), {"charging": False, "battery_pct": 12, "thermal_state": 1}),
    ]

    valid_results = []
    for name, raw, ctx in valid_v6_samples:
        res = validate_fg_v6_call(raw, ctx)
        valid_results.append({"name": name, "valid": res["valid"], "violations": res["violations"]})

    probe_results = []
    for pid, expected_policy, raw, ctx in fail_closed_probes:
        res = validate_fg_v6_call(raw, ctx)
        rejected_right = (not res["valid"]) and (expected_policy in res["policies_violated"])
        probe_results.append({
            "probe_id": pid,
            "expected_policy": expected_policy,
            "rejected_correctly": rejected_right,
            "policies_violated": res["policies_violated"],
            "violation_kinds": [v["kind"] for v in res["violations"]],
        })

    all_ok = (
        audit_active["valid"]
        and audit_no_app["valid"]
        and all(r["valid"] for r in valid_results)
        and all(p["rejected_correctly"] for p in probe_results)
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "all_passed": all_ok,
        "tool_counts": {
            "v5_canonical_tools": len(CANONICAL_FG_32_TOOLS),
            "v6_new_tools": len(CANONICAL_FG_V6_NEW_10_TOOLS),
            "v6_total_tools": len(CANONICAL_FG_42_TOOLS),
            "v5_dh2_kv_tools": len(CANONICAL_FG_DH2_KV_TOOLS),
            "v6_dh2_kv_tools": len(CANONICAL_FG_V6_DH2_KV_TOOLS),
            "fresh_styles_palettes": len(CANONICAL_FG_V6_PALETTES_16),
            "surface_materials": len(CANONICAL_FG_V6_SURFACE_MATERIALS_6),
            "v5_refusal_codes": len(CANONICAL_FG_13_REFUSAL_CODES),
            "v6_refusal_codes": len(CANONICAL_FG_V6_REFUSAL_CODES),
            "lora_packs_total": len(CANONICAL_FG_V6_LORA_ADAPTER_IDS),
            "lora_style_packs": len(V6_STYLE_PACK_LORA_IDS),
            "lora_domain_packs": len(V6_DOMAIN_PACK_LORA_IDS),
            "lora_immunization_packs": len(V6_IMMUNIZATION_LORA_IDS),
        },
        "gbnf_audit_active_app": audit_active,
        "gbnf_audit_no_active_app": audit_no_app,
        "v6_valid_tool_checks": valid_results,
        "fail_closed_policy_probes": probe_results,
        "new_10_tools": [dataclasses.asdict(V6_TOOL_SPECS[t]) for t in CANONICAL_FG_V6_NEW_10_TOOLS],
        "lora_packs": [dataclasses.asdict(p) for p in CANONICAL_FG_V6_LORA_SPECS],
    }


def render_v6_extension_report_md(summary: Dict[str, Any]) -> str:
    """Render concise Markdown report for the FunctionGemma v6 capability extension."""
    tc = summary["tool_counts"]
    ga = summary["gbnf_audit_active_app"]
    gn = summary["gbnf_audit_no_active_app"]
    lines: List[str] = [
        "# FunctionGemma v6 Capability Extensions (`32 -> 42` Sovereign Tools) — Verification Report",
        "",
        f"- **Schema Version:** `{summary['schema_version']}`",
        f"- **Generated UTC:** `{summary['generated_at_utc']}`",
        f"- **Overall Verification:** `{'PASS' if summary['all_passed'] else 'FAIL'}`",
        f"- **Tool Expansion:** `{tc['v5_canonical_tools']} -> {tc['v6_total_tools']}` (`+{tc['v6_new_tools']}` additive Sovereign tools, 100% backward-compatible)",
        f"- **Styles & Materials:** `{tc['fresh_styles_palettes']}` Fresh Styles + `{tc['surface_materials']}` Surface Materials",
        f"- **Refusal Codes:** `{tc['v5_refusal_codes']} -> {tc['v6_refusal_codes']}` canonical codes",
        f"- **Modular `3.82 MB` LoRA Packs:** `{tc['lora_packs_total']}` (`{tc['lora_style_packs']}` Style + `{tc['lora_domain_packs']}` Domain + `{tc['lora_immunization_packs']}` `b08` Immunization)",
        f"- **GBNF Active-App Grammar:** `{ga['production_count']}` productions, `{ga['byte_length']}` bytes, SHA-256 `{ga['sha256'][:16]}...`, valid=`{ga['valid']}`",
        f"- **GBNF No-Active-App Grammar:** `{gn['production_count']}` productions, `{gn['byte_length']}` bytes, SHA-256 `{gn['sha256'][:16]}...`, valid=`{gn['valid']}`",
        "",
        "## 1. Ten New Sovereign v6 Tools",
        "",
        "| # | Tool | Category | Required Args | Lean 4 Policies |",
        "|---|---|---|---|---|",
    ]
    for idx, spec in enumerate(summary["new_10_tools"], 1):
        req = ", ".join(f"`{a}`" for a in spec["required_args"])
        pol = ", ".join(f"`{p}`" for p in spec["lean_policies"])
        lines.append(f"| {idx} | `{spec['name']}` | `{spec['category']}` | {req} | {pol} |")

    lines.extend([
        "",
        "## 2. Token-Sampling-Time GBNF Policy Locks",
        "",
        "| Lock | Verified |",
        "|---|---|",
    ])
    for lock_name, passed in sorted(ga["policy_locks"].items()):
        lines.append(f"| `{lock_name}` | `{'PASS' if passed else 'FAIL'}` |")

    lines.extend([
        "",
        "## 3. Fail-Closed Adversarial Policy Probes",
        "",
        "| Probe | Expected Policy | Rejected | Violations |",
        "|---|---|---|---|",
    ])
    for pr in summary["fail_closed_policy_probes"]:
        vks = ", ".join(f"`{k}`" for k in pr["violation_kinds"])
        lines.append(f"| `{pr['probe_id']}` | `{pr['expected_policy']}` | `{'PASS' if pr['rejected_correctly'] else 'FAIL'}` | {vks} |")
    return "\n".join(lines) + "\n"


def emit_v6_artifacts(out_dir: Path) -> Dict[str, Any]:
    """Write `fg_v6_42tools.gbnf`, `summary.json`, and `report.md` into `out_dir`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    gbnf_text = generate_fg_v6_gbnf(active_app_present=True)
    summary = run_builtin_verification_suite()
    report_md = render_v6_extension_report_md(summary)
    (out_dir / "fg_v6_42tools.gbnf").write_text(gbnf_text, encoding="utf-8")
    (out_dir / "summary.json").write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    (out_dir / "report.md").write_text(report_md, encoding="utf-8")
    return summary


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="FunctionGemma v6 (`32 -> 42` Tools) GBNF & Policy Validator")
    parser.add_argument("--emit-gbnf", nargs="?", const="-", default=None, help="Emit v6 GBNF grammar to file path or stdout ('-')")
    parser.add_argument("--validate-call", type=str, default=None, help="Validate raw FunctionGemma v6 tool call or refusal string")
    parser.add_argument("--device-context", type=str, default=None, help="Optional JSON object describing device thermal/RAM/hardware context")
    parser.add_argument("--active-app-present", action="store_true", default=True, help="Emit active-app GBNF (default)")
    parser.add_argument("--no-active-app", action="store_true", help="Emit no-active-app GBNF")
    parser.add_argument("--out-dir", type=Path, default=None, help="Write fg_v6_42tools.gbnf, summary.json, and report.md")
    parser.add_argument("--json", action="store_true", help="Emit structured JSON output")
    parser.add_argument("--self-test", action="store_true", help="Run built-in verification suite")
    args = parser.parse_args(argv)

    active_app = not args.no_active_app
    if args.emit_gbnf is not None:
        gbnf_text = generate_fg_v6_gbnf(active_app_present=active_app)
        if args.emit_gbnf == "-":
            if args.json:
                print(json.dumps({"active_app_present": active_app, "audit": audit_gbnf_grammar(gbnf_text), "gbnf": gbnf_text}, indent=2))
            else:
                sys.stdout.write(gbnf_text)
        else:
            out_p = Path(args.emit_gbnf)
            out_p.parent.mkdir(parents=True, exist_ok=True)
            out_p.write_text(gbnf_text, encoding="utf-8")
            if args.json:
                print(json.dumps({"written": str(out_p), "audit": audit_gbnf_grammar(gbnf_text)}, indent=2))
        return 0

    if args.validate_call is not None:
        ctx: Optional[Dict[str, Any]] = json.loads(args.device_context) if args.device_context else None
        result = validate_fg_v6_call(args.validate_call, ctx)
        print(json.dumps(result, indent=2, sort_keys=True) if args.json else json.dumps(result))
        return 0 if result["valid"] else 1

    if args.out_dir is not None:
        summary = emit_v6_artifacts(args.out_dir)
        if args.json:
            print(json.dumps(summary, indent=2, sort_keys=True))
        else:
            print(f"Wrote FunctionGemma v6 artifacts to {args.out_dir} (all_passed={summary['all_passed']})")
        return 0 if summary["all_passed"] else 1

    summary = run_builtin_verification_suite()
    if args.json or args.self_test:
        print(json.dumps(summary, indent=2, sort_keys=True))
    else:
        print(render_v6_extension_report_md(summary))
    return 0 if summary["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
