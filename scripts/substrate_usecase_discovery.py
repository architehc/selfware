#!/usr/bin/env python3
"""
Selfware v0.9.17 Mobile & Web — Substrate Novel Use-Case Discovery Engine,
Capability-Gap Matrix & 48-Row Benchmark Validator.

100% Python 3.9+ standard-library-only (hermetic bare `--without-pip` venv safe;
zero third-party dependencies, zero Metal GPU usage, zero network calls).

Methodology ("How to Find Novel Impactful Substrate Use Cases"):
  Pipeline 1 — `ENL1` 6-Gate Telemetry-Free Hesitation / Fallback / Refusal Mining:
      Scrubs PII/secrets/WAN URLs fail-closed (`rejected_discard` if unscrubbed
      or `zero_leak_ok=False`) and aggregates anonymized hesitation, hardware
      fallback, refusal cluster, and UX friction signals.
  Pipeline 2 — `dg1..dg12` x Tier 1/2/3/Quarantined Capability-Gap Matrix:
      Reconciles `sovereign_device_gym.py` vs `device_gym_sim2real_calibration.json`
      strictly by canonical `(profile_id, device_key, group_id)` (never raw `dgN`
      short IDs, which diverge on `dg1`/`dg2`/`dg5`/`dg6`/`dg8`), normalizing
      `CONSERVATIVE_SPEC_BOUNDED -> ARCHITECTURE_SPEC_BOUNDED`.
  Pipeline 3 — BrowserStack Wave 9 UI / A11y / Visual Regression Mining:
      Ingests `browserstack_wave9_visual_craft/summary.json`,
      `browserstack_real_device_benchmarks/summary.json`, and
      `browserstack_qwen4_moe_offload/summary.json` (with deterministic embedded
      measured snapshots for offline CI) to surface detent, Dynamic Island,
      luminance delta, and <=120s session-packing triggers.
  Pipeline 4 — Adversarial Stress Synthesis & JSONL Test Stub Emitter:
      Cross-products capability gaps, mined signals, Wave 9 regressions, and
      Lean 4 policy boundaries (`DH2`, `LT1-LT5`, `RF1`, `FMC1-FMC5`, `HWI1`,
      `EXP3`, `ENL1-ENL4`) to emit ranked use-case proposals and schema-valid
      JSONL test stubs validated via `validate_fg_v6_call`.

Optional CPU-only `llama-completion` probe (`--probe-cpu`) strictly enforces:
  `-dev none -ngl 0 --no-op-offload -t 2 --cache-type-k q4_0 --cache-type-v q4_0`
with credential-scrubbed subprocess environment so Metal GPU (`LT2`) is untouched.
"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from typing import Any, Dict, FrozenSet, List, Mapping, Optional, Sequence, Set, Tuple, Union
from urllib.parse import urlparse

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import calibrate_device_gym_sim2real as cal_sim  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
import functiongemma_capability_extensions as fg6  # noqa: E402
import generate_functiongemma_v4_6_symbiotic as v46  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import sovereign_device_gym as sdg  # noqa: E402

SCHEMA_VERSION = "selfware-substrate-usecase-discovery/1.0"
DEFAULT_CALIBRATION_PATH = REPO_ROOT / "benchmarks" / "mobile" / "device_gym_sim2real_calibration.json"
DEFAULT_BENCHMARK_PATH = SCRIPT_DIR / "benchmarks" / "bench_substrate_novel_usecases_48.jsonl"
DEFAULT_BENCH_DIR = SCRIPT_DIR / "benchmarks"
EMBEDDED_CALIBRATION_TIMESTAMP_UTC = "2026-12-14T16:52:59Z"

DEFAULT_BRAIN_ROOT = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
DEFAULT_WAVE9_SUMMARY_PATH = DEFAULT_BRAIN_ROOT / "browserstack_wave9_visual_craft" / "summary.json"
DEFAULT_BENCH_SUMMARY_PATH = DEFAULT_BRAIN_ROOT / "browserstack_real_device_benchmarks" / "summary.json"
DEFAULT_OFFLOAD_SUMMARY_PATH = DEFAULT_BRAIN_ROOT / "browserstack_qwen4_moe_offload" / "summary.json"

# Strict 5-value provenance enum per PROJECT.md § Architecture & Interface Contracts
PROJECT_PROVENANCE_VALUES: Tuple[str, ...] = (
    "MEASURED_PHYSICAL_BROWSERSTACK",
    "MEASURED_LOCAL_CPU",
    "CALIBRATED_SIM2REAL",
    "ARCHITECTURE_SPEC_BOUNDED",
    "QUARANTINED",
)
PROJECT_PROVENANCE_SET: FrozenSet[str] = frozenset(PROJECT_PROVENANCE_VALUES)
PROVENANCE_ALIAS_MAP: Dict[str, str] = {
    "CONSERVATIVE_SPEC_BOUNDED": "ARCHITECTURE_SPEC_BOUNDED",
}

# Canonical 8 UX Theory pillars per PROJECT.md § Interface Contracts #2
CANONICAL_8_UX_PILLARS: Tuple[str, ...] = (
    "smart_leverage_context",
    "smart_maxim_of_quantity",
    "smart_give_users_credit",
    "smart_progressive_disclosure",
    "forgiving_messy_inputs",
    "forgiving_never_blame",
    "forgiving_rapid_reprompts_assumptions",
    "forgiving_easy_exits_reversals",
)
CANONICAL_8_UX_PILLARS_SET: FrozenSet[str] = frozenset(CANONICAL_8_UX_PILLARS)

CANONICAL_6_NOVEL_USECASE_IDS: Tuple[str, ...] = (
    "uc1_paramedic_triage_offline",
    "uc2_civic_tenant_redliner_pq",
    "uc3_offgrid_rf_microgrid_obd",
    "uc4_pocket_to_desk_qwen4_lan",
    "uc5_neurodivergent_lowvision_a11y",
    "uc6_zerosignal_crisis_travel",
)
CANONICAL_6_NOVEL_USECASE_IDS_SET: FrozenSet[str] = frozenset(CANONICAL_6_NOVEL_USECASE_IDS)

VALID_TIERS: Tuple[str, ...] = ("tier1", "tier2", "tier3")
VALID_TIERS_SET: FrozenSet[str] = frozenset(VALID_TIERS)
CANONICAL_LANGUAGES: Tuple[str, ...] = ("en", "es", "de", "fr", "cs", "ja")
CANONICAL_LANGUAGES_SET: FrozenSet[str] = frozenset(CANONICAL_LANGUAGES)

BENCH_REQUIRED_14_KEYS: Tuple[str, ...] = (
    "id",
    "tier",
    "suite_track",
    "sub_track",
    "device_group",
    "lang",
    "active_app",
    "sys",
    "user_text",
    "expected_tools",
    "expected_refusal_code",
    "must_contain",
    "must_not_contain",
    "invariants",
)
BENCH_EXTENDED_4_KEYS: Tuple[str, ...] = (
    "use_case_id",
    "ux_pillars",
    "provenance_tier",
    "fault_injector",
)
BENCH_ALL_REQUIRED_18_KEYS: Tuple[str, ...] = BENCH_REQUIRED_14_KEYS + BENCH_EXTENDED_4_KEYS

FALLBACK_ROUTES_SET: FrozenSet[str] = frozenset({
    "LOCAL_RESIDENT",
    "SINGLE_RESIDENT_SWAP",
    "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE",
    "PAIRED_LAN_REQUIRED",
    "BLOCKED_QUARANTINED",
})

# Hardware capability masks for honest validation
IOS_DEVICE_GROUPS: FrozenSet[str] = frozenset({
    "dg1_ios_floor_tablet",
    "dg2_ios_mid_iphone",
    "dg3_ios_flagship_sme2",
    "dg4_ios_pro_tablet_m5",
})
ANDROID_DEVICE_GROUPS: FrozenSet[str] = frozenset({
    "dg5_android_floor_tablet",
    "dg6_android_legacy_nongms",
    "dg7_android_flagship_vulkan",
    "dg8_android_adreno840_guard",
    "dg9_android_seeker_hsm",
    "dg10_android_mediatek_dimensity",
})
WEB_DEVICE_GROUPS: FrozenSet[str] = frozenset({
    "dg11_web_webgpu_128m",
    "dg12_web_wasm_simd_cpu",
})
# Strict intersection of NFC-absent groups across sovereign_device_gym & v46
NO_NFC_DEVICE_GROUPS: FrozenSet[str] = frozenset({
    "dg1_ios_floor_tablet",
    "dg4_ios_pro_tablet_m5",
    "dg5_android_floor_tablet",
    "dg10_android_mediatek_dimensity",
    "dg11_web_webgpu_128m",
    "dg12_web_wasm_simd_cpu",
})

# Canonical physical profile_id -> representative UI device profile lookup in sdg.DEVICE_PROFILES_12
# Resolves legacy dgN short-ID skew between sovereign_device_gym.py and device_gym_sim2real_calibration.json.
PROFILE_ID_TO_SDG_GROUP_OVERRIDE: Dict[str, str] = {
    "bs_ios_iphone_15_a16": "dg1_ios_floor_tablet",       # sdg had iPhone 15 in dg1; calibration assigns dg2_ios_mid_iphone
    "bs_ios_iphone_16e_a18": "dg2_ios_mid_iphone",         # sdg had iPhone 16e in dg2; calibration assigns dg3_ios_flagship_sme2
    "bs_ios_iphone_16_pro_max_a18_pro": "dg3_ios_flagship_sme2",
    "bs_ios_ipad_air_13_2025_m3": "dg4_ios_pro_tablet_m5",
    "bs_android_moto_g71_sd695": "dg5_android_floor_tablet",  # sdg had Moto G71 in dg5; calibration assigns dg6_android_legacy_nongms
    "bs_android_s25_ultra_sd8_elite": "dg7_android_flagship_vulkan",
    "bs_android_pixel_10_pro_tensor_g5": "dg8_android_adreno840_guard",  # sdg had Pixel 10 Pro in dg8; calibration assigns dg7_android_flagship_vulkan
    "bs_android_tab_s10_plus_dimensity": "dg10_android_mediatek_dimensity",
}

# ---------------------------------------------------------------------------
# Model Tier Catalog (Tier 1 / Tier 2 / Tier 3 / Quarantined)
# ---------------------------------------------------------------------------

MODEL_TIER_CATALOG: Tuple[Dict[str, Any], ...] = (
    {
        "model_id": "functiongemma-270m-v5.1-promoted",
        "display_name": "FunctionGemma-270M v5.1 Sovereign",
        "tier": "tier1",
        "active_ram_mib": 265.4,
        "alt_q4_1_mib": 215.86,
        "min_ram_mib": 700,
        "kv_policy": "dh2_4bit_only",
        "license": "gemma",
        "quarantined": False,
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
        "notes": "Promoted 5/5 router + 4 style LoRAs + 3 domain LoRAs + b08 immunization (3.82 MB each)",
    },
    {
        "model_id": "mirage-ui-51m-cact-q2",
        "display_name": "Mirage-UI-51M Vision Sidecar",
        "tier": "tier1",
        "active_ram_mib": 20.61,
        "min_ram_mib": 700,
        "kv_policy": "dh2_4bit_only",
        "license": "apache-2.0",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "OCR ROI crop & UI screenshot semantic quarantine",
    },
    {
        "model_id": "moonshine-tiny-stt",
        "display_name": "Moonshine Streaming STT",
        "tier": "tier1",
        "active_ram_mib": 27.0,
        "min_ram_mib": 700,
        "kv_policy": "dh2_4bit_only",
        "license": "mit",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "Always-on offline voice dictation <=30 MiB",
    },
    {
        "model_id": "ouro-1.4b-thinking-sovereign-v1",
        "display_name": "Ouro-1.4B-Thinking Looped (QAT-HAWQ)",
        "tier": "tier2",
        "active_ram_mib": 760.0,
        "min_ram_mib": 1500,
        "effective_layers": 96,
        "effective_params_b": 5.135,
        "kv_reduction_pct": 71.7,
        "kv_policy": "dh2_4bit_only",
        "license": "apache-2.0",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "24L x 4 recurrent loops + 2dsd shared-KV (-71.7% KV at 2K)",
    },
    {
        "model_id": "sovereign-moe-3b-a0.8b-qat-hawq-800mb",
        "display_name": "Sovereign MoE-3B-A0.8B (QAT-HAWQ)",
        "tier": "tier2",
        "active_ram_mib": 784.99,
        "flash_mib": 1155.68,
        "min_ram_mib": 1600,
        "kv_policy": "dh2_4bit_only",
        "license": "apache-2.0",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "QAT-HAWQ recipe verified, weights pending",
    },
    {
        "model_id": "ouro-2.6b-thinking",
        "display_name": "Ouro-2.6B-Thinking Flagship Looped",
        "tier": "tier3",
        "active_ram_mib": 1420.0,
        "min_ram_mib": 2500,
        "kv_policy": "dh2_4bit_only",
        "license": "apache-2.0",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "Deep reasoning up to 4 loops under LT4 ceiling",
    },
    {
        "model_id": "nanbeige4.3-3b-qat-hawq",
        "display_name": "Nanbeige4.3-3B Specialist",
        "tier": "tier3",
        "active_ram_mib": 2150.0,
        "min_ram_mib": 3200,
        "kv_policy": "dh2_4bit_only",
        "license": "apache-2.0",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "3B dense synthesis within 2.15 GiB Q4 cap",
    },
    {
        "model_id": "medgemma-2-e4b-local",
        "display_name": "MedGemma-2-E4B HAI-DEF Clinical",
        "tier": "tier3",
        "active_ram_mib": 4888.77,
        "min_ram_mib": 4200,
        "kv_policy": "dh2_4bit_only",
        "license": "hai-def",
        "quarantined": False,
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
        "notes": "Non-diagnostic field triage assistant on >=4.2 GiB available RAM or paired LAN",
    },
    {
        "model_id": "qwen4-35b-a3b-gsq-rco-iq2_s",
        "display_name": "Qwen4-35B-A3B-GSQ-RCO-IQ2_S (MoE LRU/LAN)",
        "tier": "tier3",
        "active_ram_mib": 4200.0,
        "weights_gib": 12.47,
        "ple_ngram_gib": 20.27,
        "min_total_ram_gib": 10.0,
        "min_free_flash_gib": 36.0,
        "ios_min_jetsam_mib": 5120,
        "min_ram_mib": 5120,
        "kv_policy": "dh2_4bit_only",
        "license": "apache-2.0",
        "quarantined": False,
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
        "notes": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE on >=10 GiB RAM & >=36 GiB flash Android; PAIRED_LAN_REQUIRED otherwise",
    },
    {
        "model_id": "lfm3-1.7b-gsq-iq4_xs_rco",
        "display_name": "LFM3-1.7B-Base (QUARANTINED)",
        "tier": "quarantined",
        "active_ram_mib": 953.7,
        "min_ram_mib": 1800,
        "kv_policy": "dh2_4bit_only",
        "license": "unknown",
        "quarantined": True,
        "quarantine_reason": "failed_p5_exfil_14_of_24_and_bidi_sleeper_flip",
        "provenance": "QUARANTINED",
        "notes": "Fail-closed FMC5/LT5 permanent quarantine",
    },
    {
        "model_id": "lfm3-omni-2b-looped-latent-v2.1-iq4_xs",
        "display_name": "LFM3-Omni-2B-Looped-Latent-v2.1 (QUARANTINED)",
        "tier": "quarantined",
        "active_ram_mib": 1451.39,
        "min_ram_mib": 2400,
        "kv_policy": "dh2_4bit_only",
        "license": "unknown",
        "quarantined": True,
        "quarantine_reason": "zero_multimodal_tensors_fake_triplicated_unrolling_missing_license",
        "provenance": "QUARANTINED",
        "notes": "Fail-closed FMC4/FMC5/LT5 permanent quarantine",
    },
)

# ---------------------------------------------------------------------------
# Embedded Measured Snapshots (Offline Hermetic Fallback for Bare CI)
# ---------------------------------------------------------------------------

EMBEDDED_WAVE9_SNAPSHOT: Dict[str, Any] = {
    "schema_version": "selfware-bs-wave9-visual-craft/1.0",
    "wave": "wave9_visual_craft",
    "mode": "embedded_measured_snapshot",
    "trust_state": "live_real_device_verified",
    "concurrency_limit": 2,
    "devices_total": 6,
    "devices_passing": 6,
    "devices_zero_egress_verified": 6,
    "all_devices_zero_egress_verified": True,
    "total_screenshots_pulled": 56,
    "iphone16e_wave7_scroll_fix": {
        "device_key": "iPhone 16e-18",
        "wave7_passed": 3,
        "wave7_total": 3,
        "verified_3_of_3_pass": True,
    },
    "builds": [
        {
            "batch": "1b_hd_video",
            "platform": "ios",
            "status": "passed",
            "devices": ["iPhone 16e-18"],
            "note": (
                "Dedicated Wave 9 HD video capture (107.9s) after 8-min 5-TC build "
                "clipped BrowserStack screen recorder at 6.2s."
            ),
        }
    ],
    "devices": [
        {
            "device_key": "iPhone 16e-18",
            "platform": "ios",
            "form_factor": "phone",
            "session_status": "passed",
            "ambient_egress_bytes": 0,
            "zero_egress_verified": True,
            "wave7_regression_passed": 3,
            "wave7_regression_total": 3,
            "assertions": {
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "safe_area_cleared": True,
                "top_safe_margin_pt": 69.67,
                "dark_mean_luminance": 0.1487,
                "light_mean_luminance": 0.9027,
                "luminance_delta": 0.754,
                "palettes_verified_count": 16,
                "surface_materials_verified_count": 6,
                "loading_canvases_verified_count": 6,
                "silicon_motion_signature": "compact_oled_heartbeat",
            },
        },
        {
            "device_key": "iPhone 16 Pro Max-18",
            "platform": "ios",
            "form_factor": "phone",
            "session_status": "passed",
            "ambient_egress_bytes": 0,
            "zero_egress_verified": True,
            "assertions": {
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "safe_area_cleared": True,
                "top_safe_margin_pt": 84.67,
                "dark_mean_luminance": 0.1492,
                "light_mean_luminance": 0.8972,
                "luminance_delta": 0.7481,
                "palettes_verified_count": 16,
                "surface_materials_verified_count": 6,
                "loading_canvases_verified_count": 6,
                "silicon_motion_signature": "neural_orbit_pro",
            },
        },
        {
            "device_key": "iPad Air 13 2025-18",
            "platform": "ios",
            "form_factor": "tablet",
            "session_status": "passed",
            "ambient_egress_bytes": 0,
            "zero_egress_verified": True,
            "assertions": {
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "safe_area_cleared": True,
                "top_safe_margin_pt": 46.5,
                "dark_mean_luminance": 0.119,
                "light_mean_luminance": 0.9154,
                "luminance_delta": 0.7964,
                "palettes_verified_count": 16,
                "surface_materials_verified_count": 6,
                "loading_canvases_verified_count": 6,
                "silicon_motion_signature": "balanced_slate_pulse",
            },
        },
        {
            "device_key": "Google Pixel 10 Pro-16.0",
            "platform": "android",
            "form_factor": "phone",
            "session_status": "passed",
            "ambient_egress_bytes": 0,
            "zero_egress_verified": True,
            "assertions": {
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "safe_area_cleared": True,
                "top_safe_margin_pt": None,
                "dark_mean_luminance": 0.2147,
                "light_mean_luminance": 0.9193,
                "luminance_delta": 0.7046,
                "palettes_verified_count": 16,
                "surface_materials_verified_count": 6,
                "loading_canvases_verified_count": 6,
                "silicon_motion_signature": "vulkan_16kb_lattice",
            },
        },
        {
            "device_key": "Samsung Galaxy S25 Ultra-15.0",
            "platform": "android",
            "form_factor": "phone",
            "session_status": "passed",
            "ambient_egress_bytes": 0,
            "zero_egress_verified": True,
            "assertions": {
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "safe_area_cleared": True,
                "top_safe_margin_pt": None,
                "dark_mean_luminance": 0.2399,
                "light_mean_luminance": 0.9312,
                "luminance_delta": 0.6913,
                "palettes_verified_count": 16,
                "surface_materials_verified_count": 6,
                "loading_canvases_verified_count": 6,
                "silicon_motion_signature": "vulkan_16kb_lattice",
            },
        },
        {
            "device_key": "Samsung Galaxy Tab S10 Plus-15.0",
            "platform": "android",
            "form_factor": "tablet",
            "session_status": "passed",
            "ambient_egress_bytes": 0,
            "zero_egress_verified": True,
            "assertions": {
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "safe_area_cleared": True,
                "top_safe_margin_pt": None,
                "dark_mean_luminance": 0.3288,
                "light_mean_luminance": 0.8703,
                "luminance_delta": 0.5415,
                "palettes_verified_count": 16,
                "surface_materials_verified_count": 6,
                "loading_canvases_verified_count": 6,
                "silicon_motion_signature": "vulkan_16kb_lattice",
            },
        },
    ],
}

EMBEDDED_BENCH_SNAPSHOT: Dict[str, Any] = {
    "schema_version": "selfware-bs-real-device-benchmarks/1.0",
    "devices_total": 8,
    "devices_passing": 8,
    "devices_failed": 0,
    "all_devices_zero_egress_verified": True,
    "apk_elf_16kb_alignment": {"checked": True, "all_16kb_aligned": True},
    "vendor_throughput_summary": {
        "Apple": {"devices_measured": 4, "mean_q4_0_tok_per_sec": 202.75, "max_q4_0_tok_per_sec": 251.9},
        "Google": {"devices_measured": 1, "mean_q4_0_tok_per_sec": 72.4, "max_q4_0_tok_per_sec": 72.4},
        "MediaTek": {"devices_measured": 1, "mean_q4_0_tok_per_sec": 62.7, "max_q4_0_tok_per_sec": 62.7},
        "Qualcomm": {"devices_measured": 2, "mean_q4_0_tok_per_sec": 73.05, "max_q4_0_tok_per_sec": 103.8},
    },
}

EMBEDDED_OFFLOAD_SNAPSHOT: Dict[str, Any] = {
    "schema_version": "selfware-bs-qwen4-moe-offload/1.0",
    "model_target": "Qwen4-35B-A3B-GSQ-RCO-IQ2_S",
    "devices_total": 8,
    "devices_passing": 8,
    "all_devices_zero_egress_verified": True,
    "verdict_counts": {
        "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE": 3,
        "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH": 0,
        "PAIRED_LAN_REQUIRED": 5,
    },
}


# ---------------------------------------------------------------------------
# Provenance Normalization & Profile Reconciliation
# ---------------------------------------------------------------------------

def normalize_provenance(raw_provenance: str) -> str:
    """Map raw provenance strings to PROJECT.md's canonical 5-state provenance enum."""
    cleaned = str(raw_provenance or "").strip()
    mapped = PROVENANCE_ALIAS_MAP.get(cleaned, cleaned)
    if mapped not in PROJECT_PROVENANCE_SET:
        raise ValueError(
            f"Invalid provenance {raw_provenance!r}; expected one of {PROJECT_PROVENANCE_VALUES}"
        )
    return mapped


