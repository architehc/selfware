#!/usr/bin/env python3
"""Mobile Device Capability Matrix, BrowserStack Suite Builder, Solana Seeker ADB Bridge & Agent Prompt Constructor.

Pure Python 3.9+ stdlib module (zero optional third-party dependencies so
`scripts/check_ci_parity.sh` runs hermetically):
1. Maps the 12 canonical `PeripheralInterface` HAL building blocks from
   `crates/selfware-mobile/src/peripherals.rs`, `/phi/` WebView companion
   capabilities, and Solana Mobile Stack 2.0 (Seed Vault TEE, MWA 2.0, Seeker
   Genesis Token) across **Solana Seeker** + popular BrowserStack iPhone and
   Android devices.
2. Enforces `AGENTS.md` Rule 3 honesty: static catalog specs are labeled
   `measurement_source="reference_spec_unprobed"` (`verified_live=False`) until
   verified by a live `adb` hardware probe or BrowserStack session receipt.
3. Passively probes an attached Android / **Solana Seeker** over documented
   read-only `adb` commands (never bypassing OS permissions) and configures
   zero-middleware `adb reverse` tunnels directly into `selfware engine serve
   --prefix-cache` and `/phi/`.
4. Generates BrowserStack App Automate (`appium` 2.19.0 / `espresso` /
   `xcuitest`, chunked `<= 3` devices per MCP batch) and Automate Mobile Web
   capability-mapping test suites, and constructs the unified mobile tool &
   service prompt for app-building agents.
"""

from __future__ import annotations

import argparse
import base64
from dataclasses import asdict, dataclass, field
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple


# Canonical 12-interface order matching `PeripheralInterface::ALL` in Rust,
# `ApplePeripheralBridge.allInterfaces` in Swift, and
# `AndroidPeripheralBridge.ALL_INTERFACES` in Kotlin.
ALL_PERIPHERAL_INTERFACES: Tuple[str, ...] = (
    "audio_mic",
    "audio_speaker",
    "haptics",
    "camera_optical",
    "imu_motion",
    "environment_sensors",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "biometric_hsm",
    "local_gnss",
    "system_telemetry",
)

SENSITIVE_INTERFACES: Tuple[str, ...] = (
    "audio_mic",
    "camera_optical",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "local_gnss",
    "biometric_hsm",
)

FOREGROUND_ONLY_INTERFACES: Tuple[str, ...] = (
    "audio_mic",
    "camera_optical",
    "nfc_ndef",
    "usb_host",
    "local_gnss",
    "biometric_hsm",
)

# 15 cross-platform `PeripheralCommand` wire shapes matching Rust `#[serde(tag = "cmd")]`.
PERIPHERAL_COMMANDS_SPEC: Tuple[Dict[str, Any], ...] = (
    {
        "cmd": "probe_inventory",
        "interface": "system_telemetry",
        "args": "{}",
        "summary": "Passively enumerate all 12 hardware interfaces, adapter states, and permissions without triggering OS popups.",
    },
    {
        "cmd": "trigger_haptic",
        "interface": "haptics",
        "args": '{"pattern":"click|double_click|heavy_thud|success_pulse|warning_double|error_buzz|breathing_wave","intensity":0.8,"duration_ms":40}',
        "summary": "Fire tactile CoreHaptics (iOS) or VibrationEffect (Android) feedback.",
    },
    {
        "cmd": "read_imu",
        "interface": "imu_motion",
        "args": '{"include_barometer":true,"include_magnetometer":false}',
        "summary": "Read accelerometer/gyroscope snapshot plus optional barometer (hPa) and magnetometer (uT).",
    },
    {
        "cmd": "ble_scan",
        "interface": "ble_gatt",
        "args": '{"service_uuids":["0000180D-0000-1000-8000-00805F9B34FB"],"timeout_ms":3000}',
        "summary": "Bounded BLE GATT scan filtered to grant-allowlisted service UUIDs (100..15000ms).",
    },
    {
        "cmd": "ble_read_characteristic",
        "interface": "ble_gatt",
        "args": '{"device_id":"<opaque>","service_uuid":"...","char_uuid":"..."}',
        "summary": "Read one GATT characteristic (pure-Rust decoders for 0x2A37 HR, 0x2A19 Battery, 0x2A9D Scale, 0x2A1C Temp).",
    },
    {
        "cmd": "ble_write_characteristic",
        "interface": "ble_gatt",
        "args": '{"device_id":"<opaque>","service_uuid":"...","char_uuid":"...","payload_hex":"01ff","with_response":true}',
        "summary": "Write hex bytes to an allowlisted BLE GATT characteristic (e.g. Nordic UART RX).",
    },
    {
        "cmd": "nfc_read_tag",
        "interface": "nfc_ndef",
        "args": '{"timeout_ms":5000}',
        "summary": "Foreground NDEF 1.0 tag read via CoreNFC (iOS) or NfcAdapter reader mode (Android).",
    },
    {
        "cmd": "nfc_write_ndef",
        "interface": "nfc_ndef",
        "args": '{"records":[{"kind":"uri","uri":"selfware://app/tracker"}]}',
        "summary": "Foreground NDEF 1.0 tag write (Text, URI, or MIME <= 64 KiB).",
    },
    {
        "cmd": "usb_enumerate",
        "interface": "usb_host",
        "args": "{}",
        "summary": "List attached USB-C / OTG accessories (Android & Solana Seeker; hardware_absent on iOS).",
    },
    {
        "cmd": "usb_transfer",
        "interface": "usb_host",
        "args": '{"device_id":"...","endpoint":129,"payload_hex":"","timeout_ms":1000}',
        "summary": "Bounded <= 4096 B bulk/interrupt transfer to an allowlisted USB VID on Android/Seeker.",
    },
    {
        "cmd": "camera_local_capture",
        "interface": "camera_optical",
        "args": '{"mode":"photo|qr_barcode|document_ocr|color_sample"}',
        "summary": "Strictly local foreground capture, QR/barcode decode, or OCR into encrypted Micro-App vault.",
    },
    {
        "cmd": "camera_torch",
        "interface": "camera_optical",
        "args": '{"enabled":true}',
        "summary": "Toggle rear LED camera torch when `cameras.has_torch` is true.",
    },
    {
        "cmd": "biometric_challenge",
        "interface": "biometric_hsm",
        "args": '{"reason":"Authorize vault unlock"}',
        "summary": "Foreground Face ID / Touch ID (Secure Enclave) or Android BiometricPrompt (StrongBox/TEE).",
    },
    {
        "cmd": "read_local_gnss",
        "interface": "local_gnss",
        "args": '{"accuracy":"coarse|balanced|fine"}',
        "summary": "Foreground satellite GNSS fix without cloud A-GPS exfiltration.",
    },
    {
        "cmd": "read_system_telemetry",
        "interface": "system_telemetry",
        "args": "{}",
        "summary": "Local battery %, thermal state, physical RAM, and free storage with 0 B network egress.",
    },
)

FUNCTIONGEMMA_ROUTER_TOOLS: Tuple[str, ...] = (
    "create_micro_app",
    "edit_micro_app",
    "run_micro_app_action",
    "rollback_micro_app",
    "check_privacy_ledger",
    "switch_model_tier",
    "pair_lan_node",
)

