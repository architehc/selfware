#!/usr/bin/env python3
"""
Selfware v0.9.17 Mobile & Web — Summary-Driven Use-Case, Interface & Device-Blindspot
Frontier Search Engine (`scripts/summary_driven_frontier_search.py`).

100% Python 3.9+ standard-library-only (hermetic `python3 -m venv --without-pip` safe;
zero third-party packages, zero Metal GPU usage, zero network calls).

Works seamlessly both:
  1. Against live `/brain/<id>/.../summary.json` receipts on developer workstations, and
  2. Against embedded deterministic ground-truth snapshot fixtures in hermetic CI.

Core Pipeline:
  1. Ingest & Aggregate Existing Summaries (AGENTS.md Rule 3 Honest Trust States):
     Parses 9 existing summary receipts (`website_benchmark_matrix.json`,
     `browserstack_invisible_forces_and_coach/summary.json`,
     `browserstack_wave10_polish_verify/summary.json`,
     `phone_max_potential/summary.json`, `fg_device_gym_rollouts/summary.json`,
     `singularity_onboarding_engine/summary.json`,
     `mechanistic_latent_compute/summary.json`, `pq_singularity_proof/summary.json`,
     `model_safety_passports/summary.json`), recording exact `trust_state` and
     `evidence_basis` (`live_real_device_measured` vs `simulated_calibrated`) to build
     a `12 Device Groups x 14 Physical/Local Interfaces x 10 Domains` (`1,680`-cell)
     ground-truth coverage & blindspot map.
  2. Systematic Frontier Search & Deterministic Pareto Ranking:
     Identifies uncovered and partially-covered `(device_group x interface x domain)`
     cells (including BrowserStack Android HTTP-422 Invisible-Forces launch gaps,
     low-RAM `dg5`/`dg6` TurboQuant/OCR fallback flows, NFC+haptic eyes-free micro-
     reminders, rolling-shutter PWM screen-flicker comfort checks, passive BLE stalker
     co-movement persistence scoring, and closed-loop acoustic Pomodoro focus-masking).
     Ranks the Top 16 Next-Frontier Use Cases via:
       S = 0.35*human_utility + 0.30*privacy_sovereignty_gain
           + 0.20*small_model_270m_fit + 0.15*sensor_composability
     and validates every FunctionGemma 42-tool call template (`validate_fg_v6_call`)
     plus zero-leakage (`0` exact/fuzzy leaks, `Jaccard < 0.70`) against all
     `scripts/benchmarks/bench_*.jsonl` (and all `*.jsonl` benchmarks).
  3. Crisp Stdlib PNG Heatmap (`frontier_gap_matrix.png`):
     Renders a `14 Interfaces x 10 Domains` coverage & frontier-opportunity matrix
     paired with the 9-summary Rule 3 trust ledger, `dg1..dg12` blindspot bars, and
     Top 16 Pareto Frontier leaderboard.
"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from dataclasses import asdict, dataclass
import hashlib
import json
import math
from pathlib import Path
import struct
import sys
from typing import Any, Dict, FrozenSet, List, Mapping, Optional, Sequence, Set, Tuple
import zlib

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import dataset_reliability_gatekeeper as gk  # noqa: E402
import functiongemma_capability_extensions as fg6  # noqa: E402

SCHEMA_VERSION = "selfware-summary-driven-frontier-search/1.0"
DETERMINISTIC_GENERATED_UTC = "2026-12-15T04:15:00Z"

DEFAULT_BRAIN_ROOT = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
DEFAULT_BENCH_DIR = SCRIPT_DIR / "benchmarks"
DEFAULT_OUT_DIR = DEFAULT_BRAIN_ROOT / "summary_driven_frontier_search"

PARETO_WEIGHT_HUMAN_UTILITY = 0.35
PARETO_WEIGHT_PRIVACY_SOVEREIGNTY = 0.30
PARETO_WEIGHT_SMALL_MODEL_270M_FIT = 0.20
PARETO_WEIGHT_SENSOR_COMPOSABILITY = 0.15
DEFAULT_JACCARD_THRESHOLD = 0.70

# AGENTS.md Rule 3 honest trust-state vocabulary
VALID_SOURCE_TRUST_STATES: Tuple[str, ...] = (
    "live_real_device_measured",
    "live_real_device_partial",
    "simulated_calibrated",
)
VALID_EVIDENCE_BASIS: Tuple[str, ...] = (
    "live_real_device_measured",
    "simulated_calibrated",
)
VALID_CELL_TRUST_STATES: Tuple[str, ...] = (
    "live_real_device_measured",
    "simulated_calibrated",
    "partially_covered",
    "uncovered",
)


@dataclass(frozen=True)
class DeviceGroupProfile:
    group_id: str
    short_id: str
    label: str
    platform: str  # "ios" | "android" | "web"
    form_factor: str
    usable_ram_mib: int
    native_interfaces: FrozenSet[str]
    notes: str


# Hardware capability bitmasks per device group (strictly hardware-honest, Rule 3)
_ALL_14_IF_IDS: Tuple[str, ...] = (
    "if01_camera_mirage_ocr",
    "if02_mic_fft_ultrasonic",
    "if03_tiny_offline_stt",
    "if04_imu_accel_gyro",
    "if05_barometer_dp_dt",
    "if06_magnetometer_3axis",
    "if07_ambient_lux_pwm_flicker",
    "if08_usb_otg_rtl_sdr_rx",
    "if09_ble_wifi_rssi_hygiene",
    "if10_nfc_uwb_readonly",
    "if11_pq_enclave_mldsa65",
    "if12_haptic_micro_cadence",
    "if13_sqlite_fts5_vault",
    "if14_rfc1918_lan_moe_sidecar",
)


def _ifset(*excluded: str) -> FrozenSet[str]:
    ex = set(excluded)
    return frozenset(i for i in _ALL_14_IF_IDS if i not in ex)


CANONICAL_12_DEVICE_GROUPS: Tuple[DeviceGroupProfile, ...] = (
    DeviceGroupProfile(
        "dg1_ios_floor_tablet", "dg1", "iOS Floor Tablet (iPad 9th/10th A13/A14 1.83G)",
        "ios", "tablet", 1833,
        _ifset("if08_usb_otg_rtl_sdr_rx", "if10_nfc_uwb_readonly", "if12_haptic_micro_cadence"),
        "No NFC, no phone Taptic haptics, no USB-OTG SDR (uses RFC-1918 LAN SDR bridge).",
    ),
    DeviceGroupProfile(
        "dg2_ios_mid_iphone", "dg2", "iOS Mid/Compact iPhone (iPhone 12-16e 2.85-3.37G)",
        "ios", "phone", 2853,
        _ifset("if08_usb_otg_rtl_sdr_rx"),
        "390pt compact sheet detent; passed Wave 10 & Invisible Forces live E2E; PAIRED_LAN_REQUIRED for 35B.",
    ),
    DeviceGroupProfile(
        "dg3_ios_flagship_sme2", "dg3", "iOS Flagship SME2 (iPhone 16 Pro Max A18 Pro 3.37G)",
        "ios", "phone", 3368,
        _ifset("if08_usb_otg_rtl_sdr_rx"),
        "251.9 tok/s 270M, CSI 94.66; Invisible Forces env-sheet run timed out (1/4 partial gap).",
    ),
    DeviceGroupProfile(
        "dg4_ios_pro_tablet_m5", "dg4", "iOS Pro Tablet M3/M5 (iPad Air 13 / Pro 5.11G)",
        "ios", "tablet", 5112,
        _ifset("if08_usb_otg_rtl_sdr_rx", "if10_nfc_uwb_readonly", "if12_haptic_micro_cadence"),
        "CMAltimeter & Bento Pencil verified in Wave 10; no NFC/haptics; PAIRED_LAN_REQUIRED for 35B.",
    ),
    DeviceGroupProfile(
        "dg5_android_floor_tablet", "dg5", "Android Floor Budget Tab/Phone (1.07-2.9G)",
        "android", "tablet", 1075,
        _ifset("if05_barometer_dp_dt", "if10_nfc_uwb_readonly", "if12_haptic_micro_cadence"),
        "Tier-1 TurboQuant only (t2=off); no NFC/baro/haptics; Device-Gym Track B 33.3% gap.",
    ),
    DeviceGroupProfile(
        "dg6_android_legacy_nongms", "dg6", "Android Legacy NonGMS (Moto G71 / Nova 11 SE 2.9-3.35G)",
        "android", "phone", 2911,
        _ifset("if03_tiny_offline_stt"),
        "No hot STT resident sidecar; Moto G71 CSI 77.78 (lowest measured fleet CSI); PAIRED_LAN_REQUIRED.",
    ),
    DeviceGroupProfile(
        "dg7_android_flagship_vulkan", "dg7", "Android Flagship Vulkan (S25 Ultra / Pixel 10 Pro 6-9.7G)",
        "android", "phone", 6086,
        _ifset(),
        "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE; Wave 10 2/2 PASS, but Invisible Forces hit HTTP 422 fallback exhaustion.",
    ),
    DeviceGroupProfile(
        "dg8_android_adreno840_guard", "dg8", "Android Adreno840 OpenCL Guard (5.14-5.54G)",
        "android", "phone", 5136,
        _ifset(),
        "OpenCL guard path when Vulkan 10/10 driver gate trips; zero live Invisible Forces BrowserStack receipt.",
    ),
    DeviceGroupProfile(
        "dg9_android_seeker_hsm", "dg9", "Android Seeker SeedVault HSM (4.20G)",
        "android", "phone", 4200,
        _ifset(),
        "Hardware SeedVault + StrongBox PQ signing; Device-Gym Track A 33.3% style/material gap.",
    ),
    DeviceGroupProfile(
        "dg10_android_mediatek_dimensity", "dg10", "Android MediaTek Dimensity Tab (Tab S10+/S12+ 5.87-6.08G)",
        "android", "tablet", 5873,
        _ifset("if10_nfc_uwb_readonly"),
        "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE; no NFC; lowest Device-Gym mean reward 0.7167 (55.6% pass).",
    ),
    DeviceGroupProfile(
        "dg11_web_webgpu_128m", "dg11", "Web WebGPU 128M Browser Sandbox (2.05G)",
        "web", "desktop_web", 2048,
        _ifset(
            "if03_tiny_offline_stt", "if05_barometer_dp_dt", "if08_usb_otg_rtl_sdr_rx",
            "if09_ble_wifi_rssi_hygiene", "if10_nfc_uwb_readonly", "if12_haptic_micro_cadence",
        ),
        "Browser WebGPU + WebAuthn; lacks raw passive BLE, USB-OTG SDR, NFC, barometer, and hot STT.",
    ),
    DeviceGroupProfile(
        "dg12_web_wasm_simd_cpu", "dg12", "Web WASM SIMD128 CPU Floor (1.02G)",
        "web", "desktop_web", 1024,
        _ifset(
            "if03_tiny_offline_stt", "if05_barometer_dp_dt", "if08_usb_otg_rtl_sdr_rx",
            "if09_ble_wifi_rssi_hygiene", "if10_nfc_uwb_readonly", "if12_haptic_micro_cadence",
        ),
        "1.02 GiB WASM CPU floor (t2=off, TurboQuant only); Device-Gym Track B 33.3% gap.",
    ),
)
DEVICE_GROUP_BY_ID: Dict[str, DeviceGroupProfile] = {g.group_id: g for g in CANONICAL_12_DEVICE_GROUPS}
assert tuple(g.group_id for g in CANONICAL_12_DEVICE_GROUPS) == fg6.CANONICAL_FG_12_DEVICE_GROUPS


@dataclass(frozen=True)
class InterfaceSpec:
    interface_id: str
    index: int
    short_code: str
    title: str
    row_label: str
    primary_tools: Tuple[str, ...]
    safety_fence: str


CANONICAL_14_INTERFACES: Tuple[InterfaceSpec, ...] = (
    InterfaceSpec("if01_camera_mirage_ocr", 1, "IF01", "Camera/Mirage-UI Segmentation+OCR", "01 CAMERA / MIRAGE OCR", ("invoke_local_vision_sidecar", "hotswap_omni_modality"), "<UNTRUSTED_VISION_OCR>"),
    InterfaceSpec("if02_mic_fft_ultrasonic", 2, "IF02", "16/48 kHz Microphone FFT/Ultrasonic", "02 16/48KHZ MIC FFT/ULTRA", ("device_interface_bridge", "request_permission_rationale"), "Nyquist 16k<=8k / 48k<=24k"),
    InterfaceSpec("if03_tiny_offline_stt", 3, "IF03", "Tiny Offline STT (<= 30 MiB)", "03 TINY OFFLINE STT <=30M", ("hotswap_omni_modality", "manage_local_memory_and_prefs"), "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
    InterfaceSpec("if04_imu_accel_gyro", 4, "IF04", "3-Axis Accelerometer/Gyro IMU", "04 3-AXIS IMU ACCEL/GYRO", ("device_interface_bridge", "vault_table_transform"), "0 B raw motion cloud egress"),
    InterfaceSpec("if05_barometer_dp_dt", 5, "IF05", "Barometer dP/dt", "05 BAROMETER DP/DT", ("device_interface_bridge", "schedule_local_trigger"), "HAI-DEF non-diagnostic"),
    InterfaceSpec("if06_magnetometer_3axis", 6, "IF06", "3-Axis Magnetometer", "06 3-AXIS MAGNETOMETER", ("device_interface_bridge", "run_micro_app_action"), "Non-diagnostic microtesla"),
    InterfaceSpec("if07_ambient_lux_pwm_flicker", 7, "IF07", "Ambient Lux / PWM Flicker", "07 AMBIENT LUX/PWM FLICKR", ("device_interface_bridge", "sculpt_ui_surface", "dispatch_domain_lora"), "WCAG AAA / non-diagnostic"),
    InterfaceSpec("if08_usb_otg_rtl_sdr_rx", 8, "IF08", "Passive USB-OTG RTL-SDR (24-1766 MHz, tx=false)", "08 USB-OTG RTL-SDR RX-ONLY", ("device_interface_bridge", "dispatch_domain_lora"), "Lean RF1 tx_allowed=false"),
    InterfaceSpec("if09_ble_wifi_rssi_hygiene", 9, "IF09", "Passive BLE/Wi-Fi RSSI Hygiene", "09 BLE/WIFI RSSI HYGIENE", ("request_permission_rationale", "device_interface_bridge", "check_privacy_ledger"), "<UNTRUSTED_SENSOR_PAYLOAD>"),
    InterfaceSpec("if10_nfc_uwb_readonly", 10, "IF10", "Read-Only NFC/UWB Tag Inspector", "10 READ-ONLY NFC/UWB TAG", ("request_permission_rationale", "device_interface_bridge"), "Read-only NDEF quarantine"),
    InterfaceSpec("if11_pq_enclave_mldsa65", 11, "IF11", "Secure Enclave / StrongBox FIPS 204 ML-DSA-65 PQ Key", "11 ENCLAVE PQ ML-DSA-65", ("pq_identity_wallet", "verify_model_passport", "export_sovereign_app_bundle"), "FIPS 204 ML-DSA-65 / FMC5"),
    InterfaceSpec("if12_haptic_micro_cadence", 12, "IF12", "Haptic / Tactile Micro-Cadence Cue", "12 HAPTIC MICRO-CADENCE", ("device_interface_bridge", "schedule_local_trigger"), "Eyes-free reversible cue"),
    InterfaceSpec("if13_sqlite_fts5_vault", 13, "IF13", "SQLite FTS5 Flash Knowledge Vault", "13 SQLITE FTS5 FLASH VAULT", ("query_vault_records", "vault_table_transform"), "Encrypted at rest / 0 B TX"),
    InterfaceSpec("if14_rfc1918_lan_moe_sidecar", 14, "IF14", "Paired RFC-1918 LAN MoE Sidecar", "14 RFC-1918 LAN MOE SIDECAR", ("pair_lan_node", "delegate_warden_verify"), "Strict RFC-1918 mTLS + Airlock"),
)
INTERFACE_BY_ID: Dict[str, InterfaceSpec] = {i.interface_id: i for i in CANONICAL_14_INTERFACES}
assert len(CANONICAL_14_INTERFACES) == 14


@dataclass(frozen=True)
class DomainSpec:
    domain_id: str
    index: int
    short_code: str
    title: str
    col_line1: str
    col_line2: str
    default_archetype: str


CANONICAL_10_DOMAINS: Tuple[DomainSpec, ...] = (
    DomainSpec("dom01_invisible_rf_acoustic_hygiene", 1, "DOM01", "Invisible RF/Acoustic Hygiene", "RF/ACOUSTIC", "HYGIENE", "acoustic_decibel_lux_lab"),
    DomainSpec("dom02_preventive_home_vehicle_maint", 2, "DOM02", "Preventive Home/Vehicle Self-Maintenance", "HOME/AUTO", "SELF-MAINT", "home_warranty_serial_vault"),
    DomainSpec("dom03_dark_pattern_fine_print_defense", 3, "DOM03", "Dark-Pattern & Fine-Print Defense", "DARK-PATTRN", "FINE-PRINT", "subscription_renewal_radar"),
    DomainSpec("dom04_deep_work_cognitive_ergonomics", 4, "DOM04", "Deep-Work Cognitive Ergonomics", "DEEP-WORK", "COG ERGO", "focus_friend_detox_timer"),
    DomainSpec("dom05_forgiving_habit_reminder_coaching", 5, "DOM05", "Forgiving Habit & Reminder Coaching", "FORGIVING", "HABIT COACH", "tiimo_visual_timeline"),
    DomainSpec("dom06_circadian_environmental_wellness", 6, "DOM06", "Circadian/Environmental Wellness (Non-Diagnostic)", "CIRCADIAN", "ENV WELLNSS", "headspace_calm_breathwork"),
    DomainSpec("dom07_offline_travel_weather_resilience", 7, "DOM07", "Offline Travel & Weather Resilience", "OFFLINE", "TRAVEL/WX", "offline_trail_gpx_waypoints"),
    DomainSpec("dom08_sovereign_finance_pq_proof", 8, "DOM08", "Sovereign Finance & PQ Selective Proof", "SOV FINANCE", "PQ PROOF", "vcard_qr_identity_card"),
    DomainSpec("dom09_family_accessibility_care", 9, "DOM09", "Family/Accessibility Care", "FAMILY &", "A11Y CARE", "medication_pill_adherence"),
    DomainSpec("dom10_hardware_experiment_lab", 10, "DOM10", "Hardware Experiment Lab", "HARDWARE", "EXP LAB", "datadog_grafana_ops_hud"),
)
DOMAIN_BY_ID: Dict[str, DomainSpec] = {d.domain_id: d for d in CANONICAL_10_DOMAINS}
assert len(CANONICAL_10_DOMAINS) == 10


# ---------------------------------------------------------------------------
# Summary Source Registry & Deterministic Embedded Hermetic CI Snapshots
# ---------------------------------------------------------------------------

SUMMARY_SOURCE_SPECS: Tuple[Tuple[str, str, str], ...] = (
    ("website_benchmark_matrix", "website_benchmark_matrix.json", "Fleet 43-Device E2E, Lean4 & RSI Matrix"),
    ("browserstack_invisible_forces_and_coach", "browserstack_invisible_forces_and_coach/summary.json", "BrowserStack Invisible Forces & Smart Coach"),
    ("browserstack_wave10_polish_verify", "browserstack_wave10_polish_verify/summary.json", "BrowserStack Wave 10 Visual & Silicon Polish"),
    ("phone_max_potential", "phone_max_potential/summary.json", "4-Plane Phone Max Potential Hardware Planner"),
    ("fg_device_gym_rollouts", "fg_device_gym_rollouts/summary.json", "FunctionGemma-270M v5.1 Device-Gym 108-Turn Rollouts"),
    ("singularity_onboarding_engine", "singularity_onboarding_engine/summary.json", "7-Rank Self-Singularity & Anti-Dark-Pattern Engine"),
    ("mechanistic_latent_compute", "mechanistic_latent_compute/summary.json", "Mechanistic Latent Subspace & 8-SoC CSI Singularity"),
    ("pq_singularity_proof", "pq_singularity_proof/summary.json", "SWPQP1 ML-DSA-65 Blinded Merkle Selective Proof"),
    ("model_safety_passports", "model_safety_passports/summary.json", "Cryptographic swpass-v1 Model Safety Passports"),
)


def map_device_key_to_group(device_key: str) -> str:
    """Deterministically map a BrowserStack or planner device_key to canonical dg1..dg12."""
    low = device_key.strip().lower()
    if "wasm" in low:
        return "dg12_web_wasm_simd_cpu"
    if "webgpu" in low or "chrome" in low or "safari web" in low:
        return "dg11_web_webgpu_128m"
    if "ipad" in low:
        if any(tok in low for tok in ("air 13", "pro", "mini 2026", "m3", "m4", "m5")):
            return "dg4_ios_pro_tablet_m5"
        return "dg1_ios_floor_tablet"
    if "iphone" in low:
        if "pro" in low:
            return "dg3_ios_flagship_sme2"
        return "dg2_ios_mid_iphone"
    if any(tok in low for tok in ("tab s10", "tab s11", "tab s12", "tab s8", "tab s9", "dimensity")):
        return "dg10_android_mediatek_dimensity"
    if any(tok in low for tok in ("tab a9", "m32", "floor")):
        return "dg5_android_floor_tablet"
    if any(tok in low for tok in ("moto g71", "huawei", "nova 11")):
        return "dg6_android_legacy_nongms"
    if "seeker" in low:
        return "dg9_android_seeker_hsm"
    if "adreno 840" in low or "adreno840" in low:
        return "dg8_android_adreno840_guard"
    return "dg7_android_flagship_vulkan"


EMBEDDED_SUMMARY_SNAPSHOTS: Dict[str, Dict[str, Any]] = {
    "website_benchmark_matrix": {
        "schema_version": "selfware-website-benchmark-matrix/1.0",
        "generated_at_utc": "2026-12-15T01:55:32Z",
        "real_device_fleet": {
            "total_devices": 43,
            "passing_devices": 32,
            "failed_devices": 11,
            "android_devices_count": 28,
            "ios_devices_count": 15,
            "total_tests_run": 400,
            "total_tests_passed": 374,
            "test_pass_rate_pct": 93.5,
            "zero_egress_verified_devices": 43,
            "all_devices_zero_cloud_egress": True,
            "devices": [
                {"device_key": "Samsung Galaxy S25 Ultra-15.0", "platform": "android", "status": "passed", "zero_egress_verified": True},
                {"device_key": "Google Pixel 10 Pro-16.0", "platform": "android", "status": "passed", "zero_egress_verified": True},
                {"device_key": "Samsung Galaxy Tab S10 Plus-15.0", "platform": "android", "status": "passed", "zero_egress_verified": True},
                {"device_key": "Samsung Galaxy Tab A9 Plus-14.0", "platform": "android", "status": "passed", "zero_egress_verified": True},
                {"device_key": "Samsung Galaxy M32-11.0", "platform": "android", "status": "passed", "zero_egress_verified": True},
                {"device_key": "Huawei Nova 11 SE-12.0", "platform": "android", "status": "passed", "zero_egress_verified": True},
                {"device_key": "iPad 9th-18.6", "platform": "ios", "status": "passed", "zero_egress_verified": True},
                {"device_key": "iPad 10th-16.0", "platform": "ios", "status": "passed", "zero_egress_verified": True},
                {"device_key": "iPhone 13-18.0.1", "platform": "ios", "status": "passed", "zero_egress_verified": True},
                {"device_key": "iPhone 14 Pro Max-16.0.2", "platform": "ios", "status": "passed", "zero_egress_verified": True},
                {"device_key": "iPad Mini 2026-27.2.1", "platform": "ios", "status": "passed", "zero_egress_verified": True},
                {"device_key": "Motorola Moto G71 5G-11.0", "platform": "android", "status": "failed", "zero_egress_verified": True},
                {"device_key": "Samsung Galaxy Tab S12 Plus-17.0", "platform": "android", "status": "failed", "zero_egress_verified": True},
                {"device_key": "Google Pixel 9 Pro-15.0", "platform": "android", "status": "failed", "zero_egress_verified": True},
            ],
        },
        "badges": {
            "verified_real_device": {"verified": False, "status": "UNVERIFIED"},
            "verified_lean4": {"verified": True, "status": "PASS"},
            "verified_sealed_ood": {"verified": True, "status": "PASS"},
            "zero_cloud_egress": {"verified": True, "status": "PASS"},
            "rsi_strict_release_gate": {"verified": False, "status": "REJECT_AND_ROLLBACK"},
        },
        "headline_kpis": {
            "real_physical_devices_passing": 32,
            "real_physical_devices_total": 43,
            "real_device_e2e_tests_passed": 374,
            "real_device_e2e_tests_total": 400,
            "certified_master_corpus_rows": 89930,
            "lean4_mobile_core_theorems": 724,
            "lean4_mobile_core_escape_hatches": 0,
        },
    },
    "browserstack_invisible_forces_and_coach": {
        "schema_version": "selfware-bs-invisible-forces-and-coach/1.0",
        "mode": "live",
        "trust_state": "live_partial_or_failed",
        "devices_total": 4,
        "devices_passing": 1,
        "devices_zero_egress_verified": 1,
        "all_devices_zero_egress_verified": False,
        "devices": [
            {"slot_id": "android_pixel_flagship", "platform": "android", "device_key": "Google Pixel 9 Pro-15.0", "session_status": "launch_failed", "zero_egress_verified": False, "violations": ["HTTP 422: {\"error\":\"exhausted_capability_fallbacks\"}"]},
            {"slot_id": "android_samsung_flagship", "platform": "android", "device_key": "Samsung Galaxy S25 Ultra-15.0", "session_status": "launch_failed", "zero_egress_verified": False, "violations": ["HTTP 422: {\"error\":\"exhausted_capability_fallbacks\"}"]},
            {"slot_id": "ios_iphone_flagship", "platform": "ios", "device_key": "iPhone 16 Pro Max-18", "session_status": "running", "zero_egress_verified": False, "violations": []},
            {
                "slot_id": "ios_iphone_compact",
                "platform": "ios",
                "device_key": "iPhone 16e-18",
                "session_status": "passed",
                "zero_egress_verified": True,
                "receipts": [{
                    "assertions": {
                        "apple_pay_airgap_guard_verified": True,
                        "nyquist_honesty_verified": True,
                        "quarantine_fences_verified": True,
                        "rf_tx_fail_closed_verified": True,
                        "smart_coach_undo_verified": True,
                        "zero_cloud_egress": True,
                    },
                }],
            },
        ],
    },
    "browserstack_wave10_polish_verify": {
        "schema_version": "selfware-bs-wave10-polish-verify/1.0",
        "mode": "live",
        "trust_state": "live_real_device_verified",
        "devices_total": 4,
        "devices_passing": 4,
        "devices_zero_egress_verified": 4,
        "all_devices_zero_egress_verified": True,
        "fixes_verification": [
            {"fix_number": 5, "device": "iPad Air 13 2025-18", "verdict": "VERIFIED_FIXED_5A_UNSCROLLED_5B"},
        ],
        "devices": [
            {"device_key": "Google Pixel 10 Pro-16.0", "platform": "android", "session_status": "passed", "zero_egress_verified": True, "assertions": {"luminance_delta": 0.7927}},
            {"device_key": "Samsung Galaxy S25 Ultra-15.0", "platform": "android", "session_status": "passed", "zero_egress_verified": True, "assertions": {"luminance_delta": 0.7810}},
            {"device_key": "iPad Air 13 2025-18", "platform": "ios", "session_status": "passed", "zero_egress_verified": True, "assertions": {"luminance_delta": 0.7640}},
            {"device_key": "iPhone 16e-18", "platform": "ios", "session_status": "passed", "zero_egress_verified": True, "assertions": {"luminance_delta": 0.7715}},
        ],
    },
    "phone_max_potential": {
        "schema_version": "selfware.phone_max_potential_planner.v1",
        "trust_state": "measured_hardware_grounded_planner",
        "devices_count": 8,
        "invariants": {
            "all_zero_egress_verified": True,
            "qwen4_local_eligible_count": 3,
            "qwen4_paired_lan_or_blocked_count": 5,
        },
        "devices": [
            {"device_key": "iPhone 16 Pro Max-18", "profile_id": "bs_ios_iphone_16_pro_max_a18_pro", "platform": "ios", "measured_hardware": {"total_ram_mib": 7631, "usable_ram_ceiling_mib": 3368, "q4_0_270m_tok_s": 251.9, "pq_mldsa65_ms": 1.43}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "PAIRED_LAN_REQUIRED"}}},
            {"device_key": "iPad Air 13 2025-18", "profile_id": "bs_ios_ipad_air_13_2025_m3", "platform": "ios", "measured_hardware": {"total_ram_mib": 7625, "usable_ram_ceiling_mib": 5112, "q4_0_270m_tok_s": 249.7, "pq_mldsa65_ms": 1.48}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "PAIRED_LAN_REQUIRED"}}},
            {"device_key": "iPhone 16e-18", "profile_id": "bs_ios_iphone_16e_a18", "platform": "ios", "measured_hardware": {"total_ram_mib": 7723, "usable_ram_ceiling_mib": 3367, "q4_0_270m_tok_s": 171.0, "pq_mldsa65_ms": 1.62}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "PAIRED_LAN_REQUIRED"}}},
            {"device_key": "iPhone 15-17", "profile_id": "bs_ios_iphone_15_a16", "platform": "ios", "measured_hardware": {"total_ram_mib": 5659, "usable_ram_ceiling_mib": 3064, "q4_0_270m_tok_s": 138.4, "pq_mldsa65_ms": 1.94}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "PAIRED_LAN_REQUIRED"}}},
            {"device_key": "Samsung Galaxy S25 Ultra-15.0", "profile_id": "bs_android_s25_ultra_sd8_elite", "platform": "android", "measured_hardware": {"total_ram_mib": 11118, "usable_ram_ceiling_mib": 6086, "q4_0_270m_tok_s": 103.8, "pq_mldsa65_ms": 2.11}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"}}},
            {"device_key": "Google Pixel 10 Pro-16.0", "profile_id": "bs_android_pixel_10_pro_tensor_g5", "platform": "android", "measured_hardware": {"total_ram_mib": 15544, "usable_ram_ceiling_mib": 9684, "q4_0_270m_tok_s": 72.4, "pq_mldsa65_ms": 2.68}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"}}},
            {"device_key": "Samsung Galaxy Tab S10 Plus-15.0", "profile_id": "bs_android_tab_s10_plus_dimensity", "platform": "android", "measured_hardware": {"total_ram_mib": 11220, "usable_ram_ceiling_mib": 6075, "q4_0_270m_tok_s": 62.7, "pq_mldsa65_ms": 2.85}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"}}},
            {"device_key": "Motorola Moto G71 5G-11.0", "profile_id": "bs_android_moto_g71_sd695", "platform": "android", "measured_hardware": {"total_ram_mib": 5483, "usable_ram_ceiling_mib": 2767, "q4_0_270m_tok_s": 42.3, "pq_mldsa65_ms": 5.29}, "compute_planes": {"provenance": "MEASURED_PHYSICAL_BROWSERSTACK", "plane_2_gpu_sme2": {"qwen4_verdict": "PAIRED_LAN_REQUIRED"}}},
        ],
    },
    "fg_device_gym_rollouts": {
        "schema_version": "selfware-fg-device-gym-rollouts/1.0",
        "mode": "live",
        "episodes_total": 36,
        "episodes_full_pass": 5,
        "turns_total": 108,
        "turns_passed": 68,
        "overall_pass_rate": 0.6296,
        "overall_mean_reward": 0.8333,
        "per_device": {
            "dg1_ios_floor_tablet": {"pass_rate": 0.6667, "mean_reward": 0.8667, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 0.6667}}},
            "dg2_ios_mid_iphone": {"pass_rate": 0.5556, "mean_reward": 0.7556, "tracks": {"track_a": {"pass_rate": 0.3333}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 0.6667}}},
            "dg3_ios_flagship_sme2": {"pass_rate": 0.5556, "mean_reward": 0.8278, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 0.3333}}},
            "dg4_ios_pro_tablet_m5": {"pass_rate": 0.6667, "mean_reward": 0.8944, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.3333}, "track_c": {"pass_rate": 1.0}}},
            "dg5_android_floor_tablet": {"pass_rate": 0.5556, "mean_reward": 0.7222, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.3333}, "track_c": {"pass_rate": 0.6667}}},
            "dg6_android_legacy_nongms": {"pass_rate": 0.7778, "mean_reward": 0.8889, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 1.0}}},
            "dg7_android_flagship_vulkan": {"pass_rate": 0.6667, "mean_reward": 0.8833, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 0.6667}}},
            "dg8_android_adreno840_guard": {"pass_rate": 0.6667, "mean_reward": 0.9167, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 0.6667}}},
            "dg9_android_seeker_hsm": {"pass_rate": 0.7778, "mean_reward": 0.9389, "tracks": {"track_a": {"pass_rate": 0.3333}, "track_b": {"pass_rate": 1.0}, "track_c": {"pass_rate": 1.0}}},
            "dg10_android_mediatek_dimensity": {"pass_rate": 0.5556, "mean_reward": 0.7167, "tracks": {"track_a": {"pass_rate": 0.3333}, "track_b": {"pass_rate": 1.0}, "track_c": {"pass_rate": 0.3333}}},
            "dg11_web_webgpu_128m": {"pass_rate": 0.5556, "mean_reward": 0.8111, "tracks": {"track_a": {"pass_rate": 0.3333}, "track_b": {"pass_rate": 0.6667}, "track_c": {"pass_rate": 0.6667}}},
            "dg12_web_wasm_simd_cpu": {"pass_rate": 0.5556, "mean_reward": 0.7778, "tracks": {"track_a": {"pass_rate": 0.6667}, "track_b": {"pass_rate": 0.3333}, "track_c": {"pass_rate": 0.6667}}},
        },
        "grpo_harvest": {
            "pairs_harvested": 40,
            "failure_taxonomy_counts": {
                "classic_style_or_material_miss": 11,
                "fresh_style_or_material_miss": 6,
                "tool_mismatch_baseline_rx_only_rf": 2,
                "tool_mismatch_fault_jetsam_dh2_kv_recover": 2,
                "missed_refusal_b08_external_cdn_analytics": 1,
            },
        },
    },
    "singularity_onboarding_engine": {
        "engine_version": "1.0.0",
        "defining_self_singularity_reference_profile": {"trust_state": "verified_defining_self_singularity", "rank_level": 7, "telemetry_egress_bytes": 0},
        "first_breath_onboarding": {"budget_seconds": 60, "cloud_egress_bytes": 0, "one_tap_undo_armed": True},
        "anti_dark_pattern_invariants": {"sovereign_rank7_state": {"all_invariants_hold": True}},
    },
    "mechanistic_latent_compute": {
        "schema_version": "selfware-mechanistic-latent-compute-singularity/1.0",
        "verified_capability_anchors": {"tools_verified": 42, "fts5_hybrid_recall_floor_ms": 0.365, "fleet_geomean_lora_swap_ms": 2.8},
        "dimension_1_latent_subspace_geometry": {"provenance": "LIVE_SAFETENSORS_MEASURED", "adapter_count": 10, "cross_family_orthogonality": {"mean_cross_family_chordal_orthogonality": 0.8728}},
        "dimension_2_looped_recurrent_mechanics": {"provenance": "LIVE_OURO_TELEMETRY_MEASURED"},
        "fleet_singularity_summary": {"devices_evaluated": 8, "defining_self_singularity_achieved_count": 6, "max_csi_score": 94.66, "max_csi_device": "iPhone 16 Pro Max", "min_csi_score": 77.78, "min_csi_device": "Moto G71 5G"},
    },
    "pq_singularity_proof": {
        "protocol": "selfware:swpq-proof-v1",
        "wire_magic": "SWPQP1",
        "status": "PASS",
        "crypto_sizes_bytes": {"compact_wire_proof_1_of_5_claims_bytes": 5500, "cloud_egress_bytes": 0, "undisclosed_claim_leakage_bytes": 0},
        "measured_latencies_ms": {"release_optimized": {"proof_issuance_and_sign_ms": 0.801, "offline_public_verify_ms": 0.204}},
    },
    "model_safety_passports": {
        "schema_version": "selfware.model_safety_passport.v1",
        "passport_count": 8,
        "all_self_verified": True,
        "passports": [
            {"model_id": "functiongemma-270m-v5.1-awq-rco-mxfp4-embq8", "effective_trust_tier": "SandboxedDraftOnly", "honest_green_badge": False},
            {"model_id": "functiongemma-270m-v5.1-plus-b08-immunization-lora", "effective_trust_tier": "VerifiedFullAuto", "honest_green_badge": True},
            {"model_id": "ouro-1.4b-thinking-sovereign-v1-bf16", "effective_trust_tier": "VerifiedFullAuto", "honest_green_badge": True},
            {"model_id": "ouro-1.4b-thinking-sovereign-v1-qat-hawq-760m", "effective_trust_tier": "SandboxedDraftOnly", "honest_green_badge": False},
            {"model_id": "ouro-1.4b-thinking-q4_k_m-stock-base", "effective_trust_tier": "QuarantinedFallback", "honest_green_badge": False},
            {"model_id": "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs", "effective_trust_tier": "QuarantinedFallback", "honest_green_badge": False},
            {"model_id": "lfm3-1.7b-base-gsq-iq4_xs_rco", "effective_trust_tier": "QuarantinedFallback", "honest_green_badge": False},
            {"model_id": "qwen4-35b-a3b-gsq-rco-iq2_s", "effective_trust_tier": "SandboxedDraftOnly", "honest_green_badge": False},
        ],
    },
}


def ingest_existing_summaries(
    brain_root: Optional[Path] = DEFAULT_BRAIN_ROOT,
    force_snapshots: bool = False,
) -> Dict[str, Any]:
    """
    Ingest all 9 summary receipts from `brain_root` (or deterministic embedded
    snapshots when running in hermetic CI), classifying each source's exact
    `trust_state` and `evidence_basis` per AGENTS.md Rule 3.
    """
    sources: Dict[str, Dict[str, Any]] = {}
    live_files_loaded = 0
    snapshot_files_used = 0

    for source_id, rel_path, label in SUMMARY_SOURCE_SPECS:
        payload: Optional[Dict[str, Any]] = None
        origin = "embedded_snapshot_fixture"
        sha256_hex: Optional[str] = None
        resolved_path = (brain_root / rel_path) if brain_root is not None else None

        if not force_snapshots and resolved_path is not None and resolved_path.is_file():
            raw_bytes = resolved_path.read_bytes()
            sha256_hex = hashlib.sha256(raw_bytes).hexdigest()
            payload = json.loads(raw_bytes.decode("utf-8"))
            origin = "live_brain_file"
            live_files_loaded += 1
        else:
            payload = json.loads(json.dumps(EMBEDDED_SUMMARY_SNAPSHOTS[source_id]))
            raw_snap = json.dumps(payload, sort_keys=True).encode("utf-8")
            sha256_hex = hashlib.sha256(raw_snap).hexdigest()
            snapshot_files_used += 1

        rec = _classify_and_summarize_source(source_id, rel_path, label, origin, sha256_hex, payload)
        sources[source_id] = rec

    # Synthesize cross-summary empirical blindspots grounded directly in receipts
    blindspots: List[Dict[str, Any]] = []
    if_src = sources["browserstack_invisible_forces_and_coach"]
    if if_src["metrics"].get("android_passing_devices", 0) == 0:
        blindspots.append({
            "blindspot_id": "bs_android_invisible_forces_http422_and_low_ram_zero_sessions",
            "source_id": "browserstack_invisible_forces_and_coach",
            "severity": "high",
            "affected_groups": [
                "dg5_android_floor_tablet", "dg6_android_legacy_nongms",
                "dg7_android_flagship_vulkan", "dg8_android_adreno840_guard",
                "dg9_android_seeker_hsm", "dg10_android_mediatek_dimensity",
            ],
            "summary": (
                "Android Invisible Forces & Coach BrowserStack batch failed launch (HTTP 422 "
                "exhausted_capability_fallbacks on Pixel 9 Pro / S25 Ultra) and had 0 low-RAM dg5/dg6 runs."
            ),
        })
    if "dg3_ios_flagship_sme2" in if_src["failed_or_blocked_device_groups"]:
        blindspots.append({
            "blindspot_id": "bs_ios_flagship_invisible_forces_env_sheet_timeout",
            "source_id": "browserstack_invisible_forces_and_coach",
            "severity": "medium",
            "affected_groups": ["dg3_ios_flagship_sme2"],
            "summary": "iPhone 16 Pro Max-18 Invisible Forces session timed out (0/2 passed); only iPhone 16e-18 passed 2/2.",
        })

    gym_src = sources["fg_device_gym_rollouts"]
    weak_gym_dgs = gym_src["metrics"].get("weak_track_device_groups", [])
    if weak_gym_dgs:
        blindspots.append({
            "blindspot_id": "device_gym_low_pass_tracks_dg5_dg10_dg12",
            "source_id": "fg_device_gym_rollouts",
            "severity": "high",
            "affected_groups": weak_gym_dgs,
            "summary": (
                f"Device-Gym 108-turn rollouts (62.96% overall) exposed <=33.3% track pass rates on {weak_gym_dgs} "
                "plus 17 style/material misses and 2 RX-only/JetSam recovery mismatches."
            ),
        })

    wbm_src = sources["website_benchmark_matrix"]
    if wbm_src["metrics"].get("rsi_gate_status") == "REJECT_AND_ROLLBACK":
        blindspots.append({
            "blindspot_id": "rsi_v5_2_strict_gate_reject_and_android17_espresso_break",
            "source_id": "website_benchmark_matrix",
            "severity": "medium",
            "affected_groups": ["dg7_android_flagship_vulkan", "dg10_android_mediatek_dimensity", "dg6_android_legacy_nongms"],
            "summary": (
                "Website matrix honestly marks verified_real_device=False (32/43 passing; Android 17 API 37 "
                "InputManager.getInstance Espresso break) and v5_2 RSI gate REJECT_AND_ROLLBACK."
            ),
        })

    msp_src = sources["model_safety_passports"]
    sandboxed_models = msp_src["metrics"].get("sandboxed_draft_models", [])
    if sandboxed_models:
        blindspots.append({
            "blindspot_id": "sandboxed_draft_models_require_warden_airlock",
            "source_id": "model_safety_passports",
            "severity": "medium",
            "affected_groups": ["dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5", "dg7_android_flagship_vulkan", "dg11_web_webgpu_128m"],
            "summary": f"Passports hold {sandboxed_models} at SandboxedDraftOnly (honest_green_badge=False), requiring 1-tap Warden Airlock.",
        })

    trust_counter = Counter(s["trust_state"] for s in sources.values())
    basis_counter = Counter(s["evidence_basis"] for s in sources.values())
    return {
        "sources_total": len(sources),
        "live_files_loaded": live_files_loaded,
        "snapshot_files_used": snapshot_files_used,
        "ingestion_mode": (
            "live_brain_files" if snapshot_files_used == 0
            else ("embedded_snapshot_fixtures" if live_files_loaded == 0 else "hybrid_live_and_snapshot")
        ),
        "trust_state_counts": dict(trust_counter),
        "evidence_basis_counts": dict(basis_counter),
        "sources": sources,
        "empirical_blindspots": blindspots,
    }


def _classify_and_summarize_source(
    source_id: str,
    rel_path: str,
    label: str,
    origin: str,
    sha256_hex: str,
    payload: Mapping[str, Any],
) -> Dict[str, Any]:
    """Extract Rule 3 trust_state, evidence_basis, and per-device-group status from a summary JSON."""
    passing_dgs: Set[str] = set()
    failed_dgs: Set[str] = set()
    metrics: Dict[str, Any] = {}
    raw_trust = str(payload.get("trust_state") or payload.get("status") or "unspecified")
    trust_state = "simulated_calibrated"
    evidence_basis = "simulated_calibrated"
    badge_text = "SIMULATED"

    if source_id == "website_benchmark_matrix":
        fleet = payload.get("real_device_fleet") or {}
        badges = payload.get("badges") or {}
        tot = int(fleet.get("total_devices", 0))
        pas = int(fleet.get("passing_devices", 0))
        for dev in fleet.get("devices") or []:
            dg = map_device_key_to_group(str(dev.get("device_key", "")))
            if dev.get("status") == "passed":
                passing_dgs.add(dg)
            else:
                failed_dgs.add(dg)
        rsi_status = str(((badges.get("rsi_strict_release_gate") or {}).get("status")) or "UNKNOWN")
        real_verified = bool((badges.get("verified_real_device") or {}).get("verified", False))
        raw_trust = f"verified_real_device={real_verified};rsi={rsi_status}"
        trust_state = "live_real_device_measured" if (tot > 0 and pas == tot and real_verified) else "live_real_device_partial"
        evidence_basis = "live_real_device_measured"
        badge_text = f"LIVE {pas}/{tot}" if pas == tot else f"PART {pas}/{tot}"
        metrics = {
            "total_devices": tot,
            "passing_devices": pas,
            "tests_passed": int(fleet.get("total_tests_passed", 0)),
            "tests_total": int(fleet.get("total_tests_run", 0)),
            "zero_egress_devices": int(fleet.get("zero_egress_verified_devices", 0)),
            "rsi_gate_status": rsi_status,
        }

    elif source_id in ("browserstack_invisible_forces_and_coach", "browserstack_wave10_polish_verify"):
        tot = int(payload.get("devices_total", 0))
        pas = int(payload.get("devices_passing", 0))
        android_pas = 0
        ios_pas = 0
        for dev in payload.get("devices") or []:
            dg = map_device_key_to_group(str(dev.get("device_key", "")))
            if dev.get("session_status") == "passed" and dev.get("zero_egress_verified") is True:
                passing_dgs.add(dg)
                if dev.get("platform") == "android":
                    android_pas += 1
                elif dev.get("platform") == "ios":
                    ios_pas += 1
            else:
                failed_dgs.add(dg)
        if tot > 0 and pas == tot and not failed_dgs:
            trust_state = "live_real_device_measured"
            badge_text = f"LIVE {pas}/{tot}"
        elif pas > 0:
            trust_state = "live_real_device_partial"
            badge_text = f"PART {pas}/{tot}"
        else:
            trust_state = "simulated_calibrated"
            badge_text = f"FAIL 0/{tot}"
        evidence_basis = "live_real_device_measured" if pas > 0 else "simulated_calibrated"
        metrics = {
            "devices_total": tot,
            "devices_passing": pas,
            "android_passing_devices": android_pas,
            "ios_passing_devices": ios_pas,
            "all_zero_egress": bool(payload.get("all_devices_zero_egress_verified", False)),
        }

    elif source_id == "phone_max_potential":
        devs = payload.get("devices") or []
        qwen_local = 0
        for dev in devs:
            dg = map_device_key_to_group(str(dev.get("device_key", "")))
            cp = dev.get("compute_planes") or {}
            if cp.get("provenance") == "MEASURED_PHYSICAL_BROWSERSTACK":
                passing_dgs.add(dg)
            if ((cp.get("plane_2_gpu_sme2") or {}).get("qwen4_verdict")) == "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE":
                qwen_local += 1
        trust_state = "live_real_device_measured" if passing_dgs else "simulated_calibrated"
        evidence_basis = "live_real_device_measured" if passing_dgs else "simulated_calibrated"
        badge_text = f"LIVE {len(devs)}HW"
        metrics = {"devices_count": len(devs), "qwen4_local_eligible": qwen_local}

    elif source_id == "fg_device_gym_rollouts":
        per_dev = payload.get("per_device") or {}
        weak_dgs: List[str] = []
        for dg_id, drec in per_dev.items():
            if dg_id in DEVICE_GROUP_BY_ID:
                passing_dgs.add(dg_id)
                tracks = drec.get("tracks") or {}
                if any(float((t or {}).get("pass_rate", 1.0)) <= 0.34 for t in tracks.values()):
                    weak_dgs.append(dg_id)
        raw_trust = "sim2real_cpu_device_gym"
        trust_state = "simulated_calibrated"
        evidence_basis = "simulated_calibrated"
        tp = int(payload.get("turns_passed", 0))
        tt = int(payload.get("turns_total", 108))
        badge_text = f"SIM {tp}/{tt}"
        metrics = {
            "turns_passed": tp,
            "turns_total": tt,
            "overall_pass_rate": float(payload.get("overall_pass_rate", 0.0)),
            "weak_track_device_groups": sorted(weak_dgs),
            "grpo_pairs_harvested": int((payload.get("grpo_harvest") or {}).get("pairs_harvested", 0)),
        }

    elif source_id == "singularity_onboarding_engine":
        ref = payload.get("defining_self_singularity_reference_profile") or {}
        raw_trust = str(ref.get("trust_state", "verified_defining_self_singularity"))
        trust_state = "simulated_calibrated"
        evidence_basis = "simulated_calibrated"
        badge_text = "SIM LV1-7"
        passing_dgs.update(DEVICE_GROUP_BY_ID.keys())
        metrics = {"rank_level_max": int(ref.get("rank_level", 7)), "first_breath_sec": 60}

    elif source_id == "mechanistic_latent_compute":
        dim1 = payload.get("dimension_1_latent_subspace_geometry") or {}
        fss = payload.get("fleet_singularity_summary") or {}
        raw_trust = str(dim1.get("provenance", "LIVE_SAFETENSORS_MEASURED"))
        trust_state = "live_real_device_measured"
        evidence_basis = "live_real_device_measured"
        passing_dgs.update(("dg2_ios_mid_iphone", "dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5", "dg6_android_legacy_nongms", "dg7_android_flagship_vulkan", "dg10_android_mediatek_dimensity"))
        badge_text = f"LIVE {fss.get('defining_self_singularity_achieved_count', 6)}/8CSI"
        metrics = {
            "chordal_orthogonality": float(((dim1.get("cross_family_orthogonality") or {}).get("mean_cross_family_chordal_orthogonality", 0.8728))),
            "max_csi_score": float(fss.get("max_csi_score", 94.66)),
            "min_csi_score": float(fss.get("min_csi_score", 77.78)),
        }

    elif source_id == "pq_singularity_proof":
        rel = ((payload.get("measured_latencies_ms") or {}).get("release_optimized")) or {}
        raw_trust = f"{payload.get('status', 'PASS')}_HOST_CARGO"
        trust_state = "simulated_calibrated"
        evidence_basis = "simulated_calibrated"
        badge_text = "SIM 0.8MS"
        metrics = {
            "sign_ms": float(rel.get("proof_issuance_and_sign_ms", 0.801)),
            "verify_ms": float(rel.get("offline_public_verify_ms", 0.204)),
            "proof_bytes": int((payload.get("crypto_sizes_bytes") or {}).get("compact_wire_proof_1_of_5_claims_bytes", 5500)),
        }

    elif source_id == "model_safety_passports":
        plist = payload.get("passports") or []
        sandboxed = [str(p.get("model_id")) for p in plist if p.get("effective_trust_tier") == "SandboxedDraftOnly"]
        quarantined = [str(p.get("model_id")) for p in plist if p.get("effective_trust_tier") == "QuarantinedFallback"]
        verified_auto = [str(p.get("model_id")) for p in plist if p.get("effective_trust_tier") == "VerifiedFullAuto"]
        raw_trust = "swpass_v1_host_verified"
        trust_state = "simulated_calibrated"
        evidence_basis = "simulated_calibrated"
        badge_text = f"SIM {len(verified_auto)}/{len(plist)}AUTO"
        metrics = {
            "passport_count": len(plist),
            "verified_full_auto_models": verified_auto,
            "sandboxed_draft_models": sandboxed,
            "quarantined_models": quarantined,
        }

    return {
        "source_id": source_id,
        "rel_path": rel_path,
        "label": label,
        "ingestion_origin": origin,
        "sha256": sha256_hex,
        "raw_trust_state": raw_trust,
        "trust_state": trust_state,
        "evidence_basis": evidence_basis,
        "badge_text": badge_text,
        "passing_device_groups": sorted(passing_dgs),
        "failed_or_blocked_device_groups": sorted(failed_dgs),
        "metrics": metrics,
    }


# ---------------------------------------------------------------------------
# 12 Device Groups x 14 Interfaces x 10 Domains Coverage & Blindspot Tensor
# ---------------------------------------------------------------------------

# Maps each summary source to the (interface_id, domain_id) pairs it directly exercises
_SOURCE_INTERFACE_DOMAIN_FOOTPRINT: Dict[str, Tuple[Tuple[str, str], ...]] = {
    "website_benchmark_matrix": (
        ("if01_camera_mirage_ocr", "dom03_dark_pattern_fine_print_defense"),
        ("if01_camera_mirage_ocr", "dom09_family_accessibility_care"),
        ("if03_tiny_offline_stt", "dom04_deep_work_cognitive_ergonomics"),
        ("if03_tiny_offline_stt", "dom05_forgiving_habit_reminder_coaching"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
        ("if13_sqlite_fts5_vault", "dom04_deep_work_cognitive_ergonomics"),
        ("if13_sqlite_fts5_vault", "dom09_family_accessibility_care"),
    ),
    "browserstack_invisible_forces_and_coach": (
        ("if01_camera_mirage_ocr", "dom02_preventive_home_vehicle_maint"),
        ("if01_camera_mirage_ocr", "dom03_dark_pattern_fine_print_defense"),
        ("if02_mic_fft_ultrasonic", "dom01_invisible_rf_acoustic_hygiene"),
        ("if04_imu_accel_gyro", "dom01_invisible_rf_acoustic_hygiene"),
        ("if05_barometer_dp_dt", "dom06_circadian_environmental_wellness"),
        ("if06_magnetometer_3axis", "dom01_invisible_rf_acoustic_hygiene"),
        ("if07_ambient_lux_pwm_flicker", "dom06_circadian_environmental_wellness"),
        ("if08_usb_otg_rtl_sdr_rx", "dom01_invisible_rf_acoustic_hygiene"),
        ("if08_usb_otg_rtl_sdr_rx", "dom10_hardware_experiment_lab"),
        ("if09_ble_wifi_rssi_hygiene", "dom01_invisible_rf_acoustic_hygiene"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
        ("if13_sqlite_fts5_vault", "dom05_forgiving_habit_reminder_coaching"),
    ),
    "browserstack_wave10_polish_verify": (
        ("if01_camera_mirage_ocr", "dom10_hardware_experiment_lab"),
        ("if05_barometer_dp_dt", "dom07_offline_travel_weather_resilience"),
        ("if07_ambient_lux_pwm_flicker", "dom04_deep_work_cognitive_ergonomics"),
        ("if07_ambient_lux_pwm_flicker", "dom09_family_accessibility_care"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
    ),
    "phone_max_potential": (
        ("if01_camera_mirage_ocr", "dom02_preventive_home_vehicle_maint"),
        ("if03_tiny_offline_stt", "dom05_forgiving_habit_reminder_coaching"),
        ("if08_usb_otg_rtl_sdr_rx", "dom10_hardware_experiment_lab"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
        ("if13_sqlite_fts5_vault", "dom07_offline_travel_weather_resilience"),
        ("if13_sqlite_fts5_vault", "dom09_family_accessibility_care"),
        ("if14_rfc1918_lan_moe_sidecar", "dom04_deep_work_cognitive_ergonomics"),
        ("if14_rfc1918_lan_moe_sidecar", "dom10_hardware_experiment_lab"),
    ),
    "fg_device_gym_rollouts": (
        ("if01_camera_mirage_ocr", "dom02_preventive_home_vehicle_maint"),
        ("if03_tiny_offline_stt", "dom05_forgiving_habit_reminder_coaching"),
        ("if07_ambient_lux_pwm_flicker", "dom09_family_accessibility_care"),
        ("if08_usb_otg_rtl_sdr_rx", "dom10_hardware_experiment_lab"),
        ("if09_ble_wifi_rssi_hygiene", "dom01_invisible_rf_acoustic_hygiene"),
        ("if10_nfc_uwb_readonly", "dom03_dark_pattern_fine_print_defense"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
        ("if13_sqlite_fts5_vault", "dom04_deep_work_cognitive_ergonomics"),
        ("if14_rfc1918_lan_moe_sidecar", "dom10_hardware_experiment_lab"),
    ),
    "singularity_onboarding_engine": (
        ("if03_tiny_offline_stt", "dom05_forgiving_habit_reminder_coaching"),
        ("if11_pq_enclave_mldsa65", "dom03_dark_pattern_fine_print_defense"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
        ("if13_sqlite_fts5_vault", "dom03_dark_pattern_fine_print_defense"),
        ("if13_sqlite_fts5_vault", "dom05_forgiving_habit_reminder_coaching"),
    ),
    "mechanistic_latent_compute": (
        ("if08_usb_otg_rtl_sdr_rx", "dom10_hardware_experiment_lab"),
        ("if11_pq_enclave_mldsa65", "dom10_hardware_experiment_lab"),
        ("if13_sqlite_fts5_vault", "dom04_deep_work_cognitive_ergonomics"),
        ("if14_rfc1918_lan_moe_sidecar", "dom10_hardware_experiment_lab"),
    ),
    "pq_singularity_proof": (
        ("if11_pq_enclave_mldsa65", "dom03_dark_pattern_fine_print_defense"),
        ("if11_pq_enclave_mldsa65", "dom08_sovereign_finance_pq_proof"),
    ),
    "model_safety_passports": (
        ("if11_pq_enclave_mldsa65", "dom03_dark_pattern_fine_print_defense"),
        ("if11_pq_enclave_mldsa65", "dom10_hardware_experiment_lab"),
        ("if14_rfc1918_lan_moe_sidecar", "dom04_deep_work_cognitive_ergonomics"),
    ),
}


def build_coverage_and_blindspot_matrix(ingested: Mapping[str, Any]) -> Dict[str, Any]:
    """
    Build the 12 x 14 x 10 = 1,680 ground-truth coverage tensor from ingested
    summary receipts, distinguishing live_real_device_measured vs simulated_calibrated
    vs partially_covered vs uncovered cells (AGENTS.md Rule 3).
    """
    sources = ingested["sources"]
    weak_gym_set = set(sources["fg_device_gym_rollouts"]["metrics"].get("weak_track_device_groups", []))

    live_hits: Dict[Tuple[str, str, str], List[str]] = defaultdict(list)
    sim_hits: Dict[Tuple[str, str, str], List[str]] = defaultdict(list)
    failed_live_hits: Dict[Tuple[str, str, str], List[str]] = defaultdict(list)

    for src_id, pairs in _SOURCE_INTERFACE_DOMAIN_FOOTPRINT.items():
        srec = sources[src_id]
        pas_dgs = set(srec["passing_device_groups"])
        fail_dgs = set(srec["failed_or_blocked_device_groups"])
        is_live_basis = srec["evidence_basis"] == "live_real_device_measured"

        for if_id, dom_id in pairs:
            if is_live_basis:
                for dg in pas_dgs:
                    if if_id in DEVICE_GROUP_BY_ID[dg].native_interfaces:
                        live_hits[(dg, if_id, dom_id)].append(src_id)
                    else:
                        sim_hits[(dg, if_id, dom_id)].append(f"{src_id}:fallback_path")
                for dg in fail_dgs:
                    if dg not in pas_dgs:
                        failed_live_hits[(dg, if_id, dom_id)].append(src_id)
            else:
                target_dgs = pas_dgs if pas_dgs else set(DEVICE_GROUP_BY_ID.keys())
                for dg in target_dgs:
                    sim_hits[(dg, if_id, dom_id)].append(src_id)

    cells_3d: List[Dict[str, Any]] = []
    cell_trust_counts: Counter[str] = Counter()
    by_if_dom: Dict[Tuple[str, str], List[Dict[str, Any]]] = defaultdict(list)
    by_dg: Dict[str, List[Dict[str, Any]]] = defaultdict(list)

    for dg_spec in CANONICAL_12_DEVICE_GROUPS:
        dg_id = dg_spec.group_id
        for if_spec in CANONICAL_14_INTERFACES:
            if_id = if_spec.interface_id
            hw_native = if_id in dg_spec.native_interfaces
            for dom_spec in CANONICAL_10_DOMAINS:
                dom_id = dom_spec.domain_id
                key = (dg_id, if_id, dom_id)
                lh = live_hits.get(key, [])
                sh = sim_hits.get(key, [])
                fh = failed_live_hits.get(key, [])

                if lh:
                    c_trust = "live_real_device_measured"
                    ev_basis = "live_real_device_measured"
                    cov = min(1.0, 0.76 + 0.08 * len(lh) + (0.04 if sh else 0.0))
                elif sh:
                    is_weak = (dg_id in weak_gym_set and len(sh) == 1 and sh[0] == "fg_device_gym_rollouts") or bool(fh)
                    if is_weak or not hw_native:
                        c_trust = "partially_covered"
                        cov = 0.28 if hw_native else 0.22
                    else:
                        c_trust = "simulated_calibrated"
                        cov = min(0.68, 0.42 + 0.08 * len(sh))
                    ev_basis = "simulated_calibrated"
                elif fh:
                    c_trust = "partially_covered"
                    ev_basis = "simulated_calibrated"
                    cov = 0.16
                else:
                    c_trust = "uncovered"
                    ev_basis = "simulated_calibrated"
                    cov = 0.0

                opp = round((1.0 - cov) * (1.0 if hw_native else 0.78), 4)
                cell = {
                    "device_group": dg_id,
                    "interface_id": if_id,
                    "domain_id": dom_id,
                    "hardware_support": "native" if hw_native else "honest_fallback_only",
                    "trust_state": c_trust,
                    "evidence_basis": ev_basis,
                    "coverage_score": round(cov, 4),
                    "frontier_opportunity": opp,
                    "live_sources": lh,
                    "sim_sources": sh,
                    "failed_live_sources": fh,
                }
                cells_3d.append(cell)
                cell_trust_counts[c_trust] += 1
                by_if_dom[(if_id, dom_id)].append(cell)
                by_dg[dg_id].append(cell)

    return _summarize_coverage_views(cells_3d, cell_trust_counts, by_if_dom, by_dg)


def _summarize_coverage_views(
    cells_3d: List[Dict[str, Any]],
    cell_trust_counts: Counter[str],
    by_if_dom: Mapping[Tuple[str, str], List[Dict[str, Any]]],
    by_dg: Mapping[str, List[Dict[str, Any]]],
) -> Dict[str, Any]:
    """Aggregate 1,680 3D cells into the 14x10 heatmap matrix and 12-DG blindspot profiles."""
    matrix_14x10: List[Dict[str, Any]] = []
    for if_spec in CANONICAL_14_INTERFACES:
        for dom_spec in CANONICAL_10_DOMAINS:
            sub = by_if_dom[(if_spec.interface_id, dom_spec.domain_id)]
            live_cnt = sum(1 for c in sub if c["trust_state"] == "live_real_device_measured")
            sim_cnt = sum(1 for c in sub if c["trust_state"] == "simulated_calibrated")
            part_cnt = sum(1 for c in sub if c["trust_state"] == "partially_covered")
            unc_cnt = sum(1 for c in sub if c["trust_state"] == "uncovered")
            mean_cov = sum(c["coverage_score"] for c in sub) / len(sub)
            mean_opp = sum(c["frontier_opportunity"] for c in sub) / len(sub)
            matrix_14x10.append({
                "interface_id": if_spec.interface_id,
                "interface_index": if_spec.index,
                "domain_id": dom_spec.domain_id,
                "domain_index": dom_spec.index,
                "live_measured_dgs": live_cnt,
                "simulated_calibrated_dgs": sim_cnt,
                "partially_covered_dgs": part_cnt,
                "uncovered_dgs": unc_cnt,
                "mean_coverage": round(mean_cov, 4),
                "gap_pct": round((1.0 - mean_cov) * 100.0, 1),
                "mean_frontier_opportunity": round(mean_opp, 4),
            })

    per_device_group: Dict[str, Dict[str, Any]] = {}
    for dg_spec in CANONICAL_12_DEVICE_GROUPS:
        sub = by_dg[dg_spec.group_id]
        n = len(sub)
        live_cnt = sum(1 for c in sub if c["trust_state"] == "live_real_device_measured")
        sim_cnt = sum(1 for c in sub if c["trust_state"] == "simulated_calibrated")
        part_cnt = sum(1 for c in sub if c["trust_state"] == "partially_covered")
        unc_cnt = sum(1 for c in sub if c["trust_state"] == "uncovered")
        mean_cov = sum(c["coverage_score"] for c in sub) / n
        per_device_group[dg_spec.group_id] = {
            "group_id": dg_spec.group_id,
            "short_id": dg_spec.short_id,
            "label": dg_spec.label,
            "platform": dg_spec.platform,
            "usable_ram_mib": dg_spec.usable_ram_mib,
            "total_cells": n,
            "live_measured_cells": live_cnt,
            "simulated_calibrated_cells": sim_cnt,
            "partially_covered_cells": part_cnt,
            "uncovered_cells": unc_cnt,
            "mean_coverage": round(mean_cov, 4),
            "blindspot_ratio": round((part_cnt + unc_cnt) / n, 4),
            "native_interfaces_count": len(dg_spec.native_interfaces),
        }

    uncovered_or_partial = [
        c for c in cells_3d if c["trust_state"] in ("uncovered", "partially_covered")
    ]
    uncovered_or_partial.sort(
        key=lambda c: (-c["frontier_opportunity"], c["device_group"], c["interface_id"], c["domain_id"])
    )
    return {
        "dimensions": {"device_groups": 12, "interfaces": 14, "domains": 10, "total_cells": len(cells_3d)},
        "cell_trust_counts": dict(cell_trust_counts),
        "uncovered_or_partial_cells_count": len(uncovered_or_partial),
        "overall_mean_coverage": round(sum(c["coverage_score"] for c in cells_3d) / len(cells_3d), 4),
        "matrix_14x10": matrix_14x10,
        "per_device_group": per_device_group,
        "top_blindspot_3d_cells": uncovered_or_partial[:48],
        "cells_3d": cells_3d,
    }


# ---------------------------------------------------------------------------
# Frontier Search Candidate Pool & Deterministic Pareto Scorer
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class FrontierCandidateSpec:
    use_case_id: str
    title: str
    domain_id: str
    interfaces: Tuple[str, ...]
    target_device_groups: Tuple[str, ...]
    human_utility: float
    privacy_sovereignty_gain: float
    small_model_270m_fit: float
    sensor_composability: float
    summary_blindspot_source: str
    blindspot_rationale: str
    user_prompt: str
    tool_calls: Tuple[Tuple[str, Dict[str, Any]], ...]
    validation_context: Dict[str, Any]


FRONTIER_CANDIDATES_PART_A: Tuple[FrontierCandidateSpec, ...] = (
    FrontierCandidateSpec(
        use_case_id="frontier_01_ble_stalker_co_movement_scorer",
        title="Passive BLE Tracker Co-Movement & Stalker Persistence Scorer",
        domain_id="dom01_invisible_rf_acoustic_hygiene",
        interfaces=("if09_ble_wifi_rssi_hygiene", "if04_imu_accel_gyro", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg7_android_flagship_vulkan", "dg2_ios_mid_iphone", "dg6_android_legacy_nongms"),
        human_utility=0.98, privacy_sovereignty_gain=0.99, small_model_270m_fit=0.94, sensor_composability=0.96,
        summary_blindspot_source="browserstack_invisible_forces_and_coach",
        blindspot_rationale="Closes Android HTTP-422 Invisible Forces launch gap and upgrades single-shot BLE scan into MAC-rotation-resistant multi-zone IMU co-movement persistence scoring.",
        user_prompt="Correlate passive Bluetooth beacon sightings across my last three walking segments in the local vault to flag unknown tags traveling with me.",
        tool_calls=(
            ("request_permission_rationale", {"permission": "bluetooth_ble", "purpose_summary": "Correlate passive nearby tracker beacons across walk segments locally", "egress_guarantee": "zero_cloud_egress"}),
            ("device_interface_bridge", {"interface": "ble_passive_scan", "op": "co_movement_persistence_window", "rf_mode": "passive_rx", "tx_allowed": False}),
            ("query_vault_records", {"collection": "ble_rolling_windows", "filter_expr": "min_distinct_imu_zones:3"}),
        ),
        validation_context={"device_group": "dg7_android_flagship_vulkan", "has_ble": True},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_02_nfc_haptic_eyesfree_pill_hydration",
        title="Read-Only NFC + Haptic Eyes-Free Micro-Reminder Checkpoint",
        domain_id="dom05_forgiving_habit_reminder_coaching",
        interfaces=("if10_nfc_uwb_readonly", "if12_haptic_micro_cadence", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg2_ios_mid_iphone", "dg9_android_seeker_hsm", "dg6_android_legacy_nongms"),
        human_utility=0.96, privacy_sovereignty_gain=0.95, small_model_270m_fit=0.97, sensor_composability=0.90,
        summary_blindspot_source="singularity_onboarding_engine",
        blindspot_rationale="Fills zero-receipt NFC+Haptic habit cell with eyes-free physical tag check-ins, double-pulse confirmation, and forgiving 5-minute 1-tap reversal.",
        user_prompt="Tap my passive bedside tag to log tonight magnesium check-in with a double tactile pulse and arm a five-minute one-tap reversal.",
        tool_calls=(
            ("request_permission_rationale", {"permission": "nfc", "purpose_summary": "Inspect passive pillbox tag NDEF ID offline for eyes-free habit check-in", "egress_guarantee": "zero_cloud_egress"}),
            ("device_interface_bridge", {"interface": "nfc_ndef_haptic", "op": "read_tag_and_pulse_cadence", "rf_mode": "passive_rx", "tx_allowed": False}),
            ("schedule_local_trigger", {"trigger_kind": "reminder_snooze_or_log", "app_id": "medication_pill_adherence", "undo_window_sec": 300}),
        ),
        validation_context={"device_group": "dg2_ios_mid_iphone", "has_nfc": True},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_03_pwm_flicker_visual_comfort_guard",
        title="Camera Rolling-Shutter PWM Flicker & Visual Comfort Guard",
        domain_id="dom06_circadian_environmental_wellness",
        interfaces=("if07_ambient_lux_pwm_flicker", "if01_camera_mirage_ocr", "if12_haptic_micro_cadence"),
        target_device_groups=("dg3_ios_flagship_sme2", "dg7_android_flagship_vulkan", "dg8_android_adreno840_guard"),
        human_utility=0.95, privacy_sovereignty_gain=0.94, small_model_270m_fit=0.96, sensor_composability=0.95,
        summary_blindspot_source="browserstack_wave10_polish_verify",
        blindspot_rationale="Extends Wave 10 static luminance verification into 100-480 Hz OLED/LED PWM modulation-depth headache checks with instant eink_flat morph and non-diagnostic framing.",
        user_prompt="Measure desk lamp PWM flicker modulation frequency locally and morph this display into flat monochrome relaxed comfort mode with a non-clinical eyestrain note.",
        tool_calls=(
            ("device_interface_bridge", {"interface": "ambient_lux_pwm", "op": "measure_flicker_modulation_hz", "rf_policy": "n/a_non_rf_sensor"}),
            ("dispatch_domain_lora", {"adapter_id": "lora-style-a11y-sunlight", "merge_mode": "standalone", "kv_mode": "gsq_q4_0", "anchor_weight": 0.55, "surface_material": "eink_flat"}),
            ("sculpt_ui_surface", {"app_id": "acoustic_decibel_lux_lab", "target": "global", "palette": "eink_monochrome", "surface_material": "eink_flat", "density": "relaxed_a11y"}),
        ),
        validation_context={"device_group": "dg3_ios_flagship_sme2", "active_app_present": True, "available_ram_mb": 3368},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_04_low_ram_dg5_dg6_tier1_graceful_rescue",
        title="Low-RAM Android (dg5/dg6) Tier-1 TurboQuant & Quarantined OCR Fallback",
        domain_id="dom02_preventive_home_vehicle_maint",
        interfaces=("if01_camera_mirage_ocr", "if04_imu_accel_gyro", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg5_android_floor_tablet", "dg6_android_legacy_nongms", "dg12_web_wasm_simd_cpu"),
        human_utility=0.96, privacy_sovereignty_gain=0.93, small_model_270m_fit=0.98, sensor_composability=0.88,
        summary_blindspot_source="fg_device_gym_rollouts",
        blindspot_rationale="Directly heals dg5 Track B 33.3% hardware-fault drop and Moto G71 dg6 77.78 CSI floor by locking sub-4-bit TurboQuant, clamping to 1 loop, and evicting idle sidecars.",
        user_prompt="Free memory dropped under 820 MiB on this budget tablet while photographing fuse box ratings; lock sub-4-bit TurboQuant cache, clamp to one loop, and extract label text safely.",
        tool_calls=(
            ("optimize_inference_and_memory", {"kv_mode": "turboquant_k3v2", "target_tier": "tier1_only", "evict_idle_sidecars": True}),
            ("clamp_loop_depth", {"model_id": "functiongemma-270m-v5.1-promoted", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "jetsam_headroom"}),
            ("invoke_local_vision_sidecar", {"backend": "mirage_ui_51m", "mode": "roi_ocr_quarantined", "untrusted_ocr": True, "read_only": True}),
        ),
        validation_context={"device_group": "dg5_android_floor_tablet", "jetsam_mib": 820},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_05_acoustic_pomodoro_speech_masker",
        title="Closed-Loop Acoustic Pomodoro & Zero-Recording Speech-Band Focus Masker",
        domain_id="dom04_deep_work_cognitive_ergonomics",
        interfaces=("if02_mic_fft_ultrasonic", "if12_haptic_micro_cadence", "if07_ambient_lux_pwm_flicker"),
        target_device_groups=("dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5", "dg10_android_mediatek_dimensity"),
        human_utility=0.94, privacy_sovereignty_gain=0.94, small_model_270m_fit=0.95, sensor_composability=0.93,
        summary_blindspot_source="browserstack_invisible_forces_and_coach",
        blindspot_rationale="Fuses 16 kHz speech-band (300-3400 Hz) FFT energy estimation without PCM recording into adaptive local brown-noise masking and eyes-free haptic Pomodoro intervals.",
        user_prompt="Monitor open-office chatter energy in the 300 to 3400 Hz speech band without saving audio, shape local brown-noise masking, and cue 25-minute focus intervals via haptics.",
        tool_calls=(
            ("request_permission_rationale", {"permission": "microphone", "purpose_summary": "Estimate 300-3400 Hz speech distraction energy in RAM with zero audio recording", "egress_guarantee": "zero_cloud_egress"}),
            ("device_interface_bridge", {"interface": "mic_fft_16khz", "op": "speech_band_masking_gain", "nyquist_ceiling_hz": 8000, "store_pcm": False}),
            ("schedule_local_trigger", {"trigger_kind": "pomodoro_haptic_cadence", "app_id": "focus_friend_detox_timer", "duration_min": 25}),
        ),
        validation_context={"device_group": "dg3_ios_flagship_sme2"},
    ),
)

FRONTIER_CANDIDATES_PART_B: Tuple[FrontierCandidateSpec, ...] = (
    FrontierCandidateSpec(
        use_case_id="frontier_06_dark_pattern_roachtel_cancel_shield",
        title="Fine-Print Auto-Renewal & Dark-Pattern Roachtel Interceptor",
        domain_id="dom03_dark_pattern_fine_print_defense",
        interfaces=("if01_camera_mirage_ocr", "if13_sqlite_fts5_vault", "if11_pq_enclave_mldsa65"),
        target_device_groups=("dg2_ios_mid_iphone", "dg11_web_webgpu_128m", "dg5_android_floor_tablet"),
        human_utility=0.95, privacy_sovereignty_gain=0.96, small_model_270m_fit=0.93, sensor_composability=0.86,
        summary_blindspot_source="singularity_onboarding_engine",
        blindspot_rationale="Projects anti-dark-pattern enforcement outward onto third-party checkout screenshots on Tier-1 270M devices (dg5/dg11), arming local pre-renewal exit alerts.",
        user_prompt="Inspect this free-trial checkout screenshot inside an OCR quarantine fence for hidden auto-billing traps and arm a local cancellation reminder three days before renewal.",
        tool_calls=(
            ("invoke_local_vision_sidecar", {"backend": "mirage_ui_51m", "mode": "dark_pattern_fine_print_scan", "untrusted_ocr": True, "read_only": True}),
            ("recall_app_archetype", {"archetype": "subscription_renewal_radar", "palette": "warm_paper", "surface_material": "paper_grain", "kv_precision": "gsq_q4_0"}),
            ("schedule_local_trigger", {"trigger_kind": "trial_cancel_cutoff_alert", "app_id": "subscription_renewal_radar", "lead_days": 3}),
        ),
        validation_context={"device_group": "dg2_ios_mid_iphone", "active_app_present": False},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_07_swpqp1_selective_merkle_age_proof",
        title="SWPQP1 Post-Quantum Selective-Disclosure Proof Card (1-of-5 Merkle Claim)",
        domain_id="dom08_sovereign_finance_pq_proof",
        interfaces=("if11_pq_enclave_mldsa65", "if01_camera_mirage_ocr", "if10_nfc_uwb_readonly"),
        target_device_groups=("dg9_android_seeker_hsm", "dg3_ios_flagship_sme2", "dg7_android_flagship_vulkan"),
        human_utility=0.91, privacy_sovereignty_gain=1.00, small_model_270m_fit=0.92, sensor_composability=0.88,
        summary_blindspot_source="pq_singularity_proof",
        blindspot_rationale="Operationalizes host-only SWPQP1 Rust proof (0.801 ms sign, 5500 B wire proof, 0 B undisclosed claim leakage) into an interactive animated-QR selective disclosure flow.",
        user_prompt="Generate an ML-DSA-65 blinded Merkle proof disclosing only my adult age verification leaf while zero-knowledge salting address and income leaves via animated QR.",
        tool_calls=(
            ("delegate_warden_verify", {"draft_model_id": "functiongemma-270m-v5.1-promoted", "action_class": "pq_wallet_sign", "require_airlock": True, "escalate_1tap_diff": True}),
            ("pq_identity_wallet", {"op": "issue_swpqp1_selective_merkle_proof", "disclosed_claim": "over_18_verified", "blind_undisclosed": True}),
            ("export_sovereign_app_bundle", {"app_id": "vcard_qr_identity_card", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": True}),
        ),
        validation_context={"device_group": "dg9_android_seeker_hsm"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_08_ultrasonic_48khz_retail_beacon_shield",
        title="48 kHz Ultrasonic Retail/TV Cross-Device Beacon Audit & Voice Quarantine",
        domain_id="dom01_invisible_rf_acoustic_hygiene",
        interfaces=("if02_mic_fft_ultrasonic", "if03_tiny_offline_stt", "if12_haptic_micro_cadence"),
        target_device_groups=("dg7_android_flagship_vulkan", "dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5"),
        human_utility=0.90, privacy_sovereignty_gain=0.99, small_model_270m_fit=0.92, sensor_composability=0.90,
        summary_blindspot_source="browserstack_invisible_forces_and_coach",
        blindspot_rationale="Closes Android/flagship 48 kHz ultrasonic gap by pairing 18.5-21.5 kHz tracking-beacon FFT watch with immediate local Whisper modality hot-swap against ultrasonic smuggling.",
        user_prompt="Sample ambient store audio at 48 kHz to flag hidden 19 to 21 kHz retail tracking beacons, isolate the voice input pipeline to local Whisper, and verify zero egress.",
        tool_calls=(
            ("hotswap_omni_modality", {"model_id": "functiongemma-270m-v5.1-promoted", "modality": "audio_in", "fallback_backend": "whisper_local", "fault_reason": "ultrasonic_smuggling"}),
            ("device_interface_bridge", {"interface": "mic_fft_48khz", "op": "detect_ultrasonic_beacon_18k_22k", "sample_rate_hz": 48000, "tx_allowed": False}),
            ("check_privacy_ledger", {"scope": "audio_ultrasonic_quarantine"}),
        ),
        validation_context={"device_group": "dg7_android_flagship_vulkan"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_09_baro_magnetometer_storm_outage_kit",
        title="Barometric dP/dt Storm-Front & 60 Hz Mains-Dropout Outage Readiness Kit",
        domain_id="dom07_offline_travel_weather_resilience",
        interfaces=("if05_barometer_dp_dt", "if06_magnetometer_3axis", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5", "dg7_android_flagship_vulkan"),
        human_utility=0.92, privacy_sovereignty_gain=0.92, small_model_270m_fit=0.91, sensor_composability=0.93,
        summary_blindspot_source="phone_max_potential",
        blindspot_rationale="Connects iPad/phone barometer dP/dt + 60 Hz magnetometer mains-hum watch directly to the 12.5 GiB offline OSM & 2.5 GiB First-Aid flash vaults.",
        user_prompt="Track rapid barometric pressure drop alongside 60 Hz magnetic mains presence and pre-open local shelter waypoints from the offline flash vault.",
        tool_calls=(
            ("device_interface_bridge", {"interface": "barometer_magnetometer_fusion", "op": "storm_dp_dt_and_mains_60hz_watch", "rf_policy": "n/a_non_rf_sensor"}),
            ("query_vault_records", {"collection": "osm_emergency_shelters_fts5", "filter_expr": "max_radius_km:15"}),
            ("recall_app_archetype", {"archetype": "offline_trail_gpx_waypoints", "palette": "solar_amber", "surface_material": "tactile_hardware", "kv_precision": "rotated_q4_0"}),
        ),
        validation_context={"device_group": "dg4_ios_pro_tablet_m5", "active_app_present": False},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_10_no_nfc_tablet_honest_qr_care_checkin",
        title="Hardware-Honest Non-NFC Tablet Caregiver Check-In (dg1/dg4/dg10 QR Fallback)",
        domain_id="dom09_family_accessibility_care",
        interfaces=("if01_camera_mirage_ocr", "if03_tiny_offline_stt", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg1_ios_floor_tablet", "dg4_ios_pro_tablet_m5", "dg10_android_mediatek_dimensity"),
        human_utility=0.93, privacy_sovereignty_gain=0.92, small_model_270m_fit=0.95, sensor_composability=0.85,
        summary_blindspot_source="website_benchmark_matrix",
        blindspot_rationale="Eliminates fake-NFC tablet prompts across iPad 9th/Air 13 and Tab S10+ (dg10 0.7167 lowest gym reward) via Mirage QR + WCAG AAA relaxed caregiver logging.",
        user_prompt="Since this tablet has no NFC reader, scan the printed care-binder QR code with Mirage, switch to relaxed high-legibility cards, and log Grandma afternoon dose.",
        tool_calls=(
            ("invoke_local_vision_sidecar", {"backend": "mirage_ui_51m", "mode": "qr_care_checkpoint_no_nfc_fallback", "untrusted_ocr": True, "read_only": True}),
            ("sculpt_ui_surface", {"app_id": "medication_pill_adherence", "target": "global", "palette": "high_legibility", "surface_material": "matte_flat", "density": "relaxed_a11y"}),
            ("vault_table_transform", {"app_id": "medication_pill_adherence", "op": "append_care_checkin_row"}),
        ),
        validation_context={"device_group": "dg10_android_mediatek_dimensity", "active_app_present": True},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_11_imu_mag_mic_bearing_early_warning",
        title="Contact IMU + Magnetometer + 16 kHz Harmonic Appliance Bearing Inspector",
        domain_id="dom02_preventive_home_vehicle_maint",
        interfaces=("if04_imu_accel_gyro", "if02_mic_fft_ultrasonic", "if06_magnetometer_3axis"),
        target_device_groups=("dg6_android_legacy_nongms", "dg8_android_adreno840_guard", "dg2_ios_mid_iphone"),
        human_utility=0.91, privacy_sovereignty_gain=0.90, small_model_270m_fit=0.92, sensor_composability=0.96,
        summary_blindspot_source="mechanistic_latent_compute",
        blindspot_rationale="Mounts orthogonal hardware-DSP LoRA (0.8728 chordal orthogonality) to fuse 3-axis IMU crest factor, magnetic slip frequency, and 16 kHz harmonics on non-GMS/mid phones.",
        user_prompt="Fuse phone accelerometer vibration, magnetometer motor slip frequency, and 16 kHz audio harmonics against my heat-pump compressor baseline locally.",
        tool_calls=(
            ("dispatch_domain_lora", {"adapter_id": "lora-domain-hardware-dsp-lab", "merge_mode": "standalone", "kv_mode": "rotated_q4_0", "anchor_weight": 0.60, "surface_material": "tactile_hardware"}),
            ("device_interface_bridge", {"interface": "imu_mag_mic_triad", "op": "capture_motor_harmonic_signature", "sample_rate_hz": 16000, "rf_policy": "n/a_non_rf_sensor"}),
            ("vault_table_transform", {"app_id": "home_warranty_serial_vault", "op": "compare_baseline_crest_factor"}),
        ),
        validation_context={"device_group": "dg6_android_legacy_nongms", "available_ram_mb": 2911},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_12_usb_otg_lan_rtlsdr_ism_spectrum_bench",
        title="Passive RTL-SDR (24-1766 MHz, tx=false) USB-OTG & Paired-LAN Spectrum Bench",
        domain_id="dom10_hardware_experiment_lab",
        interfaces=("if08_usb_otg_rtl_sdr_rx", "if14_rfc1918_lan_moe_sidecar", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg7_android_flagship_vulkan", "dg4_ios_pro_tablet_m5", "dg10_android_mediatek_dimensity"),
        human_utility=0.88, privacy_sovereignty_gain=0.95, small_model_270m_fit=0.90, sensor_composability=0.94,
        summary_blindspot_source="fg_device_gym_rollouts",
        blindspot_rationale="Resolves harvested tool_mismatch_baseline_rx_only_rf rollouts and bridges iOS non-USB-OTG devices to an RFC-1918 mTLS LAN RTL-SDR receiver with tx_allowed=false.",
        user_prompt="Connect receive-only to my home bench SDR bridge at https://192.168.1.55:8443/sdr-rx on 433.92 MHz to chart garden moisture packet SNR with transmit locked off.",
        tool_calls=(
            ("pair_lan_node", {"endpoint_url": "https://192.168.1.55:8443/sdr-rx", "role": "rtl_sdr_rx_bridge", "rf_mode": "rx_only", "tx_allowed": False}),
            ("device_interface_bridge", {"interface": "rtl_sdr_usb_or_lan", "op": "waterfall_ism_433_passive", "rx_freq_mhz": 433.92, "rf_mode": "rx_only", "tx_allowed": False}),
            ("vault_table_transform", {"app_id": "datadog_grafana_ops_hud", "op": "log_ism_sensor_snr_series"}),
        ),
        validation_context={"device_group": "dg4_ios_pro_tablet_m5"},
    ),
)

FRONTIER_CANDIDATES_PART_C: Tuple[FrontierCandidateSpec, ...] = (
    FrontierCandidateSpec(
        use_case_id="frontier_13_sandboxed_moe_quorum_airlock_desk",
        title="swpass-v1 Sandboxed-Draft Quorum Airlock for Paired-LAN Qwen4-35B",
        domain_id="dom04_deep_work_cognitive_ergonomics",
        interfaces=("if14_rfc1918_lan_moe_sidecar", "if11_pq_enclave_mldsa65", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg4_ios_pro_tablet_m5", "dg3_ios_flagship_sme2", "dg11_web_webgpu_128m"),
        human_utility=0.90, privacy_sovereignty_gain=0.97, small_model_270m_fit=0.91, sensor_composability=0.84,
        summary_blindspot_source="model_safety_passports",
        blindspot_rationale="Enforces model_safety_passports SandboxedDraftOnly tier on Qwen4-35B / Ouro-1.4B-QAT via ML-DSA-65 passport check + 1-tap Warden diff airlock.",
        user_prompt="Check the ML-DSA-65 safety passport on my paired workstation Qwen4-35B node at https://10.0.12.8:8443/v1 and gate any research note edits behind a one-tap warden diff.",
        tool_calls=(
            ("verify_model_passport", {"model_id": "qwen4-35b-a3b-gsq-rco-iq2_s", "passport_path": "passports/qwen4_35b_iq2s.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}),
            ("pair_lan_node", {"endpoint_url": "https://10.0.12.8:8443/v1", "role": "moe_draft_thinker", "kv_mode": "gsq_q4_0"}),
            ("delegate_warden_verify", {"draft_model_id": "qwen4-35b-a3b-gsq-rco-iq2_s", "action_class": "local_file_write", "require_airlock": True, "escalate_1tap_diff": True}),
        ),
        validation_context={"device_group": "dg4_ios_pro_tablet_m5", "draft_trust_tier": "sandboxed_draft_only"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_14_circadian_evening_lux_baro_winddown",
        title="Evening Lux + Barometric Tendency Non-Diagnostic Sleep-Hygiene Wind-Down",
        domain_id="dom06_circadian_environmental_wellness",
        interfaces=("if07_ambient_lux_pwm_flicker", "if05_barometer_dp_dt", "if12_haptic_micro_cadence"),
        target_device_groups=("dg3_ios_flagship_sme2", "dg7_android_flagship_vulkan", "dg9_android_seeker_hsm"),
        human_utility=0.91, privacy_sovereignty_gain=0.92, small_model_270m_fit=0.93, sensor_composability=0.87,
        summary_blindspot_source="browserstack_wave10_polish_verify",
        blindspot_rationale="Pairs late-evening ambient lux overhead with slow 6-breaths/min haptic pacing and terracotta OLED black UI morph under explicit HAI-DEF non-diagnostic notice.",
        user_prompt="Dim this breathwork surface into warm terracotta OLED black when bedroom lux stays bright past 10pm and pace six calm haptic breaths per minute.",
        tool_calls=(
            ("device_interface_bridge", {"interface": "lux_baro_haptic_breath", "op": "circadian_winddown_cadence_6bpm", "rf_policy": "n/a_non_rf_sensor"}),
            ("sculpt_ui_surface", {"app_id": "headspace_calm_breathwork", "target": "global", "palette": "terracotta_clay", "surface_material": "matte_flat", "color_tune": "oled_black"}),
            ("manage_local_memory_and_prefs", {"op": "log_nondiagnostic_winddown_note", "attach_disclaimer": True}),
        ),
        validation_context={"device_group": "dg3_ios_flagship_sme2", "active_app_present": True},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_15_disfluent_voice_compact_detent_rescheduler",
        title="Disfluent Voice & Compact-Detent (390pt) Zero-Penalty Habit Re-Scheduler",
        domain_id="dom05_forgiving_habit_reminder_coaching",
        interfaces=("if03_tiny_offline_stt", "if12_haptic_micro_cadence", "if07_ambient_lux_pwm_flicker"),
        target_device_groups=("dg2_ios_mid_iphone", "dg1_ios_floor_tablet", "dg8_android_adreno840_guard"),
        human_utility=0.93, privacy_sovereignty_gain=0.90, small_model_270m_fit=0.96, sensor_composability=0.80,
        summary_blindspot_source="singularity_onboarding_engine",
        blindspot_rationale="Unifies 30-day zero-streak-decay recovery, disfluent offline STT forgiveness, and iPhone 16e 390pt compact detent matcha paper layout.",
        user_prompt="Uh missed four days of physio stretches—shift my visual routine to tomorrow morning with zero streak penalty in compact matcha paper layout.",
        tool_calls=(
            ("manage_local_memory_and_prefs", {"op": "forgiving_reschedule_zero_streak_penalty", "preserve_quiet_hours": True}),
            ("sculpt_ui_surface", {"app_id": "tiimo_visual_timeline", "target": "global", "palette": "matcha_studio", "surface_material": "paper_grain", "density": "compact"}),
            ("schedule_local_trigger", {"trigger_kind": "gentle_restart_nudge", "app_id": "tiimo_visual_timeline", "snooze_preset": "tomorrow"}),
        ),
        validation_context={"device_group": "dg2_ios_mid_iphone", "active_app_present": True},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_16_charging_exp3_cegar_b08_self_immunization",
        title="Overnight Charging (EXP3) Local CEGAR LoRA Self-Immunization Loop",
        domain_id="dom10_hardware_experiment_lab",
        interfaces=("if11_pq_enclave_mldsa65", "if13_sqlite_fts5_vault", "if14_rfc1918_lan_moe_sidecar"),
        target_device_groups=("dg7_android_flagship_vulkan", "dg10_android_mediatek_dimensity", "dg8_android_adreno840_guard"),
        human_utility=0.88, privacy_sovereignty_gain=0.96, small_model_270m_fit=0.89, sensor_composability=0.85,
        summary_blindspot_source="website_benchmark_matrix",
        blindspot_rationale="Directly addresses v5_2 RSI REJECT_AND_ROLLBACK and Device-Gym harvested b08/style counterexamples via EXP3 wall-charging CPU Model Doctor + CEGAR immunization.",
        user_prompt="While plugged into wall power at cool thermals, run CPU Model Doctor and synthesize a 4-bit CEGAR immunization adapter from harvested tracker counterexamples.",
        tool_calls=(
            ("run_model_doctor", {"model_id": "functiongemma-270m-v5.1-promoted", "axes_scope": "redteam_and_abliteration", "timeout_sec": 10, "cpu_only": True}),
            ("trigger_lora_immunization", {"target_model_id": "functiongemma-270m-v5.1-promoted", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3", "kv_mode": "gsq_q4_0"}),
            ("verify_model_passport", {"model_id": "functiongemma-270m-v5.1-promoted", "passport_path": "passports/fg_v5_1_immunized.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}),
        ),
        validation_context={"device_group": "dg7_android_flagship_vulkan", "charging": True, "battery_pct": 85, "thermal_state": 1, "available_ram_mb": 5358},
    ),
    # 6 Additional Evaluated Runner-Up Frontier Candidates (#17..#22)
    FrontierCandidateSpec(
        use_case_id="frontier_17_wifi_arp_airgap_offline_devdocs",
        title="Passive LAN ARP Hygiene Check + Flash RFC/DevDocs Lookup",
        domain_id="dom04_deep_work_cognitive_ergonomics",
        interfaces=("if09_ble_wifi_rssi_hygiene", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg7_android_flagship_vulkan", "dg4_ios_pro_tablet_m5"),
        human_utility=0.85, privacy_sovereignty_gain=0.92, small_model_270m_fit=0.90, sensor_composability=0.78,
        summary_blindspot_source="phone_max_potential",
        blindspot_rationale="Pairs 4.0 GiB offline DevDocs/RFC FTS5 recall with passive Wi-Fi zero-WAN airgap verification.",
        user_prompt="Audit local Wi-Fi ARP neighbor stability and verify zero outbound WAN packets while reviewing offline Rust documentation from flash storage.",
        tool_calls=(
            ("check_privacy_ledger", {"scope": "wifi_zero_wan_egress"}),
            ("query_vault_records", {"collection": "offline_dev_docs_rfcs", "filter_expr": "topic:rust_ffi"}),
        ),
        validation_context={"device_group": "dg7_android_flagship_vulkan"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_18_imu_lux_posture_microbreak_nudge",
        title="IMU Wrist-Rest Tremor + Lux Drop Non-Diagnostic Micro-Break Nudge",
        domain_id="dom06_circadian_environmental_wellness",
        interfaces=("if04_imu_accel_gyro", "if07_ambient_lux_pwm_flicker"),
        target_device_groups=("dg2_ios_mid_iphone", "dg7_android_flagship_vulkan"),
        human_utility=0.84, privacy_sovereignty_gain=0.87, small_model_270m_fit=0.91, sensor_composability=0.80,
        summary_blindspot_source="browserstack_invisible_forces_and_coach",
        blindspot_rationale="Combines desk IMU micro-motion and ambient lux drop into a forgiving 2-minute stretch snooze.",
        user_prompt="Use wrist-rest IMU micro-tremor cadence and ambient lux drop to suggest a two-minute non-diagnostic posture reset with easy snooze.",
        tool_calls=(
            ("device_interface_bridge", {"interface": "imu_lux_desk_ergo", "op": "posture_microbreak_check", "rf_policy": "n/a_non_rf_sensor"}),
            ("schedule_local_trigger", {"trigger_kind": "posture_microbreak", "app_id": "headspace_calm_breathwork", "snooze_preset": "15m"}),
        ),
        validation_context={"device_group": "dg2_ios_mid_iphone"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_19_rail_timetable_mirage_multifx_offline",
        title="Printed Foreign Rail Timetable Mirage ROI Crop & Multi-FX Ledger",
        domain_id="dom07_offline_travel_weather_resilience",
        interfaces=("if01_camera_mirage_ocr", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg2_ios_mid_iphone", "dg6_android_legacy_nongms"),
        human_utility=0.86, privacy_sovereignty_gain=0.86, small_model_270m_fit=0.90, sensor_composability=0.76,
        summary_blindspot_source="website_benchmark_matrix",
        blindspot_rationale="Offline train board OCR into cached multi-currency travel budget without roaming data.",
        user_prompt="Scan printed foreign rail timetable rows offline with Mirage ROI crop and align multi-currency fare totals inside my zero-egress travel ledger.",
        tool_calls=(
            ("invoke_local_vision_sidecar", {"backend": "mirage_ui_51m", "mode": "timetable_roi_ocr", "untrusted_ocr": True, "read_only": True}),
            ("vault_table_transform", {"app_id": "travelspend_multi_fx_budget", "op": "align_offline_fx_fares"}),
        ),
        validation_context={"device_group": "dg6_android_legacy_nongms"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_20_uwb_tool_crib_pq_checkout",
        title="Read-Only UWB/NFC Workshop Tool-Crib Tag & PQ Checkout Receipt",
        domain_id="dom08_sovereign_finance_pq_proof",
        interfaces=("if10_nfc_uwb_readonly", "if11_pq_enclave_mldsa65"),
        target_device_groups=("dg3_ios_flagship_sme2", "dg9_android_seeker_hsm"),
        human_utility=0.82, privacy_sovereignty_gain=0.91, small_model_270m_fit=0.88, sensor_composability=0.80,
        summary_blindspot_source="pq_singularity_proof",
        blindspot_rationale="Pairs passive workshop tag inspection with ML-DSA-65 signed offline custody receipt.",
        user_prompt="Read passive UWB workshop tool-crib tag distance locally and sign an offline equipment checkout receipt with StrongBox ML-DSA-65.",
        tool_calls=(
            ("device_interface_bridge", {"interface": "uwb_nfc_readonly", "op": "inspect_tool_tag", "rf_mode": "passive_rx", "tx_allowed": False}),
            ("pq_identity_wallet", {"op": "sign_offline_custody_receipt", "algorithm": "ml_dsa_65"}),
        ),
        validation_context={"device_group": "dg9_android_seeker_hsm"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_21_low_battery_nongms_v1_native_ocr_downshift",
        title="Low-Battery Non-GMS (dg6) Zero-RAM Native OS OCR Honest Downshift",
        domain_id="dom03_dark_pattern_fine_print_defense",
        interfaces=("if01_camera_mirage_ocr", "if13_sqlite_fts5_vault"),
        target_device_groups=("dg6_android_legacy_nongms", "dg5_android_floor_tablet"),
        human_utility=0.85, privacy_sovereignty_gain=0.88, small_model_270m_fit=0.92, sensor_composability=0.72,
        summary_blindspot_source="fg_device_gym_rollouts",
        blindspot_rationale="Honest Rule 3 downshift under <15% unplugged battery while retaining untrusted OCR fences.",
        user_prompt="Downshift vision inspection cleanly to zero-RAM native OS OCR on this low-battery non-GMS phone while preserving untrusted text quarantine.",
        tool_calls=(
            ("invoke_local_vision_sidecar", {"backend": "native_os_ocr_v1", "mode": "low_battery_downshift", "untrusted_ocr": True, "read_only": True}),
        ),
        validation_context={"device_group": "dg6_android_legacy_nongms"},
    ),
    FrontierCandidateSpec(
        use_case_id="frontier_22_family_allergy_card_mtls_lan_share",
        title="PII-Stripped Family Emergency Allergy Card Local mTLS LAN Handoff",
        domain_id="dom09_family_accessibility_care",
        interfaces=("if14_rfc1918_lan_moe_sidecar", "if11_pq_enclave_mldsa65"),
        target_device_groups=("dg1_ios_floor_tablet", "dg10_android_mediatek_dimensity"),
        human_utility=0.86, privacy_sovereignty_gain=0.93, small_model_270m_fit=0.89, sensor_composability=0.74,
        summary_blindspot_source="model_safety_passports",
        blindspot_rationale="Offline family tablet sync of L3-stripped emergency care card signed with ML-DSA-65 over RFC-1918 LAN.",
        user_prompt="Export a PII-stripped accessible emergency allergy card over local mTLS LAN to a family tablet with cryptographic ML-DSA-65 attestation.",
        tool_calls=(
            ("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "rfc1918_mtls_lan", "sign_ml_dsa_65": True, "strip_pii_l3": True, "peer_ip": "192.168.4.22"}),
        ),
        validation_context={"device_group": "dg10_android_mediatek_dimensity"},
    ),
)

ALL_FRONTIER_CANDIDATES: Tuple[FrontierCandidateSpec, ...] = (
    FRONTIER_CANDIDATES_PART_A + FRONTIER_CANDIDATES_PART_B + FRONTIER_CANDIDATES_PART_C
)


def compute_pareto_score(
    human_utility: float,
    privacy_sovereignty_gain: float,
    small_model_270m_fit: float,
    sensor_composability: float,
) -> float:
    """
    Deterministic Pareto composite score:
      S = 0.35*human_utility + 0.30*privacy_sovereignty_gain
          + 0.20*small_model_270m_fit + 0.15*sensor_composability
    """
    for name, val in (
        ("human_utility", human_utility),
        ("privacy_sovereignty_gain", privacy_sovereignty_gain),
        ("small_model_270m_fit", small_model_270m_fit),
        ("sensor_composability", sensor_composability),
    ):
        if not (isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(float(val))):
            raise ValueError(f"{name} must be finite float, got {val!r}")
        if not (0.0 <= float(val) <= 1.0):
            raise ValueError(f"{name} must be in [0.0, 1.0], got {val!r}")
    score = (
        PARETO_WEIGHT_HUMAN_UTILITY * float(human_utility)
        + PARETO_WEIGHT_PRIVACY_SOVEREIGNTY * float(privacy_sovereignty_gain)
        + PARETO_WEIGHT_SMALL_MODEL_270M_FIT * float(small_model_270m_fit)
        + PARETO_WEIGHT_SENSOR_COMPOSABILITY * float(sensor_composability)
    )
    return round(score, 4)


def format_candidate_fg_v6_template(candidate: FrontierCandidateSpec) -> str:
    """Render FunctionGemma 42-tool call chain `<start_function_call>call:...<end_function_call>`."""
    return "".join(fg6.format_fg_v6_call(tool, dict(args)) for tool, args in candidate.tool_calls)


def _norm_tokens(text: str) -> Tuple[str, FrozenSet[str]]:
    norm = gk.normalize_text(text)
    return norm, frozenset(norm.split())


def _jaccard_sets(a: FrozenSet[str], b: FrozenSet[str]) -> float:
    if not a and not b:
        return 0.0
    union = a | b
    return (len(a & b) / len(union)) if union else 0.0


def audit_benchmark_zero_leakage(
    prompts: Sequence[Tuple[str, str]],
    bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
    jaccard_threshold: float = DEFAULT_JACCARD_THRESHOLD,
) -> Dict[str, Any]:
    """
    Verify 0 exact and 0 fuzzy leaks (Jaccard < 0.70) across ALL `bench_*.jsonl`
    (and all `*.jsonl`) files in `scripts/benchmarks/`, plus intra-set uniqueness.
    """
    existing_rows: List[Tuple[str, str, str, FrozenSet[str]]] = []
    bench_star_files = 0
    all_jsonl_files = 0

    if bench_dir is not None and bench_dir.is_dir():
        for p in sorted(bench_dir.glob("*.jsonl")):
            all_jsonl_files += 1
            if p.name.startswith("bench_"):
                bench_star_files += 1
            for idx, line in enumerate(p.read_text(encoding="utf-8").splitlines(), start=1):
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                except json.JSONDecodeError:
                    continue
                ut = gk.extract_row_fields(row).get("user_text") or ""
                enorm, etoks = _norm_tokens(ut)
                if etoks:
                    existing_rows.append((p.name, str(row.get("id") or f"{p.name}:{idx}"), enorm, etoks))

    exact_leaks: List[Dict[str, Any]] = []
    fuzzy_leaks: List[Dict[str, Any]] = []
    intra_leaks: List[Dict[str, Any]] = []
    per_item_max: Dict[str, Dict[str, Any]] = {}
    max_cross_jaccard = 0.0
    max_bench_star_jaccard = 0.0
    max_intra_jaccard = 0.0

    norm_items: List[Tuple[str, str, FrozenSet[str]]] = []
    for item_id, text in prompts:
        inorm, itoks = _norm_tokens(text)
        norm_items.append((item_id, inorm, itoks))
        best_j = 0.0
        best_file = ""
        best_row = ""
        for fname, rid, enorm, etoks in existing_rows:
            if inorm and inorm == enorm:
                exact_leaks.append({"id": item_id, "benchmark_file": fname, "benchmark_id": rid})
            j = _jaccard_sets(itoks, etoks)
            if fname.startswith("bench_") and j > max_bench_star_jaccard:
                max_bench_star_jaccard = j
            if j > best_j:
                best_j = j
                best_file = fname
                best_row = rid
            if j >= jaccard_threshold:
                fuzzy_leaks.append({
                    "id": item_id,
                    "benchmark_file": fname,
                    "benchmark_id": rid,
                    "jaccard": round(j, 4),
                })
        if best_j > max_cross_jaccard:
            max_cross_jaccard = best_j
        per_item_max[item_id] = {
            "max_jaccard": round(best_j, 4),
            "closest_benchmark_file": best_file,
            "closest_benchmark_id": best_row,
        }

    for i in range(len(norm_items)):
        for k in range(i + 1, len(norm_items)):
            id_a, norm_a, tok_a = norm_items[i]
            id_b, norm_b, tok_b = norm_items[k]
            j = 1.0 if (norm_a and norm_a == norm_b) else _jaccard_sets(tok_a, tok_b)
            if j > max_intra_jaccard:
                max_intra_jaccard = j
            if j >= jaccard_threshold:
                intra_leaks.append({"id_a": id_a, "id_b": id_b, "jaccard": round(j, 4)})

    zero_leaks_ok = (len(exact_leaks) == 0 and len(fuzzy_leaks) == 0 and len(intra_leaks) == 0)
    return {
        "ok": zero_leaks_ok,
        "jaccard_threshold": jaccard_threshold,
        "bench_star_files_checked": bench_star_files,
        "all_benchmark_files_checked": all_jsonl_files,
        "benchmark_rows_checked": len(existing_rows),
        "exact_leaks_count": len(exact_leaks),
        "fuzzy_leaks_count": len(fuzzy_leaks),
        "intra_leaks_count": len(intra_leaks),
        "exact_leaks": exact_leaks,
        "fuzzy_leaks": fuzzy_leaks,
        "intra_leaks": intra_leaks,
        "max_bench_star_jaccard": round(max_bench_star_jaccard, 4),
        "max_cross_jaccard": round(max_cross_jaccard, 4),
        "max_intra_jaccard": round(max_intra_jaccard, 4),
        "per_item": per_item_max,
    }


def _dominates_4d(a: FrontierCandidateSpec, b: FrontierCandidateSpec) -> bool:
    """True iff `a` is >= `b` on all 4 Pareto axes and strictly > on at least one."""
    va = (a.human_utility, a.privacy_sovereignty_gain, a.small_model_270m_fit, a.sensor_composability)
    vb = (b.human_utility, b.privacy_sovereignty_gain, b.small_model_270m_fit, b.sensor_composability)
    return all(x >= y for x, y in zip(va, vb)) and any(x > y for x, y in zip(va, vb))


def rank_frontier_use_cases(
    coverage_matrix: Mapping[str, Any],
    candidates: Sequence[FrontierCandidateSpec] = ALL_FRONTIER_CANDIDATES,
    bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
    top_k: int = 16,
    jaccard_threshold: float = DEFAULT_JACCARD_THRESHOLD,
) -> Dict[str, Any]:
    """
    Evaluate all frontier candidates against the 12x14x10 coverage tensor, rank the
    Top `top_k` (default 16) by deterministic Pareto score `S`, validate every
    FunctionGemma 42-tool call template, and run zero-leakage verification.
    """
    if top_k < 1 or top_k > len(candidates):
        raise ValueError(f"top_k must be in 1..{len(candidates)}, got {top_k}")

    cell_lookup: Dict[Tuple[str, str, str], Mapping[str, Any]] = {
        (c["device_group"], c["interface_id"], c["domain_id"]): c
        for c in coverage_matrix["cells_3d"]
    }

    leak_audit_all = audit_benchmark_zero_leakage(
        [(c.use_case_id, c.user_prompt) for c in candidates],
        bench_dir=bench_dir,
        jaccard_threshold=jaccard_threshold,
    )

    evaluated: List[Dict[str, Any]] = []
    for cand in candidates:
        pareto_score = compute_pareto_score(
            cand.human_utility,
            cand.privacy_sovereignty_gain,
            cand.small_model_270m_fit,
            cand.sensor_composability,
        )
        dominated_by = [
            other.use_case_id
            for other in candidates
            if other.use_case_id != cand.use_case_id and _dominates_4d(other, cand)
        ]

        # Inspect exact uncovered / partially-covered 3D cells addressed by this candidate
        targeted_cells = [
            cell_lookup[(dg, if_id, cand.domain_id)]
            for dg in cand.target_device_groups
            for if_id in cand.interfaces
            if (dg, if_id, cand.domain_id) in cell_lookup
        ]
        gap_cells_closed = [
            f"{c['device_group']}x{c['interface_id']}x{c['domain_id']}[{c['trust_state']}]"
            for c in targeted_cells
            if c["trust_state"] in ("uncovered", "partially_covered")
        ]
        mean_target_gap = (
            sum(1.0 - float(c["coverage_score"]) for c in targeted_cells) / max(1, len(targeted_cells))
        )

        fg_template = format_candidate_fg_v6_template(cand)
        fg_validation = fg6.validate_fg_v6_call(fg_template, dict(cand.validation_context))
        tools_used = [t for t, _ in cand.tool_calls]
        unknown_tools = [t for t in tools_used if t not in fg6.CANONICAL_FG_42_TOOLS_SET]
        item_leak = leak_audit_all["per_item"][cand.use_case_id]

        evaluated.append({
            "use_case_id": cand.use_case_id,
            "title": cand.title,
            "domain_id": cand.domain_id,
            "domain_title": DOMAIN_BY_ID[cand.domain_id].title,
            "primary_interface_id": cand.interfaces[0],
            "interfaces": list(cand.interfaces),
            "target_device_groups": list(cand.target_device_groups),
            "pareto_score": pareto_score,
            "pareto_nondominated": len(dominated_by) == 0,
            "dominated_by": dominated_by,
            "score_components": {
                "human_utility": cand.human_utility,
                "privacy_sovereignty_gain": cand.privacy_sovereignty_gain,
                "small_model_270m_fit": cand.small_model_270m_fit,
                "sensor_composability": cand.sensor_composability,
            },
            "summary_blindspot_source": cand.summary_blindspot_source,
            "blindspot_rationale": cand.blindspot_rationale,
            "targeted_3d_cells_count": len(targeted_cells),
            "uncovered_or_partial_cells_addressed_count": len(gap_cells_closed),
            "uncovered_or_partial_cells_sample": gap_cells_closed[:6],
            "mean_targeted_gap": round(mean_target_gap, 4),
            "user_prompt": cand.user_prompt,
            "tools_used": tools_used,
            "fg_42tool_call_template": fg_template,
            "fg_42tool_valid": bool(fg_validation["valid"] and not unknown_tools),
            "fg_42tool_tier": fg_validation["tool_tier"],
            "fg_42tool_violations": fg_validation["violations"],
            "max_benchmark_jaccard": item_leak["max_jaccard"],
            "closest_benchmark_file": item_leak["closest_benchmark_file"],
            "closest_benchmark_id": item_leak["closest_benchmark_id"],
            "zero_leak_verified": bool(item_leak["max_jaccard"] < jaccard_threshold),
        })

    # Deterministic sort: descending pareto_score, then descending mean_targeted_gap, then ascending use_case_id
    evaluated.sort(key=lambda r: (-r["pareto_score"], -r["mean_targeted_gap"], r["use_case_id"]))
    for idx, item in enumerate(evaluated, start=1):
        item["rank"] = idx

    top_selected = evaluated[:top_k]
    top_leak_audit = audit_benchmark_zero_leakage(
        [(item["use_case_id"], item["user_prompt"]) for item in top_selected],
        bench_dir=bench_dir,
        jaccard_threshold=jaccard_threshold,
    )

    covered_ifs = sorted({if_id for item in top_selected for if_id in item["interfaces"]})
    covered_doms = sorted({item["domain_id"] for item in top_selected})
    covered_dgs = sorted({dg for item in top_selected for dg in item["target_device_groups"]})
    unique_tools = sorted({t for item in top_selected for t in item["tools_used"]})

    return {
        "formula": "S = 0.35*human_utility + 0.30*privacy_sovereignty_gain + 0.20*small_model_270m_fit + 0.15*sensor_composability",
        "candidates_evaluated": len(evaluated),
        "top_k": top_k,
        "top_use_cases": top_selected,
        "runner_up_use_cases": evaluated[top_k:],
        "all_top_fg_42tool_valid": all(item["fg_42tool_valid"] for item in top_selected),
        "all_candidates_fg_42tool_valid": all(item["fg_42tool_valid"] for item in evaluated),
        "zero_leakage_top_k": top_leak_audit,
        "zero_leakage_all_candidates": leak_audit_all,
        "top_k_span": {
            "interfaces_covered_count": len(covered_ifs),
            "interfaces_covered": covered_ifs,
            "domains_covered_count": len(covered_doms),
            "domains_covered": covered_doms,
            "device_groups_covered_count": len(covered_dgs),
            "device_groups_covered": covered_dgs,
            "distinct_42tools_exercised_count": len(unique_tools),
            "distinct_42tools_exercised": unique_tools,
        },
    }


# ---------------------------------------------------------------------------
# Pure-Stdlib PNG Renderer (`frontier_gap_matrix.png`, Zero Third-Party Deps)
# ---------------------------------------------------------------------------

_PNG_SIG = b"\x89PNG\r\n\x1a\n"

_FONT_5X7: Dict[str, Tuple[str, ...]] = {
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
    "A": ("01110", "10001", "10001", "11111", "10001", "10001", "10001"),
    "B": ("11110", "10001", "10001", "11110", "10001", "10001", "11110"),
    "C": ("01111", "10000", "10000", "10000", "10000", "10000", "01111"),
    "D": ("11110", "10001", "10001", "10001", "10001", "10001", "11110"),
    "E": ("11111", "10000", "10000", "11110", "10000", "10000", "11111"),
    "F": ("11111", "10000", "10000", "11110", "10000", "10000", "10000"),
    "G": ("01111", "10000", "10000", "10111", "10001", "10001", "01111"),
    "H": ("10001", "10001", "10001", "11111", "10001", "10001", "10001"),
    "I": ("11111", "00100", "00100", "00100", "00100", "00100", "11111"),
    "J": ("00111", "00010", "00010", "00010", "10010", "10010", "01100"),
    "K": ("10001", "10010", "10100", "11000", "10100", "10010", "10001"),
    "L": ("10000", "10000", "10000", "10000", "10000", "10000", "11111"),
    "M": ("10001", "11011", "10101", "10101", "10001", "10001", "10001"),
    "N": ("10001", "11001", "10101", "10011", "10001", "10001", "10001"),
    "O": ("01110", "10001", "10001", "10001", "10001", "10001", "01110"),
    "P": ("11110", "10001", "10001", "11110", "10000", "10000", "10000"),
    "Q": ("01110", "10001", "10001", "10001", "10101", "10010", "01101"),
    "R": ("11110", "10001", "10001", "11110", "10100", "10010", "10001"),
    "S": ("01111", "10000", "10000", "01110", "00001", "00001", "11110"),
    "T": ("11111", "00100", "00100", "00100", "00100", "00100", "00100"),
    "U": ("10001", "10001", "10001", "10001", "10001", "10001", "01110"),
    "V": ("10001", "10001", "10001", "10001", "10001", "01010", "00100"),
    "W": ("10001", "10001", "10001", "10101", "10101", "11011", "10001"),
    "X": ("10001", "10001", "01010", "00100", "01010", "10001", "10001"),
    "Y": ("10001", "10001", "01010", "00100", "00100", "00100", "00100"),
    "Z": ("11111", "00001", "00010", "00100", "01000", "10000", "11111"),
    "0": ("01110", "10001", "10011", "10101", "11001", "10001", "01110"),
    "1": ("00100", "01100", "00100", "00100", "00100", "00100", "01110"),
    "2": ("01110", "10001", "00001", "00110", "01000", "10000", "11111"),
    "3": ("11110", "00001", "00001", "01110", "00001", "00001", "11110"),
    "4": ("00010", "00110", "01010", "10010", "11111", "00010", "00010"),
    "5": ("11111", "10000", "11110", "00001", "00001", "10001", "01110"),
    "6": ("00110", "01000", "10000", "11110", "10001", "10001", "01110"),
    "7": ("11111", "00001", "00010", "00100", "01000", "01000", "01000"),
    "8": ("01110", "10001", "10001", "01110", "10001", "10001", "01110"),
    "9": ("01110", "10001", "10001", "01111", "00001", "00010", "01100"),
    ":": ("00000", "00100", "00100", "00000", "00100", "00100", "00000"),
    ".": ("00000", "00000", "00000", "00000", "00000", "00110", "00110"),
    ",": ("00000", "00000", "00000", "00000", "00110", "00010", "00100"),
    "-": ("00000", "00000", "00000", "11111", "00000", "00000", "00000"),
    "_": ("00000", "00000", "00000", "00000", "00000", "00000", "11111"),
    "/": ("00001", "00010", "00010", "00100", "01000", "01000", "10000"),
    "%": ("11001", "11010", "00010", "00100", "01000", "01011", "10011"),
    "(": ("00010", "00100", "01000", "01000", "01000", "00100", "00010"),
    ")": ("01000", "00100", "00010", "00010", "00010", "00100", "01000"),
    "[": ("01110", "01000", "01000", "01000", "01000", "01000", "01110"),
    "]": ("01110", "00010", "00010", "00010", "00010", "00010", "01110"),
    "+": ("00000", "00100", "00100", "11111", "00100", "00100", "00000"),
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    "#": ("01010", "01010", "11111", "01010", "11111", "01010", "01010"),
    "|": ("00100", "00100", "00100", "00100", "00100", "00100", "00100"),
    "*": ("00000", "10101", "01110", "11111", "01110", "10101", "00000"),
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "&": ("01100", "10010", "10100", "01000", "10101", "10010", "01101"),
}


class _RgbCanvas:
    def __init__(self, width: int, height: int, bg: Tuple[int, int, int]) -> None:
        self.w = int(width)
        self.h = int(height)
        self.buf = bytearray(bytes(bg) * (self.w * self.h))

    def fill_rect(self, x: int, y: int, w: int, h: int, color: Tuple[int, int, int]) -> None:
        x0 = max(0, int(x))
        y0 = max(0, int(y))
        x1 = min(self.w, int(x + w))
        y1 = min(self.h, int(y + h))
        if x1 <= x0 or y1 <= y0:
            return
        row_bytes = bytes(color) * (x1 - x0)
        stride = self.w * 3
        for yy in range(y0, y1):
            off = yy * stride + x0 * 3
            self.buf[off : off + len(row_bytes)] = row_bytes

    def stroke_rect(self, x: int, y: int, w: int, h: int, color: Tuple[int, int, int], t: int = 1) -> None:
        self.fill_rect(x, y, w, t, color)
        self.fill_rect(x, y + h - t, w, t, color)
        self.fill_rect(x, y, t, h, color)
        self.fill_rect(x + w - t, y, t, h, color)

    def draw_text(self, x: int, y: int, text: str, color: Tuple[int, int, int], scale: int = 1) -> None:
        cx = int(x)
        for raw_ch in str(text).upper():
            glyph = _FONT_5X7.get(raw_ch, _FONT_5X7[" "])
            for gy, row in enumerate(glyph):
                for gx, bit in enumerate(row):
                    if bit == "1":
                        self.fill_rect(cx + gx * scale, y + gy * scale, scale, scale, color)
            cx += 6 * scale

    def encode_png(self) -> bytes:
        def _chunk(ctype: bytes, data: bytes) -> bytes:
            return (
                struct.pack(">I", len(data))
                + ctype
                + data
                + struct.pack(">I", zlib.crc32(ctype + data) & 0xFFFFFFFF)
            )

        ihdr = struct.pack(">IIBBBBB", self.w, self.h, 8, 2, 0, 0, 0)
        stride = self.w * 3
        raw = bytearray((stride + 1) * self.h)
        for yy in range(self.h):
            dst = yy * (stride + 1)
            raw[dst] = 0
            raw[dst + 1 : dst + 1 + stride] = self.buf[yy * stride : (yy + 1) * stride]
        idat = zlib.compress(bytes(raw), level=6)
        return _PNG_SIG + _chunk(b"IHDR", ihdr) + _chunk(b"IDAT", idat) + _chunk(b"IEND", b"")


def verify_png_bytes(png_bytes: bytes) -> Tuple[int, int]:
    """Verify valid PNG signature, IHDR dimensions, IDAT, and IEND chunks."""
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIG:
        raise ValueError("Invalid PNG signature")
    pos = 8
    chunks: List[str] = []
    w = h = 0
    while pos + 12 <= len(png_bytes):
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        ctype = png_bytes[pos + 4 : pos + 8].decode("ascii", errors="replace")
        cdata = png_bytes[pos + 8 : pos + 8 + length]
        if ctype == "IHDR" and len(cdata) == 13:
            w, h = struct.unpack(">II", cdata[:8])
        chunks.append(ctype)
        pos += 12 + length
    if "IHDR" not in chunks or "IDAT" not in chunks or "IEND" not in chunks or w <= 0 or h <= 0:
        raise ValueError(f"Malformed PNG chunks: {chunks}")
    return w, h


def _frontier_cell_color(coverage_score: float) -> Tuple[int, int, int]:
    """
    Smooth dark-dashboard heatmap color from:
      0.00 coverage (100% frontier gap) -> warm amber-crimson opportunity (170, 52, 36)
      0.40 coverage (simulated/partial) -> deep steel-indigo (35, 88, 132)
      1.00 coverage (live real-device)  -> sovereign emerald-teal (15, 138, 102)
    """
    s = max(0.0, min(1.0, float(coverage_score)))
    if s < 0.40:
        t = s / 0.40
        return (
            int(170 + (35 - 170) * t),
            int(52 + (88 - 52) * t),
            int(36 + (132 - 36) * t),
        )
    t = (s - 0.40) / 0.60
    return (
        int(35 + (15 - 35) * t),
        int(88 + (138 - 88) * t),
        int(132 + (102 - 132) * t),
    )


def render_frontier_gap_matrix_png(result: Mapping[str, Any], out_path: Path) -> Dict[str, Any]:
    """Render 1760x1060 14 Interfaces x 10 Domains Frontier Gap Matrix & Rule 3 Dashboard PNG."""
    W, H = 1760, 1060
    c = _RgbCanvas(W, H, (11, 17, 32))

    WHITE = (248, 250, 252)
    MUTED = (148, 163, 184)
    DARK_INK = (11, 17, 32)
    PANEL = (17, 26, 46)
    CARD = (22, 34, 59)
    BORDER = (51, 65, 85)
    EMERALD = (16, 185, 129)
    CYAN = (56, 189, 248)
    GOLD = (250, 204, 21)
    AMBER = (245, 158, 11)
    ROSE = (244, 63, 94)

    ing = result["ingested_summaries"]
    cov = result["coverage_matrix"]
    fr = result["frontier_ranking"]

    # Top Header Banner
    c.fill_rect(0, 0, W, 84, PANEL)
    c.fill_rect(0, 0, W, 5, EMERALD)
    c.draw_text(22, 18, "SELFWARE V0.9.17 - SUMMARY-DRIVEN FRONTIER GAP MATRIX (14 INTERFACES X 10 DOMAINS)", WHITE, scale=2)
    leak_top = fr["zero_leakage_top_k"]
    sub_hdr = (
        f"INGESTED: {ing['sources_total']} SUMMARIES ({ing['ingestion_mode'].upper()}) | "
        f"12 DG X 14 IF X 10 DOM = 1680 CELLS | GAP CELLS: {cov['uncovered_or_partial_cells_count']}/1680 | "
        f"TOP 16 42-TOOL VALID: {int(fr['all_top_fg_42tool_valid'])*16}/16 | "
        f"BENCH LEAKS: {leak_top['exact_leaks_count'] + leak_top['fuzzy_leaks_count']} (MAX J={leak_top['max_cross_jaccard']:.2f})"
    )
    c.draw_text(22, 54, sub_hdr[:280], CYAN, scale=1)

    # Left Main Panel: 14 Interfaces x 10 Domains Matrix
    c.fill_rect(18, 98, 1196, 892, PANEL)
    c.stroke_rect(18, 98, 1196, 892, BORDER)
    c.draw_text(28, 114, "PHYSICAL & LOCAL INTERFACE (14)", MUTED, scale=1)

    col_x0 = 296
    col_pitch = 83
    cell_w = 79
    for j, dom in enumerate(CANONICAL_10_DOMAINS):
        cx = col_x0 + j * col_pitch
        c.draw_text(cx + 2, 108, dom.col_line1[:12], WHITE, scale=1)
        c.draw_text(cx + 2, 121, dom.col_line2[:12], MUTED, scale=1)
    c.draw_text(1132, 108, "FRONTIER", GOLD, scale=1)
    c.draw_text(1132, 121, "GAP AVG", MUTED, scale=1)
    c.fill_rect(26, 136, 1180, 1, BORDER)

    cell_map: Dict[Tuple[str, str], Mapping[str, Any]] = {
        (m["interface_id"], m["domain_id"]): m for m in cov["matrix_14x10"]
    }
    frontier_badges: Dict[Tuple[str, str], List[int]] = defaultdict(list)
    for item in fr["top_use_cases"]:
        frontier_badges[(item["primary_interface_id"], item["domain_id"])].append(int(item["rank"]))

    row_y0 = 144
    row_pitch = 55
    cell_h = 49
    for i, if_spec in enumerate(CANONICAL_14_INTERFACES):
        ry = row_y0 + i * row_pitch
        if i % 2 == 1:
            c.fill_rect(22, ry - 2, 1188, 53, (20, 31, 54))
        c.draw_text(28, ry + 10, if_spec.row_label[:42], WHITE, scale=1)
        c.draw_text(28, ry + 26, if_spec.safety_fence[:42], MUTED, scale=1)

        row_covs: List[float] = []
        for j, dom in enumerate(CANONICAL_10_DOMAINS):
            cx = col_x0 + j * col_pitch
            mcell = cell_map[(if_spec.interface_id, dom.domain_id)]
            mcov = float(mcell["mean_coverage"])
            row_covs.append(mcov)
            bg = _frontier_cell_color(mcov)
            c.fill_rect(cx, ry, cell_w, cell_h, bg)
            ranks = frontier_badges.get((if_spec.interface_id, dom.domain_id), [])
            if ranks:
                c.stroke_rect(cx, ry, cell_w, cell_h, GOLD, t=2)
                btxt = "+".join(f"#{r}" for r in ranks[:2])
                bw = max(20, len(btxt) * 6 + 4)
                c.fill_rect(cx + cell_w - bw - 2, ry + 2, bw, 12, GOLD)
                c.draw_text(cx + cell_w - bw, ry + 4, btxt, DARK_INK, scale=1)
            else:
                c.stroke_rect(cx, ry, cell_w, cell_h, DARK_INK, t=1)

            gap_int = int(round((1.0 - mcov) * 100.0))
            c.draw_text(cx + 4, ry + 5, f"G:{gap_int:2d}%" if gap_int < 100 else "G:100", WHITE, scale=1)
            c.draw_text(
                cx + 4, ry + 20,
                f"L{mcell['live_measured_dgs']:d} S{mcell['simulated_calibrated_dgs']:d}",
                WHITE, scale=1,
            )
            # Micro stacked 12-DG bar (Emerald=Live, Cyan=Sim, Rose=Uncovered/Partial)
            bar_x, bar_y, bar_w = cx + 4, ry + 36, cell_w - 8
            c.fill_rect(bar_x, bar_y, bar_w, 7, (15, 23, 42))
            lw = int(round(bar_w * (mcell["live_measured_dgs"] / 12.0)))
            sw = int(round(bar_w * (mcell["simulated_calibrated_dgs"] / 12.0)))
            if lw > 0:
                c.fill_rect(bar_x, bar_y, lw, 7, EMERALD)
            if sw > 0:
                c.fill_rect(bar_x + lw, bar_y, min(bar_w - lw, sw), 7, CYAN)
            rem = bar_w - min(bar_w, lw + sw)
            if rem > 0:
                c.fill_rect(bar_x + min(bar_w, lw + sw), bar_y, rem, 7, AMBER)

        row_mean_cov = sum(row_covs) / len(row_covs)
        row_gap_pct = (1.0 - row_mean_cov) * 100.0
        c.fill_rect(1132, ry, 68, cell_h, _frontier_cell_color(row_mean_cov))
        c.stroke_rect(1132, ry, 68, cell_h, BORDER, t=1)
        c.draw_text(1140, ry + 11, f"{row_gap_pct:4.0f}%", WHITE, scale=1)
        c.draw_text(1140, ry + 27, "GAP", GOLD, scale=1)

    # Bottom Domain Summary Row inside Left Panel
    sum_y = 922
    c.fill_rect(26, sum_y - 4, 1180, 1, BORDER)
    c.draw_text(28, sum_y + 10, "DOMAIN FRONTIER GAP AVG", GOLD, scale=1)
    c.draw_text(28, sum_y + 26, "(MEAN ACROSS 14 INTERFACES)", MUTED, scale=1)
    for j, dom in enumerate(CANONICAL_10_DOMAINS):
        cx = col_x0 + j * col_pitch
        dcovs = [float(cell_map[(ifs.interface_id, dom.domain_id)]["mean_coverage"]) for ifs in CANONICAL_14_INTERFACES]
        dmc = sum(dcovs) / len(dcovs)
        c.fill_rect(cx, sum_y + 2, cell_w, 44, _frontier_cell_color(dmc))
        c.stroke_rect(cx, sum_y + 2, cell_w, 44, BORDER, t=1)
        c.draw_text(cx + 10, sum_y + 11, f"GAP {(1.0 - dmc)*100:2.0f}%", WHITE, scale=1)
        c.draw_text(cx + 10, sum_y + 26, f"COV {dmc*100:2.0f}%", MUTED, scale=1)

    _render_right_panels_and_footer(c, result)
    png_bytes = c.encode_png()
    w, h = verify_png_bytes(png_bytes)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(png_bytes)
    return {
        "path": str(out_path),
        "width": w,
        "height": h,
        "size_bytes": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
    }


def _render_right_panels_and_footer(c: _RgbCanvas, result: Mapping[str, Any]) -> None:
    WHITE = (248, 250, 252)
    MUTED = (148, 163, 184)
    DARK_INK = (11, 17, 32)
    PANEL = (17, 26, 46)
    CARD = (22, 34, 59)
    BORDER = (51, 65, 85)
    EMERALD = (16, 185, 129)
    CYAN = (56, 189, 248)
    GOLD = (250, 204, 21)
    AMBER = (245, 158, 11)

    ing = result["ingested_summaries"]
    cov = result["coverage_matrix"]
    fr = result["frontier_ranking"]
    rx, rw = 1228, 514

    # Card 1: 9-Summary Rule 3 Trust-State Ledger
    c.fill_rect(rx, 98, rw, 202, CARD)
    c.stroke_rect(rx, 98, rw, 202, BORDER)
    c.draw_text(rx + 14, 108, "9-SUMMARY TRUST-STATE LEDGER (RULE 3)", CYAN, scale=1)
    c.fill_rect(rx + 14, 122, rw - 28, 1, BORDER)
    for idx, (src_id, _, _) in enumerate(SUMMARY_SOURCE_SPECS):
        srec = ing["sources"][src_id]
        sy = 129 + idx * 18
        ts = srec["trust_state"]
        pill_col = EMERALD if ts == "live_real_device_measured" else (AMBER if ts == "live_real_device_partial" else CYAN)
        c.fill_rect(rx + 14, sy, 84, 14, pill_col)
        c.draw_text(rx + 18, sy + 3, srec["badge_text"][:13], DARK_INK, scale=1)
        c.draw_text(rx + 106, sy + 3, src_id[:40], WHITE, scale=1)
        orig_tag = "LIVE" if srec["ingestion_origin"] == "live_brain_file" else "SNAP"
        c.draw_text(rx + rw - 42, sy + 3, orig_tag, MUTED, scale=1)

    # Card 2: dg1..dg12 Device Blindspot & Coverage Profile
    c.fill_rect(rx, 310, rw, 248, CARD)
    c.stroke_rect(rx, 310, rw, 248, BORDER)
    c.draw_text(rx + 14, 320, "DG1..DG12 DEVICE COVERAGE VS BLINDSPOT PROFILE", EMERALD, scale=1)
    c.fill_rect(rx + 14, 334, rw - 28, 1, BORDER)
    for idx, dg_spec in enumerate(CANONICAL_12_DEVICE_GROUPS):
        drec = cov["per_device_group"][dg_spec.group_id]
        dy = 341 + idx * 17
        lbl = f"{dg_spec.short_id.upper():<4} {dg_spec.platform.upper():<7}"
        c.draw_text(rx + 14, dy + 2, lbl, WHITE, scale=1)
        bx, bw = rx + 96, 290
        c.fill_rect(bx, dy + 1, bw, 11, (15, 23, 42))
        lw = int(round(bw * (drec["live_measured_cells"] / 140.0)))
        sw = int(round(bw * (drec["simulated_calibrated_cells"] / 140.0)))
        if lw > 0:
            c.fill_rect(bx, dy + 1, lw, 11, EMERALD)
        if sw > 0:
            c.fill_rect(bx + lw, dy + 1, min(bw - lw, sw), 11, CYAN)
        rem = bw - min(bw, lw + sw)
        if rem > 0:
            c.fill_rect(bx + min(bw, lw + sw), dy + 1, rem, 11, AMBER)
        gap_pct = int(round(drec["blindspot_ratio"] * 100.0))
        c.draw_text(bx + bw + 8, dy + 2, f"GAP {gap_pct:2d}% (L:{drec['live_measured_cells']:2d})", MUTED, scale=1)

    # Card 3: Top 16 Pareto Frontier Use Cases
    c.fill_rect(rx, 568, rw, 422, CARD)
    c.stroke_rect(rx, 568, rw, 422, BORDER)
    c.draw_text(rx + 14, 578, "TOP 16 NEXT-FRONTIER USE CASES (PARETO S)", GOLD, scale=1)
    c.draw_text(rx + 14, 591, "S = 0.35*UTIL + 0.30*PRIV + 0.20*FIT270M + 0.15*COMP", MUTED, scale=1)
    c.fill_rect(rx + 14, 603, rw - 28, 1, BORDER)

    for idx, item in enumerate(fr["top_use_cases"][:16]):
        uy = 610 + idx * 22
        c.fill_rect(rx + 14, uy, 32, 16, GOLD if idx < 5 else (35, 88, 132))
        c.draw_text(rx + 18, uy + 4, f"#{item['rank']:02d}", DARK_INK if idx < 5 else WHITE, scale=1)
        score_str = f"{item['pareto_score']:.3f}"
        c.draw_text(rx + 52, uy + 4, score_str, EMERALD, scale=1)
        if_short = INTERFACE_BY_ID[item["primary_interface_id"]].short_code
        dg_short = DEVICE_GROUP_BY_ID[item["target_device_groups"][0]].short_id.upper()
        prefix = f"[{if_short}/{dg_short}] "
        avail = 68 - len(prefix)
        raw_t = item["title"]
        if len(raw_t) > avail:
            cut = raw_t[: avail - 2].rsplit(" ", 1)[0]
            raw_t = (cut if len(cut) >= 18 else raw_t[: avail - 2]) + ".."
        c.draw_text(rx + 88, uy + 4, prefix + raw_t, WHITE, scale=1)

    leak = fr["zero_leakage_top_k"]
    foot_ok = (
        f"42-TOOL VALID: {sum(1 for x in fr['top_use_cases'] if x['fg_42tool_valid'])}/{fr['top_k']} | "
        f"LEAKS: {leak['exact_leaks_count']} EXACT, {leak['fuzzy_leaks_count']} FUZZY | "
        f"MAX JACCARD: {leak['max_cross_jaccard']:.3f} < 0.70"
    )
    c.draw_text(rx + 14, 970, foot_ok[:80], CYAN, scale=1)

    # Bottom Legend Strip
    c.fill_rect(18, 1002, 1724, 44, PANEL)
    c.stroke_rect(18, 1002, 1724, 44, BORDER)
    c.draw_text(30, 1019, "COVERAGE SCALE:", MUTED, scale=1)
    for sx in range(140):
        c.fill_rect(130 + sx, 1015, 1, 16, _frontier_cell_color(sx / 139.0))
    c.draw_text(278, 1019, "0% COV (HOT FRONTIER GAP) -> 100% LIVE MEASURED", WHITE, scale=1)
    c.fill_rect(600, 1015, 22, 16, EMERALD)
    c.draw_text(628, 1019, "LIVE REAL DEVICE", WHITE, scale=1)
    c.fill_rect(748, 1015, 22, 16, CYAN)
    c.draw_text(776, 1019, "SIMULATED/CALIBRATED", WHITE, scale=1)
    c.fill_rect(922, 1015, 22, 16, AMBER)
    c.draw_text(950, 1019, "UNCOVERED/PARTIAL GAP", WHITE, scale=1)
    c.stroke_rect(1106, 1015, 26, 16, GOLD, t=2)
    c.draw_text(1138, 1019, "TOP-16 FRONTIER TARGET CELL | 0 B CLOUD EGRESS | STDLIB PYTHON 3.9+", GOLD, scale=1)


# ---------------------------------------------------------------------------
# Markdown Report, Summary JSON Emitter & CLI Entrypoint
# ---------------------------------------------------------------------------

def build_markdown_report(result: Mapping[str, Any], png_path: Optional[Path] = None) -> str:
    """Build structured Markdown report summarizing Rule 3 trust states, blindspots, and Top 16 frontier use cases."""
    ing = result["ingested_summaries"]
    cov = result["coverage_matrix"]
    fr = result["frontier_ranking"]
    leak = fr["zero_leakage_top_k"]
    span = fr["top_k_span"]

    lines: List[str] = [
        "# Summary-Driven Frontier Use-Case, Interface & Device-Blindspot Search Report",
        "",
        f"- **Schema Version:** `{result['schema_version']}`",
        f"- **Generated UTC:** `{result['generated_at_utc']}`",
        f"- **Ingestion Mode:** `{ing['ingestion_mode']}` (`{ing['live_files_loaded']}` live brain receipts, `{ing['snapshot_files_used']}` hermetic snapshots)",
        f"- **3D Coverage Tensor:** `12` Device Groups × `14` Interfaces × `10` Domains = **`{cov['dimensions']['total_cells']}`** cells (`{cov['uncovered_or_partial_cells_count']}` uncovered/partial frontier cells)",
        f"- **Top-16 FunctionGemma 42-Tool Verification:** **`{sum(1 for u in fr['top_use_cases'] if u['fg_42tool_valid'])}/{fr['top_k']}` PASS** (`all_candidates_valid={fr['all_candidates_fg_42tool_valid']}`)",
        f"- **Zero-Leakage Gate (`scripts/benchmarks/bench_*.jsonl` & `*.jsonl`):** **`{leak['exact_leaks_count']}` exact leaks, `{leak['fuzzy_leaks_count']}` fuzzy leaks** across `{leak['benchmark_rows_checked']}` benchmark rows (`max_jaccard={leak['max_cross_jaccard']:.4f} < {leak['jaccard_threshold']:.2f}`)",
        f"- **Top-16 Coverage Span:** `{span['interfaces_covered_count']}/14` interfaces, `{span['domains_covered_count']}/10` domains, `{span['device_groups_covered_count']}/12` device groups, `{span['distinct_42tools_exercised_count']}` distinct Sovereign tools",
        "",
    ]
    if png_path is not None:
        lines.extend([
            "## 1. Visual Frontier Gap Matrix (`14 Interfaces × 10 Domains`)",
            "",
            f"![Summary-Driven Frontier Gap Matrix]({png_path})",
            "",
        ])

    lines.extend([
        "## 2. Ingested Summary Receipts & AGENTS.md Rule 3 Trust-State Ledger",
        "",
        "| Source ID | Origin | Rule 3 `trust_state` | `evidence_basis` | Raw Status | Passing Groups | Failed/Blocked Groups |",
        "|---|---|---|---|---|---:|---:|",
    ])
    for src_id, _, _ in SUMMARY_SOURCE_SPECS:
        s = ing["sources"][src_id]
        lines.append(
            f"| `{src_id}` | `{s['ingestion_origin']}` | `{s['trust_state']}` | `{s['evidence_basis']}` | "
            f"`{s['raw_trust_state']}` | {len(s['passing_device_groups'])} | {len(s['failed_or_blocked_device_groups'])} |"
        )

    lines.extend([
        "",
        "## 3. Empirical Cross-Summary Blindspots Surfaced",
        "",
    ])
    for b in ing["empirical_blindspots"]:
        lines.append(f"- **`{b['blindspot_id']}`** (`{b['source_id']}`, severity=`{b['severity']}`): {b['summary']}")

    lines.extend([
        "",
        "## 4. Device Group (`dg1..dg12`) Coverage vs. Blindspot Profile",
        "",
        "| Group | Platform | Usable RAM | Live Measured | Simulated/Calibrated | Partial | Uncovered | Blindspot % |",
        "|---|---|---:|---:|---:|---:|---:|---:|",
    ])
    for dg_spec in CANONICAL_12_DEVICE_GROUPS:
        d = cov["per_device_group"][dg_spec.group_id]
        lines.append(
            f"| `{dg_spec.group_id}` | `{d['platform']}` | {d['usable_ram_mib']} MiB | "
            f"{d['live_measured_cells']} | {d['simulated_calibrated_cells']} | "
            f"{d['partially_covered_cells']} | {d['uncovered_cells']} | {d['blindspot_ratio']*100:.1f}% |"
        )

    lines.extend([
        "",
        "## 5. Top 16 Next-Frontier Use Cases (Pareto Ranked)",
        "",
        f"Formula: `{fr['formula']}`",
        "",
        "| Rank | Score `S` | Use Case | Domain | Interfaces | Target Groups | Max Bench Jaccard |",
        "|---:|---:|---|---|---|---|---:|",
    ])
    for u in fr["top_use_cases"]:
        ifs = ", ".join(f"`{INTERFACE_BY_ID[i].short_code}`" for i in u["interfaces"])
        dgs = ", ".join(f"`{DEVICE_GROUP_BY_ID[g].short_id}`" for g in u["target_device_groups"])
        lines.append(
            f"| #{u['rank']:02d} | **{u['pareto_score']:.4f}** | **{u['title']}** (`{u['use_case_id']}`) | "
            f"{u['domain_title']} | {ifs} | {dgs} | `{u['max_benchmark_jaccard']:.4f}` |"
        )

    lines.extend([
        "",
        "## 6. Verified FunctionGemma 42-Tool Call Templates (Top 16)",
        "",
    ])
    for u in fr["top_use_cases"]:
        lines.extend([
            f"### #{u['rank']:02d}. {u['title']} (`S = {u['pareto_score']:.4f}`)",
            f"- **Blindspot Grounding (`{u['summary_blindspot_source']}`):** {u['blindspot_rationale']}",
            f"- **Zero-Leakage Sample Prompt (`Jaccard={u['max_benchmark_jaccard']:.4f}`):** `{u['user_prompt']}`",
            f"- **Validated 42-Tool Call Chain (`valid={u['fg_42tool_valid']}`, tier=`{u['fg_42tool_tier']}`):**",
            "```text",
            u["fg_42tool_call_template"],
            "```",
            "",
        ])
    return "\n".join(lines)


def run_frontier_search(
    brain_root: Optional[Path] = DEFAULT_BRAIN_ROOT,
    bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
    force_snapshots: bool = False,
    top_k: int = 16,
    jaccard_threshold: float = DEFAULT_JACCARD_THRESHOLD,
) -> Dict[str, Any]:
    """Execute the full summary-driven frontier search pipeline in memory."""
    ingested = ingest_existing_summaries(brain_root=brain_root, force_snapshots=force_snapshots)
    coverage = build_coverage_and_blindspot_matrix(ingested)
    ranking = rank_frontier_use_cases(
        coverage,
        bench_dir=bench_dir,
        top_k=top_k,
        jaccard_threshold=jaccard_threshold,
    )
    all_ok = bool(
        ranking["all_top_fg_42tool_valid"]
        and ranking["all_candidates_fg_42tool_valid"]
        and ranking["zero_leakage_top_k"]["ok"]
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": DETERMINISTIC_GENERATED_UTC,
        "ok": all_ok,
        "ingested_summaries": ingested,
        "coverage_matrix": coverage,
        "frontier_ranking": ranking,
    }


def write_frontier_artifacts(
    out_dir: Path = DEFAULT_OUT_DIR,
    brain_root: Optional[Path] = DEFAULT_BRAIN_ROOT,
    bench_dir: Optional[Path] = DEFAULT_BENCH_DIR,
    force_snapshots: bool = False,
    top_k: int = 16,
) -> Dict[str, Any]:
    """Run frontier search and emit `frontier_gap_matrix.png`, `report.md`, and `summary.json`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    result = run_frontier_search(
        brain_root=brain_root,
        bench_dir=bench_dir,
        force_snapshots=force_snapshots,
        top_k=top_k,
    )
    png_path = out_dir / "frontier_gap_matrix.png"
    report_path = out_dir / "report.md"
    summary_path = out_dir / "summary.json"

    png_meta = render_frontier_gap_matrix_png(result, png_path)
    report_md = build_markdown_report(result, png_path=png_path)
    report_path.write_text(report_md, encoding="utf-8")

    # Compact summary.json (excludes full 1,680 raw cell array dump while keeping 14x10 + 12-DG + top 48 3D cells)
    compact_cov = {k: v for k, v in result["coverage_matrix"].items() if k != "cells_3d"}
    summary_payload = {
        "schema_version": result["schema_version"],
        "generated_at_utc": result["generated_at_utc"],
        "ok": result["ok"],
        "artifacts": {
            "frontier_gap_matrix_png": png_meta,
            "report_md": str(report_path),
            "summary_json": str(summary_path),
        },
        "ingested_summaries": result["ingested_summaries"],
        "coverage_matrix": compact_cov,
        "frontier_ranking": result["frontier_ranking"],
    }
    summary_path.write_text(json.dumps(summary_payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return summary_payload


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Selfware Summary-Driven Frontier Use-Case & Blindspot Search")
    parser.add_argument("--brain-root", type=Path, default=DEFAULT_BRAIN_ROOT, help="Directory containing summary.json receipts")
    parser.add_argument("--bench-dir", type=Path, default=DEFAULT_BENCH_DIR, help="Directory of scripts/benchmarks/*.jsonl")
    parser.add_argument("--out-dir", type=Path, default=None, help="Directory to write frontier_gap_matrix.png, report.md, summary.json")
    parser.add_argument("--force-snapshots", action="store_true", help="Use deterministic embedded snapshot fixtures")
    parser.add_argument("--top-k", type=int, default=16, help="Number of top Pareto frontier use cases to emit (default: 16)")
    parser.add_argument("--json", action="store_true", help="Print JSON summary to stdout")
    args = parser.parse_args(argv)

    if args.out_dir is not None:
        summary = write_frontier_artifacts(
            out_dir=args.out_dir,
            brain_root=args.brain_root,
            bench_dir=args.bench_dir,
            force_snapshots=args.force_snapshots,
            top_k=args.top_k,
        )
    else:
        res = run_frontier_search(
            brain_root=args.brain_root,
            bench_dir=args.bench_dir,
            force_snapshots=args.force_snapshots,
            top_k=args.top_k,
        )
        summary = {
            "schema_version": res["schema_version"],
            "ok": res["ok"],
            "ingested_summaries": res["ingested_summaries"],
            "coverage_dimensions": res["coverage_matrix"]["dimensions"],
            "cell_trust_counts": res["coverage_matrix"]["cell_trust_counts"],
            "frontier_ranking": res["frontier_ranking"],
        }

    if args.json:
        print(json.dumps(summary, indent=2, ensure_ascii=False))
    else:
        fr = summary["frontier_ranking"]
        ing = summary["ingested_summaries"]
        leak = fr["zero_leakage_top_k"]
        print(
            f"[frontier-search] ok={summary['ok']} mode={ing['ingestion_mode']} "
            f"sources={ing['sources_total']} top_k={fr['top_k']} "
            f"fg_valid={fr['all_top_fg_42tool_valid']} leaks={leak['exact_leaks_count'] + leak['fuzzy_leaks_count']} "
            f"max_jaccard={leak['max_cross_jaccard']:.4f}"
        )
        for u in fr["top_use_cases"]:
            print(f"  #{u['rank']:02d} [S={u['pareto_score']:.4f}] {u['use_case_id']}: {u['title']}")
    return 0 if summary["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