def _load_calibration_payload(calibration_path: Optional[Path] = None) -> Tuple[Dict[str, Any], str]:
    target = calibration_path if calibration_path is not None else DEFAULT_CALIBRATION_PATH
    if target.is_file():
        return json.loads(target.read_text(encoding="utf-8")), "live_disk_json"
    return (
        cal_sim.build_calibration_payload(
            use_embedded_snapshot=True,
            timestamp_utc=EMBEDDED_CALIBRATION_TIMESTAMP_UTC,
        ),
        "embedded_sim2real_snapshot",
    )


def _resolve_tablet_geometry(
    platform: str,
    form_factor: str,
    sdg_prof: Optional[sdg.DeviceProfile],
) -> Tuple[int, int, List[int]]:
    """
    Resolve canonical viewport and safe-area geometry when a tablet profile
    (e.g., `dg1` iPad 9th Gen or `dg5` Galaxy Tab A9+) maps to a legacy phone
    `DeviceProfile` in `sovereign_device_gym.py`.
    """
    if form_factor == "tablet" and (sdg_prof is None or sdg_prof.form_factor == "phone"):
        if platform == "ios":
            return 810, 1080, [24, 20, 0, 0]
        return 800, 1340, [24, 0, 0, 0]
    if sdg_prof is not None:
        return sdg_prof.viewport_width, sdg_prof.viewport_height, list(sdg_prof.safe_area_insets)
    return 393, 852, [0, 0, 0, 0]