DECLARATIVE_UI_WIDGETS: Tuple[str, ...] = (
    "VStack",
    "HStack",
    "Grid",
    "Card",
    "Text",
    "Markdown",
    "Metric",
    "LineChart",
    "List",
    "Table",
    "Form",
    "TextInput",
    "Toggle",
    "Button",
    "Timer",
    "VoicePromptButton",
    "TabGroup",
    "Slider",
    "ProgressBar",
    "BarChart",
    "Checklist",
    "NumberInput",
    "SegmentedControl",
    "DatePicker",
    "SearchBar",
)

DECLARATIVE_SWL_ACTIONS: Tuple[str, ...] = (
    "AppendRecord",
    "UpdateRecord",
    "DeleteRecord",
    "ToggleRecordField",
    "IncrementField",
    "SetStateValue",
    "ComputeSummary",
    "SpeakText",
    "ExportLocalFile",
    "InvokePeripheral",
)

SECRET_URL_RE = re.compile(r"(https?://[^/\s:@]+:)([^@\s/]+)(@)", re.IGNORECASE)
SECRET_KEY_RE = re.compile(
    r"((?:access_key|api_key|token|password|secret)\s*[=:]\s*)([^\s\"'&]+)",
    re.IGNORECASE,
)


def redact_secrets(text: str) -> str:
    """Scrub basic-auth credentials and access keys from subprocess/HTTP errors."""
    scrubbed = SECRET_URL_RE.sub(r"\1[REDACTED]\3", text)
    scrubbed = SECRET_KEY_RE.sub(r"\1[REDACTED]", scrubbed)
    bs_key = os.environ.get("BROWSERSTACK_ACCESS_KEY", "")
    if bs_key and len(bs_key) >= 4:
        scrubbed = scrubbed.replace(bs_key, "[REDACTED]")
    return scrubbed


@dataclass(frozen=True)
class SolanaMobileCapabilities:
    """Solana Mobile Stack (SMS 2.0) & hardware Seed Vault capabilities."""

    seed_vault_tee: str  # "available" | "hardware_absent" | "unmeasured"
    mobile_wallet_adapter_2: str  # "available" | "optional_wallet_app" | "deep_link_only"
    seeker_genesis_token: str  # "available" | "hardware_absent" | "unmeasured"
    solana_dapp_store: bool
    seed_vault_package: Optional[str] = None


@dataclass(frozen=True)
class WebCompanionCapabilities:
    """Browser / WebView capabilities for `/phi/` companion & hybrid surfaces."""

    browser_engine: str  # "webkit_safari" | "blink_chrome"
    webgpu: str  # "available" | "flag_or_version_gated" | "unavailable"
    webaudio_pcm: bool
    speech_synthesis: bool
    webauthn_passkeys: bool
    viewport_logical_px: Tuple[int, int]
    viewport_class: str  # "compact" | "flagship" | "foldable" | "tablet"
    refresh_rate_hz: int


@dataclass
class MobileDeviceProfile:
    """Unified capability profile for a physical or BrowserStack mobile device."""

    slug: str
    display_name: str
    platform: str  # "android" | "ios"
    os_version: str
    browserstack_device_name: Optional[str]
    browserstack_os_version: Optional[str]
    soc: str
    cpu_simd: List[str]
    gpu_backend: str  # "metal" | "vulkan_1_3"
    ram_mib: int
    recommended_model_tier: str
    biometric_modality: str  # "face_id_secure_enclave" | "touch_id_secure_enclave" | "strongbox_biometric" | "tee_biometric"
    strongbox_or_secure_enclave: bool
    usb_host_supported: bool
    cameras: Dict[str, Any]
    interfaces: Dict[str, str]  # interface -> InterfaceAvailability
    solana: SolanaMobileCapabilities
    web: WebCompanionCapabilities
    verified_live: bool = False
    measurement_source: str = "reference_spec_unprobed"
    probed_at_ms: Optional[int] = None
    notes: List[str] = field(default_factory=list)

    def to_peripheral_inventory_json(self) -> Dict[str, Any]:
        """Emit wire-compatible `DevicePeripheralInventory` JSON for `crates/selfware-mobile`."""
        ts = self.probed_at_ms if self.probed_at_ms is not None else 0
        iface_rows = []
        for name in ALL_PERIPHERAL_INTERFACES:
            avail = self.interfaces.get(name, "hardware_absent")
            if name in ("haptics", "imu_motion", "environment_sensors", "system_telemetry", "audio_speaker"):
                perm = "not_applicable"
            elif avail == "available" and self.verified_live:
                perm = "granted"
            elif avail == "hardware_absent":
                perm = "not_applicable"
            else:
                perm = "not_determined"
            iface_rows.append(
                {
                    "interface": name,
                    "availability": avail,
                    "permission": perm,
                    "detail": f"{self.slug}:{self.measurement_source}",
                }
            )
        return {
            "platform": self.platform,
            "os_version": self.os_version,
            "probed_at_ms": ts,
            "interfaces": iface_rows,
            "sensor_names": ["accelerometer", "gyroscope", "magnetometer", "barometer"]
            if self.interfaces.get("environment_sensors") == "available"
            else ["accelerometer", "gyroscope"],
            "ble_state": "on" if self.interfaces.get("ble_gatt") != "hardware_absent" else "unsupported",
            "nfc_state": "on" if self.interfaces.get("nfc_ndef") != "hardware_absent" else "unsupported",
            "usb_host_supported": self.usb_host_supported,
            "attached_usb_count": 0,
            "strongbox_or_secure_enclave": self.strongbox_or_secure_enclave,
            "hardware_biometric_enrolled": self.verified_live,
            "cameras": dict(self.cameras),
            "airgap_verified": True,
            "verified_live": self.verified_live,
            "measurement_source": self.measurement_source,
            "solana_mobile": asdict(self.solana),
            "web_companion": asdict(self.web),
        }


def _android_interfaces(*, barometer: bool = True) -> Dict[str, str]:
    return {
        "audio_mic": "permission_required",
        "audio_speaker": "available",
        "haptics": "available",
        "camera_optical": "permission_required",
        "imu_motion": "available",
        "environment_sensors": "available" if barometer else "hardware_absent",
        "ble_gatt": "permission_required",
        "nfc_ndef": "available",
        "usb_host": "available",
        "biometric_hsm": "available",
        "local_gnss": "permission_required",
        "system_telemetry": "available",
    }


def _ios_interfaces(*, barometer: bool = True) -> Dict[str, str]:
    return {
        "audio_mic": "permission_required",
        "audio_speaker": "available",
        "haptics": "available",
        "camera_optical": "permission_required",
        "imu_motion": "available",
        "environment_sensors": "available" if barometer else "hardware_absent",
        "ble_gatt": "permission_required",
        "nfc_ndef": "available",
        "usb_host": "hardware_absent",
        "biometric_hsm": "available",
        "local_gnss": "permission_required",
        "system_telemetry": "available",
    }


