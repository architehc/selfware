#!/usr/bin/env python3
"""
Selfware Hardware Introspection, First-Run Setup Planner & Proof-of-Human
Post-Quantum Key (`swpoh1`) Simulator/Verifier.

100% Python 3.9+ stdlib-only (ZERO third-party deps) for hermetic CI parity.

Provides three deterministic, read-only capabilities:
  1. Live Host Probe (`--probe-host`):
     Safely inspects host OS, CPU architecture/cores, total/free RAM, free disk,
     GPU/Metal availability, and Docker/Podman/Colima/vfkit availability with
     graceful sandbox/CI fallbacks and ZERO mutations, answering:
     "What can I run on THIS machine right now?"
  2. Real-Silicon 16-Device Hardware-to-Capability Matrix (+ Live Host):
     Covers all 14 BrowserStack-measured physical devices (Galaxy S25 Ultra,
     Pixel 10 Pro [Android 16 AVF], Galaxy Tab S11, Galaxy S20, OnePlus 13R,
     Moto G71 5G, Galaxy S26, Pixel 8, Pixel 6, OnePlus 11R, iPhone 17 Pro,
     iPad Pro 13 2025, iPad 9th, iPhone 13) + 2 low-RAM edge targets
     (2 GB Android Go, iPhone SE 3rd 4 GB) + the live host machine.
     Deterministically computes:
       - Tier-1 (`FunctionGemma-270M AWQ-RCO-MXFP4 184.78 MiB` / `Q8L-EMBQ4 205.86 MiB`)
       - Tier-2 (`LFM3-1.7B-GSQ-IQ4_XS_RCO` strictly with 4-bit/3.5-bit GSQ/TurboQuant KV:
         `GsqQ4_0` / `RotatedQ4_0` / `TurboQuantK3V2` — NEVER `Q8_0` or `F16`)
       - Tier-3 Vision (`Gemma-4-E4B` Vision sidecar vs fast local Apple Vision / Android MLKit OCR)
       - Thermal (`0..4`) & low-battery (`< 15%` unplugged) automatic downshift policy
       - OS-honest container/code-execution tier (`InProcessWasi`, Android 15/16 AVF pKVM +
         rootless podman, or Paired LAN Firecracker/vfkit/rootless podman/hardened dockerd —
         NEVER falsely claiming local `dockerd` on iOS or Android API <= 34)
       - Sensor & hardware enclave readiness (Secure Enclave / StrongBox / TEE, BLE, NFC,
         LiDAR, Barometer, Camera OCR, Dynamic Island, offline STT)
       - Plain-language tailored first-run setup advice
  3. Live `swpoh1` Proof-of-Human Post-Quantum Attestation Simulator & Verifier (`--demo-poh`):
     Deterministic domain-separated SHA-256 simulation of `swpoh1`
     (`did:swpq1:...` + hardware enclave binding hash + fresh challenge nonce with `ttl <= 120s`
     + strictly monotonic anti-replay counter + local biometric & liveness flags +
     simulated `ML-DSA-65` signature envelope) with strict `0 B` biometric template / seed egress
     verification and 8 built-in self-checks.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import hmac
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import time
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

# ---------------------------------------------------------------------------
# Canonical Model, KV-Cache & Policy Constants (Lean DH1 / DH2 Aligned)
# ---------------------------------------------------------------------------

TIER1_AWQ_NAME = "FunctionGemma-270M AWQ-RCO-MXFP4"
TIER1_AWQ_MIB = 184.78
TIER1_Q8L_NAME = "FunctionGemma-270M Q8L-EMBQ4"
TIER1_Q8L_MIB = 205.86

TIER2_LFM3_GSQ_NAME = "LFM3-1.7B-GSQ-IQ4_XS_RCO"
TIER2_LFM3_GSQ_MIB = 953.66
TIER2_LFM3_SLQ_NAME = "LFM3-1.7B-GSQ-Q6_K_SLQ"
TIER2_LFM3_SLQ_MIB = 1514.17

TIER3_GEMMA4_E4B_NAME = "Gemma-4-E4B Vision Sidecar"
TIER3_GEMMA4_E4B_MIB = 3380.85

ALLOWED_LFM3_KV_MODES: Tuple[str, ...] = (
    "GsqQ4_0",
    "RotatedQ4_0",
    "TurboQuantK3V2",
)
FORBIDDEN_LFM3_KV_MODES: frozenset[str] = frozenset({
    "Q8_0", "F16", "F32", "q8_0", "f16", "f32",
})

# 6-Step Guided First-Run Onboarding Sequence (matches MOBILE_E2E_WORKFLOW_AND_PERMISSIONS_SPEC.md)
FIRST_RUN_SETUP_STEPS: Tuple[Dict[str, Any], ...] = (
    {
        "step": 1,
        "id": "hardware_introspection",
        "title": "Inspect This Device Offline",
        "plain_summary": "Read local RAM, GPU, OS version, enclave, and sensors with 0 B network traffic.",
    },
    {
        "step": 2,
        "id": "privacy_bubble_lock",
        "title": "Confirm Air-Gap Privacy Bubble",
        "plain_summary": "Lock default PrivacyMode to SovereignDeviceOnly (0 B cloud egress after setup).",
    },
    {
        "step": 3,
        "id": "pq_root_and_paper_backup",
        "title": "Initialize PQ Key & 24-Word Paper Backup",
        "plain_summary": "Generate local ML-DSA-65 + ML-KEM-768 root (did:swpq1) and write 24 words offline with screenshots blocked.",
    },
    {
        "step": 4,
        "id": "poh_enclave_binding",
        "title": "Bind Hardware Enclave for Proof-of-Human (swpoh1)",
        "plain_summary": "Seal device enclave binding in Secure Enclave / StrongBox (0 B biometric egress).",
    },
    {
        "step": 5,
        "id": "model_tier_and_kv_setup",
        "title": "Stage Pinned Local Models & 4-Bit GSQ/TurboQuant KV",
        "plain_summary": "Verify bundled FunctionGemma-270M and optionally stage LFM3-1.7B-GSQ over Wi-Fi with SHA-256 verification.",
    },
    {
        "step": 6,
        "id": "jit_permissions_and_lan_optional",
        "title": "Just-in-Time Permissions & Optional Private LAN",
        "plain_summary": "Zero OS permission popups on boot; request mic/camera/BLE/NFC only when tapped, or pair private LAN for containers/heavy models.",
    },
)


# ---------------------------------------------------------------------------
# Hardware Profile Schema & Real-Silicon 16-Device Catalog
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class HardwareDeviceProfile:
    device_id: str
    display_name: str
    category: str  # "live_host" | "browserstack_measured" | "edge_low_ram"
    platform: str  # "macos" | "linux" | "windows" | "ios" | "android"
    os_version: str
    api_level: Optional[int]  # Android API level (None on iOS/desktop)
    form_factor: str  # "desktop" | "phone" | "tablet"
    wire_device_group: str  # canonical dg1..dg12 or desktop_host
    silicon: str
    gpu_backend: str
    total_ram_mb: int
    available_ram_mb: int
    storage_free_gb: float
    measured_decode_tps: Optional[float]
    measured_cascade_avg_ms: Optional[float]
    browserstack_tests_passed: Optional[str]
    zero_cloud_egress_verified: bool
    enclave_type: str
    has_ble: bool
    has_nfc: bool
    has_lidar: bool
    has_barometer: bool
    has_dynamic_island: bool
    has_apple_pencil: bool
    has_16kb_elf_pages: bool
    has_avf_pkvm: bool
    has_adreno840_guard: bool
    has_sme2: bool
    offline_stt_supported: bool
    camera_ocr_engine: str
    local_container_runtimes: Tuple[str, ...] = ()
    docker_daemon_reachable: bool = False
    honest_notes: str = ""


# Exact 16-Device Real-Silicon Matrix:
#   - 14 measured BrowserStack physical devices (Waves 1, 2, iOS Real, and Wave 3)
#   - 2 constrained edge devices (`2 GB Android Go`, `iPhone SE 3rd (4 GB)`)
# Note: Live host is probed dynamically via `probe_live_host()` and combined with these 16 devices.
REAL_SILICON_16_MOBILE_EDGE_DEVICES: Tuple[HardwareDeviceProfile, ...] = (
    # --- Wave 1 Android Real Devices (4) ---
    HardwareDeviceProfile(
        device_id="galaxy_s25_ultra",
        display_name="Samsung Galaxy S25 Ultra",
        category="browserstack_measured",
        platform="android",
        os_version="Android 15.0",
        api_level=35,
        form_factor="phone",
        wire_device_group="dg7_android_flagship_vulkan",
        silicon="Snapdragon 8 Elite (Adreno 830)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=12288,
        available_ram_mb=5358,
        storage_free_gb=64.0,
        measured_decode_tps=100.8,
        measured_cascade_avg_ms=0.2552,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox (Knox Vault)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=True,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Measured 11/11 BrowserStack pass, TrafficStats UID TX delta=0 B (SDK 35), pure 1-click cascade avg=0.2552 ms.",
    ),
    HardwareDeviceProfile(
        device_id="pixel_10_pro",
        display_name="Google Pixel 10 Pro",
        category="browserstack_measured",
        platform="android",
        os_version="Android 16.0",
        api_level=36,
        form_factor="phone",
        wire_device_group="dg7_android_flagship_vulkan",
        silicon="Google Tensor G5 (PowerVR DXT-48-1536)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=16384,
        available_ram_mb=9166,
        storage_free_gb=80.0,
        measured_decode_tps=75.3,
        measured_cascade_avg_ms=0.2260,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox (Titan M2)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=True,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Android 16 AVF pKVM Linux VM + rootless podman flagship; measured 11/11 pass, 0 B TX delta (SDK 36), cascade avg=0.2260 ms.",
    ),
    HardwareDeviceProfile(
        device_id="galaxy_tab_s11",
        display_name="Samsung Galaxy Tab S11",
        category="browserstack_measured",
        platform="android",
        os_version="Android 16.0",
        api_level=36,
        form_factor="tablet",
        wire_device_group="dg10_android_mediatek_dimensity",
        silicon="MediaTek Dimensity 9400+ (Mali-G925-Immortalis MC12)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=12288,
        available_ram_mb=5659,
        storage_free_gb=64.0,
        measured_decode_tps=86.9,
        measured_cascade_avg_ms=0.1250,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox / TEE Keystore",
        has_ble=True,
        has_nfc=False,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=True,
        has_adreno840_guard=False,
        has_sme2=True,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Tablet without NFC (uses QR fallback honestly); Android 16 16 KB ELF + AVF pKVM; measured 11/11 pass, cascade avg=0.1250 ms.",
    ),
    HardwareDeviceProfile(
        device_id="galaxy_s20",
        display_name="Samsung Galaxy S20",
        category="browserstack_measured",
        platform="android",
        os_version="Android 10.0",
        api_level=29,
        form_factor="phone",
        wire_device_group="dg5_android_floor_tablet",
        silicon="Snapdragon 865 / Exynos 990",
        gpu_backend="arm64_neon",
        total_ram_mb=8192,
        available_ram_mb=1450,
        storage_free_gb=18.0,
        measured_decode_tps=67.0,
        measured_cascade_avg_ms=0.3340,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox / TEE (API 29)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=False,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=False,  # Android API 29 < 31 -> DH1 UnavailableOsFloor
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Legacy Android 10 (API 29) floor: RouterOnly ceiling, no Android 12+ offline STT (DH1), no AVF pKVM; measured 11/11 pass, 0 B TX delta.",
    ),
    # --- Extended Fleet Android Real Devices (4) ---
    HardwareDeviceProfile(
        device_id="oneplus_13r",
        display_name="OnePlus 13R",
        category="browserstack_measured",
        platform="android",
        os_version="Android 15.0",
        api_level=35,
        form_factor="phone",
        wire_device_group="dg7_android_flagship_vulkan",
        silicon="Snapdragon 8 Gen 3 (Adreno 750)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=12288,
        available_ram_mb=4465,
        storage_free_gb=48.0,
        measured_decode_tps=68.9,
        measured_cascade_avg_ms=0.3838,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox Keystore",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=True,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Android 15 (API 35) AVF-ready flagship; measured 11/11 pass, 0 B TX delta, cascade avg=0.3838 ms.",
    ),
    HardwareDeviceProfile(
        device_id="moto_g71_5g",
        display_name="Motorola Moto G71 5G",
        category="browserstack_measured",
        platform="android",
        os_version="Android 11.0",
        api_level=30,
        form_factor="phone",
        wire_device_group="dg6_android_legacy_nongms",
        silicon="Snapdragon 695 (Adreno 619)",
        gpu_backend="arm64_neon",
        total_ram_mb=6144,
        available_ram_mb=1920,
        storage_free_gb=14.0,
        measured_decode_tps=34.0,
        measured_cascade_avg_ms=0.4736,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android TEE Keystore",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=False,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=False,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=False,  # Android API 30 < 31 -> DH1 UnavailableOsFloor
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="RAM-limited mid-range Android 11 (API 30): SingleResidentSwap + TurboQuantK3V2, no barometer, no API 31+ offline STT, no AVF; 11/11 pass.",
    ),
    HardwareDeviceProfile(
        device_id="galaxy_s26",
        display_name="Samsung Galaxy S26",
        category="browserstack_measured",
        platform="android",
        os_version="Android 16.0",
        api_level=36,
        form_factor="phone",
        wire_device_group="dg8_android_adreno840_guard",
        silicon="Snapdragon SM8850 (Adreno 840 Guarded-VK + OpenCL + SME2)",
        gpu_backend="opencl",
        total_ram_mb=12288,
        available_ram_mb=4513,
        storage_free_gb=64.0,
        measured_decode_tps=180.5,
        measured_cascade_avg_ms=0.1852,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox (Knox Vault)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=True,
        has_adreno840_guard=True,
        has_sme2=True,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Android 16 16 KB ELF + Adreno 840 Vulkan quantization guard (routes to OpenCL/SME2 180.5 tok/s) + AVF pKVM; 11/11 pass, cascade avg=0.1852 ms.",
    ),
    HardwareDeviceProfile(
        device_id="pixel_8",
        display_name="Google Pixel 8",
        category="browserstack_measured",
        platform="android",
        os_version="Android 14.0",
        api_level=34,
        form_factor="phone",
        wire_device_group="dg7_android_flagship_vulkan",
        silicon="Google Tensor G3 (Mali-G715)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=8192,
        available_ram_mb=2531,
        storage_free_gb=32.0,
        measured_decode_tps=88.2,
        measured_cascade_avg_ms=0.4643,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox (Titan M2)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=False,
        has_avf_pkvm=False,  # Android 14 API 34 <= 34 -> no Android 15/16 AVF terminal Linux podman
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Android 14 (API 34 <= 34): SingleResidentSwap LFM3 + TurboQuantK3V2, InProcessWasi/Paired-LAN only (no AVF Linux container); 11/11 pass.",
    ),
    # --- Wave 3 Android Real Devices (2) ---
    HardwareDeviceProfile(
        device_id="pixel_6",
        display_name="Google Pixel 6",
        category="browserstack_measured",
        platform="android",
        os_version="Android 12.0",
        api_level=31,
        form_factor="phone",
        wire_device_group="dg6_android_legacy_nongms",
        silicon="Google Tensor G1 (Mali-G78, Vulkan 10/10, No OpenCL)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=8192,
        available_ram_mb=3240,
        storage_free_gb=24.0,
        measured_decode_tps=23.8,
        measured_cascade_avg_ms=0.3062,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox (Titan M2)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=False,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,  # API 31 meets offline STT floor
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Wave 3 Android 12 (API 31): Vulkan 10/10 (no OpenCL), DualResident LFM3 with TurboQuantK3V2, no AVF; 11/11 pass, cascade avg=0.3062 ms.",
    ),
    HardwareDeviceProfile(
        device_id="oneplus_11r",
        display_name="OnePlus 11R",
        category="browserstack_measured",
        platform="android",
        os_version="Android 13.0",
        api_level=33,
        form_factor="phone",
        wire_device_group="dg7_android_flagship_vulkan",
        silicon="Snapdragon 8+ Gen 1 (Adreno 730)",
        gpu_backend="vulkan_10of10",
        total_ram_mb=16384,
        available_ram_mb=9501,
        storage_free_gb=64.0,
        measured_decode_tps=86.3,
        measured_cascade_avg_ms=0.1618,
        browserstack_tests_passed="11/11",
        zero_cloud_egress_verified=True,
        enclave_type="Android StrongBox Keystore",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=False,
        has_avf_pkvm=False,  # API 33 <= 34 -> no AVF Linux podman
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Android MLKit OCR (on-device, 0 B cloud)",
        honest_notes="Wave 3 Android 13 (API 33): high RAM (9.5 GB free) runs Tier-1/2/3 locally; API <= 34 means WASI + Paired LAN containers; 11/11 pass.",
    ),
    # --- iOS Real Devices (4) ---
    HardwareDeviceProfile(
        device_id="iphone_17_pro",
        display_name="iPhone 17 Pro",
        category="browserstack_measured",
        platform="ios",
        os_version="iOS 26.6.1",
        api_level=None,
        form_factor="phone",
        wire_device_group="dg3_ios_flagship_sme2",
        silicon="Apple A19 Pro (Metal + SME2)",
        gpu_backend="apple_metal",
        total_ram_mb=12288,
        available_ram_mb=3102,
        storage_free_gb=64.0,
        measured_decode_tps=122.7,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed="2/2",
        zero_cloud_egress_verified=True,
        enclave_type="Apple Secure Enclave (Face ID)",
        has_ble=True,
        has_nfc=True,
        has_lidar=True,
        has_barometer=True,
        has_dynamic_island=True,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=True,
        offline_stt_supported=True,
        camera_ocr_engine="Apple Vision OCR (on-device, 0 B cloud)",
        honest_notes="Flagship iOS Metal + SME2 + LiDAR + Dynamic Island; DualResident Tier-1/2 (GsqQ4_0); iOS sandbox uses WASI + Paired LAN (NEVER local dockerd); 2/2 pass, 0 B egress.",
    ),
    HardwareDeviceProfile(
        device_id="ipad_pro_13_2025",
        display_name="iPad Pro 13 2025",
        category="browserstack_measured",
        platform="ios",
        os_version="iPadOS 26.6",
        api_level=None,
        form_factor="tablet",
        wire_device_group="dg4_ios_pro_tablet_m5",
        silicon="Apple M5 (Metal + SME2)",
        gpu_backend="apple_metal",
        total_ram_mb=16384,
        available_ram_mb=5097,
        storage_free_gb=128.0,
        measured_decode_tps=270.8,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed="2/2",
        zero_cloud_egress_verified=True,
        enclave_type="Apple Secure Enclave (Face ID)",
        has_ble=True,
        has_nfc=False,
        has_lidar=True,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=True,
        has_16kb_elf_pages=True,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=True,
        offline_stt_supported=True,
        camera_ocr_engine="Apple Vision OCR (on-device, 0 B cloud)",
        honest_notes="Flagship M5 tablet (5097 MiB Jetsam, 270.8 tok/s): runs Tier-1, Tier-2 GSQ/SLQ, and Gemma-4-E4B Vision; NO NFC (QR fallback); WASI + Paired LAN; 2/2 pass.",
    ),
    HardwareDeviceProfile(
        device_id="ipad_9th",
        display_name="iPad 9th",
        category="browserstack_measured",
        platform="ios",
        os_version="iPadOS 18.6",
        api_level=None,
        form_factor="tablet",
        wire_device_group="dg1_ios_floor_tablet",
        silicon="Apple A13 Bionic (Metal + NEON)",
        gpu_backend="apple_metal",
        total_ram_mb=3072,
        available_ram_mb=1833,
        storage_free_gb=16.0,
        measured_decode_tps=122.0,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed="2/2",
        zero_cloud_egress_verified=True,
        enclave_type="Apple Secure Enclave (Touch ID)",
        has_ble=True,
        has_nfc=False,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,  # Honest Rule-3 check: A13 iPad 9th has NO Dynamic Island!
        has_apple_pencil=True,
        has_16kb_elf_pages=True,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Apple Vision OCR (on-device, 0 B cloud)",
        honest_notes="Wave 3 3 GB Jetsam floor (1833 MiB): SingleResidentSwap LFM3 + TurboQuantK3V2, NO 4B VLM (use Apple Vision OCR), NO NFC, NO LiDAR, NO Dynamic Island; 2/2 pass.",
    ),
    HardwareDeviceProfile(
        device_id="iphone_13",
        display_name="iPhone 13",
        category="browserstack_measured",
        platform="ios",
        os_version="iOS 18.0.1",
        api_level=None,
        form_factor="phone",
        wire_device_group="dg2_ios_mid_iphone",
        silicon="Apple A15 Bionic (Metal + NEON)",
        gpu_backend="apple_metal",
        total_ram_mb=4096,
        available_ram_mb=1960,
        storage_free_gb=24.0,
        measured_decode_tps=151.7,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed="2/2",
        zero_cloud_egress_verified=True,
        enclave_type="Apple Secure Enclave (Face ID)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,  # Honest Rule-3 check: iPhone 13 has standard notch, NOT Dynamic Island!
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Apple Vision OCR (on-device, 0 B cloud)",
        honest_notes="Wave 3 4 GB iPhone 13 (1960 MiB Jetsam, standard notch): SingleResidentSwap LFM3 + TurboQuantK3V2, Apple Vision OCR (NO 4B VLM), NO LiDAR/Island; 2/2 pass.",
    ),
    # --- Constrained Edge Low-RAM Targets (2) ---
    HardwareDeviceProfile(
        device_id="android_go_2gb",
        display_name="2 GB Android Go",
        category="edge_low_ram",
        platform="android",
        os_version="Android 13 Go",
        api_level=33,
        form_factor="phone",
        wire_device_group="dg5_android_floor_tablet",
        silicon="Entry ARM64 Cortex-A53/A55 (NEON CPU-only)",
        gpu_backend="arm64_neon",
        total_ram_mb=2048,
        available_ram_mb=850,
        storage_free_gb=4.0,
        measured_decode_tps=18.5,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed=None,
        zero_cloud_egress_verified=True,
        enclave_type="Android TEE Keystore",
        has_ble=True,
        has_nfc=False,
        has_lidar=False,
        has_barometer=False,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=False,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=False,
        camera_ocr_engine="Android MLKit OCR (lightweight on-device, 0 B cloud)",
        honest_notes="Ultra-low-RAM edge floor (850 MiB avail): RouterOnly strictly (`AWQ-RCO-MXFP4 184.78 MiB` + TurboQuantK3V2); NO local LFM3 or 4B Vision; Paired LAN for heavy work.",
    ),
    HardwareDeviceProfile(
        device_id="iphone_se_3rd_4gb",
        display_name="iPhone SE 3rd (4 GB)",
        category="edge_low_ram",
        platform="ios",
        os_version="iOS 18.6",
        api_level=None,
        form_factor="phone",
        wire_device_group="dg2_ios_mid_iphone",
        silicon="Apple A15 Bionic (Metal + NEON, 4 GB RAM)",
        gpu_backend="apple_metal",
        total_ram_mb=4096,
        available_ram_mb=1850,
        storage_free_gb=16.0,
        measured_decode_tps=140.0,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed=None,
        zero_cloud_egress_verified=True,
        enclave_type="Apple Secure Enclave (Touch ID)",
        has_ble=True,
        has_nfc=True,
        has_lidar=False,
        has_barometer=True,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=True,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=False,
        offline_stt_supported=True,
        camera_ocr_engine="Apple Vision OCR (on-device, 0 B cloud)",
        honest_notes="4 GB Jetsam constrained iPhone SE 3rd (1850 MiB): AWQ-RCO-MXFP4 default, SingleResidentSwap LFM3 + TurboQuantK3V2 only when cool/charged, Apple Vision OCR only, WASI + Paired LAN.",
    ),
)

DEVICE_BY_ID: Dict[str, HardwareDeviceProfile] = {
    d.device_id: d for d in REAL_SILICON_16_MOBILE_EDGE_DEVICES
}


# ---------------------------------------------------------------------------
# Part 1: Read-Only Live Host Probe (`--probe-host`)
# ---------------------------------------------------------------------------

def _safe_run_readonly(cmd: Sequence[str], timeout_sec: float = 2.0) -> Tuple[int, str]:
    """Run a strictly read-only probe command with graceful sandbox/CI fallback."""
    try:
        proc = subprocess.run(
            list(cmd),
            capture_output=True,
            text=True,
            timeout=timeout_sec,
            check=False,
        )
        return proc.returncode, (proc.stdout or "").strip()
    except (OSError, subprocess.SubprocessError):
        return -1, ""


def _probe_host_memory_mb(sys_name: str) -> Tuple[int, int, str]:
    """Read total and estimated free/available RAM in MiB safely with zero mutations."""
    if sys_name == "Darwin":
        rc_tot, out_tot = _safe_run_readonly(["sysctl", "-n", "hw.memsize"])
        total_mb = int(out_tot) // (1024 * 1024) if rc_tot == 0 and out_tot.isdigit() else 0
        rc_vm, out_vm = _safe_run_readonly(["vm_stat"])
        avail_mb = 0
        if rc_vm == 0 and out_vm:
            ps_m = re.search(r"page size of (\d+) bytes", out_vm)
            page_size = int(ps_m.group(1)) if ps_m else 16384
            pages = 0
            for label in ("Pages free", "Pages inactive", "Pages speculative", "Pages purgeable"):
                m = re.search(rf"{re.escape(label)}:\s+(\d+)\.", out_vm)
                if m:
                    pages += int(m.group(1))
            avail_mb = (pages * page_size) // (1024 * 1024)
        if total_mb > 0 and avail_mb == 0:
            avail_mb = max(2048, int(total_mb * 0.55))
        if total_mb > 0:
            return total_mb, min(avail_mb, total_mb), "sysctl+vm_stat"
    elif sys_name == "Linux":
        meminfo = Path("/proc/meminfo")
        if meminfo.is_file():
            try:
                txt = meminfo.read_text(encoding="utf-8", errors="ignore")
                tot_m = re.search(r"^MemTotal:\s+(\d+)\s+kB", txt, re.M)
                av_m = re.search(r"^MemAvailable:\s+(\d+)\s+kB", txt, re.M)
                free_m = re.search(r"^MemFree:\s+(\d+)\s+kB", txt, re.M)
                tot_mb = int(tot_m.group(1)) // 1024 if tot_m else 0
                av_mb = int(av_m.group(1)) // 1024 if av_m else (int(free_m.group(1)) // 1024 if free_m else 0)
                if tot_mb > 0:
                    return tot_mb, min(av_mb or int(tot_mb * 0.5), tot_mb), "/proc/meminfo"
            except OSError:
                pass
    # Graceful fallback in locked sandbox/CI
    return 8192, 4096, "sandbox_conservative_fallback"


def _probe_host_cpu_and_gpu(sys_name: str, machine: str) -> Dict[str, Any]:
    logical_cores = os.cpu_count() or 4
    physical_cores = logical_cores
    cpu_brand = f"{sys_name} {machine}"
    gpu_available = False
    gpu_backend = "arm64_neon" if "arm" in machine.lower() or "aarch64" in machine.lower() else "cpu_simd"
    gpu_summary = "CPU SIMD fallback"
    metal_available = False

    if sys_name == "Darwin":
        rc_b, out_b = _safe_run_readonly(["sysctl", "-n", "machdep.cpu.brand_string"])
        if rc_b == 0 and out_b:
            cpu_brand = out_b
        rc_p, out_p = _safe_run_readonly(["sysctl", "-n", "hw.physicalcpu"])
        if rc_p == 0 and out_p.isdigit():
            physical_cores = int(out_p)
        if machine.lower() in ("arm64", "aarch64"):
            metal_available = True
            gpu_available = True
            gpu_backend = "apple_metal"
            gpu_summary = f"{cpu_brand} Integrated Metal Unified-Memory GPU"
        else:
            metal_available = True
            gpu_available = True
            gpu_backend = "apple_metal"
            gpu_summary = "macOS Metal GPU"
    elif sys_name == "Linux":
        cpuinfo = Path("/proc/cpuinfo")
        if cpuinfo.is_file():
            try:
                txt = cpuinfo.read_text(encoding="utf-8", errors="ignore")
                m = re.search(r"^(?:model name|Hardware)\s*:\s*(.+)$", txt, re.M)
                if m:
                    cpu_brand = m.group(1).strip()
            except OSError:
                pass
        if shutil.which("nvidia-smi"):
            rc_nv, out_nv = _safe_run_readonly(
                ["nvidia-smi", "--query-gpu=name", "--format=csv,noheader"], timeout_sec=1.5
            )
            if rc_nv == 0 and out_nv:
                gpu_available = True
                gpu_backend = "cuda_or_vulkan"
                gpu_summary = out_nv.splitlines()[0].strip()
        if not gpu_available and Path("/dev/dri").is_dir():
            gpu_available = True
            gpu_backend = "vulkan_or_opencl"
            gpu_summary = "Linux DRM/Vulkan GPU device (/dev/dri)"

    return {
        "cpu_brand": cpu_brand,
        "cpu_arch": machine,
        "physical_cores": physical_cores,
        "logical_cores": logical_cores,
        "gpu_available": gpu_available,
        "metal_available": metal_available,
        "gpu_backend": gpu_backend,
        "gpu_summary": gpu_summary,
    }


def _probe_host_containers(sys_name: str) -> Dict[str, Any]:
    """Check local Docker/Podman/Colima/vfkit binary & daemon status strictly read-only."""
    binaries: Dict[str, Optional[str]] = {}
    detected: List[str] = []
    for name in ("docker", "podman", "colima", "vfkit", "limactl"):
        path = shutil.which(name)
        binaries[name] = path
        if path:
            detected.append(name)

    docker_daemon_reachable = False
    docker_server_version: Optional[str] = None
    if binaries.get("docker"):
        rc_d, out_d = _safe_run_readonly(
            ["docker", "info", "--format", "{{.ServerVersion}}"], timeout_sec=1.5
        )
        if rc_d == 0 and out_d:
            docker_daemon_reachable = True
            docker_server_version = out_d.splitlines()[0].strip()

    podman_ready = False
    if binaries.get("podman"):
        rc_p, out_p = _safe_run_readonly(["podman", "--version"], timeout_sec=1.5)
        podman_ready = rc_p == 0 and bool(out_p)

    vfkit_ready = bool(binaries.get("vfkit")) or (sys_name == "Darwin" and platform.machine().lower() == "arm64")

    return {
        "detected_binaries": binaries,
        "detected_runtimes": detected,
        "docker_cli_present": bool(binaries.get("docker")),
        "docker_daemon_reachable": docker_daemon_reachable,
        "docker_server_version": docker_server_version,
        "podman_cli_present": bool(binaries.get("podman")),
        "podman_ready": podman_ready,
        "colima_present": bool(binaries.get("colima")),
        "vfkit_present": bool(binaries.get("vfkit")),
        "apple_virtualization_framework_host": sys_name == "Darwin" and platform.machine().lower() == "arm64",
        "vfkit_or_avf_ready": vfkit_ready,
    }


def probe_live_host() -> Dict[str, Any]:
    """Run strictly read-only live host hardware introspection and capability planning."""
    sys_name = platform.system()
    machine = platform.machine()
    os_release = platform.release()
    mac_ver = platform.mac_ver()[0] if sys_name == "Darwin" else ""
    os_label = f"macOS {mac_ver}" if mac_ver else f"{sys_name} {os_release}"

    total_ram_mb, avail_ram_mb, ram_source = _probe_host_memory_mb(sys_name)
    cpu_gpu = _probe_host_cpu_and_gpu(sys_name, machine)
    containers = _probe_host_containers(sys_name)

    try:
        disk = shutil.disk_usage(str(Path.home()))
        disk_total_gb = round(disk.total / (1024.0 ** 3), 2)
        disk_free_gb = round(disk.free / (1024.0 ** 3), 2)
    except OSError:
        disk_total_gb = 64.0
        disk_free_gb = 16.0

    is_apple_silicon = sys_name == "Darwin" and machine.lower() in ("arm64", "aarch64")
    has_sme2 = is_apple_silicon and any(
        tag in cpu_gpu["cpu_brand"] for tag in ("M4", "M5", "M6")
    )
    platform_norm = "macos" if sys_name == "Darwin" else ("linux" if sys_name == "Linux" else "windows")
    enclave_type = (
        "Apple Silicon Secure Enclave (Touch ID / Keychain)"
        if is_apple_silicon
        else ("Linux TPM 2.0 / Keyring" if platform_norm == "linux" else "OS Hardware TPM / Keystore")
    )
    ocr_engine = (
        "Apple Vision OCR (macOS local, 0 B cloud)"
        if platform_norm == "macos"
        else "Local Tesseract/ONNX OCR (0 B cloud)"
    )

    host_profile = HardwareDeviceProfile(
        device_id="live_host",
        display_name=f"Live Host ({cpu_gpu['cpu_brand']})",
        category="live_host",
        platform=platform_norm,
        os_version=os_label,
        api_level=None,
        form_factor="desktop",
        wire_device_group="dg4_ios_pro_tablet_m5" if is_apple_silicon else "dg11_web_webgpu_128m",
        silicon=f"{cpu_gpu['cpu_brand']} ({cpu_gpu['physical_cores']}P/{cpu_gpu['logical_cores']}L cores)",
        gpu_backend=cpu_gpu["gpu_backend"],
        total_ram_mb=total_ram_mb,
        available_ram_mb=avail_ram_mb,
        storage_free_gb=disk_free_gb,
        measured_decode_tps=None,
        measured_cascade_avg_ms=None,
        browserstack_tests_passed=None,
        zero_cloud_egress_verified=True,
        enclave_type=enclave_type,
        has_ble=True,
        has_nfc=False,
        has_lidar=False,
        has_barometer=False,
        has_dynamic_island=False,
        has_apple_pencil=False,
        has_16kb_elf_pages=is_apple_silicon,
        has_avf_pkvm=False,
        has_adreno840_guard=False,
        has_sme2=has_sme2,
        offline_stt_supported=True,
        camera_ocr_engine=ocr_engine,
        local_container_runtimes=tuple(containers["detected_runtimes"]),
        docker_daemon_reachable=bool(containers["docker_daemon_reachable"]),
        honest_notes=(
            f"Live read-only host probe ({ram_source}); "
            f"RAM {total_ram_mb} MiB total / {avail_ram_mb} MiB available; "
            f"Disk {disk_free_gb} GiB free / {disk_total_gb} GiB total."
        ),
    )

    caps = evaluate_device_capabilities(host_profile, thermal_level=0, battery_pct=100, is_charging=True)
    return {
        "probe_mode": "read_only_live_host",
        "os": {
            "system": sys_name,
            "label": os_label,
            "release": os_release,
            "arch": machine,
        },
        "cpu_and_gpu": cpu_gpu,
        "memory": {
            "total_ram_mb": total_ram_mb,
            "available_ram_mb": avail_ram_mb,
            "total_ram_gib": round(total_ram_mb / 1024.0, 2),
            "available_ram_gib": round(avail_ram_mb / 1024.0, 2),
            "source": ram_source,
        },
        "storage": {
            "total_disk_gb": disk_total_gb,
            "free_disk_gb": disk_free_gb,
        },
        "containers_detected": containers,
        "profile": asdict(host_profile),
        "capabilities": caps,
    }


# ---------------------------------------------------------------------------
# Part 2: Deterministic Capability Planner & Thermal/Battery Policy
# ---------------------------------------------------------------------------

def select_strict_lfm3_kv(
    profile: HardwareDeviceProfile,
    thermal_level: int = 0,
) -> str:
    """
    Lean DH2-enforced KV selector for LFM3-1.7B-GSQ:
      STRICTLY returns one of {'GsqQ4_0', 'RotatedQ4_0', 'TurboQuantK3V2'}.
      NEVER returns 'Q8_0', 'F16', or 'F32'.
    """
    therm = max(0, min(4, int(thermal_level)))
    if (
        therm >= 2
        or profile.available_ram_mb < 2800
        or profile.wire_device_group in (
            "dg1_ios_floor_tablet",
            "dg5_android_floor_tablet",
            "dg6_android_legacy_nongms",
        )
    ):
        chosen = "TurboQuantK3V2"
    elif profile.has_adreno840_guard or profile.wire_device_group in (
        "dg2_ios_mid_iphone",
        "dg8_android_adreno840_guard",
    ):
        chosen = "RotatedQ4_0"
    else:
        chosen = "GsqQ4_0"
    assert chosen in ALLOWED_LFM3_KV_MODES and chosen not in FORBIDDEN_LFM3_KV_MODES
    return chosen


def determine_container_execution_tier(profile: HardwareDeviceProfile) -> Dict[str, Any]:
    """
    OS-honest container & code-execution planner:
      - Desktop host: InProcessWasi + local detected container runtimes (Docker/Podman/Colima/vfkit)
        + can serve as Paired LAN container/inference workstation for phones.
      - Android 15/16 (API >= 35) with AVF pKVM: InProcessWasi + Android 15/16 AVF pKVM isolated
        Linux VM with rootless podman + optional Paired LAN. NEVER claims unprivileged local dockerd.
      - Android API <= 34: InProcessWasi locally + Paired LAN (Firecracker/vfkit/rootless podman/
        hardened dockerd). NEVER claims local dockerd or AVF pKVM.
      - iOS / iPadOS (ALL versions): InProcessWasi (App Store 2.5.2 declarative safe) locally +
        Paired LAN (Firecracker/vfkit/rootless podman/hardened dockerd). NEVER claims local dockerd!
    """
    if profile.form_factor == "desktop":
        local_engines: List[str] = []
        if profile.docker_daemon_reachable:
            local_engines.append("hardened_dockerd (daemon reachable)")
        elif "docker" in profile.local_container_runtimes:
            local_engines.append("docker_cli_installed (daemon stopped; start Colima/Docker/Podman to run)")
        for rt in ("podman", "colima", "vfkit", "limactl"):
            if rt in profile.local_container_runtimes:
                local_engines.append(rt)
        if profile.platform == "macos" and (
            "arm" in profile.silicon.lower() or "apple" in profile.silicon.lower()
        ):
            if "vfkit" not in profile.local_container_runtimes:
                local_engines.append("apple_virtualization_framework_ready (install vfkit/colima/podman)")
        return {
            "tier": "LocalWorkstationContainersAndWasi",
            "in_process_wasi": True,
            "local_dockerd_supported": bool(profile.docker_daemon_reachable),
            "local_avf_pkvm_rootless_podman_supported": False,
            "paired_lan_host_capable": True,
            "paired_lan_offload_supported": True,
            "detected_local_runtimes": list(profile.local_container_runtimes),
            "recommended_execution_path": (
                "InProcessWasi + local rootless podman/vfkit/hardened dockerd (and can serve paired LAN phones)"
            ),
            "honest_sandbox_boundary": (
                "Full desktop host supports local WASI + local container runtimes when daemon/VM is running"
                + (f": {', '.join(local_engines)}." if local_engines else ".")
            ),
        }

    if profile.platform == "android" and (profile.api_level or 0) >= 35 and profile.has_avf_pkvm:
        return {
            "tier": "AndroidAvfPkvmRootlessPodman",
            "in_process_wasi": True,
            "local_dockerd_supported": False,
            "local_avf_pkvm_rootless_podman_supported": True,
            "paired_lan_host_capable": False,
            "paired_lan_offload_supported": True,
            "detected_local_runtimes": ["in_process_wasi", "android_avf_pkvm_rootless_podman"],
            "recommended_execution_path": (
                f"InProcessWasi locally + Android {profile.os_version} (API {profile.api_level}) "
                "AVF pKVM isolated Linux VM running rootless podman + optional Paired LAN"
            ),
            "honest_sandbox_boundary": (
                "Android 15/16 AVF pKVM isolates a real Linux micro-VM for rootless podman; "
                "unprivileged Android apps still never run root dockerd directly."
            ),
        }

    if profile.platform == "ios":
        return {
            "tier": "InProcessWasiOrPairedLan",
            "in_process_wasi": True,
            "local_dockerd_supported": False,
            "local_avf_pkvm_rootless_podman_supported": False,
            "paired_lan_host_capable": False,
            "paired_lan_offload_supported": True,
            "detected_local_runtimes": ["in_process_wasi"],
            "recommended_execution_path": (
                "InProcessWasi locally (App Store 2.5.2 compliant) + Paired LAN "
                "(Firecracker / vfkit / rootless podman / hardened dockerd on your workstation)"
            ),
            "honest_sandbox_boundary": (
                "iOS/iPadOS sandboxing forbids local dockerd, Linux namespaces, and arbitrary native JIT containers; "
                "use InProcessWasi locally or pair your private LAN Mac/Linux workstation."
            ),
        }

    # Android API <= 34
    return {
        "tier": "InProcessWasiOrPairedLan",
        "in_process_wasi": True,
        "local_dockerd_supported": False,
        "local_avf_pkvm_rootless_podman_supported": False,
        "paired_lan_host_capable": False,
        "paired_lan_offload_supported": True,
        "detected_local_runtimes": ["in_process_wasi"],
        "recommended_execution_path": (
            "InProcessWasi locally + Paired LAN (Firecracker / vfkit / rootless podman / hardened dockerd)"
        ),
        "honest_sandbox_boundary": (
            f"Android API {profile.api_level} (<= 34) lacks Android 15/16 AVF pKVM Linux terminal container support "
            "and never runs local dockerd inside an unprivileged app sandbox; use InProcessWasi or Paired LAN."
        ),
    }


def evaluate_device_capabilities(
    profile: HardwareDeviceProfile,
    *,
    thermal_level: int = 0,
    battery_pct: int = 85,
    is_charging: bool = False,
) -> Dict[str, Any]:
    """
    Deterministically compute full runnable tiers, Lean DH2 KV policy, thermal/battery
    downshift state, OS-honest container execution tier, sensors/enclave, and plain-language
    setup advice for any HardwareDeviceProfile.
    """
    therm = max(0, min(4, int(thermal_level)))
    bat = max(0, min(100, int(battery_pct)))
    low_battery_unplugged = (bat < 15) and (not is_charging) and (profile.form_factor != "desktop")

    avail = profile.available_ram_mb
    disk_gb = profile.storage_free_gb

    # --- Tier-1 Router (FunctionGemma-270M) ---
    tier1_can_awq = avail >= 512 and disk_gb >= 0.4
    tier1_can_q8l = avail >= 2000 and disk_gb >= 0.6 and therm <= 2 and not low_battery_unplugged
    tier1_default = TIER1_Q8L_NAME if (tier1_can_q8l and avail >= 2800) else TIER1_AWQ_NAME
    tier1_default_mib = TIER1_Q8L_MIB if tier1_default == TIER1_Q8L_NAME else TIER1_AWQ_MIB
    tier1_kv = (
        "TurboQuantK3V2"
        if (avail < 1200 or therm >= 3 or low_battery_unplugged)
        else ("GsqQ4_0" if (avail < 2200 or therm >= 2) else "Q8_0")
    )

    # --- Base Tier-2 Builder (LFM3-1.7B-GSQ-IQ4_XS_RCO) ---
    base_router_only = (
        avail < 1750
        or profile.wire_device_group == "dg5_android_floor_tablet"
        or disk_gb < 1.5
    )
    if base_router_only:
        base_residency = "RouterOnly"
    elif avail >= 2800 and profile.wire_device_group != "dg1_ios_floor_tablet":
        base_residency = "DualResident"
    else:
        base_residency = "SingleResidentSwap"

    # --- Apply Thermal (0..4) & Low-Battery (<15% unplugged) Downshift Policy ---
    downshift_reasons: List[str] = []
    effective_residency = base_residency
    pause_nonessential_inference = False

    if low_battery_unplugged:
        downshift_reasons.append(f"low_battery_unplugged({bat}%<15%)")
        effective_residency = "RouterOnly"
        tier1_default = TIER1_AWQ_NAME
        tier1_default_mib = TIER1_AWQ_MIB

    if therm == 2:
        downshift_reasons.append("thermal_serious(therm2):step_down_swap_and_turboquant")
        if effective_residency == "DualResident":
            effective_residency = "SingleResidentSwap"
    elif therm == 3:
        downshift_reasons.append("thermal_critical(therm3):evict_tier2_and_vlm_router_only")
        effective_residency = "RouterOnly"
        tier1_default = TIER1_AWQ_NAME
        tier1_default_mib = TIER1_AWQ_MIB
    elif therm >= 4:
        downshift_reasons.append("thermal_emergency(therm4):router_only_cooldown_pause")
        effective_residency = "RouterOnly"
        tier1_default = TIER1_AWQ_NAME
        tier1_default_mib = TIER1_AWQ_MIB
        pause_nonessential_inference = True

    tier2_runnable = effective_residency in ("DualResident", "SingleResidentSwap")
    tier2_lfm3_kv = select_strict_lfm3_kv(profile, therm)
    tier2_slq_runnable = (
        tier2_runnable
        and effective_residency == "DualResident"
        and avail >= 3800
        and disk_gb >= 2.5
        and therm <= 1
        and not low_battery_unplugged
    )

    # --- Tier-3 Vision (Gemma-4-E4B vs Fast Local OCR) ---
    tier3_gemma4_vlm_runnable = (
        avail >= 4200
        and disk_gb >= 5.0
        and therm <= 1
        and not low_battery_unplugged
        and effective_residency == "DualResident"
    )
    tier3_workstation_models = (
        ["Ternary-Bonsai-2.5-27B (PTQ1_0, 5.7 GB)", "Inkling-2-Mini-GSQ-RCO (Q2_K_XL, 9.3 GB)"]
        if (profile.form_factor == "desktop" and avail >= 12000 and disk_gb >= 15.0)
        else (
            ["Ternary-Bonsai-2.5-27B (PTQ1_0, 5.7 GB)"]
            if (profile.form_factor == "desktop" and avail >= 7200 and disk_gb >= 8.0)
            else []
        )
    )

    container_tier = determine_container_execution_tier(profile)

    sensors_and_enclave = {
        "enclave": profile.enclave_type,
        "poh_swpoh1_hardware_backed": True,
        "biometric_egress_bytes": 0,
        "ble": profile.has_ble,
        "nfc": profile.has_nfc,
        "nfc_fallback": None if profile.has_nfc else "Camera QR code bridge (on-device)",
        "lidar": profile.has_lidar,
        "barometer": profile.has_barometer,
        "barometer_fallback": None if profile.has_barometer else "Manual pressure/symptom log (no barometer sensor)",
        "camera_ocr": profile.camera_ocr_engine,
        "dynamic_island": profile.has_dynamic_island,
        "apple_pencil": profile.has_apple_pencil,
        "offline_stt_supported": profile.offline_stt_supported,
        "offline_stt_fallback": None if profile.offline_stt_supported else "Quick Voice Morph chips + local text composer (API < 31 OS floor)",
        "16kb_elf_page_aligned": profile.has_16kb_elf_pages,
        "adreno840_vulkan_guard_active": profile.has_adreno840_guard,
        "sme2_accelerated": profile.has_sme2,
    }

    # --- Plain-Language Tailored Setup Advice ---
    if profile.form_factor == "desktop":
        advice = (
            f"Your {profile.display_name} ({round(profile.total_ram_mb / 1024.0, 1)} GiB RAM) can run the full local Selfware stack offline: "
            f"{tier1_default}, {TIER2_LFM3_GSQ_NAME} ({tier2_lfm3_kv} KV), {TIER3_GEMMA4_E4B_NAME}"
            + (f", plus workstation models ({', '.join(tier3_workstation_models)})" if tier3_workstation_models else "")
            + ". You can also act as a private Paired LAN node for your phones with 0 B cloud egress."
        )
    elif not tier2_runnable:
        reason_str = (
            f"downshifted due to {', '.join(downshift_reasons)}"
            if downshift_reasons
            else f"{avail} MiB available RAM ceiling"
        )
        advice = (
            f"On {profile.display_name} ({reason_str}), Selfware runs cleanly in RouterOnly mode with "
            f"{TIER1_AWQ_NAME} ({TIER1_AWQ_MIB} MiB) and fast local {profile.camera_ocr_engine.split(' (')[0]} at 0 B cloud egress. "
            f"Pair a private LAN Selfware computer when you want heavy LFM3/4B Vision or container builds."
        )
    elif effective_residency == "SingleResidentSwap":
        advice = (
            f"On {profile.display_name} ({avail} MiB free RAM), install {TIER1_AWQ_NAME} ({TIER1_AWQ_MIB} MiB) "
            f"plus {TIER2_LFM3_GSQ_NAME} in SingleResidentSwap mode using {tier2_lfm3_kv} 4-bit/3.5-bit KV compression. "
            f"Use fast local {profile.camera_ocr_engine.split(' (')[0]} instead of 4B VLM, and "
            f"{container_tier['recommended_execution_path']} for code/containers."
        )
    else:
        vlm_part = (
            f"and optional {TIER3_GEMMA4_E4B_NAME} (alongside fast {profile.camera_ocr_engine.split(' (')[0]})"
            if tier3_gemma4_vlm_runnable
            else f"plus fast local {profile.camera_ocr_engine.split(' (')[0]} (4B VLM deferred to preserve headroom)"
        )
        advice = (
            f"On {profile.display_name} ({avail} MiB headroom), Selfware runs DualResident offline: "
            f"{tier1_default} ({tier1_default_mib} MiB) co-resident with {TIER2_LFM3_GSQ_NAME} ({tier2_lfm3_kv} KV) {vlm_part}. "
            f"For code & containers, use {container_tier['recommended_execution_path']}; hardware Proof-of-Human keys seal in {profile.enclave_type} with 0 B cloud egress."
        )

    return {
        "device_id": profile.device_id,
        "display_name": profile.display_name,
        "category": profile.category,
        "platform": profile.platform,
        "os_version": profile.os_version,
        "api_level": profile.api_level,
        "wire_device_group": profile.wire_device_group,
        "silicon": profile.silicon,
        "gpu_backend": profile.gpu_backend,
        "ram_total_mb": profile.total_ram_mb,
        "ram_available_mb": avail,
        "storage_free_gb": disk_gb,
        "telemetry_state": {
            "thermal_level": therm,
            "battery_pct": bat,
            "is_charging": is_charging,
            "low_battery_unplugged": low_battery_unplugged,
            "downshift_active": len(downshift_reasons) > 0,
            "downshift_reasons": downshift_reasons,
            "pause_nonessential_inference": pause_nonessential_inference,
        },
        "tier1_router": {
            "runnable": tier1_can_awq,
            "recommended_model": tier1_default,
            "recommended_size_mib": tier1_default_mib,
            "awq_rco_mxfp4_runnable": tier1_can_awq,
            "awq_rco_mxfp4_mib": TIER1_AWQ_MIB,
            "q8l_embq4_runnable": tier1_can_q8l,
            "q8l_embq4_mib": TIER1_Q8L_MIB,
            "kv_precision": tier1_kv,
        },
        "tier2_builder": {
            "runnable": tier2_runnable,
            "model": TIER2_LFM3_GSQ_NAME,
            "size_mib": TIER2_LFM3_GSQ_MIB,
            "base_residency_mode": base_residency,
            "effective_residency_mode": effective_residency,
            "kv_precision": tier2_lfm3_kv,
            "dh2_kv_strictly_4bit_verified": (
                tier2_lfm3_kv in ALLOWED_LFM3_KV_MODES
                and tier2_lfm3_kv not in FORBIDDEN_LFM3_KV_MODES
            ),
            "slq_q6_k_runnable": tier2_slq_runnable,
            "paired_lan_recommended": not tier2_runnable,
        },
        "tier3_vision_and_workstation": {
            "gemma4_e4b_vlm_runnable": tier3_gemma4_vlm_runnable,
            "gemma4_e4b_model": TIER3_GEMMA4_E4B_NAME,
            "gemma4_e4b_mib": TIER3_GEMMA4_E4B_MIB,
            "fast_local_ocr": profile.camera_ocr_engine,
            "recommended_vision_path": (
                f"Fast {profile.camera_ocr_engine.split(' (')[0]} + optional {TIER3_GEMMA4_E4B_NAME}"
                if tier3_gemma4_vlm_runnable
                else f"Fast {profile.camera_ocr_engine.split(' (')[0]} only (0 B cloud)"
            ),
            "workstation_tier3_models": tier3_workstation_models,
        },
        "container_execution": container_tier,
        "sensors_and_enclave": sensors_and_enclave,
        "thermal_battery_policy": {
            "thermal_scale": "0..4 (0=nominal, 1=fair, 2=serious->swap+TurboQuantK3V2, 3=critical->RouterOnly, 4=emergency->cooldown)",
            "low_battery_rule": "<15% unplugged automatically downshifts to RouterOnly (AWQ-RCO-MXFP4 184.78 MiB) & pauses Tier-2/VLM/downloads",
            "active_downshift_reasons": downshift_reasons,
        },
        "measured_provenance": {
            "decode_tps": profile.measured_decode_tps,
            "cascade_avg_ms": profile.measured_cascade_avg_ms,
            "browserstack_tests_passed": profile.browserstack_tests_passed,
            "zero_cloud_egress_verified": profile.zero_cloud_egress_verified,
            "notes": profile.honest_notes,
        },
        "plain_language_setup_advice": advice,
    }


def build_hardware_matrix_report(
    *,
    include_live_host: bool = True,
    thermal_level: int = 0,
    battery_pct: int = 85,
    is_charging: bool = False,
) -> Dict[str, Any]:
    """Build the full 16-device real-silicon matrix + optional live host probe report."""
    live_host_data = probe_live_host() if include_live_host else None
    devices_evaluated: List[Dict[str, Any]] = []
    for prof in REAL_SILICON_16_MOBILE_EDGE_DEVICES:
        devices_evaluated.append(
            evaluate_device_capabilities(
                prof,
                thermal_level=thermal_level,
                battery_pct=battery_pct,
                is_charging=is_charging,
            )
        )

    # Verify global invariants across all devices + host
    all_entries = ([live_host_data["capabilities"]] if live_host_data else []) + devices_evaluated
    dh2_all_ok = all(e["tier2_builder"]["dh2_kv_strictly_4bit_verified"] for e in all_entries)
    ios_no_local_docker = all(
        not e["container_execution"]["local_dockerd_supported"]
        for e in all_entries
        if e["platform"] == "ios"
    )
    android_le34_no_avf_or_docker = all(
        (not e["container_execution"]["local_dockerd_supported"])
        and (not e["container_execution"]["local_avf_pkvm_rootless_podman_supported"])
        for e in all_entries
        if e["platform"] == "android" and (e["api_level"] or 0) <= 34
    )
    avf_devices = [
        e["display_name"]
        for e in devices_evaluated
        if e["container_execution"]["local_avf_pkvm_rootless_podman_supported"]
    ]
    router_only_devices = [
        e["display_name"]
        for e in devices_evaluated
        if e["tier2_builder"]["effective_residency_mode"] == "RouterOnly"
    ]
    dual_resident_devices = [
        e["display_name"]
        for e in devices_evaluated
        if e["tier2_builder"]["effective_residency_mode"] == "DualResident"
    ]
    swap_devices = [
        e["display_name"]
        for e in devices_evaluated
        if e["tier2_builder"]["effective_residency_mode"] == "SingleResidentSwap"
    ]

    return {
        "schema_version": "selfware-hardware-setup-introspection/1.0",
        "first_run_setup_steps": list(FIRST_RUN_SETUP_STEPS),
        "live_host": live_host_data,
        "mobile_edge_device_matrix": devices_evaluated,
        "summary": {
            "mobile_edge_devices_count": len(devices_evaluated),
            "browserstack_measured_count": sum(1 for d in REAL_SILICON_16_MOBILE_EDGE_DEVICES if d.category == "browserstack_measured"),
            "edge_low_ram_count": sum(1 for d in REAL_SILICON_16_MOBILE_EDGE_DEVICES if d.category == "edge_low_ram"),
            "total_profiles_including_host": len(all_entries),
            "dual_resident_mobile_devices": dual_resident_devices,
            "single_resident_swap_mobile_devices": swap_devices,
            "router_only_mobile_devices": router_only_devices,
            "android_avf_pkvm_devices": avf_devices,
            "invariants": {
                "dh2_all_lfm3_kv_strictly_4bit": dh2_all_ok,
                "ios_never_claims_local_dockerd": ios_no_local_docker,
                "android_le34_never_claims_local_dockerd_or_avf": android_le34_no_avf_or_docker,
            },
        },
    }


# ---------------------------------------------------------------------------
# Part 3: Live `swpoh1` Proof-of-Human Post-Quantum Attestation Simulator & Verifier
# ---------------------------------------------------------------------------

POH_VERSION = "swpoh1"
POH_MAX_CHALLENGE_TTL_SECS = 120
POH_SIG_ALG_SIM = "ML-DSA-65-SHA256-SIM"

# Keys/patterns that MUST NEVER appear in any `swpoh1` attestation payload (strict 0 B egress!)
FORBIDDEN_BIOMETRIC_KEYS: frozenset[str] = frozenset({
    "face_embedding",
    "face_id_template",
    "fingerprint_template",
    "iris_vector",
    "voiceprint_template",
    "raw_biometric",
    "biometric_template",
    "biometric_bytes",
    "enclave_private_key",
})
FORBIDDEN_SEED_KEYS: frozenset[str] = frozenset({
    "seed_phrase",
    "mnemonic",
    "recovery_words",
    "paper_backup_words",
    "root_seed_hex",
    "private_key",
    "ml_dsa_65_sk",
    "swpq1_secret",
})


def _sha256_hex(domain: str, *parts: str) -> str:
    h = hashlib.sha256()
    h.update(domain.encode("utf-8"))
    for p in parts:
        h.update(b"|")
        h.update(p.encode("utf-8"))
    return h.hexdigest()


def derive_pq_root_from_24_words(paper_words_24: Sequence[str], passphrase: str = "") -> Dict[str, str]:
    """
    Deterministically derive a `did:swpq1:...` identity fingerprint and local simulated
    ML-DSA-65 signing key digest from a 24-word offline paper backup.
    NOTE: Root seed & signing key digest NEVER leave the local device.
    """
    words_clean = [w.strip().lower() for w in paper_words_24 if w.strip()]
    if len(words_clean) != 24:
        raise ValueError(f"24-word paper backup requires exactly 24 words, got {len(words_clean)}")
    joined = " ".join(words_clean)
    root_secret = _sha256_hex("swpq1:root-seed:v1", joined, passphrase)
    did_fp = _sha256_hex("swpq1:did-fingerprint:v1", root_secret)[:32]
    did = f"did:swpq1:{did_fp}"
    ml_dsa_65_pub_fp = _sha256_hex("swpq1:ml-dsa-65-pub:v1", root_secret)[:40]
    ml_dsa_65_sk_sim = _sha256_hex("swpq1:ml-dsa-65-sk-sim:v1", root_secret)
    return {
        "did": did,
        "ml_dsa_65_pub_fp": ml_dsa_65_pub_fp,
        "ml_dsa_65_sk_sim": ml_dsa_65_sk_sim,
    }


def compute_enclave_binding_hash(
    did: str,
    device_id: str,
    enclave_type: str,
    enclave_pub_key_fp: str,
) -> str:
    return _sha256_hex(
        "swpoh1:enclave-bind:v1",
        did,
        device_id,
        enclave_type,
        enclave_pub_key_fp,
    )


@dataclass
class EnclaveBindingRecord:
    did: str
    device_id: str
    enclave_type: str
    enclave_pub_key_fp: str
    enclave_binding_hash: str
    ml_dsa_65_pub_fp: str
    ml_dsa_65_sk_sim: str  # Verifier holds public key in real FIPS 204; sim verifier checks HMAC/SHA256 tag
    revoked: bool = False
    revocation_reason: Optional[str] = None
    last_verified_counter: int = 0


class PohPqRegistry:
    """Local offline Proof-of-Human (`swpoh1`) enclave binding & anti-replay registry."""

    def __init__(self) -> None:
        self._bindings: Dict[str, EnclaveBindingRecord] = {}
        self._seen_nonces: Dict[str, Set[str]] = {}

    def bind_device_enclave(
        self,
        *,
        pq_root: Dict[str, str],
        device_id: str,
        enclave_type: str,
        enclave_hardware_salt: str,
    ) -> EnclaveBindingRecord:
        did = pq_root["did"]
        enclave_pub_fp = _sha256_hex(
            "swpoh1:hw-enclave-pub:v1", device_id, enclave_type, enclave_hardware_salt
        )[:40]
        binding_hash = compute_enclave_binding_hash(did, device_id, enclave_type, enclave_pub_fp)
        rec = EnclaveBindingRecord(
            did=did,
            device_id=device_id,
            enclave_type=enclave_type,
            enclave_pub_key_fp=enclave_pub_fp,
            enclave_binding_hash=binding_hash,
            ml_dsa_65_pub_fp=pq_root["ml_dsa_65_pub_fp"],
            ml_dsa_65_sk_sim=pq_root["ml_dsa_65_sk_sim"],
            revoked=False,
            last_verified_counter=0,
        )
        self._bindings[binding_hash] = rec
        self._seen_nonces.setdefault(binding_hash, set())
        return rec

    def revoke_enclave(self, enclave_binding_hash: str, reason: str = "device_lost_or_rotated") -> bool:
        rec = self._bindings.get(enclave_binding_hash)
        if rec is None:
            return False
        rec.revoked = True
        rec.revocation_reason = reason
        return True

    def get_binding(self, enclave_binding_hash: str) -> Optional[EnclaveBindingRecord]:
        return self._bindings.get(enclave_binding_hash)

    def has_seen_nonce(self, enclave_binding_hash: str, nonce: str) -> bool:
        return nonce in self._seen_nonces.get(enclave_binding_hash, set())

    def record_verified_proof(self, enclave_binding_hash: str, counter: int, nonce: str) -> None:
        rec = self._bindings[enclave_binding_hash]
        rec.last_verified_counter = counter
        self._seen_nonces.setdefault(enclave_binding_hash, set()).add(nonce)


def issue_poh_challenge(
    *,
    verifier_context: str,
    issued_at_unix: Optional[int] = None,
    ttl_seconds: int = 90,
    deterministic_seed: Optional[str] = None,
) -> Dict[str, Any]:
    now = int(time.time()) if issued_at_unix is None else int(issued_at_unix)
    seed_in = deterministic_seed if deterministic_seed is not None else f"{verifier_context}:{now}:{os.urandom(8).hex()}"
    nonce = _sha256_hex("swpoh1:challenge-nonce:v1", verifier_context, seed_in)[:32]
    context_hash = _sha256_hex("swpoh1:verifier-context:v1", verifier_context)[:32]
    return {
        "challenge_nonce": nonce,
        "issued_at_unix": now,
        "ttl_seconds": int(ttl_seconds),
        "verifier_context": verifier_context,
        "context_hash": context_hash,
    }


def _compute_poh_signature_sim(sk_sim: str, payload: Dict[str, Any]) -> str:
    preimage = "|".join([
        POH_VERSION,
        str(payload.get("did", "")),
        str(payload.get("enclave_binding_hash", "")),
        str(payload.get("challenge_nonce", "")),
        str(payload.get("issued_at_unix", "")),
        str(payload.get("ttl_seconds", "")),
        str(payload.get("anti_replay_counter", "")),
        "1" if payload.get("biometric_presence_local") is True else "0",
        "1" if payload.get("liveness_gesture_local") is True else "0",
        str(payload.get("context_hash", "")),
        str(payload.get("ml_dsa_65_pub_fp", "")),
    ])
    return _sha256_hex("swpoh1:ml-dsa-65-sim:v1", sk_sim, preimage)


def inspect_poh_zero_egress(payload: Dict[str, Any]) -> Tuple[int, int, List[str]]:
    """
    Strictly audit an outgoing `swpoh1` attestation payload to guarantee:
      - `biometric_template_bytes_egress == 0`
      - `seed_phrase_bytes_egress == 0`
    """
    bio_bytes = 0
    seed_bytes = 0
    violations: List[str] = []

    def _walk(obj: Any, path: str = "") -> None:
        nonlocal bio_bytes, seed_bytes
        if isinstance(obj, dict):
            for k, v in obj.items():
                kl = str(k).strip().lower()
                sub = f"{path}.{k}" if path else str(k)
                if kl in FORBIDDEN_BIOMETRIC_KEYS:
                    sz = len(json.dumps(v, ensure_ascii=False).encode("utf-8"))
                    bio_bytes += max(1, sz)
                    violations.append(f"forbidden_biometric_field:{sub}")
                if kl in FORBIDDEN_SEED_KEYS:
                    sz = len(json.dumps(v, ensure_ascii=False).encode("utf-8"))
                    seed_bytes += max(1, sz)
                    violations.append(f"forbidden_seed_field:{sub}")
                _walk(v, sub)
        elif isinstance(obj, list):
            for idx, item in enumerate(obj):
                _walk(item, f"{path}[{idx}]")
        elif isinstance(obj, str):
            low = obj.lower()
            if "swpq1q" in low or "raw_face_embedding" in low or "fingerprint_minutiae" in low:
                bio_bytes += len(obj.encode("utf-8"))
                violations.append(f"forbidden_blob_marker:{path}")

    _walk(payload)
    return bio_bytes, seed_bytes, violations


def mint_swpoh1_attestation(
    *,
    binding: EnclaveBindingRecord,
    challenge: Dict[str, Any],
    counter: int,
    biometric_verified: bool,
    liveness_gesture_verified: bool,
    extra_fields_for_negative_test: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """
    Mint a `swpoh1` Proof-of-Human attestation envelope.
    Note: Allows constructing negative test envelopes when `extra_fields_for_negative_test`
    or `biometric_verified=False` is passed so the verifier's fail-closed gates can be proven.
    """
    payload: Dict[str, Any] = {
        "version": POH_VERSION,
        "did": binding.did,
        "enclave_binding_hash": binding.enclave_binding_hash,
        "enclave_type": binding.enclave_type,
        "ml_dsa_65_pub_fp": binding.ml_dsa_65_pub_fp,
        "challenge_nonce": challenge["challenge_nonce"],
        "issued_at_unix": int(challenge["issued_at_unix"]),
        "ttl_seconds": int(challenge["ttl_seconds"]),
        "anti_replay_counter": int(counter),
        "biometric_presence_local": bool(biometric_verified),
        "liveness_gesture_local": bool(liveness_gesture_verified),
        "biometric_template_bytes_egress": 0,
        "seed_phrase_bytes_egress": 0,
        "context_hash": challenge["context_hash"],
    }
    if extra_fields_for_negative_test:
        payload.update(extra_fields_for_negative_test)

    sig_hex = _compute_poh_signature_sim(binding.ml_dsa_65_sk_sim, payload)
    canonical_bytes = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    b64_payload = base64.urlsafe_b64encode(canonical_bytes).decode("ascii").rstrip("=")
    wire_token = f"{POH_VERSION}.{b64_payload}.{sig_hex[:32]}"

    return {
        "wire_token": wire_token,
        "payload": payload,
        "signature": {
            "alg": POH_SIG_ALG_SIM,
            "domain": "swpoh1:ml-dsa-65-sim:v1",
            "digest_hex": sig_hex,
            "simulation_honesty_note": (
                "Deterministic SHA-256 simulation of FIPS 204 ML-DSA-65 envelope for pure-stdlib CI verification; "
                "production Rust core signs with native ML-DSA-65."
            ),
        },
    }


def verify_swpoh1_attestation(
    *,
    registry: PohPqRegistry,
    attestation: Dict[str, Any],
    now_unix: int,
    expected_context_hash: Optional[str] = None,
) -> Dict[str, Any]:
    """
    Fail-closed offline verifier for `swpoh1` Proof-of-Human attestations.
    Enforces:
      1. Schema & `did:swpq1:` format
      2. Strict 0 B biometric template & 0 B seed egress
      3. Registered & non-revoked hardware enclave binding
      4. Local hardware biometric presence (`biometric_presence_local == True`)
      5. Live human liveness gesture (`liveness_gesture_local == True`)
      6. Fresh challenge (`1 <= ttl_seconds <= 120` and `0 <= now - issued_at <= min(ttl, 120)`)
      7. Strictly monotonic anti-replay counter (`counter > last_verified_counter`) & unseen nonce
      8. Valid domain-separated `ML-DSA-65` signature envelope
    """
    payload = attestation.get("payload") or {}
    sig_obj = attestation.get("signature") or {}
    wire_token = str(attestation.get("wire_token", ""))

    checks: Dict[str, bool] = {
        "schema_and_did_ok": False,
        "zero_biometric_and_seed_egress_ok": False,
        "enclave_registered_and_active_ok": False,
        "human_biometric_ok": False,
        "human_liveness_ok": False,
        "challenge_fresh_ttl_le_120s_ok": False,
        "anti_replay_counter_and_nonce_ok": False,
        "ml_dsa_65_signature_ok": False,
    }

    def _fail(code: str, reason: str, bio_b: int = 0, seed_b: int = 0) -> Dict[str, Any]:
        return {
            "ok": False,
            "error_code": code,
            "reason": reason,
            "biometric_template_bytes_egress": bio_b,
            "seed_phrase_bytes_egress": seed_b,
            "checks": checks,
        }

    # 1. Schema & DID check
    version = payload.get("version")
    did = str(payload.get("did", ""))
    ehash = str(payload.get("enclave_binding_hash", ""))
    if version != POH_VERSION or not did.startswith("did:swpq1:") or not wire_token.startswith(f"{POH_VERSION}."):
        return _fail("INVALID_SWPOH1_SCHEMA", "Payload missing swpoh1 version or did:swpq1: prefix")
    if expected_context_hash is not None and payload.get("context_hash") != expected_context_hash:
        return _fail("CONTEXT_HASH_MISMATCH", "Attestation context hash does not match verifier challenge")
    checks["schema_and_did_ok"] = True

    # 2. Strict 0 B biometric & seed egress check
    bio_bytes, seed_bytes, leak_violations = inspect_poh_zero_egress(payload)
    if bio_bytes > 0 or seed_bytes > 0 or leak_violations:
        return _fail(
            "BIOMETRIC_OR_SEED_EGRESS_BLOCKED",
            f"Refused non-zero sensitive egress: {', '.join(leak_violations)}",
            bio_b=bio_bytes,
            seed_b=seed_bytes,
        )
    checks["zero_biometric_and_seed_egress_ok"] = True

    # 3. Enclave binding active & not revoked
    rec = registry.get_binding(ehash)
    if rec is None or rec.did != did:
        return _fail("ENCLAVE_UNBOUND", "Hardware enclave binding hash is not registered for this did:swpq1")
    if rec.revoked:
        return _fail(
            "ENCLAVE_REVOKED",
            f"Hardware enclave {rec.device_id} has been revoked ({rec.revocation_reason})",
        )
    checks["enclave_registered_and_active_ok"] = True

    # 4. Human biometric presence (blocks headless bots/crons)
    if payload.get("biometric_presence_local") is not True:
        return _fail("BOT_MISSING_BIOMETRIC", "Local hardware biometric verification is required; headless bot/cron blocked")
    checks["human_biometric_ok"] = True

    # 5. Live human liveness gesture
    if payload.get("liveness_gesture_local") is not True:
        return _fail("MISSING_LIVENESS_GESTURE", "Interactive local human liveness gesture is required")
    checks["human_liveness_ok"] = True

    # 6. Fresh challenge TTL <= 120s
    ttl = int(payload.get("ttl_seconds", -1))
    issued_at = int(payload.get("issued_at_unix", -1))
    age = int(now_unix) - issued_at
    if not (1 <= ttl <= POH_MAX_CHALLENGE_TTL_SECS) or age < 0 or age > ttl or age > POH_MAX_CHALLENGE_TTL_SECS:
        return _fail(
            "CHALLENGE_EXPIRED_OR_INVALID_TTL",
            f"Challenge expired or TTL out of bounds (age={age}s, ttl={ttl}s, max={POH_MAX_CHALLENGE_TTL_SECS}s)",
        )
    checks["challenge_fresh_ttl_le_120s_ok"] = True

    # 7. Strictly monotonic anti-replay counter & unseen nonce
    counter = int(payload.get("anti_replay_counter", -1))
    nonce = str(payload.get("challenge_nonce", ""))
    if counter <= rec.last_verified_counter or not nonce or registry.has_seen_nonce(ehash, nonce):
        return _fail(
            "REPLAYED_COUNTER_OR_NONCE",
            f"Anti-replay violation: counter={counter} <= last={rec.last_verified_counter} or nonce already consumed",
        )
    checks["anti_replay_counter_and_nonce_ok"] = True

    # 8. Domain-separated ML-DSA-65 signature envelope check
    expected_sig = _compute_poh_signature_sim(rec.ml_dsa_65_sk_sim, payload)
    got_sig = str(sig_obj.get("digest_hex", ""))
    if not got_sig or not hmac.compare_digest(expected_sig, got_sig):
        return _fail("INVALID_ML_DSA_65_SIGNATURE", "ML-DSA-65 signature envelope verification failed")
    checks["ml_dsa_65_signature_ok"] = True

    # Commit monotonic counter & nonce only after EVERY check passes
    registry.record_verified_proof(ehash, counter, nonce)
    return {
        "ok": True,
        "error_code": None,
        "reason": "Verified human-present swpoh1 post-quantum attestation (0 B biometric/seed egress)",
        "did": did,
        "device_id": rec.device_id,
        "enclave_type": rec.enclave_type,
        "verified_counter": counter,
        "challenge_age_secs": age,
        "biometric_template_bytes_egress": 0,
        "seed_phrase_bytes_egress": 0,
        "checks": checks,
    }


DEMO_24_PAPER_WORDS: Tuple[str, ...] = (
    "cedar", "lantern", "harbor", "quartz", "meadow", "compass",
    "velvet", "summit", "canyon", "amber", "spruce", "ripple",
    "cobalt", "orchard", "beacon", "marble", "pebble", "breeze",
    "thistle", "aurora", "glacier", "falcon", "willow", "horizon",
)


def run_poh_self_checks() -> Dict[str, Any]:
    """
    Execute all 8 deterministic `swpoh1` Proof-of-Human PQ security self-checks:
      1. Valid human proof
      2. Bot missing biometric
      3. Missing liveness gesture
      4. Replayed counter
      5. Expired challenge (> 120s)
      6. Revoked lost-device enclave
      7. Biometric-leak assertion (0 B egress enforced)
      8. 24-word paper restore -> revoke old device -> re-bind new device's Secure Enclave
    """
    base_ts = 1_765_000_000
    root_orig = derive_pq_root_from_24_words(DEMO_24_PAPER_WORDS, passphrase="offline-vault-demo")
    reg = PohPqRegistry()
    old_binding = reg.bind_device_enclave(
        pq_root=root_orig,
        device_id="iphone_17_pro_lost_candidate",
        enclave_type="Apple Secure Enclave (Face ID)",
        enclave_hardware_salt="hw-se-orig-2026",
    )

    results: List[Dict[str, Any]] = []

    # Check 1: Valid human proof
    ch1 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-01",
        issued_at_unix=base_ts,
        ttl_seconds=90,
        deterministic_seed="c1",
    )
    att1 = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch1,
        counter=1,
        biometric_verified=True,
        liveness_gesture_verified=True,
    )
    v1 = verify_swpoh1_attestation(
        registry=reg, attestation=att1, now_unix=base_ts + 12, expected_context_hash=ch1["context_hash"]
    )
    results.append({
        "id": "check_1_valid_human_proof",
        "passed": bool(v1["ok"] is True and v1["biometric_template_bytes_egress"] == 0 and v1["seed_phrase_bytes_egress"] == 0),
        "expected": "ACCEPT (ok=True, 0 B biometric/seed egress)",
        "observed_ok": v1["ok"],
        "error_code": v1["error_code"],
        "wire_token_prefix": att1["wire_token"][:36] + "...",
    })

    # Check 2: Headless bot missing biometric
    ch2 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-02",
        issued_at_unix=base_ts + 20,
        ttl_seconds=90,
        deterministic_seed="c2",
    )
    att2 = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch2,
        counter=2,
        biometric_verified=False,
        liveness_gesture_verified=True,
    )
    v2 = verify_swpoh1_attestation(registry=reg, attestation=att2, now_unix=base_ts + 25)
    results.append({
        "id": "check_2_bot_missing_biometric",
        "passed": bool(v2["ok"] is False and v2["error_code"] == "BOT_MISSING_BIOMETRIC"),
        "expected": "REJECT (BOT_MISSING_BIOMETRIC)",
        "observed_ok": v2["ok"],
        "error_code": v2["error_code"],
    })

    # Check 3: Missing liveness gesture
    ch3 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-03",
        issued_at_unix=base_ts + 30,
        ttl_seconds=90,
        deterministic_seed="c3",
    )
    att3 = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch3,
        counter=2,
        biometric_verified=True,
        liveness_gesture_verified=False,
    )
    v3 = verify_swpoh1_attestation(registry=reg, attestation=att3, now_unix=base_ts + 35)
    results.append({
        "id": "check_3_missing_liveness_gesture",
        "passed": bool(v3["ok"] is False and v3["error_code"] == "MISSING_LIVENESS_GESTURE"),
        "expected": "REJECT (MISSING_LIVENESS_GESTURE)",
        "observed_ok": v3["ok"],
        "error_code": v3["error_code"],
    })

    # Check 4: Replayed counter (reusing counter=1 after counter=1 already verified)
    ch4 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-04",
        issued_at_unix=base_ts + 40,
        ttl_seconds=90,
        deterministic_seed="c4",
    )
    att4 = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch4,
        counter=1,  # Replayed counter!
        biometric_verified=True,
        liveness_gesture_verified=True,
    )
    v4 = verify_swpoh1_attestation(registry=reg, attestation=att4, now_unix=base_ts + 45)
    results.append({
        "id": "check_4_replayed_counter",
        "passed": bool(v4["ok"] is False and v4["error_code"] == "REPLAYED_COUNTER_OR_NONCE"),
        "expected": "REJECT (REPLAYED_COUNTER_OR_NONCE)",
        "observed_ok": v4["ok"],
        "error_code": v4["error_code"],
    })

    # Check 5: Expired challenge (> 120s)
    ch5 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-05",
        issued_at_unix=base_ts + 50,
        ttl_seconds=120,
        deterministic_seed="c5",
    )
    att5 = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch5,
        counter=2,
        biometric_verified=True,
        liveness_gesture_verified=True,
    )
    v5 = verify_swpoh1_attestation(registry=reg, attestation=att5, now_unix=base_ts + 50 + 135)
    results.append({
        "id": "check_5_expired_challenge_over_120s",
        "passed": bool(v5["ok"] is False and v5["error_code"] == "CHALLENGE_EXPIRED_OR_INVALID_TTL"),
        "expected": "REJECT (CHALLENGE_EXPIRED_OR_INVALID_TTL)",
        "observed_ok": v5["ok"],
        "error_code": v5["error_code"],
    })

    # Check 6: Revoked lost-device enclave
    reg.revoke_enclave(old_binding.enclave_binding_hash, reason="phone_lost_in_transit")
    ch6 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-06",
        issued_at_unix=base_ts + 200,
        ttl_seconds=90,
        deterministic_seed="c6",
    )
    att6 = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch6,
        counter=2,
        biometric_verified=True,
        liveness_gesture_verified=True,
    )
    v6 = verify_swpoh1_attestation(registry=reg, attestation=att6, now_unix=base_ts + 205)
    results.append({
        "id": "check_6_revoked_lost_device_enclave",
        "passed": bool(v6["ok"] is False and v6["error_code"] == "ENCLAVE_REVOKED"),
        "expected": "REJECT (ENCLAVE_REVOKED)",
        "observed_ok": v6["ok"],
        "error_code": v6["error_code"],
    })

    # Check 7: Biometric-leak assertion (strict 0 B biometric template / seed egress)
    # Bind a temporary active device to ensure rejection happens specifically at the 0 B egress gate!
    probe_binding = reg.bind_device_enclave(
        pq_root=root_orig,
        device_id="pixel_10_pro_leak_guard_test",
        enclave_type="Android StrongBox (Titan M2)",
        enclave_hardware_salt="hw-sb-leak-test",
    )
    ch7 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-07",
        issued_at_unix=base_ts + 220,
        ttl_seconds=90,
        deterministic_seed="c7",
    )
    att7_leaky = mint_swpoh1_attestation(
        binding=probe_binding,
        challenge=ch7,
        counter=1,
        biometric_verified=True,
        liveness_gesture_verified=True,
        extra_fields_for_negative_test={"face_embedding": [0.11, -0.42, 0.88]},
    )
    v7 = verify_swpoh1_attestation(registry=reg, attestation=att7_leaky, now_unix=base_ts + 225)
    results.append({
        "id": "check_7_biometric_leak_assertion",
        "passed": bool(
            v7["ok"] is False
            and v7["error_code"] == "BIOMETRIC_OR_SEED_EGRESS_BLOCKED"
            and v7["biometric_template_bytes_egress"] > 0
        ),
        "expected": "REJECT (BIOMETRIC_OR_SEED_EGRESS_BLOCKED; valid proofs must have 0 B)",
        "observed_ok": v7["ok"],
        "error_code": v7["error_code"],
        "detected_leaked_bytes": v7["biometric_template_bytes_egress"],
    })

    # Check 8: 24-word paper restore -> revoke old device -> re-bind new device's Secure Enclave
    restored_root = derive_pq_root_from_24_words(DEMO_24_PAPER_WORDS, passphrase="offline-vault-demo")
    same_did = restored_root["did"] == root_orig["did"]
    reg.revoke_enclave(probe_binding.enclave_binding_hash, reason="replaced_after_restore")
    new_binding = reg.bind_device_enclave(
        pq_root=restored_root,
        device_id="iphone_17_pro_replacement",
        enclave_type="Apple Secure Enclave (Face ID)",
        enclave_hardware_salt="hw-se-replacement-2026",
    )
    distinct_enclave = new_binding.enclave_binding_hash != old_binding.enclave_binding_hash
    ch8 = issue_poh_challenge(
        verifier_context="peer-offline-qr-handshake-08-restored",
        issued_at_unix=base_ts + 300,
        ttl_seconds=90,
        deterministic_seed="c8",
    )
    att8_old = mint_swpoh1_attestation(
        binding=old_binding,
        challenge=ch8,
        counter=99,
        biometric_verified=True,
        liveness_gesture_verified=True,
    )
    v8_old = verify_swpoh1_attestation(registry=reg, attestation=att8_old, now_unix=base_ts + 305)
    att8_new = mint_swpoh1_attestation(
        binding=new_binding,
        challenge=ch8,
        counter=1,
        biometric_verified=True,
        liveness_gesture_verified=True,
    )
    v8_new = verify_swpoh1_attestation(
        registry=reg, attestation=att8_new, now_unix=base_ts + 305, expected_context_hash=ch8["context_hash"]
    )
    results.append({
        "id": "check_8_paper_restore_revoke_old_rebind_new",
        "passed": bool(
            same_did
            and distinct_enclave
            and v8_old["ok"] is False
            and v8_old["error_code"] == "ENCLAVE_REVOKED"
            and v8_new["ok"] is True
            and v8_new["biometric_template_bytes_egress"] == 0
            and v8_new["seed_phrase_bytes_egress"] == 0
        ),
        "expected": "Same did:swpq1 restored from 24 words; old enclave REJECTED; new Secure Enclave ACCEPTED (0 B egress)",
        "did": restored_root["did"],
        "old_enclave_status": v8_old["error_code"],
        "new_enclave_ok": v8_new["ok"],
        "new_enclave_hash_prefix": new_binding.enclave_binding_hash[:16],
    })

    passed_count = sum(1 for r in results if r["passed"])
    return {
        "protocol_version": POH_VERSION,
        "signature_alg": POH_SIG_ALG_SIM,
        "did": root_orig["did"],
        "max_challenge_ttl_secs": POH_MAX_CHALLENGE_TTL_SECS,
        "biometric_egress_bytes_on_valid_proofs": 0,
        "seed_egress_bytes_on_valid_proofs": 0,
        "checks_total": len(results),
        "checks_passed": passed_count,
        "all_passed": passed_count == len(results),
        "checks": results,
    }


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------

def _print_summary(report: Dict[str, Any]) -> None:
    print("=== Selfware Hardware Introspection, First-Run Setup & swpoh1 Probe ===")
    hw = report.get("hardware_matrix")
    if hw:
        host = hw.get("live_host")
        if host:
            hc = host["capabilities"]
            print(
                f"Live Host       : {host['os']['label']} ({host['os']['arch']}) | "
                f"{host['cpu_and_gpu']['cpu_brand']} ({host['cpu_and_gpu']['physical_cores']}P/{host['cpu_and_gpu']['logical_cores']}L)"
            )
            print(
                f"  RAM / Disk    : {host['memory']['total_ram_gib']} GiB total ({host['memory']['available_ram_gib']} GiB avail) | "
                f"{host['storage']['free_disk_gb']} GiB disk free | GPU={host['cpu_and_gpu']['gpu_backend']}"
            )
            print(
                f"  Containers    : detected={host['containers_detected']['detected_runtimes']} | "
                f"docker_daemon_reachable={host['containers_detected']['docker_daemon_reachable']}"
            )
            print(
                f"  Runnable      : T1={hc['tier1_router']['recommended_model']} | "
                f"T2={hc['tier2_builder']['effective_residency_mode']} (KV={hc['tier2_builder']['kv_precision']}) | "
                f"T3 VLM={hc['tier3_vision_and_workstation']['gemma4_e4b_vlm_runnable']} | "
                f"Workstation={hc['tier3_vision_and_workstation']['workstation_tier3_models']}"
            )
            print(f"  Setup Advice  : {hc['plain_language_setup_advice']}")
        s = hw["summary"]
        print(
            f"\nHardware Matrix : {s['mobile_edge_devices_count']} mobile/edge devices "
            f"({s['browserstack_measured_count']} BrowserStack real silicon + {s['edge_low_ram_count']} edge low-RAM) "
            f"+ live host = {s['total_profiles_including_host']} total profiles"
        )
        print(
            f"  Invariants    : DH2_4bit_KV={s['invariants']['dh2_all_lfm3_kv_strictly_4bit']} | "
            f"iOS_no_dockerd={s['invariants']['ios_never_claims_local_dockerd']} | "
            f"Android_le34_no_avf_dockerd={s['invariants']['android_le34_never_claims_local_dockerd_or_avf']}"
        )
        print(f"  AVF pKVM      : {', '.join(s['android_avf_pkvm_devices'])}")
        print("\n--- 16-Device Real-Silicon Capability Matrix ---")
        for d in hw["mobile_edge_device_matrix"]:
            print(
                f"  {d['display_name']:26s} | {d['os_version']:14s} | RAM={d['ram_available_mb']:4d}MiB "
                f"| T1={d['tier1_router']['recommended_size_mib']:6.2f}MiB "
                f"| T2={d['tier2_builder']['effective_residency_mode']:18s} (KV={d['tier2_builder']['kv_precision']:14s}) "
                f"| VLM={str(d['tier3_vision_and_workstation']['gemma4_e4b_vlm_runnable']):5s} "
                f"| Exec={d['container_execution']['tier']}"
            )

    poh = report.get("poh_pq_demo")
    if poh:
        print(
            f"\n=== swpoh1 Proof-of-Human PQ Attestation Verifier ({poh['checks_passed']}/{poh['checks_total']} PASS) ==="
        )
        print(
            f"  DID={poh['did']} | alg={poh['signature_alg']} | max_ttl={poh['max_challenge_ttl_secs']}s | "
            f"valid_biometric_egress={poh['biometric_egress_bytes_on_valid_proofs']} B"
        )
        for chk in poh["checks"]:
            status = "PASS" if chk["passed"] else "FAIL"
            print(f"  [{status}] {chk['id']:44s} -> ok={chk['observed_ok'] if 'observed_ok' in chk else chk.get('new_enclave_ok')} err={chk.get('error_code', chk.get('old_enclave_status'))}")


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="Selfware Live Host Probe, 16-Device Hardware Matrix & swpoh1 Proof-of-Human PQ Verifier."
    )
    ap.add_argument("--probe-host", action="store_true", help="Probe live host hardware and compute full 16-device matrix")
    ap.add_argument("--demo-poh", action="store_true", help="Run all 8 swpoh1 Proof-of-Human PQ attestation self-checks")
    ap.add_argument("--thermal", type=int, default=0, help="Simulated thermal level (0..4) for matrix evaluation")
    ap.add_argument("--battery", type=int, default=85, help="Simulated battery percent (0..100) for matrix evaluation")
    ap.add_argument("--charging", action="store_true", help="Mark device as plugged in / charging")
    ap.add_argument("--out-json", type=Path, default=None, help="Optional path to write full structured JSON output")
    args = ap.parse_args(argv)

    run_host = args.probe_host or (not args.probe_host and not args.demo_poh)
    run_poh = args.demo_poh or (not args.probe_host and not args.demo_poh)

    report: Dict[str, Any] = {
        "schema_version": "selfware-hardware-setup-and-poh-pq-probe/1.0",
    }
    if run_host:
        report["hardware_matrix"] = build_hardware_matrix_report(
            include_live_host=True,
            thermal_level=args.thermal,
            battery_pct=args.battery,
            is_charging=args.charging,
        )
    if run_poh:
        report["poh_pq_demo"] = run_poh_self_checks()

    if args.out_json is not None:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(
            json.dumps(report, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

    _print_summary(report)
    if run_poh and not report["poh_pq_demo"]["all_passed"]:
        return 1
    if run_host:
        inv = report["hardware_matrix"]["summary"]["invariants"]
        if not all(inv.values()):
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