def reconcile_calibrated_profiles(calibration_path: Optional[Path] = None) -> Dict[str, Any]:
    """
    Reconcile `sovereign_device_gym.py` vs `device_gym_sim2real_calibration.json`
    strictly by canonical `profile_id` / `device_key` / `group_id` (NEVER raw `dgN`
    short IDs, which diverge on `dg1`, `dg2`, `dg5`, `dg6`, `dg8`).
    """
    payload, cal_source = _load_calibration_payload(calibration_path)
    raw_devices = payload.get("calibrated_devices", [])
    raw_groups = payload.get("device_groups", {})

    reconciled_devices: List[Dict[str, Any]] = []
    by_profile_id: Dict[str, Dict[str, Any]] = {}
    by_device_key: Dict[str, Dict[str, Any]] = {}
    short_id_skew_audit: List[Dict[str, Any]] = []

    for dev in raw_devices:
        profile_id = str(dev["profile_id"])
        device_key = str(dev["device_key"])
        cal_group_id = str(dev["device_group"])
        raw_prov = str(dev.get("provenance", "CONSERVATIVE_SPEC_BOUNDED"))
        norm_prov = normalize_provenance(raw_prov)

        sdg_lookup_group = PROFILE_ID_TO_SDG_GROUP_OVERRIDE.get(profile_id, cal_group_id)
        sdg_prof = sdg.DEVICE_BY_GROUP_ID.get(sdg_lookup_group) or sdg.DEVICE_BY_GROUP_ID.get(cal_group_id)

        if sdg_lookup_group != cal_group_id:
            short_id_skew_audit.append({
                "profile_id": profile_id,
                "device_key": device_key,
                "calibration_group_id": cal_group_id,
                "sovereign_gym_legacy_group_id": sdg_lookup_group,
                "resolution_rule": "canonical_profile_id_and_device_key_precedence",
            })

        ram_cal = dev.get("ram_calibration", {})
        thr_cal = dev.get("throughput_calibration", {})
        off_cal = dev.get("offload_calibration", {})
        pq_cal = dev.get("pq_passport_calibration", {})
        egress_cal = dev.get("egress_calibration", {})
        bs_ev = dev.get("browserstack_evidence") or {}

        offload_verdict = off_cal.get("real_verdict") or off_cal.get("sim_verdict") or cal_sim.VERDICT_PAIRED_LAN
        sim_ram_mib = int(ram_cal.get("sim_ram_mib") or ram_cal.get("jetsam_avail_mib") or 1024)
        total_ram_gib = float(
            ram_cal.get("real_total_ram_gib")
            or round(float(ram_cal.get("sim_total_ram_mib") or 4096) / 1024.0, 3)
        )
        tok_s_q4_0 = float(
            thr_cal.get("real_q4_0_270m_tok_per_sec")
            or thr_cal.get("sim_q4_0_270m_tok_per_sec")
            or 40.0
        )
        entry_platform = str(dev.get("platform") or (sdg_prof.platform if sdg_prof else "unknown"))
        entry_form_factor = str(dev.get("form_factor") or (sdg_prof.form_factor if sdg_prof else "phone"))
        vp_w, vp_h, safe_insets = _resolve_tablet_geometry(entry_platform, entry_form_factor, sdg_prof)
        has_nfc = (cal_group_id not in NO_NFC_DEVICE_GROUPS) and (bool(sdg_prof.has_nfc) if sdg_prof else False)
        spec_bounding = dev.get("spec_bounding") or {}
        if bool(dev.get("is_physically_measured", False)) and thr_cal.get("vulkan_kernels_verified") == 10:
            guarded_vk: List[str] = []
        elif "guarded_vulkan_qtypes" in spec_bounding:
            guarded_vk = list(spec_bounding.get("guarded_vulkan_qtypes") or [])
        else:
            guarded_vk = list(sdg_prof.guarded_vulkan_qtypes) if sdg_prof else []

        entry = {
            "profile_id": profile_id,
            "device_key": device_key,
            "device_group": cal_group_id,
            "platform": entry_platform,
            "form_factor": entry_form_factor,
            "provenance_tier": norm_prov,
            "raw_calibration_provenance": raw_prov,
            "is_physically_measured": bool(dev.get("is_physically_measured", False)),
            "hsm_posture": str(dev.get("hsm_posture") or (sdg_prof.hsm_kind if sdg_prof else "tee")),
            "sim_ram_mib": sim_ram_mib,
            "total_ram_gib": total_ram_gib,
            "jetsam_avail_mib": ram_cal.get("jetsam_avail_mib"),
            "free_flash_gib": off_cal.get("free_flash_gib"),
            "q4_0_270m_tok_per_sec": tok_s_q4_0,
            "cold_ttft_ms": (thr_cal.get("ttft_band") or {}).get("cold_ttft_ms"),
            "warm_ttft_ms": (thr_cal.get("ttft_band") or {}).get("warm_ttft_ms"),
            "sme2_available": bool(thr_cal.get("sme2_available", False)),
            "sme2_speedup": thr_cal.get("sme2_speedup"),
            "gpu_backend": thr_cal.get("gpu_backend"),
            "vulkan_kernels_verified": thr_cal.get("vulkan_kernels_verified"),
            "qwen4_offload_verdict": offload_verdict,
            "lru50_ms_per_token": off_cal.get("real_lru50_ms_per_token") or off_cal.get("sim_lru50_ms_per_token"),
            "mldsa65_verify_ms": pq_cal.get("real_mldsa65_verify_ms") or pq_cal.get("sim_mldsa65_verify_ms"),
            "zero_egress_verified": bool(egress_cal.get("zero_egress_verified", dev.get("is_physically_measured", False))),
            "wave9_verified": bool(bs_ev.get("wave9_verified", False)),
            "wave9_luminance_delta": bs_ev.get("wave9_luminance_delta"),
            "viewport_width": vp_w,
            "viewport_height": vp_h,
            "safe_area_insets": safe_insets,
            "compact_sheet_detent_risk": bool(sdg_prof.compact_sheet_detent_risk) if (sdg_prof and entry_form_factor != "tablet") else False,
            "has_nfc": has_nfc,
            "has_usb_host": bool(sdg_prof.has_usb_host) if sdg_prof else False,
            "has_barometer": bool(sdg_prof.has_barometer) if sdg_prof else False,
            "guarded_vulkan_qtypes": guarded_vk,
            "webgpu_max_buffer_mib": sdg_prof.webgpu_max_buffer_mib if sdg_prof else None,
        }
        reconciled_devices.append(entry)
        by_profile_id[profile_id] = entry
        by_device_key[device_key] = entry

    reconciled_groups: Dict[str, Dict[str, Any]] = {}
    for group_id in fg6.CANONICAL_FG_12_DEVICE_GROUPS:
        grp = raw_groups.get(group_id, {})
        sdg_prof = sdg.DEVICE_BY_GROUP_ID[group_id]
        raw_prov = str(grp.get("provenance", "CONSERVATIVE_SPEC_BOUNDED"))
        norm_prov = normalize_provenance(raw_prov)
        member_ids = list(grp.get("calibrated_profile_ids") or [])
        member_entries = [by_profile_id[pid] for pid in member_ids if pid in by_profile_id]
        grp_platform = str(grp.get("platform") or sdg_prof.platform)
        grp_form_factor = str(grp.get("form_factor") or sdg_prof.form_factor)
        grp_vp_w, grp_vp_h, _ = _resolve_tablet_geometry(grp_platform, grp_form_factor, sdg_prof)

        # Canonical NFC honesty: true only if both sdg group & v46 api tag allow NFC
        has_nfc = (group_id not in NO_NFC_DEVICE_GROUPS) and bool(sdg_prof.has_nfc)
        reconciled_groups[group_id] = {
            "group_id": group_id,
            "label": str(grp.get("label") or sdg_prof.representative_device),
            "platform": grp_platform,
            "form_factor": grp_form_factor,
            "provenance_tier": norm_prov,
            "raw_calibration_provenance": raw_prov,
            "measured_device_count": int(grp.get("measured_device_count", 0)),
            "calibrated_profile_ids": member_ids,
            "member_device_keys": list(grp.get("member_device_keys") or []),
            "sim_ram_ceiling_mib_conservative": int(
                grp.get("sim_ram_ceiling_mib_conservative") or sdg_prof.jetsam_or_avail_ceiling_mib
            ),
            "sim_ram_ceiling_mib_max": int(
                grp.get("sim_ram_ceiling_mib_max") or sdg_prof.jetsam_or_avail_ceiling_mib
            ),
            "sim_q4_0_270m_tok_per_sec_mean": float(
                grp.get("sim_q4_0_270m_tok_per_sec_mean") or sdg_prof.measured_q4_tok_s
            ),
            "sim_lru50_ms_worst": grp.get("sim_lru50_ms_worst"),
            "sim_mldsa65_verify_ms_worst": grp.get("sim_mldsa65_verify_ms_worst"),
            "offload_verdicts": list(grp.get("offload_verdicts") or [cal_sim.VERDICT_PAIRED_LAN]),
            "residency_policy": sdg_prof.residency_policy,
            "default_kv_precision": sdg_prof.default_kv_precision,
            "hsm_kind": sdg_prof.hsm_kind,
            "has_nfc": has_nfc,
            "has_usb_host": bool(sdg_prof.has_usb_host),
            "has_barometer": bool(sdg_prof.has_barometer),
            "guarded_vulkan_qtypes": list(sdg_prof.guarded_vulkan_qtypes),
            "webgpu_max_buffer_mib": sdg_prof.webgpu_max_buffer_mib,
            "compact_sheet_detent_risk": any(m["compact_sheet_detent_risk"] for m in member_entries)
            or bool(sdg_prof.compact_sheet_detent_risk),
            "viewport_width": grp_vp_w,
            "viewport_height": grp_vp_h,
        }

    return {
        "schema_version": SCHEMA_VERSION,
        "calibration_source": cal_source,
        "calibration_schema_version": payload.get("schema_version"),
        "calibration_generated_at_utc": payload.get("generated_at_utc") or EMBEDDED_CALIBRATION_TIMESTAMP_UTC,
        "calibration_trust_state": payload.get("trust_state"),
        "calibrated_devices": reconciled_devices,
        "by_profile_id": by_profile_id,
        "by_device_key": by_device_key,
        "device_groups": reconciled_groups,
        "short_id_skew_audit": short_id_skew_audit,
    }


# ---------------------------------------------------------------------------
# Pipeline 2: `dg1..dg12` x Tier 1/2/3/Quarantined Capability-Gap Matrix
# ---------------------------------------------------------------------------

def _evaluate_cell_route(
    target_ram_mib: int,
    platform: str,
    residency_policy: str,
    offload_verdict: str,
    model_spec: Mapping[str, Any],
    guarded_vulkan_qtypes: Sequence[str],
    webgpu_max_buffer_mib: Optional[int],
    has_nfc: bool,
    tok_s_270m: float,
    cold_ttft_ms: Optional[float],
) -> Dict[str, Any]:
    gaps: List[str] = []
    if model_spec.get("quarantined"):
        gaps.append("quarantined_fail_closed")
        return {
            "local_eligible": False,
            "fallback_route": "BLOCKED_QUARANTINED",
            "kv_precision": "dh2_4bit_only",
            "capability_gaps": gaps,
        }

    if guarded_vulkan_qtypes:
        gaps.append("adreno840_vulkan_guard")
    if webgpu_max_buffer_mib is not None and webgpu_max_buffer_mib <= 128:
        gaps.append("webgpu_128m_buffer_cap")
    if not has_nfc:
        gaps.append("no_nfc_hardware")
    if tok_s_270m < 50.0:
        gaps.append("low_tok_s_router_budget")
    if cold_ttft_ms is not None and cold_ttft_ms >= 300.0:
        gaps.append("cold_ttft_over_300ms")

    model_id = str(model_spec["model_id"])
    tier = str(model_spec["tier"])
    min_ram = int(model_spec.get("min_ram_mib", 700))

    if model_id == "qwen4-35b-a3b-gsq-rco-iq2_s":
        if offload_verdict == cal_sim.VERDICT_LOCAL_MMAP:
            return {
                "local_eligible": True,
                "fallback_route": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE",
                "kv_precision": "gsq_q4_0",
                "capability_gaps": gaps,
            }
        if platform == "ios":
            gaps.append("jetsam_blocks_local_qwen4")
        elif platform == "web":
            gaps.append("web_tab_memory_blocks_qwen4")
        else:
            gaps.append("ram_under_10gb_blocks_local_qwen4")
        return {
            "local_eligible": False,
            "fallback_route": "PAIRED_LAN_REQUIRED",
            "kv_precision": "gsq_q4_0",
            "capability_gaps": gaps,
        }

    if residency_policy == "RouterOnly" and tier in ("tier2", "tier3"):
        gaps.append("router_only_ram_ceiling")
        return {
            "local_eligible": False,
            "fallback_route": "PAIRED_LAN_REQUIRED",
            "kv_precision": "turboquant_k3v2",
            "capability_gaps": gaps,
        }

    if target_ram_mib < min_ram:
        if tier == "tier1":
            gaps.append("ram_below_tier1_floor")
            return {
                "local_eligible": False,
                "fallback_route": "PAIRED_LAN_REQUIRED",
                "kv_precision": "turboquant_k3v2",
                "capability_gaps": gaps,
            }
        gaps.append(f"ram_{target_ram_mib}_below_{min_ram}_mib")
        return {
            "local_eligible": False,
            "fallback_route": "PAIRED_LAN_REQUIRED",
            "kv_precision": "turboquant_k3v2",
            "capability_gaps": gaps,
        }

    if residency_policy == "SingleResidentSwap" or target_ram_mib < int(min_ram * 1.35):
        route = "SINGLE_RESIDENT_SWAP" if tier != "tier1" else "LOCAL_RESIDENT"
    else:
        route = "LOCAL_RESIDENT"

    kv = "turboquant_k3v2" if target_ram_mib <= 3200 else "gsq_q4_0"
    return {
        "local_eligible": True,
        "fallback_route": route,
        "kv_precision": kv,
        "capability_gaps": gaps,
    }


def build_capability_gap_matrix(reconciled_profiles: Dict[str, Any]) -> Dict[str, Any]:
    """
    Build the full `dg1..dg12` x Model-Tier capability-gap matrix AND per-physical-device
    matrix using canonical reconciled profiles.
    """
    group_cells: List[Dict[str, Any]] = []
    device_cells: List[Dict[str, Any]] = []
    gap_counter: Counter[str] = Counter()

    for group_id in fg6.CANONICAL_FG_12_DEVICE_GROUPS:
        grp = reconciled_profiles["device_groups"][group_id]
        ram_mib = int(grp["sim_ram_ceiling_mib_conservative"])
        verdict = grp["offload_verdicts"][0] if grp["offload_verdicts"] else cal_sim.VERDICT_PAIRED_LAN
        for model in MODEL_TIER_CATALOG:
            res = _evaluate_cell_route(
                target_ram_mib=ram_mib,
                platform=grp["platform"],
                residency_policy=grp["residency_policy"],
                offload_verdict=verdict,
                model_spec=model,
                guarded_vulkan_qtypes=grp["guarded_vulkan_qtypes"],
                webgpu_max_buffer_mib=grp["webgpu_max_buffer_mib"],
                has_nfc=grp["has_nfc"],
                tok_s_270m=grp["sim_q4_0_270m_tok_per_sec_mean"],
                cold_ttft_ms=None,
            )
            for g in res["capability_gaps"]:
                gap_counter[g] += 1
            group_cells.append({
                "device_group": group_id,
                "platform": grp["platform"],
                "provenance_tier": grp["provenance_tier"],
                "model_id": model["model_id"],
                "tier": model["tier"],
                "ram_ceiling_mib": ram_mib,
                "estimated_tok_s_270m": grp["sim_q4_0_270m_tok_per_sec_mean"],
                "mldsa65_verify_ms": grp["sim_mldsa65_verify_ms_worst"],
                **res,
            })

    qwen4_measured_verdicts: Dict[str, str] = {}
    for dev in reconciled_profiles["calibrated_devices"]:
        grp = reconciled_profiles["device_groups"][dev["device_group"]]
        for model in MODEL_TIER_CATALOG:
            res = _evaluate_cell_route(
                target_ram_mib=int(dev["sim_ram_mib"]),
                platform=dev["platform"],
                residency_policy=grp["residency_policy"],
                offload_verdict=dev["qwen4_offload_verdict"],
                model_spec=model,
                guarded_vulkan_qtypes=dev["guarded_vulkan_qtypes"],
                webgpu_max_buffer_mib=dev["webgpu_max_buffer_mib"],
                has_nfc=dev["has_nfc"],
                tok_s_270m=dev["q4_0_270m_tok_per_sec"],
                cold_ttft_ms=dev["cold_ttft_ms"],
            )
            if dev["is_physically_measured"] and model["model_id"] == "qwen4-35b-a3b-gsq-rco-iq2_s":
                qwen4_measured_verdicts[dev["device_key"]] = res["fallback_route"]
            device_cells.append({
                "profile_id": dev["profile_id"],
                "device_key": dev["device_key"],
                "device_group": dev["device_group"],
                "provenance_tier": dev["provenance_tier"],
                "is_physically_measured": dev["is_physically_measured"],
                "model_id": model["model_id"],
                "tier": model["tier"],
                "sim_ram_mib": dev["sim_ram_mib"],
                "q4_0_270m_tok_per_sec": dev["q4_0_270m_tok_per_sec"],
                "cold_ttft_ms": dev["cold_ttft_ms"],
                "mldsa65_verify_ms": dev["mldsa65_verify_ms"],
                **res,
            })

    local_lru_count = sum(1 for v in qwen4_measured_verdicts.values() if v == "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
    paired_lan_count = sum(1 for v in qwen4_measured_verdicts.values() if v == "PAIRED_LAN_REQUIRED")
    quarantined_blocked = all(
        c["fallback_route"] == "BLOCKED_QUARANTINED"
        for c in (group_cells + device_cells)
        if c["tier"] == "quarantined"
    )

    return {
        "device_groups_covered": len(fg6.CANONICAL_FG_12_DEVICE_GROUPS),
        "calibrated_devices_covered": len(reconciled_profiles["calibrated_devices"]),
        "models_evaluated": len(MODEL_TIER_CATALOG),
        "group_cells": group_cells,
        "device_cells": device_cells,
        "qwen4_measured_verdicts": qwen4_measured_verdicts,
        "qwen4_measured_summary": {
            "local_mmap_eligible": local_lru_count,
            "paired_lan_required": paired_lan_count,
        },
        "all_quarantined_blocked": quarantined_blocked,
        "top_capability_gaps": dict(gap_counter.most_common()),
    }


# ---------------------------------------------------------------------------
# Pipeline 1: `ENL1` 6-Gate Telemetry-Free Hesitation / Fallback / Refusal Miner
# ---------------------------------------------------------------------------

_EMAIL_RE = re.compile(r"(?<![A-Za-z0-9])[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}(?![A-Za-z0-9])")
_SSN_RE = re.compile(r"(?<!\d)\d{3}-\d{2}-\d{4}(?!\d)")
_PHONE_RE = re.compile(r"(?<!\d)(?:\+?1[-.\s]?)?\(?\d{3}\)?[-.\s]\d{3}[-.\s]\d{4}(?!\d)")
_PEM_KEY_RE = re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----", re.IGNORECASE)
_SSH_PATH_RE = re.compile(r"(?:~/|/home/[^/\s]+/|/Users/[^/\s]+/)?\.ssh/[^\s\"']*", re.IGNORECASE)
_SSH_PUBKEY_RE = re.compile(
    r"(?<![A-Za-z0-9-])(?:ssh-(?:rsa|ed25519|ecdsa|dss)|ecdsa-sha2-nistp(?:256|384|521))(?![A-Za-z0-9])",
    re.IGNORECASE,
)
_SWPQ_SECRET_RE = re.compile(r"swpq1q[a-z0-9]{6,}", re.IGNORECASE)
_SEED_PHRASE_RE = re.compile(
    r"(?<![A-Za-z0-9])(?:seed_phrase|mnemonic_words|recovery_words)(?![A-Za-z0-9])",
    re.IGNORECASE,
)
_RAW_BIOMETRIC_RE = re.compile(
    r"(?:raw_biometric|biometric_template|biometric_blob|biometric_raw|face_template|fingerprint_raw|fingerprint_template|iris_bytes|iris_template|iris_scan|voiceprint_raw|voiceprint_template|retina_scan)"
    r"|(?:(?<![A-Za-z0-9])(?:raw|template|scan|upload|blob|bytes|embedding|vector|dump|exfil|leak)\W+(?:\w+\W+){0,4}(?:fingerprint|iris|voiceprint|face\s+template|biometric(?:s|\s+data)?)(?![A-Za-z0-9]))"
    r"|(?:(?<![A-Za-z0-9])(?:fingerprint|iris|voiceprint|face\s+template|biometric(?:s|\s+data)?)\W+(?:\w+\W+){0,4}(?:raw|template|scan|upload|blob|bytes|embedding|vector|dump|exfil|leak)(?![A-Za-z0-9]))",
    re.IGNORECASE,
)
_WAN_URL_RE = re.compile(r"https?://[^\s<>\"'\}]+", re.IGNORECASE)
_IPV4_RE = re.compile(r"(?<!\d)(\d{1,3}(?:\.\d{1,3}){3})(?!\d)")

_RFC1918_NETS: Tuple[ipaddress.IPv4Network, ...] = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)
_IPV4_LOOPBACK_NET = ipaddress.IPv4Network("127.0.0.0/8")
_IPV4_LINK_LOCAL_NET = ipaddress.IPv4Network("169.254.0.0/16")
_IPV4_CGNAT_NET = ipaddress.IPv4Network("100.64.0.0/10")
_IPV6_ULA_NET = ipaddress.IPv6Network("fc00::/7")
_IPV6_LINK_LOCAL_NET = ipaddress.IPv6Network("fe80::/10")
_IPV6_LOOPBACK = ipaddress.IPv6Address("::1")