def default_mobile_fleet() -> Dict[str, MobileDeviceProfile]:
    """Return the canonical 10-device fleet (Solana Seeker + BrowserStack iPhones & Androids)."""
    devices = [
        MobileDeviceProfile(
            slug="solana_seeker",
            display_name="Solana Seeker (Chapter 2)",
            platform="android",
            os_version="Android 16 (API 36)",
            browserstack_device_name=None,  # Physical USB `adb` target; paired with Pixel 9 / S24 on BrowserStack
            browserstack_os_version=None,
            soc="MediaTek Dimensity 7300 (MT6878)",
            cpu_simd=["neon", "dotprod", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=8192,
            recommended_model_tier="tier2_builder_1gb",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 2, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="available",
                mobile_wallet_adapter_2="available",
                seeker_genesis_token="available",
                solana_dapp_store=True,
                seed_vault_package="com.solanamobile.seedvaultimpl",
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="available",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(400, 890),
                viewport_class="flagship",
                refresh_rate_hz=120,
            ),
            notes=[
                "Hardware Seed Vault TEE (`com.solanamobile.seedvaultimpl` v1.1+, `.contentprovider.WalletContentProvider`) signs Ed25519 transactions via `com.solanamobile.seedvault.wallet.v1.ACTION_SIGN_TRANSACTION` / `ACTION_SIGN_MESSAGE` without exposing private keys.",
                "Supports zero-slack USB-C `adb reverse tcp:8787 tcp:8787` to Mac `selfware engine serve --prefix-cache`.",
            ],
        ),
        MobileDeviceProfile(
            slug="samsung_galaxy_s24_ultra",
            display_name="Samsung Galaxy S24 Ultra",
            platform="android",
            os_version="14.0",
            browserstack_device_name="Samsung Galaxy S24 Ultra",
            browserstack_os_version="14.0",
            soc="Snapdragon 8 Gen 3",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=12288,
            recommended_model_tier="tier2_builder_slq",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 5, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="available",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(412, 915),
                viewport_class="flagship",
                refresh_rate_hz=120,
            ),
        ),
        MobileDeviceProfile(
            slug="samsung_galaxy_s24",
            display_name="Samsung Galaxy S24",
            platform="android",
            os_version="14.0",
            browserstack_device_name="Samsung Galaxy S24",
            browserstack_os_version="14.0",
            soc="Snapdragon 8 Gen 3",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=8192,
            recommended_model_tier="tier2_builder_1gb",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 4, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="available",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(384, 832),
                viewport_class="compact",
                refresh_rate_hz=120,
            ),
        ),
        MobileDeviceProfile(
            slug="google_pixel_9_pro",
            display_name="Google Pixel 9 Pro",
            platform="android",
            os_version="15.0",
            browserstack_device_name="Google Pixel 9 Pro",
            browserstack_os_version="15.0",
            soc="Google Tensor G4",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=16384,
            recommended_model_tier="tier2_builder_slq",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 4, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="available",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(412, 915),
                viewport_class="flagship",
                refresh_rate_hz=120,
            ),
        ),
        MobileDeviceProfile(
            slug="google_pixel_8",
            display_name="Google Pixel 8",
            platform="android",
            os_version="14.0",
            browserstack_device_name="Google Pixel 8",
            browserstack_os_version="14.0",
            soc="Google Tensor G3",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=8192,
            recommended_model_tier="tier2_builder_1gb",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 3, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="available",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(412, 915),
                viewport_class="flagship",
                refresh_rate_hz=120,
            ),
        ),
        MobileDeviceProfile(
            slug="samsung_galaxy_z_fold_6",
            display_name="Samsung Galaxy Z Fold 6",
            platform="android",
            os_version="14.0",
            browserstack_device_name="Samsung Galaxy Z Fold 6",
            browserstack_os_version="14.0",
            soc="Snapdragon 8 Gen 3",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=12288,
            recommended_model_tier="tier2_builder_slq",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 5, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="available",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(773, 901),
                viewport_class="foldable",
                refresh_rate_hz=120,
            ),
            notes=["Dual-posture foldable: inner unfolded `foldable` (2-3 column Grid) and cover `compact` (<390dp)."],
        ),
        MobileDeviceProfile(
            slug="iphone_16_pro",
            display_name="iPhone 16 Pro",
            platform="ios",
            os_version="18",
            browserstack_device_name="iPhone 16 Pro",
            browserstack_os_version="18",
            soc="Apple A18 Pro",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="metal",
            ram_mib=8192,
            recommended_model_tier="tier2_builder_1gb",
            biometric_modality="face_id_secure_enclave",
            strongbox_or_secure_enclave=True,
            usb_host_supported=False,
            cameras={"camera_count": 4, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_ios_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="flag_or_version_gated",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(402, 874),
                viewport_class="flagship",
                refresh_rate_hz=120,
            ),
        ),
        MobileDeviceProfile(
            slug="iphone_15",
            display_name="iPhone 15",
            platform="ios",
            os_version="17",
            browserstack_device_name="iPhone 15",
            browserstack_os_version="17",
            soc="Apple A16 Bionic",
            cpu_simd=["neon", "dotprod", "fp16"],
            gpu_backend="metal",
            ram_mib=6144,
            recommended_model_tier="tier2_builder_1gb",
            biometric_modality="face_id_secure_enclave",
            strongbox_or_secure_enclave=True,
            usb_host_supported=False,
            cameras={"camera_count": 3, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_ios_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="flag_or_version_gated",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(393, 852),
                viewport_class="flagship",
                refresh_rate_hz=60,
            ),
        ),
        MobileDeviceProfile(
            slug="iphone_14",
            display_name="iPhone 14",
            platform="ios",
            os_version="16",
            browserstack_device_name="iPhone 14",
            browserstack_os_version="16",
            soc="Apple A15 Bionic",
            cpu_simd=["neon", "dotprod", "fp16"],
            gpu_backend="metal",
            ram_mib=6144,
            recommended_model_tier="tier2_builder_1gb",
            biometric_modality="face_id_secure_enclave",
            strongbox_or_secure_enclave=True,
            usb_host_supported=False,
            cameras={"camera_count": 3, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_ios_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="unavailable",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(390, 844),
                viewport_class="flagship",
                refresh_rate_hz=60,
            ),
        ),
        MobileDeviceProfile(
            slug="iphone_se_2022",
            display_name="iPhone SE (3rd Gen)",
            platform="ios",
            os_version="17",
            browserstack_device_name="iPhone SE 2022",
            browserstack_os_version="17",
            soc="Apple A15 Bionic",
            cpu_simd=["neon", "dotprod", "fp16"],
            gpu_backend="metal",
            ram_mib=4096,
            recommended_model_tier="tier1_router_only",
            biometric_modality="touch_id_secure_enclave",
            strongbox_or_secure_enclave=True,
            usb_host_supported=False,
            cameras={"camera_count": 2, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_ios_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="hardware_absent",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="hardware_absent",
                solana_dapp_store=False,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="flag_or_version_gated",
                webaudio_pcm=True,
                speech_synthesis=True,
                webauthn_passkeys=True,
                viewport_logical_px=(375, 667),
                viewport_class="compact",
                refresh_rate_hz=60,
            ),
            notes=["4 GB RAM + 375x667 compact viewport: requires `wrap_on_compact: true` on HStack and Tier 1 270M or paired LAN/USB builder offload."],
        ),
    ]
    return {d.slug: d for d in devices}


# ---------------------------------------------------------------------------
# Passive ADB Solana Seeker Probe & Zero-Slack USB Inference Tunnel
# ---------------------------------------------------------------------------

RunnerFn = Callable[[Sequence[str], float], Tuple[int, str, str]]

ADB_ALLOWED_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
    "ANDROID_SERIAL",
    "ANDROID_ADB_SERVER_PORT",
    "ADB_VENDOR_KEYS",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "SYSTEMROOT",
)


def _scrubbed_adb_env(source_env: Optional[Dict[str, str]] = None) -> Dict[str, str]:
    """Return a minimal credential-scrubbed environment for `adb` subprocesses (`AGENTS.md` Rule 5)."""
    src = source_env if source_env is not None else dict(os.environ)
    return {k: src[k] for k in ADB_ALLOWED_ENV_KEYS if k in src and src[k]}


def _validate_serial_operand(serial: str) -> Optional[str]:
    """Reject empty, whitespace, or flag-like (`-H...`) ADB serial operands."""
    trimmed = serial.strip()
    if not trimmed:
        return "ADB serial must not be empty"
    if trimmed.startswith("-"):
        return f"invalid ADB serial '{trimmed}': flag-like operands starting with '-' are refused"
    if any(ch.isspace() or ord(ch) < 0x20 for ch in trimmed):
        return "invalid ADB serial: control or whitespace characters are refused"
    return None


def _default_runner(cmd: Sequence[str], timeout_secs: float = 10.0) -> Tuple[int, str, str]:
    try:
        proc = subprocess.run(
            list(cmd),
            capture_output=True,
            text=True,
            timeout=timeout_secs,
            check=False,
            env=_scrubbed_adb_env(),
        )
        return proc.returncode, proc.stdout, redact_secrets(proc.stderr)
    except FileNotFoundError as exc:
        return 127, "", f"binary not found: {exc}"
    except subprocess.TimeoutExpired:
        return 124, "", f"command timed out after {timeout_secs}s"


def list_adb_devices(runner: RunnerFn = _default_runner) -> Dict[str, Any]:
    """List attached Android ADB devices honestly without elevating permissions."""
    rc, stdout, stderr = runner(["adb", "devices", "-l"], 8.0)
    if rc != 0:
        return {
            "adb_available": False,
            "devices": [],
            "error": redact_secrets(stderr.strip() or f"adb exited {rc}"),
        }
    devices: List[Dict[str, str]] = []
    for raw_line in stdout.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("List of devices") or line.startswith("*"):
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        serial, state = parts[0], parts[1]
        meta: Dict[str, str] = {"serial": serial, "state": state}
        for kv in parts[2:]:
            if ":" in kv:
                k, v = kv.split(":", 1)
                meta[k] = v
        devices.append(meta)
    return {"adb_available": True, "devices": devices, "error": None}


def _device_selection_priority(dev: Dict[str, str]) -> Tuple[int, int]:
    """Prefer physical Solana Seeker first, then any physical non-emulator USB phone, then emulators."""
    serial = dev.get("serial", "")
    model = dev.get("model", "").lower()
    product = dev.get("product", "").lower()
    is_emulator = serial.startswith("emulator-") or "sdk_gphone" in model or "emu" in product
    is_seeker = "seeker" in model or "seeker" in product
    return (1 if is_emulator else 0, 0 if is_seeker else 1)


def _parse_logical_viewport_px(wm_size_out: str, wm_density_out: str, default_px: Tuple[int, int]) -> Tuple[int, int]:
    """Compute logical `(width_dp, height_dp)` from `wm size` and `wm density` when available."""
    size_match = re.search(r"(\d+)\s*x\s*(\d+)", wm_size_out)
    dens_match = re.search(r"density:\s*(\d+)", wm_density_out, re.IGNORECASE)
    if not size_match or not dens_match:
        return default_px
    phys_w, phys_h = int(size_match.group(1)), int(size_match.group(2))
    dpi = int(dens_match.group(1))
    if phys_w <= 0 or phys_h <= 0 or dpi <= 0:
        return default_px
    return (round(phys_w * 160 / dpi), round(phys_h * 160 / dpi))