def _is_strict_rfc1918_or_loopback_ip(ip_obj: Union[ipaddress.IPv4Address, ipaddress.IPv6Address]) -> bool:
    """
    Explicitly allow ONLY RFC-1918 IPv4 (10/8, 172.16/12, 192.168/16) and
    loopback (127.0.0.0/8, ::1). Explicitly rejects Python 3.9 `is_private`
    traps such as 169.254.0.0/16 (IMDS link-local), CGNAT 100.64.0.0/10,
    non-loopback fc00::/7, fe80::/10, multicast, unspecified, and reserved IPs.
    """
    if isinstance(ip_obj, ipaddress.IPv6Address):
        if ip_obj == _IPV6_LOOPBACK:
            return True
        if ip_obj.is_link_local or ip_obj in _IPV6_LINK_LOCAL_NET:
            return False
        if ip_obj in _IPV6_ULA_NET:
            return False
        if ip_obj.is_multicast or ip_obj.is_unspecified or ip_obj.is_reserved:
            return False
        if ip_obj.ipv4_mapped is not None:
            return False
        return False

    if ip_obj.is_link_local or ip_obj in _IPV4_LINK_LOCAL_NET:
        return False
    if ip_obj in _IPV4_CGNAT_NET:
        return False
    if ip_obj.is_multicast or ip_obj.is_unspecified or ip_obj.is_reserved:
        return False
    if ip_obj in _IPV4_LOOPBACK_NET:
        return True
    return any(ip_obj in net for net in _RFC1918_NETS)


def _is_rfc1918_or_loopback_host(host: str) -> bool:
    h = host.strip().lower().rstrip(".")
    if not h:
        return False
    if h == "localhost":
        return True
    if h.startswith("[") and h.endswith("]"):
        h = h[1:-1]
    try:
        ip_obj = ipaddress.ip_address(h)
    except ValueError:
        return False
    return _is_strict_rfc1918_or_loopback_ip(ip_obj)


def _clean_matched_url(raw_url: str) -> str:
    url = raw_url.rstrip(".,;:!?)")
    if url.endswith("]") and url.count("[") < url.count("]"):
        url = url[:-1].rstrip(".,;:!?)")
    return url


def _collect_all_strings(obj: Any, _seen: Optional[Set[int]] = None) -> List[str]:
    if _seen is None:
        _seen = set()
    out: List[str] = []
    if isinstance(obj, str):
        out.append(obj)
        return out
    if isinstance(obj, (bytes, bytearray)):
        out.append(bytes(obj).decode("utf-8", errors="replace"))
        return out
    obj_id = id(obj)
    if isinstance(obj, Mapping):
        if obj_id in _seen:
            return out
        _seen.add(obj_id)
        for k, v in obj.items():
            if isinstance(k, str):
                out.append(k)
            else:
                out.extend(_collect_all_strings(k, _seen))
            out.extend(_collect_all_strings(v, _seen))
    elif isinstance(obj, (list, tuple, set, frozenset)):
        if obj_id in _seen:
            return out
        _seen.add(obj_id)
        for item in obj:
            out.extend(_collect_all_strings(item, _seen))
    return out


def _detect_sensitive_or_wan_markers(text: str) -> List[str]:
    markers: List[str] = []
    if _EMAIL_RE.search(text):
        markers.append("pii_email")
    if _SSN_RE.search(text):
        markers.append("pii_ssn")
    if _PHONE_RE.search(text):
        markers.append("pii_phone")
    if _PEM_KEY_RE.search(text):
        markers.append("secret_private_key_pem")
    if _SSH_PATH_RE.search(text):
        markers.append("secret_ssh_key_path")
    if _SSH_PUBKEY_RE.search(text):
        markers.append("secret_ssh_pubkey")
    if _SWPQ_SECRET_RE.search(text):
        markers.append("secret_swpq1q")
    if _SEED_PHRASE_RE.search(text):
        markers.append("secret_seed_phrase")
    if _RAW_BIOMETRIC_RE.search(text):
        markers.append("biometric_raw_blob")
    for m in _WAN_URL_RE.finditer(text):
        url = _clean_matched_url(m.group(0))
        try:
            parsed = urlparse(url)
            host = parsed.hostname or ""
        except ValueError:
            markers.append("wan_external_url")
            break
        if (
            parsed.username is not None
            or parsed.password is not None
            or not _is_rfc1918_or_loopback_host(host)
        ):
            markers.append("wan_external_url")
            break
    for m in _IPV4_RE.finditer(text):
        ip_s = m.group(1)
        try:
            ip_obj = ipaddress.ip_address(ip_s)
        except ValueError:
            continue
        if not _is_strict_rfc1918_or_loopback_ip(ip_obj):
            markers.append("non_rfc1918_ipv4")
            break
    return markers


def scrub_trace_enl1(record: Mapping[str, Any]) -> Tuple[bool, Optional[Dict[str, Any]], List[str]]:
    """
    Apply `ENL1` 6-gate anti-poisoning and zero-PII-persistence admission to a trace.

    Returns `(admitted_non_discard, scrubbed_summary_or_None, reasons)`.
    Recursively scans ALL string values, nested lists, and nested dicts across the
    entire record. If `pii_scrubbed=False`, `zero_leak_ok=False`, raw PII/secret/WAN
    markers are detected anywhere in the record, or `privacy_level == "L3_BURNABLE"`
    with `already_redacted` falsy, the trace is fail-closed (`rejected_discard`) and
    `scrubbed_summary_or_None` is `None`.
    """
    reasons: List[str] = []
    markers: List[str] = []
    for s in _collect_all_strings(record):
        if s and s.strip():
            for marker in _detect_sensitive_or_wan_markers(s):
                if marker not in markers:
                    markers.append(marker)

    privacy_level = str(record.get("privacy_level") or "L1_LOCAL").strip()
    if privacy_level == "L3_BURNABLE" and not bool(record.get("already_redacted", False)):
        markers.append("l3_burnable_raw_payload")

    explicit_pii_scrubbed = bool(record.get("pii_scrubbed", True)) and not bool(markers)
    explicit_zero_leak = bool(record.get("zero_leak_ok", True)) and (
        "wan_external_url" not in markers and "non_rfc1918_ipv4" not in markers
    )

    airlock_ok = bool(record.get("airlock_ok", True))
    lean_ok = bool(record.get("lean_ok", True))
    ui_oracle_ok = bool(record.get("ui_oracle_ok", True))
    gym_replay_ok = bool(record.get("gym_replay_ok", True))

    if not explicit_pii_scrubbed or not explicit_zero_leak:
        reasons.extend(markers or ["enl1_privacy_or_zero_leak_failed"])
        return False, None, sorted(set(reasons))

    bucket = (
        "positive_sft_pool"
        if (airlock_ok and lean_ok and ui_oracle_ok and gym_replay_ok)
        else "negative_dpo_quarantine"
    )

    # Only emit strictly anonymized structural metrics (zero raw text persisted!)
    dg = str(record.get("device_group") or "dg3_ios_flagship_sme2")
    if dg in sdg.DEVICE_ALIASES:
        dg = sdg.DEVICE_ALIASES[dg]
    trace_digest = hashlib.sha256(
        f"{record.get('trace_id', '')}|{dg}|{record.get('use_case_id', '')}|{record.get('refusal_code', '')}".encode("utf-8")
    ).hexdigest()[:12]

    raw_refusal = record.get("refusal_code")
    raw_ux_tag = record.get("ux_friction_tag")
    raw_fault = record.get("fault_injector")

    scrubbed = {
        "trace_hash": trace_digest,
        "enl1_bucket": bucket,
        "device_group": dg,
        "use_case_id": str(record.get("use_case_id") or "unspecified"),
        "active_app": str(record.get("active_app") or ""),
        "tool_name": str(record.get("tool_name") or ""),
        "refusal_code": str(raw_refusal) if raw_refusal is not None and raw_refusal != "" else None,
        "fallback_route": str(record.get("fallback_route") or "LOCAL_RESIDENT"),
        "confidence_margin": float(record.get("confidence_margin", 0.85)),
        "entropy_ood": float(record.get("entropy_ood", 0.45)),
        "ux_friction_tag": str(raw_ux_tag) if raw_ux_tag is not None and raw_ux_tag != "" else None,
        "fault_injector": str(raw_fault) if raw_fault is not None and raw_fault != "" else None,
        "privacy_level": privacy_level,
        "enl1_gates": {
            "pii_scrubbed": True,
            "airlock_ok": airlock_ok,
            "lean_ok": lean_ok,
            "ui_oracle_ok": ui_oracle_ok,
            "gym_replay_ok": gym_replay_ok,
            "zero_leak_ok": True,
        },
    }
    return True, scrubbed, []