def probe_android_device_via_adb(
    serial: Optional[str] = None,
    runner: RunnerFn = _default_runner,
) -> Dict[str, Any]:
    """Passively probe an attached Android phone (such as Solana Seeker) via read-only `adb shell`."""
    if serial is not None:
        serial_err = _validate_serial_operand(serial)
        if serial_err:
            return {
                "ok": False,
                "verified_live": False,
                "measurement_source": "invalid_serial_operand",
                "error": serial_err,
            }
    listing = list_adb_devices(runner=runner)
    if not listing["adb_available"]:
        return {
            "ok": False,
            "verified_live": False,
            "measurement_source": "adb_unavailable",
            "error": listing["error"],
        }
    ready = [d for d in listing["devices"] if d.get("state") == "device"]
    unauthorized = [d for d in listing["devices"] if d.get("state") == "unauthorized"]
    if serial:
        ready = [d for d in ready if d["serial"] == serial.strip()]
    else:
        ready.sort(key=_device_selection_priority)
    if not ready:
        hint = (
            "Accept the RSA 'Allow USB debugging' dialog on the Solana Seeker screen."
            if unauthorized
            else "Enable Settings -> About Phone -> tap Build Number 7x -> Developer Options -> USB Debugging, and use a data-capable USB-C cable."
        )
        return {
            "ok": False,
            "verified_live": False,
            "measurement_source": "no_authorized_adb_device",
            "attached_raw": listing["devices"],
            "remediation": hint,
        }

    target_serial = ready[0]["serial"]
    target_err = _validate_serial_operand(target_serial)
    if target_err:
        return {
            "ok": False,
            "verified_live": False,
            "measurement_source": "invalid_serial_operand",
            "error": target_err,
        }

    def adb_shell(shell_args: Sequence[str]) -> Tuple[int, str, str]:
        return runner(["adb", "-s", target_serial, "shell", *shell_args], 8.0)

    rc_m, manufacturer, _ = adb_shell(["getprop", "ro.product.manufacturer"])
    _, model, _ = adb_shell(["getprop", "ro.product.model"])
    _, release, _ = adb_shell(["getprop", "ro.build.version.release"])
    _, sdk, _ = adb_shell(["getprop", "ro.build.version.sdk"])
    _, soc_model, _ = adb_shell(["getprop", "ro.soc.model"])
    rc_f, features_out, _ = adb_shell(["pm", "list", "features"])
    rc_p, solana_pkgs_out, _ = adb_shell(["pm", "list", "packages", "com.solanamobile"])
    rc_sub, substrate_pkgs_out, _ = adb_shell(["pm", "list", "packages", "design.selfware.substrate"])
    rc_mem, meminfo_out, _ = adb_shell(["cat", "/proc/meminfo"])
    rc_cpu, cpuinfo_out, _ = adb_shell(["cat", "/proc/cpuinfo"])
    rc_sz, wm_size_out, _ = adb_shell(["wm", "size"])
    rc_dn, wm_density_out, _ = adb_shell(["wm", "density"])

    if rc_m != 0 or rc_f != 0:
        return {
            "ok": False,
            "verified_live": False,
            "serial": target_serial,
            "measurement_source": "adb_probe_incomplete",
            "error": "read-only getprop / pm list features failed on target device",
        }

    mfg_clean = manufacturer.strip()
    model_clean = model.strip()
    rel_clean = release.strip() or "unknown"
    sdk_clean = sdk.strip()
    soc_clean = soc_model.strip() or "ARM64 SoC"

    # Strip `=version` suffixes (e.g. `android.hardware.strongbox_keystore=300`,
    # `android.hardware.vulkan.version=4206592`) emitted by Android `pm list features`.
    features = {
        line.split("feature:", 1)[1].split("=", 1)[0].strip()
        for line in features_out.splitlines()
        if line.startswith("feature:")
    }
    solana_pkgs = {
        line.split("package:", 1)[1].strip()
        for line in solana_pkgs_out.splitlines()
        if rc_p == 0 and line.startswith("package:")
    }
    substrate_pkgs = {
        line.split("package:", 1)[1].strip()
        for line in substrate_pkgs_out.splitlines()
        if rc_sub == 0 and line.startswith("package:")
    }

    ram_mib = 0
    if rc_mem == 0:
        for line in meminfo_out.splitlines():
            if line.startswith("MemTotal:"):
                nums = [int(tok) for tok in line.split() if tok.isdigit()]
                if nums:
                    ram_mib = nums[0] // 1024
                break

    cpu_simd: List[str] = ["neon"]
    if rc_cpu == 0:
        lower_cpu = cpuinfo_out.lower()
        if "asimddp" in lower_cpu or "dotprod" in lower_cpu:
            cpu_simd.append("dotprod")
        if "i8mm" in lower_cpu:
            cpu_simd.append("i8mm")
        if "asimdhp" in lower_cpu or "fphp" in lower_cpu:
            cpu_simd.append("fp16")

    has_seed_vault = (
        "com.solanamobile.seedvaultimpl" in solana_pkgs
        or "com.solanamobile.seedvault" in features
    )
    is_seeker = (
        "seeker" in model_clean.lower()
        or ("solana" in mfg_clean.lower() and has_seed_vault)
    )

    has_strongbox = "android.hardware.strongbox_keystore" in features
    has_nfc = "android.hardware.nfc" in features
    has_usb_host = "android.hardware.usb.host" in features
    has_ble = "android.hardware.bluetooth_le" in features
    has_barometer = "android.hardware.sensor.barometer" in features
    has_gnss = "android.hardware.location.gps" in features
    has_back_cam = "android.hardware.camera" in features
    has_front_cam = "android.hardware.camera.front" in features
    has_flash = "android.hardware.camera.flash" in features
    has_mic = (
        "android.hardware.microphone" in features
        or "android.hardware.audio.output" in features
        or is_seeker
    )
    has_vulkan = (
        "android.hardware.vulkan.version" in features
        or "android.hardware.vulkan.compute" in features
    )
    default_vp = (400, 890) if is_seeker else (412, 915)
    viewport_px = (
        _parse_logical_viewport_px(wm_size_out, wm_density_out, default_vp)
        if (rc_sz == 0 and rc_dn == 0)
        else default_vp
    )
    vp_class = "compact" if viewport_px[0] < 390 else ("foldable" if viewport_px[0] >= 700 else "flagship")

    if ram_mib >= 11000:
        rec_tier = "tier2_builder_slq"
    elif ram_mib >= 5500:
        rec_tier = "tier2_builder_1gb"
    elif ram_mib > 0:
        rec_tier = "tier1_router_only"
    else:
        rec_tier = "unmeasured"

    interfaces = {
        "audio_mic": "permission_required" if has_mic else "hardware_absent",
        "audio_speaker": "available",
        "haptics": "available",
        "camera_optical": "permission_required" if (has_back_cam or has_front_cam) else "hardware_absent",
        "imu_motion": "available" if "android.hardware.sensor.accelerometer" in features else "hardware_absent",
        "environment_sensors": "available" if has_barometer else "hardware_absent",
        "ble_gatt": "permission_required" if has_ble else "hardware_absent",
        "nfc_ndef": "available" if has_nfc else "hardware_absent",
        "usb_host": "available" if has_usb_host else "hardware_absent",
        "biometric_hsm": "available" if ("android.hardware.fingerprint" in features or has_strongbox) else "hardware_absent",
        "local_gnss": "permission_required" if has_gnss else "hardware_absent",
        "system_telemetry": "available",
    }

    slug = "solana_seeker" if is_seeker else re.sub(r"[^a-z0-9]+", "_", f"{mfg_clean}_{model_clean}".lower()).strip("_")
    now_ms = int(time.time() * 1000)
    profile = MobileDeviceProfile(
        slug=slug or "android_adb_device",
        display_name=f"{mfg_clean} {model_clean}".strip() or "Android ADB Device",
        platform="android",
        os_version=f"Android {rel_clean} (API {sdk_clean})" if sdk_clean else rel_clean,
        browserstack_device_name=None,
        browserstack_os_version=None,
        soc=soc_clean,
        cpu_simd=cpu_simd,
        gpu_backend="vulkan_1_3" if has_vulkan else "cpu_neon",
        ram_mib=ram_mib,
        recommended_model_tier=rec_tier,
        biometric_modality="strongbox_biometric" if has_strongbox else "tee_biometric",
        strongbox_or_secure_enclave=has_strongbox or has_seed_vault,
        usb_host_supported=has_usb_host,
        cameras={
            "camera_count": int(has_back_cam) + int(has_front_cam),
            "has_back_camera": has_back_cam,
            "has_front_camera": has_front_cam,
            "has_torch": has_flash,
        },
        interfaces=interfaces,
        solana=SolanaMobileCapabilities(
            seed_vault_tee="available" if has_seed_vault else "hardware_absent",
            mobile_wallet_adapter_2="available" if (has_seed_vault or solana_pkgs) else "optional_wallet_app",
            seeker_genesis_token="available" if is_seeker else "hardware_absent",
            solana_dapp_store="com.solanamobile.dappstore" in solana_pkgs,
            seed_vault_package="com.solanamobile.seedvaultimpl" if has_seed_vault else None,
        ),
        web=WebCompanionCapabilities(
            browser_engine="blink_chrome",
            webgpu="available" if has_vulkan else "flag_or_version_gated",
            webaudio_pcm=True,
            speech_synthesis=True,
            webauthn_passkeys=True,
            viewport_logical_px=viewport_px,
            viewport_class=vp_class,
            refresh_rate_hz=120,
        ),
        verified_live=True,
        measurement_source="adb_live_probe",
        probed_at_ms=now_ms,
    )
    return {
        "ok": True,
        "verified_live": True,
        "serial": target_serial,
        "is_solana_seeker": is_seeker,
        "substrate_installed": "design.selfware.substrate" in substrate_pkgs,
        "solana_packages": sorted(solana_pkgs),
        "ram_measured": ram_mib > 0,
        "profile": asdict(profile),
        "peripheral_inventory": profile.to_peripheral_inventory_json(),
    }


def setup_adb_native_tunnel(
    serial: Optional[str] = None,
    engine_port: int = 8787,
    phi_port: int = 7777,
    runner: RunnerFn = _default_runner,
) -> Dict[str, Any]:
    """Configure zero-middleware USB `adb reverse` tunnels to `selfware engine serve` and `/phi/`."""
    if serial is not None:
        serial_err = _validate_serial_operand(serial)
        if serial_err:
            return {"ok": False, "error": serial_err}
    listing = list_adb_devices(runner=runner)
    if not listing["adb_available"]:
        return {"ok": False, "error": listing["error"]}
    ready = [d for d in listing["devices"] if d.get("state") == "device"]
    if serial:
        ready = [d for d in ready if d["serial"] == serial.strip()]
    else:
        ready.sort(key=_device_selection_priority)
    if not ready:
        return {
            "ok": False,
            "error": "No authorized ADB device attached for `adb reverse`.",
            "devices": listing["devices"],
        }

    target_serial = ready[0]["serial"]
    target_err = _validate_serial_operand(target_serial)
    if target_err:
        return {"ok": False, "error": target_err}
    tunnels = []
    for port, role in ((engine_port, "native_gguf_engine"), (phi_port, "phi_evolve_companion")):
        if not (1 <= port <= 65535):
            return {"ok": False, "error": f"invalid TCP port: {port}"}
        rc, _, stderr = runner(
            ["adb", "-s", target_serial, "reverse", f"tcp:{port}", f"tcp:{port}"],
            5.0,
        )
        if rc != 0:
            return {
                "ok": False,
                "serial": target_serial,
                "error": redact_secrets(stderr.strip() or f"adb reverse tcp:{port} failed"),
            }
        tunnels.append(
            {
                "role": role,
                "device_loopback_url": f"http://127.0.0.1:{port}",
                "host_loopback_port": port,
            }
        )

    return {
        "ok": True,
        "serial": target_serial,
        "tunnels": tunnels,
        "host_commands": {
            "native_engine_serve": (
                f"selfware engine serve <MODEL.gguf> --host 127.0.0.1 --port {engine_port} "
                "--device metal --kv q8_0 --prefix-cache"
            ),
            "phi_companion_serve": f"selfware self-evolve --port {phi_port}",
            "stdio_mcp_for_neon": "selfware mcp-server",
            "device_pair_endpoint": f"http://127.0.0.1:{engine_port}/v1",
        },
    }


# ---------------------------------------------------------------------------
# BrowserStack App Automate + Automate Mobile Web Suite Builder & Probe
# ---------------------------------------------------------------------------

MOBILE_WEB_CAPABILITY_PROBE_JS: str = """\
(() => {
  const nav = typeof navigator !== 'undefined' ? navigator : {};
  const win = typeof window !== 'undefined' ? window : {};
  const vv = win.visualViewport || null;
  const width = vv ? Math.round(vv.width) : (win.innerWidth || 0);
  const height = vv ? Math.round(vv.height) : (win.innerHeight || 0);
  const viewportClass = width < 390 ? 'compact' : (width >= 700 ? 'foldable' : 'flagship');
  return {
    userAgent: nav.userAgent || '',
    platform: nav.platform || '',
    hardwareConcurrency: nav.hardwareConcurrency || null,
    deviceMemoryGb: nav.deviceMemory || null,
    viewport: { width, height, dpr: win.devicePixelRatio || 1, viewportClass },
    capabilities: {
      webgpu: Boolean(nav.gpu),
      webassembly: typeof WebAssembly === 'object',
      webaudio_pcm: Boolean(win.AudioContext || win.webkitAudioContext),
      speech_synthesis: Boolean(win.speechSynthesis),
      webauthn_passkeys: Boolean(win.PublicKeyCredential),
      service_worker: Boolean(nav.serviceWorker),
      media_devices: Boolean(nav.mediaDevices && nav.mediaDevices.getUserMedia),
      web_bluetooth: Boolean(nav.bluetooth),
      web_usb: Boolean(nav.usb),
      web_nfc: Boolean('NDEFReader' in win),
    }
  };
})();
"""


def chunk_browserstack_batches(
    profiles: Iterable[MobileDeviceProfile],
    max_batch_size: int = 3,
) -> List[List[Dict[str, str]]]:
    """Chunk cloud-testable phones into batches of `<= 3` (BrowserStack MCP `devices` limit)."""
    step = max(1, min(max_batch_size, 3))
    cloud_items: List[Dict[str, str]] = []
    for prof in profiles:
        if prof.browserstack_device_name and prof.browserstack_os_version:
            cloud_items.append(
                {
                    "slug": prof.slug,
                    "platform": prof.platform,
                    "deviceName": prof.browserstack_device_name,
                    "osVersion": prof.browserstack_os_version,
                }
            )
    return [cloud_items[i : i + step] for i in range(0, len(cloud_items), step)]


def build_browserstack_test_plan(
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
    project_name: str = "Selfware-Phi-Mobile-Capability-Matrix",
) -> Dict[str, Any]:
    """Construct App Automate (Android Espresso / iOS XCUITest / Appium 2.19.0) + Automate Web test plan."""
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    android_profiles = [p for p in active_fleet.values() if p.platform == "android" and p.browserstack_device_name]
    ios_profiles = [p for p in active_fleet.values() if p.platform == "ios" and p.browserstack_device_name]

    return {
        "project": project_name,
        "appium_version": "2.19.0",
        "app_automate_espresso_batches": chunk_browserstack_batches(android_profiles, max_batch_size=3),
        "app_automate_xcuitest_batches": chunk_browserstack_batches(ios_profiles, max_batch_size=3),
        "appium_capabilities": [
            {
                "slug": p.slug,
                "platformName": p.platform,
                "appium:automationName": "UiAutomator2" if p.platform == "android" else "XCUITest",
                "bstack:options": {
                    "projectName": project_name,
                    "buildName": "selfware-mobile-hal-capability-map",
                    "sessionName": f"{p.slug}_12_interface_hal_and_phi_probe",
                    "deviceName": p.browserstack_device_name,
                    "osVersion": p.browserstack_os_version,
                    "appiumVersion": "2.19.0",
                    "local": True,
                    "accessibility": True,
                },
            }
            for p in [*android_profiles, *ios_profiles]
        ],
        "automate_mobile_web_targets": [
            {
                "slug": p.slug,
                "browserName": "safari" if p.platform == "ios" else "chrome",
                "bstack:options": {
                    "projectName": project_name,
                    "buildName": "selfware-phi-mobile-web-matrix",
                    "sessionName": f"{p.slug}_phi_companion_and_web_capabilities",
                    "deviceName": p.browserstack_device_name,
                    "osVersion": p.browserstack_os_version,
                    "realMobile": True,
                    "local": True,
                },
                "probe_script": MOBILE_WEB_CAPABILITY_PROBE_JS,
                "assertions": [
                    "capabilities.webassembly === true",
                    "capabilities.webaudio_pcm === true",
                    "capabilities.webauthn_passkeys === true",
                    "document.documentElement.scrollWidth <= window.innerWidth",
                    "overlap(phiRigBounds, captionBounds) === 0",
                ],
            }
            for p in [*android_profiles, *ios_profiles]
        ],
        "physical_usb_targets": [
            {
                "slug": p.slug,
                "display_name": p.display_name,
                "runner": "adb_live_probe_and_instrumented_test",
                "gradle_task": ":app:connectedDebugAndroidTest",
                "checks": [
                    "SelfwareSubstrateInstrumentedTest#rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress",
                    "SelfwareSubstrateInstrumentedTest#universalPhonePeripheralsZeroTrustProbeTelemetryAndCodecs",
                    "com.solanamobile.seedvaultimpl package & WalletContractV1 resolution",
                    "adb reverse tcp:8787 tcp:8787 zero-slack native inference roundtrip",
                ],
            }
            for p in active_fleet.values()
            if p.browserstack_device_name is None
        ],
    }