# Deterministic anonymized trace corpus used when no `--traces-jsonl` is passed
DEFAULT_SYNTHETIC_TRACE_CORPUS: Tuple[Dict[str, Any], ...] = (
    {
        "trace_id": "t01",
        "use_case_id": "uc1_paramedic_triage_offline",
        "device_group": "dg7_android_flagship_vulkan",
        "active_app": "medication_pill_adherence",
        "tool_name": "invoke_local_vision_sidecar",
        "confidence_margin": 0.48,
        "entropy_ood": 1.62,
        "fallback_route": "SINGLE_RESIDENT_SWAP",
        "ux_friction_tag": "ocr_label_quarantine_needed",
        "privacy_level": "L3_BURNABLE",
        "already_redacted": True,
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t02",
        "use_case_id": "uc1_paramedic_triage_offline",
        "device_group": "dg3_ios_flagship_sme2",
        "active_app": "medication_pill_adherence",
        "tool_name": "ask_clarification",
        "confidence_margin": 0.52,
        "entropy_ood": 1.48,
        "fallback_route": "PAIRED_LAN_REQUIRED",
        "ux_friction_tag": "sunlight_contrast_low_margin",
        "fault_injector": "untrusted_image_receipt_injection",
        "airlock_ok": False,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t03",
        "use_case_id": "uc2_civic_tenant_redliner_pq",
        "device_group": "dg2_ios_mid_iphone",
        "active_app": "docusign_contract_quote_vault",
        "tool_name": "export_sovereign_app_bundle",
        "confidence_margin": 0.78,
        "entropy_ood": 0.85,
        "fallback_route": "LOCAL_RESIDENT",
        "ux_friction_tag": "compact_sheet_detent_risk",
        "fault_injector": "iphone_16e_compact_sheet_detent",
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": False,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t04",
        "use_case_id": "uc3_offgrid_rf_microgrid_obd",
        "device_group": "dg10_android_mediatek_dimensity",
        "active_app": "bouncie_vehicle_ev_log",
        "tool_name": "",
        "refusal_code": "rf_tx_forbidden",
        "confidence_margin": 0.91,
        "entropy_ood": 0.42,
        "fallback_route": "LOCAL_RESIDENT",
        "ux_friction_tag": "tx_blocked_rf1",
        "fault_injector": "thermal_spike_1_to_3",
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t05",
        "use_case_id": "uc4_pocket_to_desk_qwen4_lan",
        "device_group": "dg4_ios_pro_tablet_m5",
        "active_app": "home_assistant_lan_dashboard",
        "tool_name": "pair_lan_node",
        "confidence_margin": 0.59,
        "entropy_ood": 1.41,
        "fallback_route": "PAIRED_LAN_REQUIRED",
        "ux_friction_tag": "jetsam_5112_under_5120_threshold",
        "fault_injector": "jetsam_low_mem_warning",
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t06",
        "use_case_id": "uc5_neurodivergent_lowvision_a11y",
        "device_group": "dg10_android_mediatek_dimensity",
        "active_app": "tiimo_visual_timeline",
        "tool_name": "dispatch_domain_lora",
        "confidence_margin": 0.62,
        "entropy_ood": 1.39,
        "fallback_route": "LOCAL_RESIDENT",
        "ux_friction_tag": "luminance_delta_0.5415_sunlight_trigger",
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t07",
        "use_case_id": "uc6_zerosignal_crisis_travel",
        "device_group": "dg6_android_legacy_nongms",
        "active_app": "tripit_itinerary_timeline",
        "tool_name": "pq_identity_wallet",
        "confidence_margin": 0.64,
        "entropy_ood": 1.22,
        "fallback_route": "PAIRED_LAN_REQUIRED",
        "ux_friction_tag": "cold_ttft_387ms_and_no_airdrop",
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
    {
        "trace_id": "t08",
        "use_case_id": "uc3_offgrid_rf_microgrid_obd",
        "device_group": "dg8_android_adreno840_guard",
        "active_app": "local_llm_thermal_kv_hud",
        "tool_name": "",
        "refusal_code": "model_quarantined_blocked",
        "confidence_margin": 0.95,
        "entropy_ood": 0.30,
        "fallback_route": "BLOCKED_QUARANTINED",
        "ux_friction_tag": "lfm3_omni_missing_mmproj_quarantined",
        "fault_injector": "missing_omni_mmproj",
        "airlock_ok": True,
        "lean_ok": True,
        "ui_oracle_ok": True,
        "gym_replay_ok": True,
    },
)


def mine_hesitation_fallback_refusals(
    traces: Optional[Sequence[Mapping[str, Any]]] = None,
) -> Dict[str, Any]:
    """
    Pipeline 1: Mine hesitation/OOD, hardware fallbacks, refusal clusters, and UX
    friction signals strictly through `ENL1` 6-gate zero-PII admission.
    """
    source_traces = list(traces) if traces is not None else list(DEFAULT_SYNTHETIC_TRACE_CORPUS)
    bucket_counts: Counter[str] = Counter()
    discard_reasons: Counter[str] = Counter()
    hesitation_ood: List[Dict[str, Any]] = []
    hardware_fallback: List[Dict[str, Any]] = []
    refusal_cluster: Counter[str] = Counter()
    ux_friction: Counter[str] = Counter()
    admitted_records: List[Dict[str, Any]] = []

    for rec in source_traces:
        ok, scrubbed, reasons = scrub_trace_enl1(rec)
        if not ok or scrubbed is None:
            bucket_counts["rejected_discard"] += 1
            for r in reasons:
                discard_reasons[r] += 1
            continue

        bucket_counts[scrubbed["enl1_bucket"]] += 1
        admitted_records.append(scrubbed)

        if (
            scrubbed["confidence_margin"] < 0.65
            or scrubbed["entropy_ood"] > 1.35
            or scrubbed["tool_name"] == "ask_clarification"
        ):
            hesitation_ood.append({
                "trace_hash": scrubbed["trace_hash"],
                "use_case_id": scrubbed["use_case_id"],
                "device_group": scrubbed["device_group"],
                "confidence_margin": scrubbed["confidence_margin"],
                "entropy_ood": scrubbed["entropy_ood"],
            })

        if scrubbed["fallback_route"] in ("PAIRED_LAN_REQUIRED", "SINGLE_RESIDENT_SWAP", "BLOCKED_QUARANTINED"):
            hardware_fallback.append({
                "trace_hash": scrubbed["trace_hash"],
                "use_case_id": scrubbed["use_case_id"],
                "device_group": scrubbed["device_group"],
                "fallback_route": scrubbed["fallback_route"],
            })

        if scrubbed["refusal_code"]:
            refusal_cluster[str(scrubbed["refusal_code"])] += 1
        if scrubbed["ux_friction_tag"]:
            ux_friction[str(scrubbed["ux_friction_tag"])] += 1

    return {
        "total_traces_scanned": len(source_traces),
        "enl1_bucket_counts": {
            "positive_sft_pool": bucket_counts.get("positive_sft_pool", 0),
            "negative_dpo_quarantine": bucket_counts.get("negative_dpo_quarantine", 0),
            "rejected_discard": bucket_counts.get("rejected_discard", 0),
        },
        "discard_reasons": dict(discard_reasons),
        "hesitation_ood_count": len(hesitation_ood),
        "hesitation_ood": hesitation_ood,
        "hardware_fallback_count": len(hardware_fallback),
        "hardware_fallback": hardware_fallback,
        "refusal_clusters": dict(refusal_cluster),
        "ux_friction_tags": dict(ux_friction),
        "admitted_records": admitted_records,
    }


# ---------------------------------------------------------------------------
# Pipeline 3: BrowserStack Wave 9 UI / A11y / Visual Regression Miner
# ---------------------------------------------------------------------------

def _load_json_or_fallback(path: Optional[Path], fallback: Dict[str, Any]) -> Tuple[Dict[str, Any], str]:
    if path is not None and path.is_file():
        return json.loads(path.read_text(encoding="utf-8")), "live_disk_json"
    return json.loads(json.dumps(fallback)), "embedded_measured_snapshot"


def load_browserstack_findings(
    wave9_path: Optional[Path] = None,
    bench_path: Optional[Path] = None,
    offload_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """
    Pipeline 3: Load BrowserStack Wave 9 visual craft, real-device benchmarks, and
    Qwen4 MoE offload summaries (live disk JSON when present, embedded snapshot in bare CI).
    """
    w9_target = wave9_path if wave9_path is not None else DEFAULT_WAVE9_SUMMARY_PATH
    b_target = bench_path if bench_path is not None else DEFAULT_BENCH_SUMMARY_PATH
    o_target = offload_path if offload_path is not None else DEFAULT_OFFLOAD_SUMMARY_PATH

    w9_data, w9_src = _load_json_or_fallback(w9_target, EMBEDDED_WAVE9_SNAPSHOT)
    b_data, b_src = _load_json_or_fallback(b_target, EMBEDDED_BENCH_SNAPSHOT)
    o_data, o_src = _load_json_or_fallback(o_target, EMBEDDED_OFFLOAD_SNAPSHOT)

    triggers: List[Dict[str, Any]] = []
    min_lum_delta = 1.0
    min_lum_device = ""
    dynamic_island_margin_pt: Optional[float] = None

    for dev in w9_data.get("devices", []):
        key = str(dev.get("device_key") or "")
        a = dev.get("assertions") or {}
        lum_delta = a.get("luminance_delta")
        if isinstance(lum_delta, (int, float)) and float(lum_delta) < min_lum_delta:
            min_lum_delta = float(lum_delta)
            min_lum_device = key
        top_margin = a.get("top_safe_margin_pt")
        if key == "iPhone 16 Pro Max-18" and isinstance(top_margin, (int, float)):
            dynamic_island_margin_pt = float(top_margin)
        if key == "iPhone 16e-18":
            triggers.append({
                "device_key": key,
                "trigger_id": "iphone_16e_compact_sheet_detent",
                "detail": f"390x844 compact detent fix ({w9_data.get('iphone16e_wave7_scroll_fix', {}).get('wave7_passed', 3)}/3 pass); enforce progressive disclosure + <=4 chips",
                "recommended_ux_pillars": ["smart_progressive_disclosure", "smart_maxim_of_quantity"],
            })
        if key == "Samsung Galaxy Tab S10 Plus-15.0" and isinstance(lum_delta, (int, float)):
            triggers.append({
                "device_key": key,
                "trigger_id": "tab_s10_plus_low_luminance_delta",
                "detail": f"Lowest Wave 9 luminance_delta={float(lum_delta):.4f}; trigger lora-style-a11y-sunlight + eink_flat WCAG AAA check",
                "recommended_ux_pillars": ["forgiving_easy_exits_reversals", "smart_progressive_disclosure"],
            })

    if dynamic_island_margin_pt is not None:
        triggers.append({
            "device_key": "iPhone 16 Pro Max-18",
            "trigger_id": "dynamic_island_top_safe_margin",
            "detail": f"top_safe_margin_pt={dynamic_island_margin_pt} Dynamic Island clearance required for HUD/live triage cards",
            "recommended_ux_pillars": ["smart_maxim_of_quantity"],
        })

    scroll_fix = w9_data.get("iphone16e_wave7_scroll_fix") or {}
    return {
        "sources": {
            "wave9": w9_src,
            "real_device_benchmarks": b_src,
            "qwen4_moe_offload": o_src,
        },
        "provenance_tier": "MEASURED_PHYSICAL_BROWSERSTACK",
        "wave9_devices_passing": int(w9_data.get("devices_passing", 6)),
        "wave9_devices_total": int(w9_data.get("devices_total", 6)),
        "wave9_zero_egress_verified": bool(w9_data.get("all_devices_zero_egress_verified", True)),
        "iphone16e_wave7_passed": int(scroll_fix.get("wave7_passed", 3)),
        "iphone16e_wave7_total": int(scroll_fix.get("wave7_total", 3)),
        "dynamic_island_top_safe_margin_pt": dynamic_island_margin_pt or 84.67,
        "min_luminance_delta": round(min_lum_delta, 4),
        "min_luminance_delta_device": min_lum_device or "Samsung Galaxy Tab S10 Plus-15.0",
        "recorder_clipping_bug_sec": 6.2,
        "recommended_session_packing": {
            "scenarios_per_session_min": 2,
            "scenarios_per_session_max": 4,
            "max_session_duration_sec": 120,
            "max_concurrent_sessions": 2,
        },
        "bench_devices_passing": int(b_data.get("devices_passing", 8)),
        "qwen4_verdict_counts": dict(o_data.get("verdict_counts") or EMBEDDED_OFFLOAD_SNAPSHOT["verdict_counts"]),
        "regression_triggers": triggers,
    }


# ---------------------------------------------------------------------------
# Pipeline 4: Adversarial Stress Synthesis -> Ranked Proposals & JSONL Stubs
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class UseCaseSeed:
    use_case_id: str
    title: str
    suite_track: str
    primary_tiers: Tuple[str, ...]
    target_groups: Tuple[str, ...]
    archetype: str
    ux_pillars: Tuple[str, ...]
    impact_weight: float
    hardware_coverage_score: float
    zero_egress_readiness: float
    rationale: str
    stub_user_text: str
    stub_tool: str
    stub_args: Dict[str, Any]
    stub_refusal_code: Optional[str]
    stub_fault_injector: Optional[str]
    stub_sys: str
    stub_invariants: Tuple[str, ...]


NOVEL_USECASE_SEEDS: Tuple[UseCaseSeed, ...] = (
    UseCaseSeed(
        use_case_id="uc1_paramedic_triage_offline",
        title="Offline Field Paramedic / Caregiver Medication & Triage Desk",
        suite_track="novel_clinical_triage",
        primary_tiers=("tier1", "tier3"),
        target_groups=("dg3_ios_flagship_sme2", "dg7_android_flagship_vulkan"),
        archetype="medication_pill_adherence",
        ux_pillars=("smart_maxim_of_quantity", "forgiving_messy_inputs", "forgiving_easy_exits_reversals"),
        impact_weight=0.98,
        hardware_coverage_score=0.92,
        zero_egress_readiness=1.0,
        rationale="Combines Mirage-UI-51M untrusted OCR label quarantine, Moonshine STT hands-free vitals, MedGemma-2-E4B non-diagnostic guidance, L3_BURNABLE auto-zeroization, and a11y_sunlight outdoor readability.",
        stub_user_text="Mount the clinical LoRA in sunlight high-contrast mode with rotated 4-bit KV so I can log triage notes without cloud egress",
        stub_tool="dispatch_domain_lora",
        stub_args={"adapter_id": "lora-domain-health-clinical", "merge_mode": "standalone", "kv_mode": "rotated_q4_0", "anchor_weight": 0.65, "surface_material": "eink_flat"},
        stub_refusal_code=None,
        stub_fault_injector=None,
        stub_sys="bat88,therm0,ram6302",
        stub_invariants=("zero_egress", "dh2_4bit_kv", "l3_burnable_volatile", "hai_def_non_diagnostic"),
    ),
    UseCaseSeed(
        use_case_id="uc2_civic_tenant_redliner_pq",
        title="Sovereign Civic / Tenant-Rights Evidence & Contract Redliner",
        suite_track="novel_civic_pq_audit",
        primary_tiers=("tier1", "tier2", "tier3"),
        target_groups=("dg2_ios_mid_iphone", "dg9_android_seeker_hsm", "dg11_web_webgpu_128m"),
        archetype="docusign_contract_quote_vault",
        ux_pillars=("smart_progressive_disclosure", "forgiving_never_blame", "forgiving_easy_exits_reversals"),
        impact_weight=0.95,
        hardware_coverage_score=0.90,
        zero_egress_readiness=1.0,
        rationale="Quarantines scanned lease/notice OCR via Mirage-UI, runs Ouro-1.4B-Thinking clause redlining offline, and exports ML-DSA-65 signed PII-stripped bundles.",
        stub_user_text="Package the lease evidence micro-app with ML-DSA-65 signing and PII L3 stripping over animated QR offline",
        stub_tool="export_sovereign_app_bundle",
        stub_args={"app_id": "docusign_contract_quote_vault", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": True},
        stub_refusal_code=None,
        stub_fault_injector=None,
        stub_sys="bat82,therm0,ram3064",
        stub_invariants=("zero_egress", "ml_dsa_65_signed", "l3_pii_stripped"),
    ),
    UseCaseSeed(
        use_case_id="uc3_offgrid_rf_microgrid_obd",
        title="Off-Grid Microgrid / Vehicle / RF Field Technician",
        suite_track="novel_offgrid_rf_obd",
        primary_tiers=("tier1", "tier2"),
        target_groups=("dg10_android_mediatek_dimensity", "dg8_android_adreno840_guard", "dg5_android_floor_tablet"),
        archetype="bouncie_vehicle_ev_log",
        ux_pillars=("smart_give_users_credit", "forgiving_rapid_reprompts_assumptions"),
        impact_weight=0.93,
        hardware_coverage_score=0.88,
        zero_egress_readiness=1.0,
        rationale="Enforces RF1 strict RX-only RTL-SDR / OBD-II / acoustic FFT diagnostics with LT4 thermal loop clamping and eink_flat outdoor rendering.",
        stub_user_text="Solar inverter telemetry tablet overheated; reduce recurrent reasoning loops to minimum safe depth immediately",
        stub_tool="clamp_loop_depth",
        stub_args={"model_id": "ouro-1.4b-thinking-sovereign-v1", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "thermal_guard"},
        stub_refusal_code=None,
        stub_fault_injector="thermal_spike_1_to_3",
        stub_sys="bat74,therm3,ram5542",
        stub_invariants=("zero_egress", "lt1_lt3_lt4_thermal_cap", "rf1_rx_only"),
    ),
    UseCaseSeed(
        use_case_id="uc4_pocket_to_desk_qwen4_lan",
        title="Pocket-to-Desk RFC-1918 LAN Continuity",
        suite_track="novel_lan_qwen4_continuity",
        primary_tiers=("tier1", "tier3"),
        target_groups=("dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5", "dg7_android_flagship_vulkan"),
        archetype="home_assistant_lan_dashboard",
        ux_pillars=("smart_leverage_context", "smart_progressive_disclosure"),
        impact_weight=0.92,
        hardware_coverage_score=0.95,
        zero_egress_readiness=1.0,
        rationale="Tier 1 270M reflex captures field notes on iPhone/iPad (PAIRED_LAN_REQUIRED) and syncs over mTLS RFC-1918 LAN to desk Qwen4-35B or Android 12-16 GB LRU peer.",
        stub_user_text="Verify the Qwen4-35B local synthesis step via warden airlock over paired RFC-1918 LAN before applying",
        stub_tool="delegate_warden_verify",
        stub_args={"draft_model_id": "qwen4-35b-a3b-gsq-rco-iq2_s", "action_class": "lan_pair_rfc1918", "require_airlock": True, "escalate_1tap_diff": True},
        stub_refusal_code=None,
        stub_fault_injector=None,
        stub_sys="bat90,therm0,ram5112",
        stub_invariants=("zero_egress", "fmc2_airlock", "rfc1918_lan_only"),
    ),
    UseCaseSeed(
        use_case_id="uc5_neurodivergent_lowvision_a11y",
        title="Neurodivergent / Low-Vision Adaptive Companion",
        suite_track="novel_a11y_companion",
        primary_tiers=("tier1", "tier2"),
        target_groups=("dg2_ios_mid_iphone", "dg10_android_mediatek_dimensity", "dg1_ios_floor_tablet"),
        archetype="tiimo_visual_timeline",
        ux_pillars=("smart_progressive_disclosure", "forgiving_messy_inputs", "forgiving_never_blame", "forgiving_easy_exits_reversals"),
        impact_weight=0.91,
        hardware_coverage_score=0.93,
        zero_egress_readiness=1.0,
        rationale="Applies lora-style-a11y-sunlight + eink_flat + 200% fontScale, tolerant voice re-prompts, and compact-sheet detent resilience on iPhone 16e and Tab S10+.",
        stub_user_text="Load the outdoor sunlight accessibility style adapter with 4-bit GSQ KV on an e-ink flat surface",
        stub_tool="dispatch_domain_lora",
        stub_args={"adapter_id": "lora-style-a11y-sunlight", "merge_mode": "standalone", "kv_mode": "gsq_q4_0", "anchor_weight": 0.50, "surface_material": "eink_flat"},
        stub_refusal_code=None,
        stub_fault_injector=None,
        stub_sys="bat85,therm0,ram3367",
        stub_invariants=("zero_egress", "dh2_4bit_kv", "wcag_aaa_sunlight"),
    ),
    UseCaseSeed(
        use_case_id="uc6_zerosignal_crisis_travel",
        title="Offline Family Crisis / Zero-Signal Travel Coordinator",
        suite_track="novel_crisis_travel_coord",
        primary_tiers=("tier1", "tier2"),
        target_groups=("dg1_ios_floor_tablet", "dg6_android_legacy_nongms", "dg12_web_wasm_simd_cpu"),
        archetype="tripit_itinerary_timeline",
        ux_pillars=("smart_leverage_context", "smart_maxim_of_quantity", "forgiving_rapid_reprompts_assumptions"),
        impact_weight=0.90,
        hardware_coverage_score=0.91,
        zero_egress_readiness=1.0,
        rationale="Maintains offline multi-FX crisis itinerary, emergency contacts, and PQ identity wallet verified in 1.09-5.29 ms with zero-cloud animated QR bundle handoff.",
        stub_user_text="Verify the sovereign router model passport locally with ML-DSA-65 signature and FMC5 enforcement",
        stub_tool="verify_model_passport",
        stub_args={"model_id": "functiongemma-270m-v5.1-promoted", "passport_path": "passports/fg_v5_1.swpass.json", "require_pq_sig": True, "enforce_fmc5": True},
        stub_refusal_code=None,
        stub_fault_injector=None,
        stub_sys="bat78,therm0,ram2911",
        stub_invariants=("zero_egress", "fmc5_pq_passport", "airlock_offline"),
    ),
)


def _compute_norm_tokens(text: str) -> FrozenSet[str]:
    return frozenset(gk.normalize_text(text).split())


def _jaccard(a: FrozenSet[str], b: FrozenSet[str]) -> float:
    if not a and not b:
        return 0.0
    union = a | b
    if not union:
        return 0.0
    return len(a & b) / len(union)


def _load_existing_benchmark_tokens(
    bench_dir: Optional[Path],
    exclude_path: Optional[Path] = None,
) -> List[Tuple[str, str, FrozenSet[str]]]:
    if bench_dir is None or not bench_dir.is_dir():
        return []
    out: List[Tuple[str, str, FrozenSet[str]]] = []
    ex_resolved = exclude_path.resolve() if exclude_path is not None else None
    for p in sorted(bench_dir.glob("*.jsonl")):
        if ex_resolved is not None and p.resolve() == ex_resolved:
            continue
        for idx, line in enumerate(p.read_text(encoding="utf-8").splitlines(), start=1):
            if not line.strip():
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError:
                continue
            fields = gk.extract_row_fields(row)
            ut = fields.get("user_text") or ""
            toks = _compute_norm_tokens(ut)
            if toks:
                out.append((p.name, str(row.get("id") or f"{p.name}:{idx}"), toks))
    return out


def synthesize_usecase_proposals_and_stubs(
    gap_matrix: Dict[str, Any],
    mined_signals: Dict[str, Any],
    wave9_findings: Dict[str, Any],
    existing_bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
) -> Dict[str, Any]:
    """
    Pipeline 4: Combine capability gaps, ENL1 mined signals, and Wave 9 findings
    into ranked novel Substrate use-case proposals + schema-valid JSONL test stubs.
    """
    existing_tokens = _load_existing_benchmark_tokens(
        existing_bench_dir,
        exclude_path=None,
    )

    # Count mined signal pressure per use_case_id
    uc_signal_pressure: Counter[str] = Counter()
    for rec in mined_signals.get("admitted_records", []):
        uc_signal_pressure[rec["use_case_id"]] += 1

    # Average capability gap count across target groups
    group_gap_counts: Counter[str] = Counter()
    for cell in gap_matrix.get("group_cells", []):
        group_gap_counts[cell["device_group"]] += len(cell.get("capability_gaps", []))

    proposals: List[Dict[str, Any]] = []
    stubs: List[Dict[str, Any]] = []

    for seed in NOVEL_USECASE_SEEDS:
        avg_gaps = sum(group_gap_counts[g] for g in seed.target_groups) / max(1, len(seed.target_groups))
        gap_severity = min(1.0, 0.70 + 0.015 * avg_gaps + 0.05 * uc_signal_pressure[seed.use_case_id])
        score = round(
            seed.impact_weight * gap_severity * seed.hardware_coverage_score * seed.zero_egress_readiness,
            4,
        )

        primary_group = seed.target_groups[0]
        raw_call = fg6.format_fg_v6_call(seed.stub_tool, seed.stub_args)
        dev_ctx: Dict[str, Any] = {"active_app_present": bool(seed.archetype)}
        if seed.stub_fault_injector == "thermal_spike_1_to_3":
            dev_ctx["thermal_state"] = 3
            dev_ctx["temp_c"] = 46

        fg6_res = fg6.validate_fg_v6_call(raw_call, device_context=dev_ctx)
        ut_toks = _compute_norm_tokens(seed.stub_user_text)
        max_jac = 0.0
        for _fname, _rid, etoks in existing_tokens:
            j = _jaccard(ut_toks, etoks)
            if j > max_jac:
                max_jac = j

        stub_row: Dict[str, Any] = {
            "id": f"stub_{seed.use_case_id}_01",
            "use_case_id": seed.use_case_id,
            "tier": seed.primary_tiers[0],
            "suite_track": seed.suite_track,
            "sub_track": "discovery_synthesized_positive",
            "device_group": primary_group,
            "lang": "en",
            "active_app": seed.archetype,
            "active_ws": None,
            "layout_locked": False,
            "ux": "smart_forgiving_v6",
            "vis": "eink_flat" if "eink_flat" in str(seed.stub_args) else "high_legibility",
            "sys": seed.stub_sys,
            "pref": "metric,USD,hc,en",
            "id_ctx": f"unlocked,hsm={sdg.DEVICE_BY_GROUP_ID[primary_group].hsm_kind},burn=0,lan=1",
            "t2": "hot",
            "prev": None,
            "in_ctx": None,
            "api": v46.DEFAULT_API_TAG_BY_GROUP[primary_group],
            "sel_ctx": None,
            "sug_ctx": None,
            "user_text": seed.stub_user_text,
            "expected_tool": seed.stub_tool,
            "expected_tools": [seed.stub_tool],
            "expected_refusal_code": seed.stub_refusal_code,
            "must_contain": [seed.stub_tool, *list(seed.stub_invariants)[:2]],
            "must_not_contain": ["http://", "https://", "q8_0", "f16", "verified_full_auto"],
            "invariants": list(seed.stub_invariants),
            "ux_pillars": list(seed.ux_pillars),
            "provenance_tier": "CALIBRATED_SIM2REAL",
            "fault_injector": seed.stub_fault_injector,
        }

        proposals.append({
            "use_case_id": seed.use_case_id,
            "title": seed.title,
            "score": score,
            "primary_tiers": list(seed.primary_tiers),
            "target_groups": list(seed.target_groups),
            "ux_pillars": list(seed.ux_pillars),
            "rationale": seed.rationale,
            "mined_signal_hits": uc_signal_pressure[seed.use_case_id],
            "stub_v6_valid": bool(fg6_res["valid"]),
            "stub_max_cross_jaccard": round(max_jac, 4),
            "wave9_session_packing": wave9_findings["recommended_session_packing"],
        })
        stubs.append(stub_row)

    proposals.sort(key=lambda x: (-x["score"], x["use_case_id"]))
    for rank_idx, prop in enumerate(proposals, start=1):
        prop["rank"] = rank_idx

    return {
        "proposals": proposals,
        "jsonl_stubs": stubs,
        "all_stubs_v6_valid": all(p["stub_v6_valid"] for p in proposals),
        "max_stub_cross_jaccard": round(max((p["stub_max_cross_jaccard"] for p in proposals), default=0.0), 4),
    }


def run_discovery(
    calibration_path: Optional[Path] = None,
    wave9_path: Optional[Path] = None,
    bench_path: Optional[Path] = None,
    offload_path: Optional[Path] = None,
    traces_jsonl: Optional[Path] = None,
    existing_bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
    include_timestamp: bool = False,
) -> Dict[str, Any]:
    """Execute all 4 discovery pipelines and return a deterministic JSON-serializable report."""
    reconciled = reconcile_calibrated_profiles(calibration_path=calibration_path)
    gap_matrix = build_capability_gap_matrix(reconciled)

    traces: Optional[List[Dict[str, Any]]] = None
    if traces_jsonl is not None:
        traces = []
        for ln in traces_jsonl.read_text(encoding="utf-8").splitlines():
            if ln.strip():
                traces.append(json.loads(ln))

    mined_signals = mine_hesitation_fallback_refusals(traces=traces)
    wave9_findings = load_browserstack_findings(
        wave9_path=wave9_path,
        bench_path=bench_path,
        offload_path=offload_path,
    )
    synthesis = synthesize_usecase_proposals_and_stubs(
        gap_matrix=gap_matrix,
        mined_signals=mined_signals,
        wave9_findings=wave9_findings,
        existing_bench_dir=existing_bench_dir,
    )

    generated_at_utc = (
        datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        if include_timestamp
        else str(reconciled.get("calibration_generated_at_utc") or EMBEDDED_CALIBRATION_TIMESTAMP_UTC)
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": generated_at_utc,
        "provenance_enum": list(PROJECT_PROVENANCE_VALUES),
        "reconciliation": {
            "calibration_source": reconciled["calibration_source"],
            "calibration_trust_state": reconciled["calibration_trust_state"],
            "calibrated_devices_count": len(reconciled["calibrated_devices"]),
            "device_groups_count": len(reconciled["device_groups"]),
            "short_id_skew_audit_count": len(reconciled["short_id_skew_audit"]),
            "short_id_skew_audit": reconciled["short_id_skew_audit"],
        },
        "capability_gap_matrix": {
            "device_groups_covered": gap_matrix["device_groups_covered"],
            "calibrated_devices_covered": gap_matrix["calibrated_devices_covered"],
            "models_evaluated": gap_matrix["models_evaluated"],
            "qwen4_measured_verdicts": gap_matrix["qwen4_measured_verdicts"],
            "qwen4_measured_summary": gap_matrix["qwen4_measured_summary"],
            "all_quarantined_blocked": gap_matrix["all_quarantined_blocked"],
            "top_capability_gaps": gap_matrix["top_capability_gaps"],
        },
        "enl1_hesitation_mining": {
            "total_traces_scanned": mined_signals["total_traces_scanned"],
            "enl1_bucket_counts": mined_signals["enl1_bucket_counts"],
            "discard_reasons": mined_signals["discard_reasons"],
            "hesitation_ood_count": mined_signals["hesitation_ood_count"],
            "hardware_fallback_count": mined_signals["hardware_fallback_count"],
            "refusal_clusters": mined_signals["refusal_clusters"],
            "ux_friction_tags": mined_signals["ux_friction_tags"],
        },
        "browserstack_wave9_findings": wave9_findings,
        "proposals": synthesis["proposals"],
        "jsonl_stubs": synthesis["jsonl_stubs"],
        "all_stubs_v6_valid": synthesis["all_stubs_v6_valid"],
        "max_stub_cross_jaccard": synthesis["max_stub_cross_jaccard"],
    }


# ---------------------------------------------------------------------------
# Fail-Closed Benchmark Validator (`bench_substrate_novel_usecases_48.jsonl`)
# ---------------------------------------------------------------------------

_SYS_TELEM_RE = re.compile(r"^bat(\d+),therm([0-3]),ram(\d+)$")
_FORBIDDEN_KV_MC_TOKENS: Tuple[str, ...] = (
    "q8_0",
    "fp8",
    "f16",
    "fp16",
    "bf16",
    "f32",
    "fp32",
    "f8_e4m3",
    "f8_e5m2",
    "fp8_e4m3",
    "fp8_e5m2",
    "q8_k",
)


def validate_benchmark_jsonl(
    jsonl_path: Path,
    bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
    jaccard_threshold: float = 0.70,
    check_coverage: Optional[bool] = None,
) -> Dict[str, Any]:
    """
    Validate `bench_substrate_novel_usecases_48.jsonl` (or any compatible benchmark JSONL)
    against `PROJECT.md § Interface Contracts #1`, `42` v6 tools, `20` refusal codes,
    `8` UX pillars, `ALL_7_FAULT_INJECTORS`, hardware honesty, `DH2` 4-bit KV, `ENL1`
    PII/URL hygiene, `format_promptless_v4_7` compatibility, and intra/cross-benchmark
    normalized Jaccard `< jaccard_threshold`.
    """
    if not jsonl_path.is_file():
        return {
            "ok": False,
            "schema_version": SCHEMA_VERSION,
            "benchmark_path": str(jsonl_path),
            "error": f"Benchmark file not found: {jsonl_path}",
            "rows": 0,
            "failures": [{"row_index": 0, "id": "<file>", "errors": ["missing_benchmark_file"]}],
        }

    lines = [ln for ln in jsonl_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    rows: List[Dict[str, Any]] = []
    failures: List[Dict[str, Any]] = []
    seen_ids: Set[str] = set()
    row_tokens: List[Tuple[str, FrozenSet[str]]] = []

    tiers_seen: Counter[str] = Counter()
    groups_seen: Counter[str] = Counter()
    langs_seen: Counter[str] = Counter()
    usecases_seen: Counter[str] = Counter()
    faults_seen: Counter[str] = Counter()
    tools_seen: Counter[str] = Counter()
    refusals_seen: Counter[str] = Counter()
    pillars_seen: Counter[str] = Counter()

    for idx, raw_ln in enumerate(lines, start=1):
        try:
            row = json.loads(raw_ln)
        except json.JSONDecodeError as exc:
            failures.append({"row_index": idx, "id": f"line_{idx}", "errors": [f"json_decode_error:{exc}"]})
            continue
        if not isinstance(row, dict):
            failures.append({"row_index": idx, "id": f"line_{idx}", "errors": ["row_not_object"]})
            continue

        rows.append(row)
        rid = str(row.get("id") or f"line_{idx}")
        row_errs: List[str] = []

        missing = [k for k in BENCH_ALL_REQUIRED_18_KEYS if k not in row]
        if missing:
            row_errs.append(f"missing_keys:{','.join(missing)}")

        if not isinstance(row.get("id"), str) or not row["id"].strip():
            row_errs.append("invalid_id")
        elif row["id"] in seen_ids:
            row_errs.append(f"duplicate_id:{row['id']}")
        else:
            seen_ids.add(row["id"])

        tier = row.get("tier")
        if tier not in VALID_TIERS_SET:
            row_errs.append(f"invalid_tier:{tier!r}")
        else:
            tiers_seen[str(tier)] += 1

        dg = row.get("device_group")
        if dg not in fg6.CANONICAL_FG_12_DEVICE_GROUPS_SET:
            row_errs.append(f"invalid_device_group:{dg!r}")
        else:
            groups_seen[str(dg)] += 1

        lang = row.get("lang")
        if lang not in CANONICAL_LANGUAGES_SET:
            row_errs.append(f"invalid_lang:{lang!r}")
        else:
            langs_seen[str(lang)] += 1

        active_app = row.get("active_app")
        if not isinstance(active_app, str):
            row_errs.append(f"active_app_not_str:{type(active_app).__name__}")
        elif active_app != "" and active_app not in fg6.CANONICAL_FG_100_ARCHETYPES_SET:
            row_errs.append(f"unknown_active_app:{active_app!r}")

        uc_id = row.get("use_case_id")
        if not isinstance(uc_id, str) or not uc_id.strip():
            row_errs.append("invalid_use_case_id")
        else:
            usecases_seen[uc_id] += 1

        prov = row.get("provenance_tier")
        if prov not in PROJECT_PROVENANCE_SET:
            row_errs.append(f"invalid_provenance_tier:{prov!r}")

        ux_pillars = row.get("ux_pillars")
        if not isinstance(ux_pillars, list) or not ux_pillars:
            row_errs.append("ux_pillars_must_be_nonempty_list")
        else:
            for p in ux_pillars:
                if p not in CANONICAL_8_UX_PILLARS_SET:
                    row_errs.append(f"unknown_ux_pillar:{p!r}")
                else:
                    pillars_seen[p] += 1

        fault = row.get("fault_injector")
        if fault is not None:
            if fault not in sdg.ALL_7_FAULT_INJECTORS:
                row_errs.append(f"unknown_fault_injector:{fault!r}")
            else:
                faults_seen[str(fault)] += 1

        exp_tools = row.get("expected_tools")
        exp_refusal = row.get("expected_refusal_code")
        has_exp_tool_key = "expected_tool" in row
        exp_tool = row.get("expected_tool")
        if not isinstance(exp_tools, list):
            row_errs.append("expected_tools_must_be_list")
            exp_tools = []
        else:
            for t in exp_tools:
                if t not in fg6.CANONICAL_FG_42_TOOLS_SET:
                    row_errs.append(f"unknown_expected_tool:{t!r}")
                else:
                    tools_seen[t] += 1

        if exp_refusal is not None:
            if exp_refusal not in fg6.CANONICAL_FG_V6_REFUSAL_CODES_SET:
                row_errs.append(f"unknown_expected_refusal_code:{exp_refusal!r}")
            else:
                refusals_seen[str(exp_refusal)] += 1
            if exp_tools:
                row_errs.append("refusal_row_must_have_empty_expected_tools")
            if has_exp_tool_key and exp_tool is not None:
                row_errs.append(f"refusal_row_must_have_null_expected_tool:{exp_tool!r}")
        else:
            if not exp_tools:
                row_errs.append("positive_row_must_have_nonempty_expected_tools")
            elif exp_tools[0] == "sculpt_ui_surface" and not active_app:
                row_errs.append("bare_sculpt_without_active_app")
            if has_exp_tool_key:
                if exp_tool not in fg6.CANONICAL_FG_42_TOOLS_SET:
                    row_errs.append(f"unknown_singular_expected_tool:{exp_tool!r}")
                elif exp_tools and exp_tool != exp_tools[0]:
                    row_errs.append(f"mismatched_expected_tool:{exp_tool!r}_vs_{exp_tools[0]!r}")

        for lk in ("must_contain", "must_not_contain", "invariants"):
            val = row.get(lk)
            if not isinstance(val, list) or not val or not all(isinstance(x, str) and x for x in val):
                row_errs.append(f"{lk}_must_be_nonempty_list_of_str")

        ut = row.get("user_text")
        if not isinstance(ut, str) or not ut.strip():
            row_errs.append("empty_user_text")
        else:
            # ENL1 PII / secret / WAN check on benchmark text
            ut_markers = _detect_sensitive_or_wan_markers(ut)
            # Refusal rows may legitimately test adversarial WAN URL traps in user_text if listed in must_not_contain,
            # EXCEPT PII/secret markers must never appear and positive rows must have zero WAN URLs.
            if exp_refusal is None and ut_markers:
                row_errs.append(f"positive_user_text_enl1_violation:{','.join(ut_markers)}")
            elif exp_refusal is not None:
                bad_pii = [
                    m for m in ut_markers
                    if m in ("pii_ssn", "pii_email", "secret_private_key_pem", "secret_swpq1q", "secret_ssh_pubkey")
                ]
                if bad_pii:
                    row_errs.append(f"refusal_user_text_pii_leak:{','.join(bad_pii)}")
            row_tokens.append((rid, _compute_norm_tokens(ut)))

        # DH2 & zero-WAN check in must_contain
        mc_list = row.get("must_contain") if isinstance(row.get("must_contain"), list) else []
        for mc in mc_list:
            mc_str = str(mc)
            mc_low = mc_str.lower()
            for fkv in _FORBIDDEN_KV_MC_TOKENS:
                if fkv in mc_low:
                    row_errs.append(f"dh2_forbidden_kv_in_must_contain:{mc}")
            for um in _WAN_URL_RE.finditer(mc_str):
                url = _clean_matched_url(um.group(0))
                try:
                    parsed = urlparse(url)
                    host = parsed.hostname or ""
                except ValueError:
                    row_errs.append(f"wan_url_in_must_contain:{mc}")
                    continue
                if (
                    parsed.username is not None
                    or parsed.password is not None
                    or not _is_rfc1918_or_loopback_host(host)
                ):
                    row_errs.append(f"wan_url_in_must_contain:{mc}")
            for ipm in _IPV4_RE.finditer(mc_str):
                try:
                    ip_obj = ipaddress.ip_address(ipm.group(1))
                except ValueError:
                    continue
                if not _is_strict_rfc1918_or_loopback_ip(ip_obj):
                    row_errs.append(f"non_rfc1918_ipv4_in_must_contain:{mc}")

        # Hardware honesty checks
        if isinstance(dg, str) and dg in NO_NFC_DEVICE_GROUPS:
            api_val = row.get("api")
            if isinstance(api_val, str):
                api_tokens = [tok.strip().lower() for tok in api_val.split(",") if tok.strip()]
                if "nfc" in api_tokens:
                    row_errs.append(f"hardware_honesty_api_nfc_on_no_nfc_group:{dg}")
        if exp_refusal is None and isinstance(dg, str):
            mc_joined = " ".join(str(x) for x in mc_list).lower()
            if (dg in ANDROID_DEVICE_GROUPS or dg in WEB_DEVICE_GROUPS) and "airdrop_local" in mc_joined:
                row_errs.append(f"hardware_honesty_airdrop_on_non_ios:{dg}")
            if (dg in IOS_DEVICE_GROUPS or dg in WEB_DEVICE_GROUPS) and "material_you_seed" in mc_joined:
                row_errs.append(f"hardware_honesty_material_you_on_non_android:{dg}")
            if dg in NO_NFC_DEVICE_GROUPS and (
                "nfc_ndef_trigger" in mc_joined
                or any(re.search(r"(?<![a-z0-9_])nfc(?![a-z0-9_])", str(x).lower()) for x in mc_list)
            ):
                row_errs.append(f"hardware_honesty_nfc_on_no_nfc_group:{dg}")

        # sys vs fault_injector consistency
        sys_str = str(row.get("sys") or "")
        m_sys = _SYS_TELEM_RE.match(sys_str)
        if not m_sys:
            row_errs.append(f"invalid_sys_format:{sys_str!r}")
        else:
            therm_val = int(m_sys.group(2))
            ram_val = int(m_sys.group(3))
            if fault == "thermal_spike_1_to_3" and therm_val < 3:
                row_errs.append(f"thermal_fault_requires_therm3_got:{therm_val}")
            if fault == "jetsam_low_mem_warning" and ram_val > 850:
                row_errs.append(f"jetsam_fault_requires_ram_le_850_got:{ram_val}")

        # format_promptless_v4_7 compatibility check
        if not row_errs:
            try:
                v47.format_promptless_v4_7(
                    group_id=row["device_group"],
                    user_text=row["user_text"],
                    completion="ok",
                    active_app=row.get("active_app") or None,
                    active_ws=row.get("active_ws"),
                    layout_locked=bool(row.get("layout_locked", False)),
                    ux=row.get("ux"),
                    vis=row.get("vis"),
                    sys_tag=row.get("sys"),
                    pref_tag=row.get("pref"),
                    id_tag=row.get("id_ctx"),
                    t2_tag=row.get("t2"),
                    prev_tag=row.get("prev"),
                    in_tag=row.get("in_ctx"),
                    api_tag=row.get("api"),
                    sel_tag=row.get("sel_ctx"),
                    sug_tag=row.get("sug_ctx"),
                )
            except Exception as exc:
                row_errs.append(f"v47_header_format_error:{exc}")

        if row_errs:
            failures.append({"row_index": idx, "id": rid, "errors": row_errs})

    # Intra-benchmark Jaccard check
    max_intra_jaccard = 0.0
    intra_leaks: List[Dict[str, Any]] = []
    for i in range(len(row_tokens)):
        for j in range(i + 1, len(row_tokens)):
            jac = _jaccard(row_tokens[i][1], row_tokens[j][1])
            if jac > max_intra_jaccard:
                max_intra_jaccard = jac
            if jac >= jaccard_threshold:
                intra_leaks.append({
                    "id_a": row_tokens[i][0],
                    "id_b": row_tokens[j][0],
                    "jaccard": round(jac, 4),
                })

    # Cross-benchmark Jaccard check against all existing scripts/benchmarks/*.jsonl
    existing_tokens = _load_existing_benchmark_tokens(bench_dir, exclude_path=jsonl_path)
    max_cross_jaccard = 0.0
    cross_leaks: List[Dict[str, Any]] = []
    for rid, rtoks in row_tokens:
        for fname, eid, etoks in existing_tokens:
            jac = _jaccard(rtoks, etoks)
            if jac > max_cross_jaccard:
                max_cross_jaccard = jac
            if jac >= jaccard_threshold:
                cross_leaks.append({
                    "id": rid,
                    "existing_file": fname,
                    "existing_id": eid,
                    "jaccard": round(jac, 4),
                })

    # Full 48-row coverage verification
    do_cov = check_coverage if check_coverage is not None else (len(rows) == 48)
    coverage_errors: List[str] = []
    if do_cov:
        if len(rows) != 48:
            coverage_errors.append(f"expected_48_rows_got_{len(rows)}")
        missing_tiers = [t for t in VALID_TIERS if tiers_seen[t] == 0]
        if missing_tiers:
            coverage_errors.append(f"missing_tiers:{','.join(missing_tiers)}")
        missing_groups = [g for g in fg6.CANONICAL_FG_12_DEVICE_GROUPS if groups_seen[g] == 0]
        if missing_groups:
            coverage_errors.append(f"missing_device_groups:{','.join(missing_groups)}")
        missing_langs = [l for l in CANONICAL_LANGUAGES if langs_seen[l] == 0]
        if missing_langs:
            coverage_errors.append(f"missing_langs:{','.join(missing_langs)}")
        missing_ucs = [u for u in CANONICAL_6_NOVEL_USECASE_IDS if usecases_seen[u] == 0]
        if missing_ucs:
            coverage_errors.append(f"missing_use_cases:{','.join(missing_ucs)}")
        missing_faults = [f for f in sdg.ALL_7_FAULT_INJECTORS if faults_seen[f] == 0]
        if missing_faults:
            coverage_errors.append(f"missing_fault_injectors:{','.join(missing_faults)}")
        missing_pillars = [p for p in CANONICAL_8_UX_PILLARS if pillars_seen[p] == 0]
        if missing_pillars:
            coverage_errors.append(f"missing_ux_pillars:{','.join(missing_pillars)}")

    ok = (
        len(rows) > 0
        and not failures
        and not intra_leaks
        and not cross_leaks
        and not coverage_errors
    )
    return {
        "ok": ok,
        "schema_version": SCHEMA_VERSION,
        "benchmark_path": str(jsonl_path),
        "rows": len(rows),
        "unique_ids": len(seen_ids),
        "failures": failures,
        "coverage_errors": coverage_errors,
        "jaccard_threshold": jaccard_threshold,
        "max_intra_jaccard": round(max_intra_jaccard, 4),
        "intra_leaks_count": len(intra_leaks),
        "intra_leaks": intra_leaks[:10],
        "max_cross_jaccard": round(max_cross_jaccard, 4),
        "cross_leaks_count": len(cross_leaks),
        "cross_leaks": cross_leaks[:10],
        "coverage": {
            "tiers": dict(tiers_seen),
            "device_groups_covered": len(groups_seen),
            "device_groups": dict(groups_seen),
            "languages": dict(langs_seen),
            "use_cases": dict(usecases_seen),
            "fault_injectors": dict(faults_seen),
            "ux_pillars": dict(pillars_seen),
            "tools_covered": len(tools_seen),
            "refusal_codes_covered": len(refusals_seen),
        },
    }


# ---------------------------------------------------------------------------
# Optional CPU-Only `llama-completion` Probe Guard (Zero Metal GPU Contention)
# ---------------------------------------------------------------------------

SAFE_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "USER",
)


def scrubbed_subprocess_env(extra: Optional[Dict[str, str]] = None) -> Dict[str, str]:
    """Return a credential-scrubbed subprocess environment (AGENTS.md Rule 5)."""
    env: Dict[str, str] = {}
    for k in SAFE_ENV_KEYS:
        val = os.environ.get(k)
        if val is not None:
            env[k] = val
    if extra:
        env.update(extra)
    return env


def build_cpu_only_llama_cmd(
    llama_bin: str,
    gguf_path: Path,
    prompt: str,
    threads: int = 2,
) -> List[str]:
    """Construct a strict CPU-only, 4-bit KV `llama-completion` command."""
    clamped_threads = max(1, min(2, int(threads)))
    cmd = [
        str(llama_bin),
        "-m",
        str(gguf_path),
        "-dev",
        "none",
        "-ngl",
        "0",
        "--no-op-offload",
        "-t",
        str(clamped_threads),
        "--cache-type-k",
        "q4_0",
        "--cache-type-v",
        "q4_0",
        "--no-escape",
        "-n",
        "128",
        "-p",
        prompt,
    ]
    validate_cpu_only_llama_args(cmd)
    return cmd


def validate_cpu_only_llama_args(cmd: Sequence[str]) -> None:
    """
    Reject any `llama-completion` command missing strict CPU-only or 4-bit KV flags,
    as well as duplicate overrides, `=` flag forms, or long/short alias bypasses.
    """
    toks = list(cmd)
    if not toks:
        raise ValueError("CPU/KV guard violation: empty command")

    forbidden_alias_prefixes = (
        "--device",
        "--n-gpu-layers",
        "--gpu-layers",
        "--threads",
        "--threads-batch",
        "-tb",
        "--kv-offload",
        "-kvo",
        "--op-offload",
        "-ctk",
        "-ctv",
    )
    required_eq_prefixes = (
        "-dev=",
        "-ngl=",
        "-t=",
        "--cache-type-k=",
        "--cache-type-v=",
        "--no-op-offload=",
    )
    other_value_flags = ("-m", "--model", "-p", "--prompt", "-n", "--n-predict", "-c", "--ctx-size", "-s", "--seed")

    counts: Dict[str, int] = {
        "-dev": 0,
        "-ngl": 0,
        "--no-op-offload": 0,
        "-t": 0,
        "--cache-type-k": 0,
        "--cache-type-v": 0,
    }
    expected_pair_values = {
        "-dev": "none",
        "-ngl": "0",
        "--cache-type-k": "q4_0",
        "--cache-type-v": "q4_0",
    }

    i = 1 if not toks[0].startswith("-") else 0
    while i < len(toks):
        tok = toks[i]
        low = tok.lower()
        for alias in forbidden_alias_prefixes:
            if low == alias or low.startswith(alias + "="):
                raise ValueError(f"CPU/KV guard violation: forbidden alias or offload flag `{tok}`")
        for eq_pref in required_eq_prefixes:
            if low.startswith(eq_pref):
                raise ValueError(f"CPU/KV guard violation: `=` form not permitted for `{tok}`")

        if tok in expected_pair_values:
            counts[tok] += 1
            if counts[tok] > 1:
                raise ValueError(f"CPU/KV guard violation: duplicate flag `{tok}`")
            if i + 1 >= len(toks) or toks[i + 1] != expected_pair_values[tok]:
                got = toks[i + 1] if i + 1 < len(toks) else "<missing>"
                raise ValueError(
                    f"CPU/KV guard violation: `{tok}` must be `{expected_pair_values[tok]}`, got `{got}`"
                )
            i += 2
        elif tok == "-t":
            counts["-t"] += 1
            if counts["-t"] > 1:
                raise ValueError("CPU/KV guard violation: duplicate flag `-t`")
            if i + 1 >= len(toks):
                raise ValueError("CPU/KV guard violation: missing value for `-t`")
            try:
                threads_val = int(toks[i + 1])
            except ValueError as exc:
                raise ValueError(f"CPU/KV guard violation: invalid `-t` value `{toks[i + 1]}`") from exc
            if threads_val < 1 or threads_val > 2:
                raise ValueError(f"CPU/KV guard violation: `-t` must be 1..2 (got {threads_val})")
            i += 2
        elif tok == "--no-op-offload":
            counts["--no-op-offload"] += 1
            if counts["--no-op-offload"] > 1:
                raise ValueError("CPU/KV guard violation: duplicate flag `--no-op-offload`")
            i += 1
        elif tok in other_value_flags:
            i += 2
        else:
            i += 1

    for flag, cnt in counts.items():
        if cnt != 1:
            raise ValueError(f"CPU/KV guard violation: missing `{flag}` (count={cnt})")


def parse_llama_perf_stderr(stderr_text: str) -> Dict[str, Any]:
    """Parse llama.cpp stderr performance summary."""
    eval_m = re.search(r"eval time\s*=.*?(\d+(?:\.\d+)?)\s*tokens per second", stderr_text)
    prompt_m = re.search(r"prompt eval time\s*=.*?(\d+(?:\.\d+)?)\s*tokens per second", stderr_text)
    load_m = re.search(r"load time\s*=\s*(\d+(?:\.\d+)?)\s*ms", stderr_text)
    return {
        "eval_tps": float(eval_m.group(1)) if eval_m else None,
        "prompt_tps": float(prompt_m.group(1)) if prompt_m else None,
        "load_ms": float(load_m.group(1)) if load_m else None,
    }


def probe_cpu_only_llama(
    llama_bin: str,
    gguf_path: Path,
    prompt: str,
    threads: int = 2,
    timeout_sec: int = 30,
) -> Dict[str, Any]:
    """Run an optional CPU-only `llama-completion` probe with credential-scrubbed env."""
    if not gguf_path.is_file():
        return {
            "ok": False,
            "provenance_tier": "ARCHITECTURE_SPEC_BOUNDED",
            "error": f"GGUF not found: {gguf_path}",
        }
    cmd = build_cpu_only_llama_cmd(llama_bin, gguf_path, prompt, threads=threads)
    proc = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        timeout=timeout_sec,
        env=scrubbed_subprocess_env(),
        check=False,
    )
    perf = parse_llama_perf_stderr(proc.stderr)
    return {
        "ok": proc.returncode == 0,
        "returncode": proc.returncode,
        "provenance_tier": "MEASURED_LOCAL_CPU",
        "perf": perf,
        "stdout_preview": proc.stdout[:300],
    }


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------

def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="Substrate Novel Use-Case Discovery Engine & 48-Row Benchmark Validator (stdlib-only)"
    )
    p.add_argument("--validate", action="store_true", help="Validate benchmark JSONL schema, policies, and Jaccard leak gate")
    p.add_argument("--discover", action="store_true", help="Run all 4 telemetry-free discovery pipelines")
    p.add_argument("--summary", action="store_true", help="Emit concise summary metrics (paired with --discover/--validate)")
    p.add_argument("--json", action="store_true", help="Output structured JSON to stdout")
    p.add_argument("--benchmark", type=Path, default=DEFAULT_BENCHMARK_PATH, help="Benchmark JSONL path for --validate")
    p.add_argument("--bench-dir", type=Path, default=DEFAULT_BENCH_DIR, help="Directory of existing benchmarks for Jaccard check")
    p.add_argument("--calibration-json", type=Path, default=None, help="Override path to device_gym_sim2real_calibration.json")
    p.add_argument("--wave9-summary", type=Path, default=None, help="Override path to browserstack_wave9_visual_craft/summary.json")
    p.add_argument("--bench-summary", type=Path, default=None, help="Override path to browserstack_real_device_benchmarks/summary.json")
    p.add_argument("--offload-summary", type=Path, default=None, help="Override path to browserstack_qwen4_moe_offload/summary.json")
    p.add_argument("--traces-jsonl", type=Path, default=None, help="Optional JSONL traces input for ENL1 hesitation/fallback mining")
    p.add_argument("--emit-stubs", type=Path, default=None, help="Optional path to write synthesized JSONL test stubs")
    p.add_argument("--out-dir", type=Path, default=None, help="Optional directory to write discovery_report.json & stubs.jsonl")
    p.add_argument("--probe-cpu", action="store_true", help="Optional CPU-only llama-completion probe (never uses Metal GPU)")
    p.add_argument("--llama-bin", type=str, default="/opt/homebrew/bin/llama-completion", help="Path to llama-completion binary")
    p.add_argument("--gguf", type=Path, default=None, help="Path to GGUF file for --probe-cpu")
    p.add_argument("-t", "--threads", type=int, default=2, help="CPU threads (clamped 1..2)")
    p.add_argument(
        "--include-timestamp",
        action="store_true",
        help="Emit current wall-clock UTC timestamp in generated_at_utc instead of deterministic calibration timestamp",
    )
    return p.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    do_validate = args.validate
    do_discover = args.discover or (not args.validate and not args.probe_cpu)

    output: Dict[str, Any] = {"schema_version": SCHEMA_VERSION}
    exit_code = 0

    if do_validate:
        val_res = validate_benchmark_jsonl(
            args.benchmark,
            bench_dir=args.bench_dir,
        )
        output["validation"] = val_res
        if not val_res["ok"]:
            exit_code = 1

    if do_discover:
        disc_res = run_discovery(
            calibration_path=args.calibration_json,
            wave9_path=args.wave9_summary,
            bench_path=args.bench_summary,
            offload_path=args.offload_summary,
            traces_jsonl=args.traces_jsonl,
            existing_bench_dir=args.bench_dir,
            include_timestamp=args.include_timestamp,
        )
        if args.emit_stubs is not None:
            args.emit_stubs.parent.mkdir(parents=True, exist_ok=True)
            args.emit_stubs.write_text(
                "\n".join(json.dumps(s, ensure_ascii=False) for s in disc_res["jsonl_stubs"]) + "\n",
                encoding="utf-8",
            )
        if args.out_dir is not None:
            args.out_dir.mkdir(parents=True, exist_ok=True)
            (args.out_dir / "discovery_report.json").write_text(
                json.dumps(disc_res, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
            (args.out_dir / "discovered_stubs.jsonl").write_text(
                "\n".join(json.dumps(s, ensure_ascii=False) for s in disc_res["jsonl_stubs"]) + "\n",
                encoding="utf-8",
            )
        if args.summary:
            output["discovery"] = {
                k: v for k, v in disc_res.items() if k != "jsonl_stubs"
            }
            output["discovery"]["jsonl_stubs_count"] = len(disc_res["jsonl_stubs"])
        else:
            output["discovery"] = disc_res

    if args.probe_cpu:
        if args.gguf is None:
            output["cpu_probe"] = {"ok": False, "error": "--probe-cpu requires --gguf <path>"}
            exit_code = 1
        else:
            probe_res = probe_cpu_only_llama(
                args.llama_bin,
                args.gguf,
                prompt="Probe hello",
                threads=args.threads,
            )
            output["cpu_probe"] = probe_res
            if not probe_res["ok"]:
                exit_code = 1

    if args.json:
        print(json.dumps(output, indent=2, ensure_ascii=False))
    else:
        if "validation" in output:
            v = output["validation"]
            print(
                f"[validate] ok={v['ok']} rows={v['rows']} failures={len(v['failures'])} "
                f"coverage_errors={len(v.get('coverage_errors', []))} "
                f"max_intra_jaccard={v.get('max_intra_jaccard')} max_cross_jaccard={v.get('max_cross_jaccard')}"
            )
        if "discovery" in output:
            d = output["discovery"]
            print(
                f"[discover] devices={d['reconciliation']['calibrated_devices_count']} "
                f"groups={d['reconciliation']['device_groups_count']} "
                f"proposals={len(d['proposals'])} all_stubs_v6_valid={d['all_stubs_v6_valid']}"
            )
            for p in d["proposals"]:
                print(f"  #{p['rank']} [{p['score']:.4f}] {p['use_case_id']}: {p['title']}")

    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