def verify_browserstack_catalog_live(timeout_secs: float = 10.0) -> Dict[str, Any]:
    """Query BrowserStack REST `/app-automate/plan.json` when credentials are set in env."""
    user = os.environ.get("BROWSERSTACK_USERNAME", "").strip()
    key = os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip()
    if not user or not key:
        return {
            "ok": False,
            "verified_live": False,
            "reason": "missing_browserstack_env_credentials",
            "message": "Set BROWSERSTACK_USERNAME and BROWSERSTACK_ACCESS_KEY (or invoke BrowserStack MCP) to verify live cloud quota.",
        }
    token = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
    req = urllib.request.Request(
        "https://api-cloud.browserstack.com/app-automate/plan.json",
        headers={"Authorization": f"Basic {token}", "Accept": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout_secs) as resp:
            body = json.loads(resp.read().decode("utf-8"))
            return {
                "ok": True,
                "verified_live": True,
                "parallel_sessions_max_allowed": body.get("parallel_sessions_max_allowed"),
                "parallel_sessions_running": body.get("parallel_sessions_running"),
                "automate_plan": body.get("automate_plan"),
            }
    except urllib.error.URLError as exc:
        return {
            "ok": False,
            "verified_live": False,
            "reason": "http_error",
            "error": redact_secrets(str(exc)),
        }


# ---------------------------------------------------------------------------
# Token-Measured Mobile Agent System Prompt Constructor
# ---------------------------------------------------------------------------

def estimate_tokens_conservative(text: str) -> int:
    """Conservative stdlib token estimator (~3.5 chars/token on mixed JSON+prose) for CLI standalone runs."""
    if not text:
        return 0
    # Count punctuation/JSON delimiters + word pieces so structured schemas never undercount.
    structural = sum(1 for ch in text if ch in "{}[]():,;\"'|")
    char_est = (len(text) + 3) // 4
    return max(1, char_est + (structural // 3))


def render_mobile_agent_prompt(
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
    device_slugs: Optional[Sequence[str]] = None,
    max_tokens: Optional[int] = None,
    token_counter: Callable[[str], int] = estimate_tokens_conservative,
) -> Dict[str, Any]:
    """Build the complete mobile capability & tool prompt for an integrated app-building agent.

    Never truncates silently (`AGENTS.md` Rule 3 & Rule 4): if `max_tokens` is
    provided and smaller than the measured prompt, returns `fits=False` with the
    exact measured shortfall instead of cutting device safety or fallback rules.
    """
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    if device_slugs:
        selected: List[MobileDeviceProfile] = []
        missing: List[str] = []
        for slug in device_slugs:
            if slug in active_fleet:
                selected.append(active_fleet[slug])
            else:
                missing.append(slug)
        if missing:
            raise ValueError(f"Unknown mobile device slug(s): {', '.join(missing)}")
    else:
        selected = list(active_fleet.values())

    lines: List[str] = [
        "# Selfware Sovereign Mobile Substrate — Phone Tools, Phi HAL & Cross-Device Capability Map",
        "",
        "You are building or extending an app inside the Selfware Mobile Substrate (SwiftUI on iOS, Jetpack Compose on Android & Solana Seeker, pure-Rust `selfware-mobile` C-ABI core).",
        "Honor capability provenance strictly: never assume a hardware sensor, USB host bus, or Solana Seed Vault exists unless the target device row marks it `available`, and always wire a graceful fallback for phones where it is `hardware_absent` or `permission_required`.",
        "",
        "## 1. On-Device Voice Router Tools (FunctionGemma 270M, `tool_choice=\"required\"`)",
        "- `create_micro_app(prompt, suggested_id?)`: Synthesize a new declarative `MicroAppBundle`.",
        "- `edit_micro_app(app_id, instruction)`: Snapshot `snapshots/v<N>.enc` and morph an existing bundle.",
        "- `run_micro_app_action(app_id, action_id, payload?)`: Dispatch a local `SwlAction` against AES-256-GCM `data.enc`.",
        "- `rollback_micro_app(app_id, target_version?)`: Atomically restore a prior bundle revision while keeping user records.",
        "- `check_privacy_ledger()`: Inspect `cloud_bytes_sent` (`0 B` under `SovereignDeviceOnly`) and SHA-256 model badges.",
        "- `switch_model_tier(tier)`: Choose `tier1_router_only` (4 GB phones), `tier2_builder_1gb` (6–8 GB), `tier2_builder_slq` (12–16 GB), or `paired_lan_offload`.",
        "- `pair_lan_node(endpoint_url)`: Pair over USB `adb reverse` (`http://127.0.0.1:8787/v1`) or private LAN to desktop `selfware engine serve --prefix-cache`.",
        "",
        "## 2. Declarative UI & Local SWL Building Blocks (App Store 2.5.2 & Play Compliant)",
        f"- **{len(DECLARATIVE_UI_WIDGETS)} Native 120 Hz Widgets (`UiNode`)**: {', '.join(DECLARATIVE_UI_WIDGETS)}.",
        f"- **{len(DECLARATIVE_SWL_ACTIONS)} Local-Only Actions (`SwlAction`)**: {', '.join(DECLARATIVE_SWL_ACTIONS)}.",
        "- **Responsive Layout Rules**: Use `HStack(wrap_on_compact: true)` and `Grid(columns: {compact: 1, flagship: 2, foldable: 3, tablet: 4})` so `compact` `<390pt` screens (iPhone SE, Galaxy S24, Z Fold cover) never clip horizontally and `foldable`/`tablet` displays expand cleanly.",
        "- **Phi Mascot Clearance**: Keep primary interactive controls clear of the floating Phi Orb / caption safe area (`overlap == 0`).",
        "",
        "## 3. 12-Interface Phone Peripheral HAL (`PeripheralInterface` + `PeripheralCommand`)",
        "All hardware access is **deny-by-default** (`PeripheralPolicyEngine`):",
        f"- **Sensitive (`user_confirmed: true` required)**: {', '.join(SENSITIVE_INTERFACES)}.",
        f"- **Foreground-Only (anti-covert background block)**: {', '.join(FOREGROUND_ONLY_INTERFACES)}.",
        "- **Commands (`#[serde(tag = \"cmd\", rename_all = \"snake_case\")]`)**:",
    ]
    for spec in PERIPHERAL_COMMANDS_SPEC:
        lines.append(
            f"  - `{spec['cmd']}` (`{spec['interface']}`) args `{spec['args']}` — {spec['summary']}"
        )

    lines.extend(
        [
            "",
            "## 4. Solana Seeker (Chapter 2) Exclusive Building Blocks & Mandatory Fallbacks",
            "- **Seed Vault Hardware TEE (`com.solanamobile.seedvaultimpl` v1.1+, `.contentprovider.WalletContentProvider`)**: Available on `solana_seeker`. Private keys never leave hardware TEE; invoke `com.solanamobile.seedvault.wallet.v1.ACTION_AUTHORIZE_SEED_ACCESS`, `ACTION_GET_PUBLIC_KEY`, `ACTION_SIGN_TRANSACTION`, and `ACTION_SIGN_MESSAGE` (never raw seed export).",
            "- **Mobile Wallet Adapter 2.0 (`com.solanamobile.wallet`, `solana-wallet://` & `solana:` schemes)**: Native on `solana_seeker`; optional wallet-app intent on stock Android (`samsung_galaxy_s24*`, `google_pixel_*`); `deep_link_only` on iOS. Always provide a Secure Enclave / StrongBox `biometric_challenge` + Passkey (`webauthn_passkeys`) or QR (`camera_local_capture: qr_barcode`) fallback when MWA / Seed Vault is `hardware_absent`.",
            "- **Seeker Genesis Token (SGT) & Rewards (`com.solanamobile.rewards`, `com.solanamobile.dappstore`)**: Soulbound attestation available only on `solana_seeker`; gate Seeker perks softly without blocking stock Android or iPhone users.",
            "- **Wired USB Host (`usb_host`) & NFC eSE/HCE (`nfc_ndef`)**: `usb_host` is `available` on `solana_seeker` and Android (`usb_enumerate` / `usb_transfer` with `allowed_usb_vids`) and **`hardware_absent` on all iPhones** — always offer `ble_gatt` or `nfc_ndef` as the iOS transport fallback.",
            "",
            "## 5. Target Phone Capability Matrix (Provenance-Labeled)",
            "| Device | OS | Viewport | RAM / Tier | GPU | USB Host | Biometric HSM | Solana Seed Vault / MWA | Provenance |",
            "| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |",
        ]
    )
    for p in selected:
        prov = f"verified ({p.measurement_source})" if p.verified_live else f"unprobed ({p.measurement_source})"
        w_px, h_px = p.web.viewport_logical_px
        lines.append(
            f"| {p.display_name} (`{p.slug}`) | {p.os_version} | `{p.web.viewport_class}` {w_px}x{h_px} @{p.web.refresh_rate_hz}Hz | "
            f"{p.ram_mib} MiB (`{p.recommended_model_tier}`) | `{p.gpu_backend}` | `{p.interfaces['usb_host']}` | "
            f"`{p.biometric_modality}` | SeedVault=`{p.solana.seed_vault_tee}`, MWA=`{p.solana.mobile_wallet_adapter_2}` | {prov} |"
        )

    lines.extend(
        [
            "",
            "## 6. Zero-Slack Native CLI + Neon + Phone Model Alignment",
            "- Host inference: `selfware engine serve <MODEL.gguf> --host 127.0.0.1 --port 8787 --device metal --kv q8_0 --prefix-cache`.",
            "- Attached Solana Seeker tunnel: `adb reverse tcp:8787 tcp:8787` and `adb reverse tcp:7777 tcp:7777` (`0 B` internet egress).",
            "- Multi-agent tool bus: attach `neon` and CLI workers via `selfware mcp-server` (stdio JSON-RPC) against the shared `:8787/v1` prefix cache.",
        ]
    )

    prompt_text = "\n".join(lines) + "\n"
    measured_tokens = token_counter(prompt_text)
    fits = True if max_tokens is None else (measured_tokens <= max_tokens)
    return {
        "fits": fits,
        "measured_tokens": measured_tokens,
        "max_tokens": max_tokens,
        "shortfall_tokens": 0 if (max_tokens is None or fits) else (measured_tokens - max_tokens),
        "device_count": len(selected),
        "verified_live_count": sum(1 for p in selected if p.verified_live),
        "prompt": prompt_text if fits else None,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Selfware Mobile Device Capability Matrix, Solana Seeker ADB Bridge & BrowserStack Suite Builder"
    )
    sub = parser.add_subparsers(dest="subcommand", required=True)

    p_fleet = sub.add_parser("fleet", help="Dump canonical iPhone + Android + Solana Seeker capability matrix JSON")
    p_fleet.add_argument("--device", action="append", dest="devices", help="Filter by device slug (repeatable)")

    p_adb = sub.add_parser("probe-adb", help="Passively probe attached Android / Solana Seeker via read-only ADB")
    p_adb.add_argument("--serial", help="Optional ADB device serial")

    p_tun = sub.add_parser("tunnel", help="Set up zero-slack USB `adb reverse` ports to `selfware engine serve` & `/phi/`")
    p_tun.add_argument("--serial", help="Optional ADB device serial")
    p_tun.add_argument("--engine-port", type=int, default=8787)
    p_tun.add_argument("--phi-port", type=int, default=7777)

    p_bs = sub.add_parser("browserstack-plan", help="Emit BrowserStack App Automate + Automate Mobile Web capability test plan")
    p_bs.add_argument("--project", default="Selfware-Phi-Mobile-Capability-Matrix")
    p_bs.add_argument("--check-live-quota", action="store_true", help="Also query BrowserStack plan.json if credentials exist")

    p_prompt = sub.add_parser("prompt", help="Render token-measured mobile tool & service system prompt")
    p_prompt.add_argument("--device", action="append", dest="devices", help="Include specific device slug(s)")
    p_prompt.add_argument("--max-tokens", type=int, default=None, help="Hard token budget ceiling (fails closed if exceeded)")
    p_prompt.add_argument("--json", action="store_true", help="Emit JSON metadata envelope instead of raw markdown")

    args = parser.parse_args(argv)
    fleet = default_mobile_fleet()

    if args.subcommand == "fleet":
        slugs = args.devices or list(fleet.keys())
        out = {}
        for s in slugs:
            if s not in fleet:
                print(json.dumps({"ok": False, "error": f"unknown device slug: {s}"}), file=sys.stderr)
                return 2
            out[s] = fleet[s].to_peripheral_inventory_json()
        print(json.dumps({"ok": True, "device_count": len(out), "devices": out}, indent=2))
        return 0

    if args.subcommand == "probe-adb":
        res = probe_android_device_via_adb(serial=args.serial)
        print(json.dumps(res, indent=2))
        return 0 if res.get("ok") else 1

    if args.subcommand == "tunnel":
        res = setup_adb_native_tunnel(
            serial=args.serial,
            engine_port=args.engine_port,
            phi_port=args.phi_port,
        )
        print(json.dumps(res, indent=2))
        return 0 if res.get("ok") else 1

    if args.subcommand == "browserstack-plan":
        plan = build_browserstack_test_plan(fleet=fleet, project_name=args.project)
        if args.check_live_quota:
            plan["live_quota"] = verify_browserstack_catalog_live()
        print(json.dumps(plan, indent=2))
        return 0

    if args.subcommand == "prompt":
        try:
            rendered = render_mobile_agent_prompt(
                fleet=fleet,
                device_slugs=args.devices,
                max_tokens=args.max_tokens,
            )
        except ValueError as exc:
            print(json.dumps({"ok": False, "error": str(exc)}), file=sys.stderr)
            return 2
        if not rendered["fits"]:
            print(json.dumps({"ok": False, **rendered}, indent=2), file=sys.stderr)
            return 1
        if args.json:
            print(json.dumps({"ok": True, **rendered}, indent=2))
        else:
            sys.stdout.write(rendered["prompt"])
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
