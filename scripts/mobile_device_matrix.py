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
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import time
import urllib.error
import urllib.request
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple, Union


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
    "SuggestionChips",
    "KanbanBoard",
    "FlashcardDeck",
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
SHA256_HEX_RE = re.compile(r"^[0-9a-fA-F]{64}$")

# Minimum supported iOS deployment major version matching `Package.swift` (.iOS(.v17))
# and `mobile/ios/SelfwareSubstrateApp/project.yml` (`IPHONEOS_DEPLOYMENT_TARGET = "17.0"`).
MIN_IOS_DEPLOYMENT_MAJOR: int = 17


def parse_ios_major_version(raw_version: Optional[str]) -> Optional[int]:
    """Extract the leading integer major version from strings like '17', '18.1', or 'iOS 17.4'."""
    if not isinstance(raw_version, str):
        return None
    m = re.search(r"(\d+)", raw_version.strip())
    return int(m.group(1)) if m else None


def is_supported_ios_deployment_profile(prof: "MobileDeviceProfile") -> bool:
    """Return True iff `prof` is non-iOS or targets iOS >= MIN_IOS_DEPLOYMENT_MAJOR (17)."""
    if prof.platform.strip().lower() != "ios":
        return True
    os_major = parse_ios_major_version(prof.os_version)
    if os_major is None or os_major < MIN_IOS_DEPLOYMENT_MAJOR:
        return False
    if prof.browserstack_os_version is not None:
        bs_major = parse_ios_major_version(prof.browserstack_os_version)
        if bs_major is None or bs_major < MIN_IOS_DEPLOYMENT_MAJOR:
            return False
    return True


def _is_valid_sha256_digest(raw: Any) -> Optional[str]:
    """Normalize a valid non-zero 64-char hex SHA-256 digest to lowercase, or return None."""
    if not isinstance(raw, str):
        return None
    cleaned = raw.strip().lower()
    if not SHA256_HEX_RE.match(cleaned):
        return None
    if cleaned == ("0" * 64):
        return None
    return cleaned


def compute_artifact_sha256(artifact_path: Union[str, Path]) -> Dict[str, Any]:
    """Measure a fail-closed SHA-256 digest for a regular binary (`.apk`, `.ipa`) or bundle directory (`SelfwareCore.xcframework`).

    Refuses missing paths, symlinks (`O_NOFOLLOW` / `os.lstat`), empty 0-byte files, and empty directories.
    """
    p = Path(artifact_path)
    try:
        st = os.lstat(p)
    except FileNotFoundError as exc:
        raise ValueError(f"artifact path does not exist: {p}") from exc
    if stat.S_ISLNK(st.st_mode):
        raise ValueError(f"refusing symlinked artifact path: {p}")

    open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    if stat.S_ISREG(st.st_mode):
        hasher = hashlib.sha256()
        total_bytes = 0
        fd = os.open(os.fspath(p), open_flags)
        with os.fdopen(fd, "rb") as fh:
            while True:
                chunk = fh.read(65536)
                if not chunk:
                    break
                total_bytes += len(chunk)
                hasher.update(chunk)
        if total_bytes <= 0:
            raise ValueError(f"refusing empty 0-byte artifact file: {p}")
        return {
            "path": os.fspath(p),
            "kind": "file",
            "sha256": hasher.hexdigest(),
            "size_bytes": total_bytes,
            "file_count": 1,
        }

    if stat.S_ISDIR(st.st_mode):
        rel_entries: List[Tuple[str, Path]] = []
        stack: List[Path] = [p]
        while stack:
            cur_dir = stack.pop()
            for child_name in sorted(os.listdir(cur_dir)):
                child = cur_dir / child_name
                cst = os.lstat(child)
                if stat.S_ISLNK(cst.st_mode):
                    raise ValueError(f"refusing symlink inside artifact bundle '{p}': {child}")
                if stat.S_ISDIR(cst.st_mode):
                    stack.append(child)
                elif stat.S_ISREG(cst.st_mode):
                    rel_posix = child.relative_to(p).as_posix()
                    rel_entries.append((rel_posix, child))
                else:
                    raise ValueError(
                        f"refusing non-regular/non-directory entry inside artifact bundle '{p}': {child}"
                    )
        rel_entries.sort(key=lambda item: item[0])
        if not rel_entries:
            raise ValueError(f"artifact bundle directory contains 0 regular files: {p}")
        tree_hasher = hashlib.sha256()
        tree_hasher.update(b"SELFWARE_DIR_BUNDLE_SHA256_V1\x00")
        total_bytes = 0
        for rel_posix, file_path in rel_entries:
            file_hasher = hashlib.sha256()
            file_bytes = 0
            fd = os.open(os.fspath(file_path), open_flags)
            with os.fdopen(fd, "rb") as fh:
                while True:
                    chunk = fh.read(65536)
                    if not chunk:
                        break
                    file_bytes += len(chunk)
                    file_hasher.update(chunk)
            if file_bytes <= 0:
                raise ValueError(f"refusing empty 0-byte file inside artifact bundle '{p}': {file_path}")
            total_bytes += file_bytes
            tree_hasher.update(f"{rel_posix}\0{file_bytes}\0{file_hasher.hexdigest()}\n".encode("utf-8"))
        if total_bytes <= 0:
            raise ValueError(f"artifact bundle directory has 0 total bytes: {p}")
        return {
            "path": os.fspath(p),
            "kind": "directory_tree",
            "sha256": tree_hasher.hexdigest(),
            "size_bytes": total_bytes,
            "file_count": len(rel_entries),
        }

    raise ValueError(f"unsupported non-file/non-directory artifact path: {p}")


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
    mobile_wallet_adapter_2: str  # "available" | "optional_wallet_app" | "deep_link_only" | "unmeasured"
    seeker_genesis_token: str  # "available" | "hardware_absent" | "unmeasured"
    solana_dapp_store: Optional[bool]
    seed_vault_package: Optional[str] = None


@dataclass(frozen=True)
class WebCompanionCapabilities:
    """Browser / WebView capabilities for `/phi/` companion & hybrid surfaces."""

    browser_engine: str  # "webkit_safari" | "blink_chrome" | "unmeasured"
    webgpu: str  # "available" | "flag_or_version_gated" | "unavailable" | "unmeasured"
    webaudio_pcm: Optional[bool]
    speech_synthesis: Optional[bool]
    webauthn_passkeys: Optional[bool]
    viewport_logical_px: Tuple[int, int]
    viewport_class: str  # "compact" | "flagship" | "foldable" | "tablet"
    refresh_rate_hz: Optional[int]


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
    ram_measured: bool = False
    airgap_verified: bool = False
    hardware_biometric_enrolled: bool = False
    notes: List[str] = field(default_factory=list)
    sensor_names: Optional[List[str]] = None

    def interface_availability(self, name: str) -> str:
        """Return measured availability for `name`, defaulting omitted/unread keys to `unmeasured`."""
        return self.interfaces.get(name, "unmeasured")

    def to_peripheral_inventory_json(self) -> Dict[str, Any]:
        """Emit wire-compatible `DevicePeripheralInventory` JSON for `crates/selfware-mobile`."""
        ts = self.probed_at_ms if self.probed_at_ms is not None else 0
        iface_rows = []
        for name in ALL_PERIPHERAL_INTERFACES:
            avail = self.interface_availability(name)
            if avail == "unmeasured":
                perm = "not_determined"
            elif name in ("haptics", "imu_motion", "environment_sensors", "system_telemetry", "audio_speaker") or avail == "hardware_absent":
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
        resolved_sensor_names = list(self.sensor_names) if self.sensor_names is not None else []
        return {
            "slug": self.slug,
            "display_name": self.display_name,
            "platform": self.platform,
            "os_version": self.os_version,
            "probed_at_ms": ts,
            "soc": self.soc,
            "cpu_simd": list(self.cpu_simd),
            "gpu_backend": self.gpu_backend,
            "ram_mib": self.ram_mib,
            "ram_measured": self.ram_measured,
            "recommended_model_tier": self.recommended_model_tier,
            "biometric_modality": self.biometric_modality,
            "interfaces": iface_rows,
            "sensor_names": resolved_sensor_names,
            "ble_state": "unmeasured" if self.interface_availability("ble_gatt") != "hardware_absent" else "unsupported",
            "nfc_state": "unmeasured" if self.interface_availability("nfc_ndef") != "hardware_absent" else "unsupported",
            "usb_host_supported": self.usb_host_supported,
            "attached_usb_count": None,
            "strongbox_or_secure_enclave": self.strongbox_or_secure_enclave,
            "hardware_biometric_enrolled": bool(self.hardware_biometric_enrolled and self.verified_live),
            "cameras": dict(self.cameras),
            "airgap_verified": bool(
                self.airgap_verified
                and self.verified_live
                and self.measurement_source != "reference_spec_unprobed"
                and not self.measurement_source.startswith("receipt_ingested")
            ),
            "verified_live": self.verified_live,
            "measurement_source": self.measurement_source,
            "solana_mobile": asdict(self.solana),
            "web_companion": asdict(self.web),
            "notes": list(self.notes),
        }


def _android_interfaces(*, barometer: bool = True) -> Dict[str, str]:
    return {
        "audio_mic": "permission_required",
        "audio_speaker": "unmeasured",
        "haptics": "unmeasured",
        "camera_optical": "permission_required",
        "imu_motion": "unmeasured",
        "environment_sensors": "unmeasured" if barometer else "hardware_absent",
        "ble_gatt": "permission_required",
        "nfc_ndef": "unmeasured",
        "usb_host": "unmeasured",
        "biometric_hsm": "unmeasured",
        "local_gnss": "permission_required",
        "system_telemetry": "unmeasured",
    }


def _ios_interfaces(*, barometer: bool = True) -> Dict[str, str]:
    return {
        "audio_mic": "permission_required",
        "audio_speaker": "unmeasured",
        "haptics": "unmeasured",
        "camera_optical": "permission_required",
        "imu_motion": "unmeasured",
        "environment_sensors": "unmeasured" if barometer else "hardware_absent",
        "ble_gatt": "permission_required",
        "nfc_ndef": "unmeasured",
        "usb_host": "hardware_absent",
        "biometric_hsm": "unmeasured",
        "local_gnss": "permission_required",
        "system_telemetry": "unmeasured",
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="unmeasured",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
                seed_vault_package=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
                viewport_logical_px=(412, 915),
                viewport_class="flagship",
                refresh_rate_hz=120,
            ),
        ),
        MobileDeviceProfile(
            slug="samsung_galaxy_tab_s10_plus",
            display_name="Samsung Galaxy Tab S10 Plus",
            platform="android",
            os_version="15.0",
            browserstack_device_name="Samsung Galaxy Tab S10 Plus",
            browserstack_os_version="15.0",
            soc="MediaTek Dimensity 9300+",
            cpu_simd=["neon", "dotprod", "i8mm", "fp16"],
            gpu_backend="vulkan_1_3",
            ram_mib=12288,
            recommended_model_tier="tier2_builder_slq",
            biometric_modality="strongbox_biometric",
            strongbox_or_secure_enclave=True,
            usb_host_supported=True,
            cameras={"camera_count": 3, "has_back_camera": True, "has_front_camera": True, "has_torch": True},
            interfaces=_android_interfaces(barometer=True),
            solana=SolanaMobileCapabilities(
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="optional_wallet_app",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="blink_chrome",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
                viewport_logical_px=(800, 1280),
                viewport_class="tablet",
                refresh_rate_hz=120,
            ),
            notes=["12.4-inch wide `tablet` display (800x1280dp): adaptive multi-column `VStack`/`Card`/`KanbanBoard` layout."],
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
                viewport_logical_px=(393, 852),
                viewport_class="flagship",
                refresh_rate_hz=60,
            ),
        ),
        MobileDeviceProfile(
            slug="iphone_14",
            display_name="iPhone 14",
            platform="ios",
            os_version="17",
            browserstack_device_name="iPhone 14",
            browserstack_os_version="17",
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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
                seed_vault_tee="unmeasured",
                mobile_wallet_adapter_2="deep_link_only",
                seeker_genesis_token="unmeasured",
                solana_dapp_store=None,
            ),
            web=WebCompanionCapabilities(
                browser_engine="webkit_safari",
                webgpu="unmeasured",
                webaudio_pcm=None,
                speech_synthesis=None,
                webauthn_passkeys=None,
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


def _parse_logical_viewport_px(
    wm_size_out: str,
    wm_density_out: str,
    default_px: Tuple[int, int] = (0, 0),
) -> Tuple[int, int]:
    """Compute logical `(width_dp, height_dp)` from `wm size` and `wm density` when available."""
    size_match = re.search(r"(\d+)\s*x\s*(\d+)", wm_size_out)
    dens_match = re.search(r"density:\s*(\d+)", wm_density_out, re.IGNORECASE)
    if not size_match or not dens_match:
        return default_px
    phys_w, phys_h = int(size_match.group(1)), int(size_match.group(2))
    dpi = int(dens_match.group(1))
    if phys_w <= 0 or phys_h <= 0 or dpi <= 0:
        return default_px
    w_dp = round(phys_w * 160 / dpi)
    h_dp = round(phys_h * 160 / dpi)
    if w_dp <= 0 or h_dp <= 0:
        return default_px
    return (w_dp, h_dp)


def _parse_android_vulkan_backend(features_out: str) -> str:
    has_vulkan_compute = False
    best_ver: Optional[Tuple[int, int]] = None
    for line in features_out.splitlines():
        if not line.startswith("feature:"):
            continue
        rest = line.split("feature:", 1)[1].strip()
        if "=" in rest:
            name, ver_str = rest.split("=", 1)
            name = name.strip()
            if name == "android.hardware.vulkan.version":
                try:
                    v = int(ver_str.strip())
                except ValueError:
                    continue
                major = (v >> 22) & 0x7F
                minor = (v >> 12) & 0x3FF
                if best_ver is None or (major, minor) > best_ver:
                    best_ver = (major, minor)
            elif name == "android.hardware.vulkan.compute":
                has_vulkan_compute = True
        elif rest in ("android.hardware.vulkan.compute", "android.hardware.vulkan.version"):
            has_vulkan_compute = True
    if best_ver is not None:
        return f"vulkan_{best_ver[0]}_{best_ver[1]}"
    if has_vulkan_compute:
        return "vulkan"
    return "unmeasured"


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
    rc_mod, model, _ = adb_shell(["getprop", "ro.product.model"])
    rc_rel, release, _ = adb_shell(["getprop", "ro.build.version.release"])
    rc_sdk, sdk, _ = adb_shell(["getprop", "ro.build.version.sdk"])
    rc_soc, soc_model, _ = adb_shell(["getprop", "ro.soc.model"])
    rc_gen, genesis_prop, _ = adb_shell(["getprop", "ro.solanamobile.genesis"])
    rc_f, features_out, _ = adb_shell(["pm", "list", "features"])
    rc_all_pkg, all_pkgs_out, _ = adb_shell(["pm", "list", "packages"])
    rc_p, solana_pkgs_out, _ = adb_shell(["pm", "list", "packages", "com.solanamobile"])
    rc_sub, substrate_pkgs_out, _ = adb_shell(["pm", "list", "packages", "design.selfware.substrate"])
    rc_mem, meminfo_out, _ = adb_shell(["cat", "/proc/meminfo"])
    rc_cpu, cpuinfo_out, _ = adb_shell(["cat", "/proc/cpuinfo"])
    rc_sz, wm_size_out, _ = adb_shell(["wm", "size"])
    rc_dn, wm_density_out, _ = adb_shell(["wm", "density"])
    rc_vib, vib_out, _ = adb_shell(["dumpsys", "vibrator_manager"])
    rc_bat, bat_out, _ = adb_shell(["dumpsys", "battery"])

    if rc_m != 0 or rc_f != 0:
        return {
            "ok": False,
            "verified_live": False,
            "serial": target_serial,
            "measurement_source": "adb_probe_incomplete",
            "error": "read-only getprop / pm list features failed on target device",
        }

    mfg_clean = manufacturer.strip()
    model_clean = model.strip() if rc_mod == 0 else ""
    rel_clean = (release.strip() if rc_rel == 0 else "") or "unknown"
    sdk_clean = sdk.strip() if rc_sdk == 0 else ""
    soc_clean = (soc_model.strip() if rc_soc == 0 else "") or "unmeasured"

    # Strip `=version` suffixes (e.g. `android.hardware.strongbox_keystore=300`,
    # `android.hardware.vulkan.version=4206592`) emitted by Android `pm list features`.
    features = {
        line.split("feature:", 1)[1].split("=", 1)[0].strip()
        for line in features_out.splitlines()
        if line.startswith("feature:")
    }
    all_packages_probed_ok = rc_all_pkg == 0
    all_pkgs = {
        line.split("package:", 1)[1].strip()
        for line in all_pkgs_out.splitlines()
        if all_packages_probed_ok and line.startswith("package:") and line.split("package:", 1)[1].strip()
    }
    packages_probed_ok = (rc_p == 0) or (all_packages_probed_ok and bool(all_pkgs))
    solana_pkgs = {
        line.split("package:", 1)[1].strip()
        for line in solana_pkgs_out.splitlines()
        if rc_p == 0 and line.startswith("package:") and line.split("package:", 1)[1].strip()
    }
    if packages_probed_ok:
        solana_pkgs |= {p for p in all_pkgs if p.startswith("com.solanamobile")}

    substrate_probed_ok = (rc_sub == 0) or (all_packages_probed_ok and bool(all_pkgs))
    substrate_pkgs = {
        line.split("package:", 1)[1].strip()
        for line in substrate_pkgs_out.splitlines()
        if rc_sub == 0 and line.startswith("package:") and line.split("package:", 1)[1].strip()
    }
    if substrate_probed_ok:
        substrate_installed: Optional[bool] = (
            "design.selfware.substrate" in substrate_pkgs
            or "design.selfware.substrate" in all_pkgs
        )
    else:
        substrate_installed = None

    ram_mib = 0
    if rc_mem == 0:
        for line in meminfo_out.splitlines():
            if line.startswith("MemTotal:"):
                nums = [int(tok) for tok in line.split() if tok.isdigit()]
                if nums:
                    ram_mib = nums[0] // 1024
                break

    cpu_simd: List[str] = []
    if rc_cpu == 0 and cpuinfo_out.strip():
        cpu_tokens = set(re.findall(r"[a-z0-9_]+", cpuinfo_out.lower()))
        if "asimd" in cpu_tokens or "neon" in cpu_tokens:
            cpu_simd.append("neon")
        if "asimddp" in cpu_tokens or "dotprod" in cpu_tokens:
            cpu_simd.append("dotprod")
        if "i8mm" in cpu_tokens:
            cpu_simd.append("i8mm")
        if "asimdhp" in cpu_tokens or "fphp" in cpu_tokens:
            cpu_simd.append("fp16")

    has_seed_vault_pkg = packages_probed_ok and ("com.solanamobile.seedvaultimpl" in solana_pkgs)
    has_seed_vault = has_seed_vault_pkg or ("com.solanamobile.seedvault" in features)
    is_seeker = (
        "seeker" in model_clean.lower()
        or ("solana" in mfg_clean.lower() and has_seed_vault)
    )

    has_strongbox = "android.hardware.strongbox_keystore" in features
    has_nfc = "android.hardware.nfc" in features
    has_usb_host = "android.hardware.usb.host" in features
    has_ble = "android.hardware.bluetooth_le" in features
    has_accel = "android.hardware.sensor.accelerometer" in features
    has_gyro = "android.hardware.sensor.gyroscope" in features
    has_compass = "android.hardware.sensor.compass" in features
    has_barometer = "android.hardware.sensor.barometer" in features
    has_gnss = "android.hardware.location.gps" in features
    has_back_cam = "android.hardware.camera" in features
    has_front_cam = "android.hardware.camera.front" in features
    has_flash = "android.hardware.camera.flash" in features
    has_mic = "android.hardware.microphone" in features
    has_speaker = "android.hardware.audio.output" in features
    has_biometric = any(
        f in features
        for f in (
            "android.hardware.fingerprint",
            "android.hardware.biometrics.face",
            "android.hardware.biometrics.iris",
        )
    )
    has_haptics_measured = rc_vib == 0 and any(
        tok in vib_out.lower()
        for tok in ("vibratorids", "vibrator_ids", "mhasvibrator=true", "defaultvibrator", "vibratorinfo")
    )
    has_telemetry_measured = rc_bat == 0 and bool(re.search(r"(?m)^\s*level:\s*\d+", bat_out))

    measured_sensors: List[str] = []
    if has_accel:
        measured_sensors.append("accelerometer")
    if has_gyro:
        measured_sensors.append("gyroscope")
    if has_compass:
        measured_sensors.append("magnetometer")
    if has_barometer:
        measured_sensors.append("barometer")

    gpu_backend = _parse_android_vulkan_backend(features_out)
    viewport_px = (
        _parse_logical_viewport_px(wm_size_out, wm_density_out, (0, 0))
        if (rc_sz == 0 and rc_dn == 0)
        else (0, 0)
    )
    if viewport_px[0] <= 0 or viewport_px[1] <= 0:
        viewport_px = (0, 0)
        vp_class = "unmeasured"
    elif viewport_px[0] < 390:
        vp_class = "compact"
    elif viewport_px[0] >= 700:
        vp_class = "tablet"
    else:
        vp_class = "flagship"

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
        "audio_speaker": "available" if has_speaker else "unmeasured",
        "haptics": "available" if has_haptics_measured else "unmeasured",
        "camera_optical": "permission_required" if (has_back_cam or has_front_cam) else "hardware_absent",
        "imu_motion": "available" if has_accel else "hardware_absent",
        "environment_sensors": "available" if has_barometer else "hardware_absent",
        "ble_gatt": "permission_required" if has_ble else "hardware_absent",
        "nfc_ndef": "available" if has_nfc else "hardware_absent",
        "usb_host": "available" if has_usb_host else "hardware_absent",
        "biometric_hsm": (
            "available"
            if (has_strongbox and has_biometric)
            else ("unmeasured" if (has_strongbox or has_biometric) else "hardware_absent")
        ),
        "local_gnss": "permission_required" if has_gnss else "hardware_absent",
        "system_telemetry": "available" if has_telemetry_measured else "unmeasured",
    }

    genesis_packages = ("com.solanamobile.genesis", "com.solanamobile.genesistoken")
    gen_prop_clean = genesis_prop.strip().lower() if rc_gen == 0 else ""
    has_genesis_token = (
        any(pkg in solana_pkgs for pkg in genesis_packages)
        or any(feat in features for feat in genesis_packages)
        or (gen_prop_clean not in ("", "0", "false", "none", "absent", "null"))
    )
    mwa_wallet_packages = (
        "com.solanamobile.wallet",
        "com.solanamobile.mwa",
        "com.solanamobile.fakewallet",
    )
    has_mwa_wallet = packages_probed_ok and any(pkg in solana_pkgs for pkg in mwa_wallet_packages)
    has_blink_browser = all_packages_probed_ok and (
        "com.android.chrome" in all_pkgs or "com.google.android.webview" in all_pkgs
    )
    # ADB shell runs no JS `navigator.gpu` probe; never infer WebGPU from Vulkan `pm list features`.
    webgpu_state = "unmeasured"

    if has_strongbox and has_biometric:
        biometric_modality = "strongbox_biometric"
    elif has_biometric:
        biometric_modality = "biometric"
    else:
        biometric_modality = "none"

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
        gpu_backend=gpu_backend,
        ram_mib=ram_mib,
        recommended_model_tier=rec_tier,
        biometric_modality=biometric_modality,
        strongbox_or_secure_enclave=has_strongbox,
        usb_host_supported=has_usb_host,
        cameras={
            "camera_count": int(has_back_cam) + int(has_front_cam),
            "has_back_camera": has_back_cam,
            "has_front_camera": has_front_cam,
            "has_torch": has_flash,
        },
        interfaces=interfaces,
        solana=SolanaMobileCapabilities(
            seed_vault_tee=(
                "available"
                if has_seed_vault
                else ("unmeasured" if not packages_probed_ok else "hardware_absent")
            ),
            mobile_wallet_adapter_2=(
                "unmeasured"
                if not packages_probed_ok
                else ("available" if has_mwa_wallet else "optional_wallet_app")
            ),
            seeker_genesis_token="available" if has_genesis_token else "unmeasured",
            solana_dapp_store=("com.solanamobile.dappstore" in solana_pkgs) if packages_probed_ok else None,
            seed_vault_package="com.solanamobile.seedvaultimpl" if has_seed_vault_pkg else None,
        ),
        web=WebCompanionCapabilities(
            browser_engine="blink_chrome" if has_blink_browser else "unmeasured",
            webgpu=webgpu_state,
            webaudio_pcm=None,
            speech_synthesis=None,
            webauthn_passkeys=None,
            viewport_logical_px=viewport_px,
            viewport_class=vp_class,
            refresh_rate_hz=None,
        ),
        verified_live=True,
        measurement_source="adb_live_probe",
        probed_at_ms=now_ms,
        ram_measured=(ram_mib > 0),
        airgap_verified=False,
        hardware_biometric_enrolled=False,
        sensor_names=measured_sensors,
    )
    return {
        "ok": True,
        "verified_live": True,
        "serial": target_serial,
        "is_solana_seeker": is_seeker,
        "substrate_installed": substrate_installed,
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
  const doc = typeof document !== 'undefined' ? document : null;
  const vv = win.visualViewport || null;
  const width = vv ? Math.round(vv.width) : (win.innerWidth || 0);
  const height = vv ? Math.round(vv.height) : (win.innerHeight || 0);
  const vw = win.innerWidth || (doc && doc.documentElement ? doc.documentElement.clientWidth : 0) || width;
  const viewportClass = width < 390 ? 'compact' : (width >= 700 ? 'tablet' : 'flagship');
  const horizontalOverflow = Boolean(doc && doc.documentElement && vw > 0 && doc.documentElement.scrollWidth > vw);
  let phiOverlapPx = 0;
  if (doc && doc.querySelectorAll) {
    const mascots = doc.querySelectorAll('.phi-mascot-wrapper');
    const captions = doc.querySelectorAll('.narration-panel, #transcript, [data-phi-caption]');
    for (let i = 0; i < mascots.length; i++) {
      const mascot = mascots[i];
      if (!mascot || !mascot.getBoundingClientRect) continue;
      const r = mascot.getBoundingClientRect();
      if (!(r.width > 0 && r.height > 0)) continue;
      for (let j = 0; j < captions.length; j++) {
        const caption = captions[j];
        if (!caption || caption === mascot || (mascot.contains && mascot.contains(caption)) || !caption.getBoundingClientRect) continue;
        const c = caption.getBoundingClientRect();
        if (!(c.width > 0 && c.height > 0)) continue;
        const dx = Math.max(0, Math.min(r.right, c.right) - Math.max(r.left, c.left));
        const dy = Math.max(0, Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top));
        phiOverlapPx += Math.round(dx * dy);
      }
    }
  }
  return {
    userAgent: nav.userAgent || '',
    platform: nav.platform || '',
    hardwareConcurrency: nav.hardwareConcurrency || null,
    deviceMemoryGb: nav.deviceMemory || null,
    viewport: { width, height, dpr: win.devicePixelRatio || 1, viewportClass },
    horizontalOverflow,
    phiOverlapPx,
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
      web_nfc: Boolean('NDEFReader' in win)
    }
  };
})();"""


def chunk_browserstack_batches(
    profiles: Iterable[MobileDeviceProfile],
    max_batch_size: int = 3,
) -> List[List[Dict[str, str]]]:
    """Chunk cloud-testable phones into batches of `<= 3` (BrowserStack MCP `devices` limit), excluding iOS < 17."""
    step = max(1, min(max_batch_size, 3))
    cloud_items: List[Dict[str, str]] = []
    for prof in profiles:
        if not is_supported_ios_deployment_profile(prof):
            continue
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
    """Construct App Automate (Android Espresso / iOS XCUITest / Appium 2.19.0) + Automate Web test plan.

    Enforces `IPHONEOS_DEPLOYMENT_TARGET = 17.0`: any iOS profile below iOS 17 is strictly filtered out
    of BrowserStack execution batches and reported under `excluded_unsupported_ios_targets`.
    """
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    android_profiles = [p for p in active_fleet.values() if p.platform == "android" and p.browserstack_device_name]
    all_cloud_ios = [p for p in active_fleet.values() if p.platform == "ios" and p.browserstack_device_name]
    ios_profiles = [p for p in all_cloud_ios if is_supported_ios_deployment_profile(p)]
    excluded_ios = [
        {
            "slug": p.slug,
            "os_version": p.os_version,
            "browserstack_os_version": p.browserstack_os_version,
            "reason": f"below IPHONEOS_DEPLOYMENT_TARGET {MIN_IOS_DEPLOYMENT_MAJOR}.0",
        }
        for p in all_cloud_ios
        if not is_supported_ios_deployment_profile(p)
    ]

    return {
        "project": project_name,
        "appium_version": "2.19.0",
        "min_ios_deployment_target": f"{MIN_IOS_DEPLOYMENT_MAJOR}.0",
        "excluded_unsupported_ios_targets": excluded_ios,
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
                "browserName": "iphone" if p.platform == "ios" else "android",
                "bstack:options": {
                    "projectName": project_name,
                    "buildName": "selfware-phi-mobile-web-matrix",
                    "sessionName": f"{p.slug}_phi_companion_and_web_capabilities",
                    "deviceName": p.browserstack_device_name,
                    "osVersion": p.browserstack_os_version,
                    "realMobile": "true",
                    "local": True,
                },
                "probe_script": MOBILE_WEB_CAPABILITY_PROBE_JS,
                "assertions": [
                    "capabilities.webassembly === true",
                    "capabilities.webaudio_pcm === true",
                    "capabilities.webauthn_passkeys === true",
                    "horizontalOverflow === false",
                    "phiOverlapPx === 0",
                ],
            }
            for p in [*android_profiles, *ios_profiles]
        ],
        "desktop_web_targets": [
            {
                "slug": "windows_11_desktop",
                "os": "Windows",
                "osVersion": "11",
                "browsers": ["chrome", "edge", "firefox"],
                "resolution": "1920x1080",
                "browserstack_supported": True,
                "runner": "browserstack_automate",
                "local": True,
            },
            {
                "slug": "windows_10_desktop",
                "os": "Windows",
                "osVersion": "10",
                "browsers": ["chrome", "edge", "firefox"],
                "resolution": "1920x1080",
                "browserstack_supported": True,
                "runner": "browserstack_automate",
                "local": True,
            },
            {
                "slug": "osx_sequoia_desktop",
                "os": "OS X",
                "osVersion": "Sequoia",
                "browsers": ["safari", "chrome"],
                "resolution": "1920x1080",
                "browserstack_supported": True,
                "runner": "browserstack_automate",
                "local": True,
            },
            {
                "slug": "osx_sonoma_desktop",
                "os": "OS X",
                "osVersion": "Sonoma",
                "browsers": ["safari", "chrome"],
                "resolution": "1920x1080",
                "browserstack_supported": True,
                "runner": "browserstack_automate",
                "local": True,
            },
            {
                "slug": "linux_local_container_chromium",
                "os": "Linux (local/container)",
                "osVersion": "local_or_container",
                "browsers": ["chromium"],
                "resolution": "1920x1080",
                "browserstack_supported": False,
                "runner": "local_or_container_playwright_chromium",
                "notes": "BrowserStack Automate catalog has 0 Linux rows; run honestly via local or container Playwright/Chromium.",
            },
        ],
        "ios_safari_webdriver_rules": [
            'Use `get_element_attribute` (`name: "value"`) instead of `get_element_property` (HTTP 405 Method Not Allowed on Safari for iOS).',
            'Never rely on `\\n` in `send_keys` to submit forms on Safari for iOS; locate the submit button, call `scroll_to_element` if needed, and invoke `click_element`.',
            'Prefer `scroll_to_element` over `scroll_page("bottom")`, or re-read resting `scrollY` with `scroll_page(0)` before measuring coordinates.',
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
        "Honor capability provenance strictly: never assume a hardware sensor, USB host bus, WebGPU, or Solana Seed Vault exists unless the target device row has `verified_live: true` AND marks that capability `available`; always wire a graceful fallback for phones where `verified_live` is `false` or the capability is `unmeasured`, `hardware_absent`, or `permission_required`.",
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
        "- **Responsive Layout & Phi Clearance**: Use `HStack(wrap_on_compact: true)` and adaptive `VStack`/`Card`/`KanbanBoard`/`SuggestionChips` for `<390pt` `compact` and `foldable` screens; keep controls clear of Phi Orb (`overlap == 0`).",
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
            "- **Seed Vault Hardware TEE (`com.solanamobile.seedvaultimpl` v1.1+, `.contentprovider.WalletContentProvider`)**: Assume ONLY when `verified_live: true` and `seed_vault_tee: available` on `solana_seeker`. Private keys never leave hardware TEE; invoke `com.solanamobile.seedvault.wallet.v1.ACTION_AUTHORIZE_SEED_ACCESS`, `ACTION_GET_PUBLIC_KEY`, `ACTION_SIGN_TRANSACTION`, and `ACTION_SIGN_MESSAGE` (never raw seed export).",
            "- **Mobile Wallet Adapter 2.0 (`com.solanamobile.wallet`, `solana-wallet://` & `solana:` schemes)**: Native when `verified_live: true` and `available`; optional wallet-app intent on stock Android (`samsung_galaxy_s24*`, `google_pixel_*`); `deep_link_only` on iOS. Always provide a Secure Enclave / StrongBox `biometric_challenge` + Passkey (`webauthn_passkeys`) or QR (`camera_local_capture: qr_barcode`) fallback when unprobed, `unmeasured`, or `hardware_absent`.",
            "- **Seeker Genesis Token (SGT) & Rewards (`com.solanamobile.rewards`, `com.solanamobile.dappstore`)**: Soulbound attestation available only when `verified_live: true` and `available`; gate Seeker perks softly without blocking unprobed, stock Android, or iPhone users.",
            "- **Wired USB Host (`usb_host`) & NFC eSE/HCE (`nfc_ndef`)**: Assume `usb_host` (`usb_enumerate` / `usb_transfer` with `allowed_usb_vids`) ONLY when `verified_live: true` and `usb_host: available` (**`hardware_absent` on all iPhones**) — always offer `ble_gatt` or `nfc_ndef` as the fallback.",
            "",
            "## 5. Target Phone Capability Matrix (Provenance-Labeled)",
            "| Device | OS | Viewport | RAM / Tier | GPU | USB Host | Biometric HSM | Solana Seed Vault / MWA | Provenance |",
            "| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |",
        ]
    )
    for p in selected:
        prov = f"verified ({p.measurement_source})" if p.verified_live else f"unprobed ({p.measurement_source})"
        ram_label = (
            f"{p.ram_mib} MiB (`{p.recommended_model_tier}`)"
            if (p.verified_live and p.ram_measured)
            else f"unmeasured (`{p.recommended_model_tier}`)"
        )
        clamp = lambda val: ("unmeasured" if (not p.verified_live and val in ("available", "supported")) else val)
        w_px, h_px = p.web.viewport_logical_px
        hz_label = f"@{p.web.refresh_rate_hz}Hz" if p.web.refresh_rate_hz is not None else "@unmeasured"
        gpu_cell = p.gpu_backend if p.verified_live else "unmeasured"
        bio_cell = p.biometric_modality if p.verified_live else "unmeasured"
        lines.append(
            f"| {p.display_name} (`{p.slug}`) | {p.os_version} | `{p.web.viewport_class}` {w_px}x{h_px} {hz_label} | "
            f"{ram_label} | `{gpu_cell}` | `{clamp(p.interface_availability('usb_host'))}` | "
            f"`{bio_cell}` | SeedVault=`{clamp(p.solana.seed_vault_tee)}`, MWA=`{clamp(p.solana.mobile_wallet_adapter_2)}` | {prov} |"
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


# ---------------------------------------------------------------------------
# Fail-Closed BrowserStack Receipt Ingestion, App Audit & Native Alignment
# ---------------------------------------------------------------------------

VALID_HAPTIC_PATTERNS: Tuple[str, ...] = (
    "click",
    "double_click",
    "heavy_thud",
    "success_pulse",
    "warning_double",
    "error_buzz",
    "breathing_wave",
)
VALID_CAMERA_MODES: Tuple[str, ...] = ("photo", "qr_barcode", "document_ocr", "color_sample")
VALID_GNSS_ACCURACIES: Tuple[str, ...] = ("coarse", "balanced", "fine")
VALID_NDEF_RECORD_KINDS: Tuple[str, ...] = ("text", "uri", "mime")
VALID_SOLANA_FEATURES: Tuple[str, ...] = (
    "seed_vault_tee",
    "mobile_wallet_adapter_2",
    "seeker_genesis_token",
    "solana_dapp_store",
)
VALID_FALLBACKS: Tuple[str, ...] = (
    "ble_gatt",
    "nfc_ndef",
    "biometric_challenge",
    "webauthn_passkeys",
    "qr_barcode",
    "paired_lan_offload",
    "soft_perk_gate",
    "barometer_optional",
    "torch_optional",
)
VALID_MODEL_TIERS: Tuple[str, ...] = (
    "tier1_router_only",
    "tier2_builder_1gb",
    "tier2_builder_slq",
    "paired_lan_offload",
)
VALID_INTERFACE_AVAILABILITIES: Tuple[str, ...] = (
    "available",
    "permission_required",
    "hardware_absent",
    "unmeasured",
)
_PRIVATE_DISCOVERY_DIRS = frozenset({
    ".claude",
    ".codex",
    ".agents",
    ".qwen",
    ".superpowers",
    ".git",
    ".selfware",
})
_MAX_CLI_JSON_BYTES = 4 * 1024 * 1024


def _read_cli_json_input(path_or_dash: str) -> str:
    """Read up to 4 MiB JSON from `-` (stdin) or a safe file path."""
    if path_or_dash.strip() == "-":
        raw_bytes = sys.stdin.buffer.read(_MAX_CLI_JSON_BYTES + 1)
        if len(raw_bytes) > _MAX_CLI_JSON_BYTES:
            raise ValueError("JSON input on stdin exceeds 4 MiB limit")
        return raw_bytes.decode("utf-8")

    p = Path(path_or_dash)
    if ".." in p.parts:
        raise ValueError(f"refusing path containing '..' traversal: {p}")
    if any(part.lower() in _PRIVATE_DISCOVERY_DIRS for part in p.parts):
        raise ValueError(f"refusing to read JSON input inside private discovery directory: {p}")
    abs_p = Path(os.path.abspath(os.fspath(p))) if not p.is_absolute() else p
    cur = Path(abs_p.anchor or "/")
    abs_parts = abs_p.parts[1:] if abs_p.anchor else abs_p.parts
    firmlink_targets = {
        "/var": ("private/var", "/private/var"),
        "/tmp": ("private/tmp", "/private/tmp"),
        "/etc": ("private/etc", "/private/etc"),
    }
    mapped_private = False
    for idx, part in enumerate(abs_parts):
        cur = cur / part
        is_leaf = idx == len(abs_parts) - 1
        try:
            st = os.lstat(cur)
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(st.st_mode):
            exp_targets = firmlink_targets.get(os.fspath(cur)) if (sys.platform == "darwin" and not is_leaf) else None
            if exp_targets is None or os.readlink(cur) not in exp_targets:
                raise ValueError(f"refusing symlinked path component '{cur}' in '{p}'")
            mapped_private = True
    if mapped_private:
        priv_cur = Path("/")
        for part in ("private", *abs_parts):
            priv_cur = priv_cur / part
            try:
                pst = os.lstat(priv_cur)
            except FileNotFoundError:
                continue
            if stat.S_ISLNK(pst.st_mode):
                raise ValueError(f"refusing symlinked /private path component '{priv_cur}' in '{p}'")
            if part.lower() in _PRIVATE_DISCOVERY_DIRS:
                raise ValueError(f"refusing resolved JSON input inside private discovery directory: {priv_cur}")
        open_target = os.fspath(priv_cur)
    else:
        open_target = os.fspath(abs_p)
    if any(part.lower() in _PRIVATE_DISCOVERY_DIRS for part in Path(open_target).parts):
        raise ValueError(f"refusing resolved JSON input inside private discovery directory: {open_target}")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(open_target, flags)
    with os.fdopen(fd, "rb") as fh:
        raw_bytes = fh.read(_MAX_CLI_JSON_BYTES + 1)
    if len(raw_bytes) > _MAX_CLI_JSON_BYTES:
        raise ValueError(f"JSON input '{p}' exceeds 4 MiB limit")
    return raw_bytes.decode("utf-8")


def _normalize_receipt_os(raw_os: str) -> Optional[str]:
    low = raw_os.strip().lower()
    if not low:
        return None
    if "windows" in low:
        return "Windows"
    if "os x" in low or "macos" in low or "darwin" in low:
        return "OS X"
    if "ios" in low or "iphone" in low or "ipad" in low:
        return "iOS"
    if "android" in low:
        return "Android"
    if "linux" in low:
        return "Linux (local/container)"
    return None


def _validate_linux_local_provenance(rec: Dict[str, Any]) -> Optional[str]:
    prov = str(rec.get("provenance") or "").strip().lower()
    runner = str(rec.get("runner") or "").strip().lower()
    combined = f"{prov} {runner}"
    if "browserstack" in combined:
        return "Linux cannot claim BrowserStack cloud provenance; BrowserStack has 0 Linux rows — must use local_container provenance"
    if not any(tok in combined for tok in ("local", "container", "playwright", "docker", "podman")):
        return "Linux receipt must honestly declare local_container provenance/runner (`AGENTS.md` Rule 3)"
    return None


def _validate_mobile_web_ua_platform(dev_platform: str, probe: Dict[str, Any]) -> Optional[str]:
    ua = probe.get("userAgent")
    if isinstance(ua, str) and ua.strip():
        low = ua.strip().lower()
        if dev_platform == "ios":
            if any(tok in low for tok in ("android", "linux", "windows")):
                return f"web_probe.userAgent '{ua.strip()}' mismatches device platform 'ios'"
            if not any(tok in low for tok in ("iphone", "ipad", "ipod", "ios", "cpu os")):
                return f"web_probe.userAgent '{ua.strip()}' lacks iOS device token for platform 'ios'"
        elif dev_platform == "android":
            if any(tok in low for tok in ("iphone", "ipad", "ipod")):
                return f"web_probe.userAgent '{ua.strip()}' mismatches device platform 'android'"
            if "android" not in low:
                return f"web_probe.userAgent '{ua.strip()}' lacks Android token for platform 'android'"
    plat = probe.get("platform")
    if isinstance(plat, str) and plat.strip():
        low = plat.strip().lower()
        if dev_platform == "ios":
            if any(tok in low for tok in ("android", "linux", "win")):
                return f"web_probe.platform '{plat.strip()}' mismatches device platform 'ios'"
        elif dev_platform == "android":
            if any(tok in low for tok in ("iphone", "ipad", "ipod", "ios")):
                return f"web_probe.platform '{plat.strip()}' mismatches device platform 'android'"
            if not any(tok in low for tok in ("linux", "android", "arm", "aarch64")):
                return f"web_probe.platform '{plat.strip()}' mismatches device platform 'android'"
    return None


def _as_nonneg_int(val: Any) -> Optional[int]:
    if isinstance(val, bool) or not isinstance(val, int) or val < 0:
        return None
    return val


def _first_non_none(mapping: Dict[str, Any], primary: str, alias: str) -> Any:
    val = mapping.get(primary)
    if val is not None:
        return val
    return mapping.get(alias)


VALID_SESSION_RECEIPT_STATUSES: Tuple[str, ...] = (
    "passed",
    "failed",
    "unverified",
    "dry_run",
    "skipped",
)

_PLACEHOLDER_SESSION_IDS: Tuple[str, ...] = (
    "dry_run",
    "dry-run",
    "skipped",
    "unexecuted",
    "simulated",
    "unverified",
    "none",
    "null",
    "placeholder",
    "mock",
    "todo",
    "tbd",
)

_NON_EXECUTED_EXECUTION_MODES: Tuple[str, ...] = (
    "dry_run",
    "dry-run",
    "simulated",
    "simulation",
    "mock",
    "preview",
    "unexecuted",
    "not_run",
    "skipped",
    "unverified",
)


def _evaluate_assertion_outcomes(assertions: Any) -> Tuple[int, int, List[str]]:
    """Evaluate structured assertion outcomes (`dict` or `list`) into `(passed_count, failed_count, reasons)`."""
    passed_count = 0
    failed_count = 0
    reasons: List[str] = []

    def _item_ok(raw: Any) -> bool:
        if isinstance(raw, bool):
            return raw is True
        if isinstance(raw, str):
            return raw.strip().lower() == "passed"
        return False

    if isinstance(assertions, dict):
        if not assertions:
            return 0, 0, ["assertions mapping is empty (0 verified assertions)"]
        for name, val in assertions.items():
            raw = val.get("passed", val.get("status", val.get("outcome"))) if isinstance(val, dict) else val
            if _item_ok(raw):
                passed_count += 1
            else:
                failed_count += 1
                reasons.append(f"assertion '{name}' failed ({raw!r})")
        return passed_count, failed_count, reasons

    if isinstance(assertions, (list, tuple)):
        if not assertions:
            return 0, 0, ["assertions list is empty (0 verified assertions)"]
        for idx, item in enumerate(assertions):
            if isinstance(item, dict):
                name = str(item.get("name") or item.get("assertion") or f"assertions[{idx}]")
                raw = item.get("passed", item.get("status", item.get("outcome")))
            else:
                name = f"assertions[{idx}]"
                raw = item
            if _item_ok(raw):
                passed_count += 1
            else:
                failed_count += 1
                reasons.append(f"assertion '{name}' failed ({raw!r})")
        return passed_count, failed_count, reasons

    return 0, 1, [f"invalid assertions container type: {type(assertions).__name__}"]


def parse_live_session_execution_log(log_text: str) -> Dict[str, Any]:
    """Parse real Appium / XCTest / Android Instrumentation / unittest / pytest logs honestly (`AGENTS.md` Rule 3)."""
    if not isinstance(log_text, str) or not log_text.strip():
        return {
            "has_log": False,
            "summary_parsed": False,
            "passed_count": 0,
            "failed_count": 0,
            "skipped_count": 0,
            "has_hard_failure": False,
            "is_dry_run": False,
            "is_simulated": False,
            "failure_markers": [],
        }

    hard_failure_tokens = (
        "FAILURES!!!",
        "INSTRUMENTATION_FAILED",
        "** TEST FAILED **",
        "AssertionError",
        "Traceback (most recent call last):",
        "FATAL EXCEPTION",
        "UnsatisfiedLinkError",
        "Process crashed",
        "[ASSERT FAIL]",
    )
    failure_markers = [tok for tok in hard_failure_tokens if tok in log_text]
    is_dry_run = bool(re.search(r"(?:\[DRY[-_ ]RUN\]|\bDRY_RUN\s*=\s*(?:1|true)\b)", log_text, re.IGNORECASE))
    is_simulated = bool(re.search(r"(?:\[SIMULATED\]|\bSIMULATED_SESSION\b)", log_text, re.IGNORECASE))

    passed_count = 0
    failed_count = 0
    skipped_count = 0
    summary_parsed = False

    # 1. XCTest / XCUITest: "Executed N tests, with F failures"
    for m in re.finditer(r"Executed\s+(\d+)\s+tests?,\s+with\s+(\d+)\s+failures?", log_text):
        summary_parsed = True
        t_cnt, f_cnt = int(m.group(1)), int(m.group(2))
        passed_count += max(0, t_cnt - f_cnt)
        failed_count += f_cnt

    # 2. Android `am instrument` / JUnit: "OK (N tests)" or "Tests run: T,  Failures: F[,  Errors: E]"
    for m in re.finditer(r"Tests run:\s*(\d+),\s*Failures:\s*(\d+)(?:,\s*Errors:\s*(\d+))?", log_text):
        summary_parsed = True
        t_cnt = int(m.group(1))
        f_cnt = int(m.group(2)) + int(m.group(3) or "0")
        passed_count += max(0, t_cnt - f_cnt)
        failed_count += f_cnt
    if not summary_parsed:
        for m in re.finditer(r"(?m)^\s*OK\s+\((\d+)\s+tests?\)\s*$", log_text):
            summary_parsed = True
            passed_count += int(m.group(1))

    # 3. Python unittest: "Ran N tests in ...s" + "OK [(skipped=S)]" or "FAILED (failures=F, errors=E, skipped=S)"
    m_ran = re.search(r"Ran\s+(\d+)\s+tests?\s+in\s+[0-9.]+s", log_text)
    if m_ran:
        summary_parsed = True
        ran_total = int(m_ran.group(1))
        f_u = 0
        sk_u = 0
        m_fail = re.search(r"(?m)^FAILED\s*\(([^)]*)\)", log_text)
        m_ok = re.search(r"(?m)^OK(?:\s*\(([^)]*)\))?\s*$", log_text)
        detail_blob = m_fail.group(1) if m_fail else ((m_ok.group(1) or "") if m_ok else "")
        if m_fail and not detail_blob:
            f_u = 1
        for k_m in re.finditer(r"(failures|errors|skipped)\s*=\s*(\d+)", detail_blob):
            key_name, k_val = k_m.group(1), int(k_m.group(2))
            if key_name in ("failures", "errors"):
                f_u += k_val
            elif key_name == "skipped":
                sk_u += k_val
        if m_fail and f_u == 0:
            f_u = 1
        failed_count += f_u
        skipped_count += sk_u
        passed_count += max(0, ran_total - f_u - sk_u)

    # 4. pytest summary line (e.g. "=== 5 passed, 1 skipped in 4.12s ===" or "3 failed, 2 passed in 1.0s")
    if not summary_parsed:
        for m_py in re.finditer(r"(?m)^=+\s*(.+?)\s+in\s+[0-9.]+s\s*=+\s*$", log_text):
            blob = m_py.group(1)
            got_any = False
            for c_m in re.finditer(r"(\d+)\s+(passed|failed|error|errors|skipped)\b", blob):
                got_any = True
                n_val, kind_tok = int(c_m.group(1)), c_m.group(2)
                if kind_tok == "passed":
                    passed_count += n_val
                elif kind_tok in ("failed", "error", "errors"):
                    failed_count += n_val
                elif kind_tok == "skipped":
                    skipped_count += n_val
            if got_any:
                summary_parsed = True

    # 5. Structured `[ASSERT PASS]` / `[ASSERT FAIL]` lines
    assert_passes = len(re.findall(r"\[ASSERT PASS\]", log_text))
    assert_fails = len(re.findall(r"\[ASSERT FAIL\]", log_text))
    if assert_passes or assert_fails:
        if not summary_parsed:
            passed_count += assert_passes
        failed_count += assert_fails
        summary_parsed = True

    if re.search(r"(?m)^\s*SKIPPED\b", log_text) and passed_count == 0 and failed_count == 0 and skipped_count == 0:
        skipped_count = 1
        summary_parsed = True

    return {
        "has_log": True,
        "summary_parsed": summary_parsed,
        "passed_count": passed_count,
        "failed_count": failed_count,
        "skipped_count": skipped_count,
        "has_hard_failure": bool(failure_markers) or failed_count > 0,
        "is_dry_run": is_dry_run,
        "is_simulated": is_simulated,
        "failure_markers": failure_markers,
    }


def _read_session_log_fail_closed(
    session_log: Optional[str],
    session_log_path: Optional[Union[str, Path]],
) -> Tuple[Optional[str], Optional[str], Optional[str]]:
    """Return `(log_text, log_sha256, error_reason)` reading `session_log_path` via `O_NOFOLLOW` when given."""
    if session_log_path is not None:
        p = Path(session_log_path)
        try:
            st = os.lstat(p)
        except FileNotFoundError:
            return None, None, f"missing session execution log file: {p}"
        except OSError as exc:
            return None, None, f"cannot stat session execution log file '{p}': {exc}"
        if stat.S_ISLNK(st.st_mode):
            return None, None, f"refusing symlinked session execution log file: {p}"
        if not stat.S_ISREG(st.st_mode):
            return None, None, f"session execution log path is not a regular file: {p}"
        open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
        try:
            fd = os.open(os.fspath(p), open_flags)
            with os.fdopen(fd, "rb") as fh:
                raw_bytes = fh.read(_MAX_CLI_JSON_BYTES + 1)
        except OSError as exc:
            return None, None, f"unreadable session execution log file '{p}': {exc}"
        if len(raw_bytes) > _MAX_CLI_JSON_BYTES:
            return None, None, f"session execution log file '{p}' exceeds 4 MiB cap"
        text = raw_bytes.decode("utf-8", errors="replace")
        if not text.strip():
            return None, None, f"session execution log file is empty: {p}"
        return text, hashlib.sha256(raw_bytes).hexdigest(), None

    if session_log is not None:
        if not isinstance(session_log, str) or not session_log.strip():
            return None, None, "session_log is empty or whitespace-only"
        raw_bytes = session_log.encode("utf-8")
        return session_log, hashlib.sha256(raw_bytes).hexdigest(), None

    return None, None, None


def derive_live_session_receipt(
    *,
    slug: str,
    session_id: str,
    exit_code: Optional[int],
    artifacts: Optional[Dict[str, Union[str, Path]]] = None,
    probed_at_ms: Optional[int] = None,
    session_log: Optional[str] = None,
    session_log_path: Optional[Union[str, Path]] = None,
    require_session_log: bool = True,
    assertions: Optional[Any] = None,
    passed_tests: Optional[int] = None,
    failed_tests: Optional[int] = None,
    skipped_tests: int = 0,
    dry_run: bool = False,
    skipped: bool = False,
    simulated: bool = False,
    executed: bool = True,
    expected_artifact_hashes: Optional[Dict[str, str]] = None,
    kind: str = "app_automate",
    build_id: Optional[str] = None,
    simulator_udid: Optional[str] = None,
    device_udid: Optional[str] = None,
    device_serial: Optional[str] = None,
    peripheral_inventory: Optional[Dict[str, Any]] = None,
    web_probe: Optional[Dict[str, Any]] = None,
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
) -> Dict[str, Any]:
    """Derive an Appium / BrowserStack / connected-device receipt strictly from actual execution outcomes (`AGENTS.md` Rule 3).

    Status is always one of `("passed", "failed", "unverified", "dry_run", "skipped")`:
    - NEVER emits `"status": "VERIFIED"` or `"passed": True` for dry-run, skipped, simulated,
      unexecuted, missing-log, unverified-artifact, or partially failing sessions.
    """
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    cleaned_session = str(session_id).strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be a non-empty token without whitespace or control characters")

    resolved_ts = probed_at_ms if probed_at_ms is not None else 0
    if probed_at_ms is not None and (isinstance(probed_at_ms, bool) or not isinstance(probed_at_ms, int) or probed_at_ms < 0):
        raise ValueError("probed_at_ms must be a non-negative integer")

    hard_failures: List[str] = []
    unverified_reasons: List[str] = []

    dev = active_fleet.get(slug)
    if dev is None:
        hard_failures.append(f"unknown device slug '{slug}'")
        platform = "unknown"
        os_family = None
        os_ver = None
    else:
        platform = dev.platform
        os_family = "iOS" if dev.platform == "ios" else "Android"
        os_ver = dev.browserstack_os_version or dev.os_version
        if not is_supported_ios_deployment_profile(dev):
            hard_failures.append(
                f"iOS target '{slug}' ({os_ver}) is below IPHONEOS_DEPLOYMENT_TARGET {MIN_IOS_DEPLOYMENT_MAJOR}.0"
            )

    if cleaned_session.lower() in _PLACEHOLDER_SESSION_IDS:
        unverified_reasons.append(f"placeholder session_id '{cleaned_session}' cannot be verified")

    log_text, log_sha256, log_err = _read_session_log_fail_closed(session_log, session_log_path)
    if log_err is not None:
        unverified_reasons.append(log_err)
    elif require_session_log and log_text is None:
        unverified_reasons.append("missing required session execution log")

    parsed_log = parse_live_session_execution_log(log_text or "")
    if parsed_log["has_hard_failure"]:
        markers = ", ".join(parsed_log["failure_markers"]) or f"failed_count={parsed_log['failed_count']}"
        hard_failures.append(f"session log reported test/assertion failures ({markers})")

    assert_passed = 0
    assert_failed = 0
    if assertions is not None:
        assert_passed, assert_failed, assert_reasons = _evaluate_assertion_outcomes(assertions)
        if assert_failed > 0:
            hard_failures.extend(assert_reasons)
        elif assert_passed == 0:
            unverified_reasons.extend(assert_reasons)

    if exit_code is not None:
        if isinstance(exit_code, bool) or not isinstance(exit_code, int):
            hard_failures.append(f"invalid exit_code={exit_code!r}")
        elif exit_code != 0:
            hard_failures.append(f"command exit_code={exit_code} (require 0)")
    else:
        unverified_reasons.append("missing command exit_code (session not executed)")

    eff_failed = 0
    if failed_tests is not None:
        if isinstance(failed_tests, bool) or not isinstance(failed_tests, int) or failed_tests < 0:
            hard_failures.append(f"invalid failed_tests={failed_tests!r}")
        else:
            eff_failed = max(eff_failed, failed_tests)
    eff_failed = max(eff_failed, parsed_log["failed_count"], assert_failed)
    if eff_failed > 0:
        hard_failures.append(f"failed_tests={eff_failed} (require 0)")

    if isinstance(skipped_tests, bool) or not isinstance(skipped_tests, int) or skipped_tests < 0:
        hard_failures.append(f"invalid skipped_tests={skipped_tests!r}")
        eff_skipped = 0
    else:
        eff_skipped = max(skipped_tests, parsed_log["skipped_count"])

    if passed_tests is not None:
        if isinstance(passed_tests, bool) or not isinstance(passed_tests, int) or passed_tests < 0:
            hard_failures.append(f"invalid passed_tests={passed_tests!r}")
            eff_passed = 0
        else:
            eff_passed = passed_tests
    elif assertions is not None and parsed_log["summary_parsed"]:
        eff_passed = min(assert_passed, parsed_log["passed_count"]) if parsed_log["passed_count"] > 0 else 0
    elif assertions is not None:
        eff_passed = assert_passed
    else:
        eff_passed = parsed_log["passed_count"]

    if require_session_log and log_text is not None and not parsed_log["summary_parsed"] and assertions is None:
        unverified_reasons.append("session execution log contains no parseable test/assertion summary")

    measured_artifacts: Dict[str, Dict[str, Any]] = {}
    if not isinstance(artifacts, dict) or not artifacts:
        unverified_reasons.append("artifacts mapping is empty; verified SHA-256 digests are required")
    else:
        for key, raw_path in sorted(artifacts.items()):
            if raw_path is None or str(raw_path).strip() == "":
                unverified_reasons.append(f"artifact '{key}' path is empty")
                continue
            try:
                measured_artifacts[key] = compute_artifact_sha256(raw_path)
            except (OSError, ValueError) as exc:
                hard_failures.append(f"artifact '{key}' SHA-256 verification failed: {exc}")

    if expected_artifact_hashes:
        for exp_k, exp_v in sorted(expected_artifact_hashes.items()):
            norm_exp = _is_valid_sha256_digest(exp_v)
            if norm_exp is None:
                hard_failures.append(f"invalid expected SHA-256 for '{exp_k}': {exp_v!r}")
            elif exp_k not in measured_artifacts:
                unverified_reasons.append(f"missing expected artifact '{exp_k}' for SHA-256 comparison")
            elif measured_artifacts[exp_k]["sha256"] != norm_exp:
                hard_failures.append(
                    f"artifact '{exp_k}' SHA-256 {measured_artifacts[exp_k]['sha256']} != expected {norm_exp}"
                )

    if kind == "app_automate" and dev is not None:
        if dev.platform == "android":
            for req_key in ("apk", "android_test_apk"):
                if req_key not in measured_artifacts:
                    unverified_reasons.append(f"Android app_automate receipt missing measured '{req_key}' SHA-256")
        elif dev.platform == "ios":
            if "ipa" not in measured_artifacts and "xcframework" not in measured_artifacts:
                unverified_reasons.append("iOS app_automate receipt requires measured 'ipa' and/or 'xcframework' SHA-256")

    is_dry = bool(dry_run or parsed_log["is_dry_run"])
    is_sim = bool(simulated or parsed_log["is_simulated"])
    is_skip = bool(skipped or eff_skipped > 0)

    if eff_passed <= 0:
        unverified_reasons.append(f"passed_tests={eff_passed} (require > 0 verified assertions/tests)")
    if resolved_ts <= 0:
        unverified_reasons.append("probed_at_ms must be > 0 for verified live execution")

    if hard_failures:
        derived_status = "failed"
        reasons = hard_failures + unverified_reasons
    elif is_dry:
        derived_status = "dry_run"
        reasons = ["session ran in dry_run mode without live device execution"] + unverified_reasons
    elif is_skip:
        derived_status = "skipped"
        reasons = [f"session or test assertions skipped (skipped_tests={eff_skipped})"] + unverified_reasons
    elif not executed or is_sim or unverified_reasons:
        derived_status = "unverified"
        extra = []
        if not executed:
            extra.append("session was not executed")
        if is_sim:
            extra.append("simulated session cannot claim live device verification")
        reasons = extra + unverified_reasons
    else:
        derived_status = "passed"
        reasons = []

    is_verified = derived_status == "passed"
    primary_sha = None
    for candidate_key in ("apk", "ipa", "xcframework", "android_test_apk"):
        if candidate_key in measured_artifacts:
            primary_sha = measured_artifacts[candidate_key]["sha256"]
            break
    if primary_sha is None and measured_artifacts:
        primary_sha = next(iter(measured_artifacts.values()))["sha256"]

    receipt: Dict[str, Any] = {
        "slug": slug,
        "session_id": cleaned_session,
        "build_id": build_id,
        "kind": kind,
        "pillar": "app_automate" if kind == "app_automate" else "web_automate",
        "os": os_family,
        "os_version": os_ver,
        "platform": platform,
        "status": derived_status,
        "verified": is_verified,
        "all_assertions_passed": is_verified,
        "dry_run": is_dry,
        "simulated": is_sim,
        "executed": bool(executed and not is_dry and exit_code is not None),
        "session_log_present": log_text is not None,
        "session_log_sha256": log_sha256,
        "exit_code": exit_code,
        "build_status": derived_status,
        "passed_tests": eff_passed if is_verified else 0,
        "observed_passed_tests": eff_passed,
        "failed_tests": eff_failed,
        "skipped_tests": eff_skipped,
        "probed_at_ms": resolved_ts,
        "artifact_sha256": primary_sha,
        "artifacts": measured_artifacts,
        "failure_reasons": reasons,
    }
    if peripheral_inventory is not None:
        receipt["peripheral_inventory"] = peripheral_inventory
    if web_probe is not None:
        receipt["web_probe"] = web_probe
    if simulator_udid is not None:
        receipt["simulator_udid"] = simulator_udid
    if device_udid is not None:
        receipt["device_udid"] = device_udid
    if device_serial is not None:
        receipt["device_serial"] = device_serial
    return receipt


def _is_valid_identity_token(raw: Any) -> Optional[str]:
    """Return stripped non-empty non-placeholder identity token without control chars, or None."""
    if not isinstance(raw, str):
        return None
    cleaned = raw.strip()
    if not cleaned or any(ord(ch) < 0x20 for ch in cleaned):
        return None
    if cleaned.lower() in _PLACEHOLDER_SESSION_IDS:
        return None
    return cleaned


def build_artifact_bound_browserstack_receipt(
    *,
    slug: str,
    session_id: str,
    exit_code: int,
    build_status: str,
    passed_tests: int,
    failed_tests: int,
    artifacts: Dict[str, Union[str, Path]],
    probed_at_ms: int,
    kind: str = "app_automate",
    build_id: Optional[str] = None,
    simulator_udid: Optional[str] = None,
    device_udid: Optional[str] = None,
    device_serial: Optional[str] = None,
    peripheral_inventory: Optional[Dict[str, Any]] = None,
    web_probe: Optional[Dict[str, Any]] = None,
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
    skipped_tests: int = 0,
    dry_run: bool = False,
    skipped: bool = False,
    simulated: bool = False,
    executed: bool = True,
    assertions: Optional[Any] = None,
    session_log: Optional[str] = None,
    session_log_path: Optional[Union[str, Path]] = None,
    require_session_log: bool = False,
    expected_artifact_hashes: Optional[Dict[str, str]] = None,
) -> Dict[str, Any]:
    """Construct an honest BrowserStack / device test receipt bound to actual command/build outcomes and SHA-256 digests.

    Enforces `AGENTS.md` Rule 3: NEVER emits `"status": "VERIFIED"`, `"status": "passed"`, or `"verified": True` unless:
    1. `exit_code == 0`, `build_status.strip().lower() == "passed"`, and session was neither `dry_run`, `skipped`, `simulated`, nor `unexecuted`,
    2. `passed_tests > 0`, `failed_tests == 0`, `skipped_tests == 0`, and all assertions / required logs passed,
    3. Target device exists and satisfies `iOS >= 17.0` on iOS, and
    4. Every required artifact (`.apk` + `android_test_apk` on Android; `ipa` and/or `xcframework` on iOS)
       exists and measures a valid 64-hex SHA-256 digest matching any `expected_artifact_hashes`.
    """
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    cleaned_session = str(session_id).strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be a non-empty token without whitespace or control characters")
    if isinstance(probed_at_ms, bool) or not isinstance(probed_at_ms, int) or probed_at_ms <= 0:
        raise ValueError("probed_at_ms must be a positive integer (> 0)")

    failure_reasons: List[str] = []
    hard_failed = False
    dev = active_fleet.get(slug)
    if dev is None:
        failure_reasons.append(f"unknown device slug '{slug}'")
        hard_failed = True
        platform = "unknown"
        os_family = None
        os_ver = None
    else:
        platform = dev.platform
        os_family = "iOS" if dev.platform == "ios" else "Android"
        os_ver = dev.browserstack_os_version or dev.os_version
        if not is_supported_ios_deployment_profile(dev):
            failure_reasons.append(
                f"iOS target '{slug}' ({os_ver}) is below IPHONEOS_DEPLOYMENT_TARGET {MIN_IOS_DEPLOYMENT_MAJOR}.0"
            )
            hard_failed = True

    if cleaned_session.lower() in _PLACEHOLDER_SESSION_IDS:
        failure_reasons.append(f"placeholder session_id '{cleaned_session}' cannot be marked passed")

    if isinstance(exit_code, bool) or not isinstance(exit_code, int) or exit_code != 0:
        failure_reasons.append(f"command exit_code={exit_code!r} (require exit_code == 0)")
        hard_failed = True

    norm_build_status = str(build_status).strip().lower()
    if norm_build_status == "dry-run":
        norm_build_status = "dry_run"
    if norm_build_status != "passed":
        failure_reasons.append(f"BrowserStack build_status={build_status!r} (require 'passed')")
        if norm_build_status in ("failed", "error", "timed_out", "timeout", "verified"):
            hard_failed = True

    if isinstance(passed_tests, bool) or not isinstance(passed_tests, int) or passed_tests <= 0:
        failure_reasons.append(f"passed_tests={passed_tests!r} (require > 0)")
        if norm_build_status == "passed":
            hard_failed = True
    if isinstance(failed_tests, bool) or not isinstance(failed_tests, int) or failed_tests != 0:
        failure_reasons.append(f"failed_tests={failed_tests!r} (require == 0)")
        hard_failed = True
    if isinstance(skipped_tests, bool) or not isinstance(skipped_tests, int) or skipped_tests < 0:
        failure_reasons.append(f"skipped_tests={skipped_tests!r} (require == 0)")
        hard_failed = True
    elif skipped_tests > 0:
        failure_reasons.append(f"skipped_tests={skipped_tests} (partial or skipped runs cannot be marked passed)")

    log_text, log_sha256, log_err = _read_session_log_fail_closed(session_log, session_log_path)
    if log_err is not None:
        failure_reasons.append(log_err)
    elif require_session_log and log_text is None:
        failure_reasons.append("missing required session execution log")
    parsed_log = parse_live_session_execution_log(log_text or "")
    if parsed_log["has_hard_failure"]:
        failure_reasons.append("session execution log reported test/assertion failures")
        hard_failed = True
    if require_session_log and log_text is not None and not parsed_log["summary_parsed"] and assertions is None:
        failure_reasons.append("session execution log contains no parseable test/assertion summary")

    if assertions is not None:
        a_passed, a_failed, a_reasons = _evaluate_assertion_outcomes(assertions)
        if a_failed > 0:
            failure_reasons.extend(a_reasons)
            hard_failed = True
        elif a_passed <= 0:
            failure_reasons.extend(a_reasons)

    if dry_run or parsed_log["is_dry_run"]:
        failure_reasons.append("dry_run session was not executed against a real target")
    if skipped or parsed_log["skipped_count"] > 0:
        failure_reasons.append("session reported skipped tests/execution")
    if simulated or parsed_log["is_simulated"]:
        failure_reasons.append("simulated session cannot claim live verification")
    if not executed:
        failure_reasons.append("session was not executed")

    measured_artifacts: Dict[str, Dict[str, Any]] = {}
    if not isinstance(artifacts, dict) or not artifacts:
        failure_reasons.append("artifacts mapping is empty; measured SHA-256 digests are required")
        if norm_build_status == "passed":
            hard_failed = True
    else:
        for key, raw_path in sorted(artifacts.items()):
            if raw_path is None or str(raw_path).strip() == "":
                failure_reasons.append(f"artifact '{key}' path is empty")
                hard_failed = True
                continue
            try:
                measured_artifacts[key] = compute_artifact_sha256(raw_path)
            except (OSError, ValueError) as exc:
                failure_reasons.append(f"artifact '{key}' SHA-256 measurement failed: {exc}")
                hard_failed = True

    if expected_artifact_hashes:
        for exp_k, exp_v in sorted(expected_artifact_hashes.items()):
            norm_exp = _is_valid_sha256_digest(exp_v)
            if norm_exp is None:
                failure_reasons.append(f"invalid expected SHA-256 for '{exp_k}': {exp_v!r}")
                hard_failed = True
            elif exp_k not in measured_artifacts:
                failure_reasons.append(f"missing expected artifact '{exp_k}'")
                hard_failed = True
            elif measured_artifacts[exp_k]["sha256"] != norm_exp:
                failure_reasons.append(
                    f"artifact '{exp_k}' SHA-256 {measured_artifacts[exp_k]['sha256']} != expected {norm_exp}"
                )
                hard_failed = True

    if kind == "app_automate" and dev is not None:
        if dev.platform == "android":
            for req_key in ("apk", "android_test_apk"):
                if req_key not in measured_artifacts:
                    failure_reasons.append(f"Android app_automate receipt missing measured '{req_key}' SHA-256")
                    if norm_build_status == "passed":
                        hard_failed = True
        elif dev.platform == "ios":
            if "ipa" not in measured_artifacts and "xcframework" not in measured_artifacts:
                failure_reasons.append("iOS app_automate receipt requires measured 'ipa' and/or 'xcframework' SHA-256")
                if norm_build_status == "passed":
                    hard_failed = True

    all_passed = len(failure_reasons) == 0
    if all_passed:
        derived_status = "passed"
    elif hard_failed:
        derived_status = "failed"
    elif dry_run or parsed_log["is_dry_run"] or norm_build_status == "dry_run":
        derived_status = "dry_run"
    elif skipped or skipped_tests > 0 or parsed_log["skipped_count"] > 0 or norm_build_status in ("skipped", "skip"):
        derived_status = "skipped"
    elif (
        not executed
        or simulated
        or parsed_log["is_simulated"]
        or log_err is not None
        or (require_session_log and (log_text is None or not parsed_log["summary_parsed"]))
        or norm_build_status in ("unverified", "simulated", "unexecuted", "not_run", "pending", "mock", "preview")
    ):
        derived_status = "unverified"
    else:
        derived_status = "failed"

    primary_sha = None
    for candidate_key in ("apk", "ipa", "xcframework", "android_test_apk"):
        if candidate_key in measured_artifacts:
            primary_sha = measured_artifacts[candidate_key]["sha256"]
            break
    if primary_sha is None and measured_artifacts:
        primary_sha = next(iter(measured_artifacts.values()))["sha256"]

    receipt: Dict[str, Any] = {
        "slug": slug,
        "session_id": cleaned_session,
        "build_id": build_id,
        "kind": kind,
        "pillar": "app_automate" if kind == "app_automate" else "web_automate",
        "os": os_family,
        "os_version": os_ver,
        "platform": platform,
        "status": derived_status,
        "verified": all_passed,
        "exit_code": exit_code,
        "build_status": build_status,
        "executed_tests": (passed_tests + failed_tests) if all_passed else 0,
        "passed_tests": passed_tests if all_passed else 0,
        "failed_tests": failed_tests,
        "skipped_tests": skipped_tests,
        "passed": passed_tests if all_passed else 0,
        "failed": failed_tests,
        "skipped": skipped_tests,
        "probed_at_ms": probed_at_ms,
        "artifact_sha256": primary_sha,
        "artifacts": measured_artifacts,
        "failure_reasons": failure_reasons,
    }
    if simulator_udid is not None:
        receipt["simulator_udid"] = simulator_udid
    if device_udid is not None:
        receipt["device_udid"] = device_udid
    if device_serial is not None:
        receipt["device_serial"] = device_serial
    if log_sha256 is not None:
        receipt["session_log_sha256"] = log_sha256
    if peripheral_inventory is not None:
        receipt["peripheral_inventory"] = peripheral_inventory
    if web_probe is not None:
        receipt["web_probe"] = web_probe
    if simulator_udid is not None:
        receipt["simulator_udid"] = simulator_udid
    if device_udid is not None:
        receipt["device_udid"] = device_udid
    if device_serial is not None:
        receipt["device_serial"] = device_serial
    return receipt


def _is_valid_identity_token(raw: Any) -> Optional[str]:
    """Return stripped non-empty non-placeholder identity token without control chars, or None."""
    if not isinstance(raw, str):
        return None
    cleaned = raw.strip()
    if not cleaned or any(ord(ch) < 0x20 for ch in cleaned):
        return None
    if cleaned.lower() in _PLACEHOLDER_SESSION_IDS:
        return None
    return cleaned


def _validate_receipt_execution_and_artifacts(
    rec: Dict[str, Any],
    *,
    kind: str,
    dev_platform: Optional[str],
    require_artifact_hashes: bool,
    expected_artifact_hashes: Optional[Dict[str, str]],
    require_release_grade_evidence: bool = False,
) -> Tuple[Optional[str], Dict[str, str]]:
    """Validate optional/required execution outcome counters, session identity, log SHA-256, and SHA-256 artifact digests fail-closed."""
    strict_evidence = bool(require_artifact_hashes or require_release_grade_evidence)
    if "exit_code" in rec and rec["exit_code"] is not None:
        ec = rec["exit_code"]
        if isinstance(ec, bool) or not isinstance(ec, int) or ec != 0:
            return (f"receipt reports non-zero command exit_code={ec!r} despite status='passed'", {})
    elif "exit_code" in rec and rec["exit_code"] is None:
        return ("receipt has null `exit_code` (unexecuted session cannot be marked passed)", {})
    if "build_status" in rec and rec["build_status"] is not None:
        bs_stat = str(rec["build_status"]).strip().lower()
        if bs_stat != "passed":
            return (f"receipt build_status '{rec['build_status']}' is not 'passed'", {})
    if rec.get("verified") is False:
        return ("receipt explicitly marks `verified: false`", {})
    if rec.get("all_assertions_passed") is False:
        return ("receipt explicitly marks `all_assertions_passed: false`", {})
    if rec.get("executed") is False:
        return ("receipt marks `executed: false` (unexecuted session)", {})
    if rec.get("session_log_present") is False or rec.get("log_missing") is True:
        return ("receipt reports missing session execution log", {})
    for non_live_flag in ("dry_run", "dryRun", "simulated", "unexecuted", "is_local_preview", "isLocalPreview"):
        if rec.get(non_live_flag) is True:
            return (f"receipt marks `{non_live_flag}: true` (non-live/unexecuted session cannot be marked passed)", {})
    for mode_key in ("execution_mode", "mode"):
        if mode_key in rec and rec[mode_key] is not None:
            mode_val = str(rec[mode_key]).strip().lower()
            if mode_val in _NON_EXECUTED_EXECUTION_MODES:
                return (f"receipt `{mode_key}={rec[mode_key]!r}` cannot claim passed verification", {})

    valid_identity_keys: List[str] = []
    for id_key in ("build_id", "simulator_udid", "device_udid", "device_serial"):
        if id_key in rec and rec[id_key] is not None:
            norm_id = _is_valid_identity_token(rec[id_key])
            if norm_id is None:
                return (f"receipt has invalid or placeholder `{id_key}`: {rec[id_key]!r}", {})
            valid_identity_keys.append(id_key)

    effective_log_sha256: Optional[str] = None
    if "session_log" in rec and rec["session_log"] is not None:
        if not isinstance(rec["session_log"], str) or not rec["session_log"].strip():
            return ("receipt `session_log` is empty or invalid", {})
        parsed_inline = parse_live_session_execution_log(rec["session_log"])
        if parsed_inline["has_hard_failure"] or parsed_inline["is_dry_run"] or parsed_inline["is_simulated"]:
            return ("receipt `session_log` contains failure, dry-run, or simulated markers", {})
        if parsed_inline["skipped_count"] > 0:
            return (f"receipt `session_log` reports skipped_count={parsed_inline['skipped_count']}", {})
        effective_log_sha256 = hashlib.sha256(rec["session_log"].encode("utf-8")).hexdigest()

    if "session_log_path" in rec and rec["session_log_path"] is not None:
        disk_log_text, disk_log_sha, disk_log_err = _read_session_log_fail_closed(None, rec["session_log_path"])
        if disk_log_err is not None or disk_log_text is None or disk_log_sha is None:
            return (f"receipt `session_log_path` failed verification: {disk_log_err or 'missing log'}", {})
        parsed_disk = parse_live_session_execution_log(disk_log_text)
        if parsed_disk["has_hard_failure"] or parsed_disk["is_dry_run"] or parsed_disk["is_simulated"]:
            return ("receipt `session_log_path` contains failure, dry-run, or simulated markers", {})
        if parsed_disk["skipped_count"] > 0:
            return (f"receipt `session_log_path` reports skipped_count={parsed_disk['skipped_count']}", {})
        effective_log_sha256 = disk_log_sha

    if "session_log_sha256" in rec and rec["session_log_sha256"] is not None:
        norm_log_sha = _is_valid_sha256_digest(rec["session_log_sha256"])
        if norm_log_sha is None:
            return (f"invalid `session_log_sha256`: {rec['session_log_sha256']!r}", {})
        if effective_log_sha256 is not None and effective_log_sha256 != norm_log_sha:
            return (
                f"`session_log_sha256` ({norm_log_sha}) mismatches measured execution log SHA-256 ({effective_log_sha256})",
                {},
            )
        effective_log_sha256 = norm_log_sha
    elif strict_evidence and "session_log_sha256" in rec and rec["session_log_sha256"] is None:
        return ("missing `session_log_sha256` (null) under strict release receipt validation", {})

    if effective_log_sha256 is None and isinstance(rec.get("suite_evidence"), dict) and rec["suite_evidence"]:
        suite_log_shas: List[str] = []
        for s_name, s_obj in sorted(rec["suite_evidence"].items()):
            if not isinstance(s_obj, dict):
                return (f"receipt `suite_evidence.{s_name}` must be a JSON object", {})
            s_log_sha = _is_valid_sha256_digest(s_obj.get("session_log_sha256"))
            if s_log_sha is None:
                return (f"receipt `suite_evidence.{s_name}` missing valid 64-hex `session_log_sha256`", {})
            suite_log_shas.append(f"{s_name}:{s_log_sha}")
            for id_key in ("build_id", "simulator_udid", "device_udid", "device_serial"):
                if id_key in s_obj and s_obj[id_key] is not None and _is_valid_identity_token(s_obj[id_key]) is not None:
                    if id_key not in valid_identity_keys:
                        valid_identity_keys.append(id_key)
        if suite_log_shas:
            effective_log_sha256 = hashlib.sha256("\n".join(suite_log_shas).encode("utf-8")).hexdigest()

    for assert_key in ("assertions", "assertion_outcomes"):
        if assert_key in rec and rec[assert_key] is not None:
            a_p, a_f, a_reasons = _evaluate_assertion_outcomes(rec[assert_key])
            if a_f > 0 or a_p <= 0:
                return (f"receipt `{assert_key}` failed validation: {'; '.join(a_reasons) or '0 passed'}", {})
    if isinstance(rec.get("failure_reasons"), list) and len(rec["failure_reasons"]) > 0:
        return (f"receipt carries non-empty failure_reasons: {rec['failure_reasons'][0]}", {})

    summary_sources: List[Dict[str, Any]] = [rec]
    if isinstance(rec.get("build_summary"), dict):
        summary_sources.append(rec["build_summary"])
    positive_test_counts_seen = 0
    for src in summary_sources:
        for fail_key in ("failed", "failed_tests", "failures", "errors", "skipped", "skipped_tests"):
            if fail_key in src and src[fail_key] is not None:
                f_int = _as_nonneg_int(src[fail_key])
                if f_int is None or f_int > 0:
                    return (f"receipt reports `{fail_key}={src[fail_key]!r}` (require 0 failures/skips)", {})
        for pass_key in ("passed", "passed_tests", "executed_tests"):
            if pass_key in src and src[pass_key] is not None:
                v = src[pass_key]
                if not (not isinstance(v, bool) and isinstance(v, int) and v > 0):
                    return (
                        f"receipt reports `{pass_key}={v!r}` (require strict integer > 0 executed/passed tests; boolean rejected)",
                        {},
                    )
                positive_test_counts_seen += 1

    if strict_evidence and (kind in ("app_automate", "mobile_web") or require_release_grade_evidence):
        if positive_test_counts_seen == 0:
            return (
                "strict release receipt requires measured positive integer test count (`passed` / `passed_tests` / `executed_tests` > 0)",
                {},
            )
        if not valid_identity_keys:
            return (
                "strict release receipt requires non-empty target/build identity (`build_id`, `simulator_udid`, `device_udid`, or `device_serial`)",
                {},
            )
        if effective_log_sha256 is None:
            return (
                "strict release receipt requires valid 64-hex `session_log_sha256` of a non-empty execution log",
                {},
            )

    normalized_hashes: Dict[str, str] = {}
    if "artifact_sha256" in rec and rec["artifact_sha256"] is not None:
        norm_top = _is_valid_sha256_digest(rec["artifact_sha256"])
        if norm_top is None:
            return (f"invalid 64-hex SHA-256 digest in `artifact_sha256`: {rec['artifact_sha256']!r}", {})
        normalized_hashes["artifact_sha256"] = norm_top
    elif require_artifact_hashes and "artifact_sha256" in rec and rec["artifact_sha256"] is None:
        return ("missing `artifact_sha256` (null) under strict artifact-hash enforcement", {})

    if "artifacts" in rec and rec["artifacts"] is not None:
        arts = rec["artifacts"]
        if not isinstance(arts, dict) or not arts:
            return ("`artifacts` field must be a non-empty JSON object of SHA-256 digests", {})
        for art_key, art_val in arts.items():
            raw_sha = art_val.get("sha256") if isinstance(art_val, dict) else art_val
            norm_sha = _is_valid_sha256_digest(raw_sha)
            if norm_sha is None:
                return (f"artifact '{art_key}' has missing or invalid 64-hex SHA-256 digest: {raw_sha!r}", {})
            if isinstance(art_val, dict) and "size_bytes" in art_val:
                sz = _as_nonneg_int(art_val.get("size_bytes"))
                if sz is None or sz <= 0:
                    return (f"artifact '{art_key}' must have `size_bytes > 0`", {})
            normalized_hashes[str(art_key)] = norm_sha

    if strict_evidence and kind == "app_automate":
        if not normalized_hashes:
            return ("app_automate receipt missing measured artifact SHA-256 digests (`artifacts` / `artifact_sha256`)", {})
        if dev_platform == "android":
            if "artifacts" in rec and isinstance(rec.get("artifacts"), dict):
                for req_k in ("apk", "android_test_apk"):
                    if req_k not in normalized_hashes:
                        return (f"Android app_automate receipt missing required '{req_k}' SHA-256 digest", {})
        elif dev_platform == "ios":
            if "artifacts" in rec and isinstance(rec.get("artifacts"), dict):
                if require_release_grade_evidence:
                    for req_k in ("ipa", "xcframework"):
                        if req_k not in normalized_hashes:
                            return (f"iOS release app_automate receipt missing required '{req_k}' SHA-256 digest", {})
                elif "ipa" not in normalized_hashes and "xcframework" not in normalized_hashes:
                    return ("iOS app_automate receipt requires 'ipa' and/or 'xcframework' SHA-256 digest", {})

    if expected_artifact_hashes:
        for exp_key, exp_raw in expected_artifact_hashes.items():
            exp_norm = _is_valid_sha256_digest(exp_raw)
            if exp_norm is None:
                return (f"invalid expected SHA-256 configured for '{exp_key}': {exp_raw!r}", {})
            if exp_key in normalized_hashes and normalized_hashes[exp_key] != exp_norm:
                return (
                    f"artifact '{exp_key}' SHA-256 mismatch: receipt has {normalized_hashes[exp_key]}, expected {exp_norm}",
                    {},
                )
            if strict_evidence and kind == "app_automate" and exp_key not in normalized_hashes:
                if (dev_platform == "android" and exp_key in ("apk", "android_test_apk")) or (
                    dev_platform == "ios" and exp_key in ("ipa", "xcframework")
                ):
                    return (f"receipt missing expected '{exp_key}' SHA-256 digest", {})

    return (None, normalized_hashes)


def ingest_browserstack_receipts(
    fleet: Dict[str, MobileDeviceProfile],
    receipts: Sequence[Dict[str, Any]],
    *,
    require_artifact_hashes: bool = False,
    expected_artifact_hashes: Optional[Dict[str, str]] = None,
    require_release_grade_evidence: bool = False,
) -> Dict[str, Any]:
    """Validate and merge BrowserStack (and local/container Linux) receipts fail-closed."""
    accepted_slugs: List[str] = []
    rejections: List[Dict[str, str]] = []
    accepted_pillars: Dict[str, int] = {}
    accepted_oses: Dict[str, int] = {}
    verified_artifact_hashes: Dict[str, Dict[str, str]] = {}

    def reject(rec: Dict[str, Any], reason: str) -> None:
        rejections.append(
            {
                "slug": str(rec.get("slug", "")),
                "session_id": str(rec.get("session_id", "")),
                "reason": reason,
            }
        )

    for rec in receipts:
        if not isinstance(rec, dict):
            rejections.append({"slug": "", "session_id": "", "reason": "receipt entry must be a JSON object"})
            continue
        slug = str(rec.get("slug", ""))
        session_raw = str(rec.get("session_id", ""))
        session_trimmed = session_raw.strip()
        if not session_trimmed or any(ch.isspace() or ord(ch) < 0x20 for ch in session_trimmed):
            reject(rec, "missing or malformed BrowserStack session_id")
            continue
        if session_trimmed.lower() in _PLACEHOLDER_SESSION_IDS:
            reject(rec, f"placeholder/non-executed BrowserStack session_id '{session_trimmed}' refused")
            continue
        status = str(rec.get("status", "")).strip().lower()
        if status != "passed":
            reject(rec, f"session status '{rec.get('status', '')}' is not 'passed'")
            continue
        rec_ts = rec.get("probed_at_ms")
        if rec_ts is not None:
            ts_int = _as_nonneg_int(rec_ts)
            if ts_int is None or ts_int == 0:
                reject(rec, "probed_at_ms must be > 0 (never 0)")
                continue

        norm_os: Optional[str] = None
        if rec.get("os") is not None:
            norm_os = _normalize_receipt_os(str(rec.get("os")))
            if norm_os is None:
                reject(rec, f"unsupported receipt os '{rec.get('os')}'")
                continue
            if norm_os == "Linux (local/container)":
                err = _validate_linux_local_provenance(rec)
                if err:
                    reject(rec, err)
                    continue

        kind = str(rec.get("kind", "")).strip()
        raw_pillar = rec.get("pillar")

        if kind == "mobile_web":
            if raw_pillar is not None and str(raw_pillar).strip() not in ("web_automate", "mobile_web"):
                reject(rec, f"receipt pillar '{raw_pillar}' does not match kind '{kind}'")
                continue
            dev = fleet.get(slug)
            if dev is None:
                reject(rec, f"unknown mobile device slug '{slug}'")
                continue
            expected_os = "iOS" if dev.platform == "ios" else "Android"
            if norm_os is not None and norm_os != expected_os:
                reject(rec, f"receipt os '{norm_os}' mismatches device platform '{dev.platform}' ({expected_os})")
                continue
            if dev.platform == "ios":
                if not is_supported_ios_deployment_profile(dev):
                    reject(rec, f"iOS device '{slug}' ({dev.os_version}) is below minimum iOS {MIN_IOS_DEPLOYMENT_MAJOR}.0 target")
                    continue
                if rec.get("os_version") is not None:
                    rec_ios_major = parse_ios_major_version(str(rec.get("os_version")))
                    if rec_ios_major is None or rec_ios_major < MIN_IOS_DEPLOYMENT_MAJOR:
                        reject(rec, f"iOS receipt os_version '{rec.get('os_version')}' is below minimum iOS {MIN_IOS_DEPLOYMENT_MAJOR}.0")
                        continue
            exec_err, art_hashes = _validate_receipt_execution_and_artifacts(
                rec,
                kind=kind,
                dev_platform=dev.platform,
                require_artifact_hashes=require_artifact_hashes,
                expected_artifact_hashes=expected_artifact_hashes,
                require_release_grade_evidence=require_release_grade_evidence,
            )
            if exec_err:
                reject(rec, exec_err)
                continue
            probe = rec.get("web_probe")
            if not isinstance(probe, dict):
                reject(rec, "mobile_web receipt missing `web_probe` payload")
                continue
            vp = probe.get("viewport") if isinstance(probe.get("viewport"), dict) else {}
            width = _as_nonneg_int(vp.get("width")) or 0
            height = _as_nonneg_int(vp.get("height")) or 0
            if width == 0 or height == 0:
                reject(rec, f"invalid 0-dimension viewport ({width}x{height})")
                continue
            h_ov = rec.get("horizontal_overflow")
            if h_ov is None:
                reject(rec, "missing required `horizontal_overflow` measurement (fail-closed)")
                continue
            if h_ov is not False:
                reject(rec, "horizontal overflow detected (`scrollWidth > innerWidth`)")
                continue
            if "horizontalOverflow" in probe and probe.get("horizontalOverflow") is not False:
                reject(rec, "web_probe.horizontalOverflow must be false")
                continue
            phi_ov = rec.get("phi_overlap_px")
            if phi_ov is None:
                reject(rec, "missing required `phi_overlap_px` measurement (fail-closed)")
                continue
            phi_int = _as_nonneg_int(phi_ov)
            if phi_int is None or phi_int > 0:
                reject(rec, f"Phi mascot overlapped caption/controls by {phi_ov} px")
                continue
            if "phiOverlapPx" in probe and _as_nonneg_int(probe.get("phiOverlapPx")) != 0:
                reject(rec, "web_probe.phiOverlapPx must be 0")
                continue
            ua_err = _validate_mobile_web_ua_platform(dev.platform, probe)
            if ua_err:
                reject(rec, ua_err)
                continue
            if "probed_at_ms" in probe:
                p_ts = _as_nonneg_int(probe.get("probed_at_ms"))
                if p_ts is None or p_ts == 0:
                    reject(rec, "web_probe.probed_at_ms must be > 0")
                    continue
            caps = probe.get("capabilities") if isinstance(probe.get("capabilities"), dict) else {}
            wasm_ok = caps.get("webassembly") is True
            audio_ok = caps.get("webaudio_pcm") is True
            passkeys_ok = caps.get("webauthn_passkeys") is True
            if not (wasm_ok and audio_ok and passkeys_ok):
                reject(rec, f"mandatory web substrate check failed (wasm={wasm_ok}, webaudio={audio_ok}, passkeys={passkeys_ok})")
                continue

            raw_vp_class = (
                vp.get("viewportClass")
                if vp.get("viewportClass") is not None
                else (
                    vp.get("viewport_class")
                    if vp.get("viewport_class") is not None
                    else (
                        probe.get("viewportClass")
                        if probe.get("viewportClass") is not None
                        else probe.get("viewport_class")
                    )
                )
            )
            if isinstance(raw_vp_class, str) and raw_vp_class.strip() in ("compact", "flagship", "foldable", "tablet"):
                vp_class = raw_vp_class.strip()
            elif width < 390:
                vp_class = "compact"
            elif width >= 700:
                vp_class = "tablet"
            else:
                vp_class = "flagship"
            raw_engine = (
                probe.get("browser_engine")
                if "browser_engine" in probe
                else (probe.get("browserEngine") if "browserEngine" in probe else caps.get("browser_engine"))
            )
            browser_engine = (
                raw_engine.strip()
                if isinstance(raw_engine, str) and raw_engine.strip() in ("blink_chrome", "webkit_safari")
                else "unmeasured"
            )
            raw_webgpu = caps.get("webgpu") if "webgpu" in caps else probe.get("webgpu")
            # Caller receipts keep `verified_live == False`; never promote `webgpu: True` to `"available"`.
            if raw_webgpu is False:
                webgpu_state = "unavailable"
            else:
                webgpu_state = "unmeasured"
            raw_audio = caps.get("webaudio_pcm") if "webaudio_pcm" in caps else probe.get("webaudio_pcm")
            webaudio_pcm = raw_audio if isinstance(raw_audio, bool) else None
            raw_speech = (
                caps.get("speech_synthesis")
                if "speech_synthesis" in caps
                else (probe.get("speech_synthesis") if "speech_synthesis" in probe else probe.get("speechSynthesis"))
            )
            speech_synthesis = raw_speech if isinstance(raw_speech, bool) else None
            raw_passkeys = caps.get("webauthn_passkeys") if "webauthn_passkeys" in caps else probe.get("webauthn_passkeys")
            webauthn_passkeys = raw_passkeys if isinstance(raw_passkeys, bool) else None
            raw_hz = (
                probe.get("refresh_rate_hz")
                if "refresh_rate_hz" in probe
                else (
                    probe.get("refreshRateHz")
                    if "refreshRateHz" in probe
                    else (vp.get("refresh_rate_hz") if "refresh_rate_hz" in vp else vp.get("refreshRateHz"))
                )
            )
            hz_int = _as_nonneg_int(raw_hz)
            refresh_rate_hz = hz_int if (hz_int is not None and hz_int > 0) else None
            dev.web = WebCompanionCapabilities(
                browser_engine=browser_engine,
                webgpu=webgpu_state,
                webaudio_pcm=webaudio_pcm,
                speech_synthesis=speech_synthesis,
                webauthn_passkeys=webauthn_passkeys,
                viewport_logical_px=(width, height),
                viewport_class=vp_class,
                refresh_rate_hz=refresh_rate_hz,
            )
            resolved_ts = rec_ts if rec_ts is not None else probe.get("probed_at_ms")
            if isinstance(resolved_ts, int) and not isinstance(resolved_ts, bool) and resolved_ts > 0:
                dev.probed_at_ms = resolved_ts
            # Record receipt provenance honestly without promoting unprobed `verified_live` (`AGENTS.md` Rule 3).
            dev.verified_live = False
            dev.ram_measured = False
            dev.measurement_source = f"receipt_ingested:browserstack_web:{session_trimmed}"
            if art_hashes:
                verified_artifact_hashes[session_trimmed] = art_hashes
            accepted_slugs.append(dev.slug)
            accepted_pillars["web_automate"] = accepted_pillars.get("web_automate", 0) + 1
            accepted_oses[expected_os] = accepted_oses.get(expected_os, 0) + 1

        elif kind == "app_automate":
            if raw_pillar is not None and str(raw_pillar).strip() != "app_automate":
                reject(rec, f"receipt pillar '{raw_pillar}' does not match kind '{kind}'")
                continue
            dev = fleet.get(slug)
            if dev is None:
                reject(rec, f"unknown mobile device slug '{slug}'")
                continue
            expected_os = "iOS" if dev.platform == "ios" else "Android"
            if norm_os is not None and norm_os != expected_os:
                reject(rec, f"receipt os '{norm_os}' mismatches device platform '{dev.platform}' ({expected_os})")
                continue
            if dev.platform == "ios":
                if not is_supported_ios_deployment_profile(dev):
                    reject(
                        rec,
                        f"iOS app_automate target '{slug}' ({dev.os_version}) is below IPHONEOS_DEPLOYMENT_TARGET {MIN_IOS_DEPLOYMENT_MAJOR}.0",
                    )
                    continue
                for raw_ios_ver in (rec.get("os_version"), (rec.get("peripheral_inventory") or {}).get("os_version") if isinstance(rec.get("peripheral_inventory"), dict) else None):
                    if raw_ios_ver is not None:
                        ios_major = parse_ios_major_version(str(raw_ios_ver))
                        if ios_major is None or ios_major < MIN_IOS_DEPLOYMENT_MAJOR:
                            reject(
                                rec,
                                f"iOS app_automate os_version '{raw_ios_ver}' is below IPHONEOS_DEPLOYMENT_TARGET {MIN_IOS_DEPLOYMENT_MAJOR}.0",
                            )
                            ios_major = -1
                            break
                else:
                    ios_major = MIN_IOS_DEPLOYMENT_MAJOR
                if ios_major == -1:
                    continue
            exec_err, art_hashes = _validate_receipt_execution_and_artifacts(
                rec,
                kind=kind,
                dev_platform=dev.platform,
                require_artifact_hashes=require_artifact_hashes,
                expected_artifact_hashes=expected_artifact_hashes,
                require_release_grade_evidence=require_release_grade_evidence,
            )
            if exec_err:
                reject(rec, exec_err)
                continue
            inv = rec.get("peripheral_inventory")
            if not isinstance(inv, dict):
                reject(rec, "app_automate receipt missing `peripheral_inventory`")
                continue
            if inv.get("airgap_verified") is not True:
                reject(rec, "`airgap_verified` was not true in `peripheral_inventory`")
                continue
            if inv.get("verified_live") is not True:
                reject(rec, "`verified_live` was not true in `peripheral_inventory`")
                continue
            if inv.get("platform") != dev.platform:
                reject(rec, f"`peripheral_inventory.platform` {inv.get('platform')!r} does not match expected '{dev.platform}'")
                continue
            probed_ts = _as_nonneg_int(inv.get("probed_at_ms"))
            if probed_ts is None or probed_ts == 0:
                reject(rec, "`probed_at_ms` must be > 0 in `peripheral_inventory`")
                continue
            rows = inv.get("interfaces")
            if not isinstance(rows, list):
                reject(rec, "`interfaces` array missing in `peripheral_inventory`")
                continue
            parsed_ifaces: Dict[str, str] = {}
            bad_iface_reason: Optional[str] = None
            for expected in ALL_PERIPHERAL_INTERFACES:
                found = next((r for r in rows if isinstance(r, dict) and r.get("interface") == expected), None)
                if found is None:
                    bad_iface_reason = f"incomplete 12-interface inventory: missing '{expected}'"
                    break
                avail = found.get("availability")
                if not isinstance(avail, str):
                    bad_iface_reason = f"missing availability on interface '{expected}'"
                    break
                if avail not in VALID_INTERFACE_AVAILABILITIES:
                    bad_iface_reason = f"invalid availability '{avail}' on interface '{expected}'"
                    break
                parsed_ifaces[expected] = avail
            if bad_iface_reason:
                reject(rec, bad_iface_reason)
                continue

            usb_sup = inv.get("usb_host_supported")
            usb_avail = parsed_ifaces.get("usb_host")
            if isinstance(usb_sup, bool):
                if usb_sup and usb_avail == "hardware_absent":
                    reject(
                        rec,
                        "contradictory app_automate receipt: `usb_host_supported: true` conflicts with `interfaces.usb_host: hardware_absent`",
                    )
                    continue
                if (not usb_sup) and usb_avail in ("available", "supported"):
                    reject(
                        rec,
                        f"contradictory app_automate receipt: `usb_host_supported: false` conflicts with `interfaces.usb_host: {usb_avail}`",
                    )
                    continue

            # Caller receipts remain `verified_live == False`: never promote caller `"available"` / `True` claims
            # into live hardware availability assumptions (`AGENTS.md` Rule 3).
            dev.interfaces = {
                iface: ("unmeasured" if avail in ("available", "supported") else avail)
                for iface, avail in parsed_ifaces.items()
            }
            if isinstance(inv.get("usb_host_supported"), bool) and not inv["usb_host_supported"]:
                dev.usb_host_supported = False
            if isinstance(inv.get("strongbox_or_secure_enclave"), bool) and not inv["strongbox_or_secure_enclave"]:
                dev.strongbox_or_secure_enclave = False
            if isinstance(inv.get("cameras"), dict):
                merged_cams = dict(inv["cameras"])
                if not dev.cameras.get("has_torch", False):
                    merged_cams["has_torch"] = False
                dev.cameras = merged_cams
            # Do NOT promote `verified_live`, `ram_measured`, or overwrite `ram_mib` from caller JSON (`AGENTS.md` Rule 3).
            dev.ram_measured = False
            dev.probed_at_ms = probed_ts
            dev.verified_live = False
            dev.measurement_source = f"receipt_ingested:browserstack_app:{session_trimmed}"
            if art_hashes:
                verified_artifact_hashes[session_trimmed] = art_hashes
            accepted_slugs.append(dev.slug)
            accepted_pillars["app_automate"] = accepted_pillars.get("app_automate", 0) + 1
            accepted_oses[expected_os] = accepted_oses.get(expected_os, 0) + 1

        elif kind in ("desktop_web", "accessibility", "percy", "load_test", "test_management"):
            if not slug.strip():
                reject(rec, f"{kind} receipt requires non-empty `slug`")
                continue
            if norm_os is None:
                reject(rec, f"{kind} receipt requires valid `os` (Windows, OS X, iOS, Android, or Linux (local/container))")
                continue
            exec_err, art_hashes = _validate_receipt_execution_and_artifacts(
                rec,
                kind=kind,
                dev_platform=None,
                require_artifact_hashes=False,
                expected_artifact_hashes=expected_artifact_hashes,
                require_release_grade_evidence=require_release_grade_evidence,
            )
            if exec_err:
                reject(rec, exec_err)
                continue
            metrics_obj = rec.get("metrics") if isinstance(rec.get("metrics"), dict) else None
            probe_obj = rec.get("web_probe") if isinstance(rec.get("web_probe"), dict) else None
            top_ts = _as_nonneg_int(rec_ts) if rec_ts is not None else None
            wp_ts: Optional[int] = None
            if probe_obj is not None and probe_obj.get("probed_at_ms") is not None:
                wp_ts = _as_nonneg_int(probe_obj.get("probed_at_ms"))
                if wp_ts is None or wp_ts <= 0:
                    reject(rec, f"{kind} receipt has non-positive `web_probe.probed_at_ms`")
                    continue
                if top_ts is not None and top_ts > 0 and wp_ts != top_ts:
                    reject(rec, f"{kind} receipt `web_probe.probed_at_ms` ({wp_ts}) mismatches top-level `probed_at_ms` ({top_ts})")
                    continue
            metrics_ts: Optional[int] = None
            if metrics_obj is not None and metrics_obj.get("probed_at_ms") is not None:
                metrics_ts = _as_nonneg_int(metrics_obj.get("probed_at_ms"))
                if metrics_ts is None or metrics_ts <= 0:
                    reject(rec, f"{kind} receipt has non-positive `metrics.probed_at_ms`")
                    continue
                if top_ts is not None and top_ts > 0 and metrics_ts != top_ts:
                    reject(rec, f"{kind} receipt `metrics.probed_at_ms` ({metrics_ts}) mismatches top-level `probed_at_ms` ({top_ts})")
                    continue
            if wp_ts is not None and metrics_ts is not None and wp_ts != metrics_ts:
                reject(rec, f"{kind} receipt `web_probe.probed_at_ms` ({wp_ts}) mismatches `metrics.probed_at_ms` ({metrics_ts})")
                continue
            ts_cand = top_ts if (top_ts is not None and top_ts > 0) else (wp_ts if wp_ts is not None else metrics_ts)
            if not isinstance(ts_cand, int) or ts_cand <= 0:
                reject(rec, f"{kind} receipt requires `probed_at_ms > 0`")
                continue

            pillar_name: Optional[str] = None
            err_msg: Optional[str] = None
            if kind == "desktop_web":
                if raw_pillar is not None and str(raw_pillar).strip() not in ("web_automate", "desktop_web"):
                    err_msg = f"receipt pillar '{raw_pillar}' does not match kind '{kind}'"
                elif norm_os not in ("Windows", "OS X", "Linux (local/container)"):
                    err_msg = f"desktop_web expects Windows, OS X, or Linux (local/container), got '{norm_os}'"
                elif rec.get("horizontal_overflow") is not False:
                    err_msg = "desktop_web requires `horizontal_overflow: false` (fail-closed)"
                elif _as_nonneg_int(rec.get("phi_overlap_px")) != 0:
                    err_msg = "desktop_web requires `phi_overlap_px: 0` (fail-closed)"
                else:
                    vp_source = probe_obj or metrics_obj
                    if not isinstance(vp_source, dict):
                        err_msg = "desktop_web receipt requires `web_probe` or `metrics`"
                    else:
                        vp = vp_source.get("viewport") if isinstance(vp_source.get("viewport"), dict) else {}
                        w = _as_nonneg_int(vp.get("width")) or 0
                        h = _as_nonneg_int(vp.get("height")) or 0
                        if w == 0 or h == 0:
                            err_msg = f"desktop_web invalid 0-dimension viewport ({w}x{h})"
                        elif probe_obj is not None and "horizontalOverflow" in probe_obj and probe_obj.get("horizontalOverflow") is not False:
                            err_msg = "web_probe.horizontalOverflow must be false"
                        elif probe_obj is not None and "phiOverlapPx" in probe_obj and _as_nonneg_int(probe_obj.get("phiOverlapPx")) != 0:
                            err_msg = "web_probe.phiOverlapPx must be 0"
                        elif probe_obj is not None and "capabilities" in probe_obj:
                            caps = probe_obj.get("capabilities")
                            wasm_ok = isinstance(caps, dict) and caps.get("webassembly") is True
                            audio_ok = isinstance(caps, dict) and caps.get("webaudio_pcm") is True
                            if not (wasm_ok and audio_ok):
                                err_msg = f"desktop_web capability check failed (wasm={wasm_ok}, webaudio={audio_ok})"
                    if err_msg is None:
                        pillar_name = "web_automate"

            elif kind == "accessibility":
                if raw_pillar is not None and str(raw_pillar).strip() != "accessibility":
                    err_msg = f"receipt pillar '{raw_pillar}' does not match kind '{kind}'"
                elif metrics_obj is None:
                    err_msg = "accessibility receipt missing `metrics`"
                elif metrics_obj.get("wcag_passed") is False:
                    err_msg = "accessibility `wcag_passed` was false"
                else:
                    crit = _as_nonneg_int(_first_non_none(metrics_obj, "critical_issues", "critical"))
                    ser = _as_nonneg_int(_first_non_none(metrics_obj, "serious_issues", "serious"))
                    if crit is None:
                        err_msg = "accessibility `metrics` missing `critical_issues`"
                    elif ser is None:
                        err_msg = "accessibility `metrics` missing `serious_issues`"
                    elif crit > 0 or ser > 0:
                        err_msg = f"accessibility scan failed (critical={crit}, serious={ser})"
                    else:
                        pillar_name = "accessibility"

            elif kind == "percy":
                if raw_pillar is not None and str(raw_pillar).strip() != "percy":
                    err_msg = f"receipt pillar '{raw_pillar}' does not match kind '{kind}'"
                elif metrics_obj is None:
                    err_msg = "percy receipt missing `metrics`"
                else:
                    snaps = _as_nonneg_int(_first_non_none(metrics_obj, "snapshots_count", "snapshots")) or 0
                    diffs = _as_nonneg_int(_first_non_none(metrics_obj, "diff_count", "unapproved_diffs"))
                    if snaps == 0:
                        err_msg = "percy receipt requires `snapshots_count > 0`"
                    elif diffs is None:
                        err_msg = "percy `metrics` missing `diff_count`"
                    elif diffs > 0 or metrics_obj.get("approved") is False:
                        err_msg = f"percy visual diff check failed (diff_count={diffs})"
                    else:
                        pillar_name = "percy"

            elif kind == "load_test":
                if raw_pillar is not None and str(raw_pillar).strip() != "load_test":
                    err_msg = f"receipt pillar '{raw_pillar}' does not match kind '{kind}'"
                elif metrics_obj is None:
                    err_msg = "load_test receipt missing `metrics`"
                else:
                    reqs = _as_nonneg_int(_first_non_none(metrics_obj, "requests_total", "requests")) or 0
                    err_rate = _first_non_none(metrics_obj, "error_rate_pct", "error_rate")
                    p95 = metrics_obj.get("p95_latency_ms")
                    if reqs == 0:
                        err_msg = "load_test receipt requires `requests_total > 0`"
                    elif isinstance(err_rate, bool) or not isinstance(err_rate, (int, float)) or not math.isfinite(float(err_rate)):
                        err_msg = "load_test `metrics` missing `error_rate_pct`"
                    elif not (0.0 <= float(err_rate) <= 5.0):
                        err_msg = f"load_test error_rate_pct {err_rate} exceeds 5.0% ceiling"
                    elif isinstance(p95, bool) or not isinstance(p95, (int, float)) or not math.isfinite(float(p95)) or float(p95) <= 0.0:
                        err_msg = "load_test receipt requires `p95_latency_ms > 0`"
                    else:
                        pillar_name = "load_test"

            elif kind == "test_management":
                if raw_pillar is not None and str(raw_pillar).strip() != "test_management":
                    err_msg = f"receipt pillar '{raw_pillar}' does not match kind '{kind}'"
                elif metrics_obj is None:
                    err_msg = "test_management receipt missing `metrics`"
                else:
                    run_id = str(metrics_obj.get("test_run_id") or "").strip()
                    has_case = (
                        (isinstance(metrics_obj.get("test_case_id"), str) and bool(metrics_obj["test_case_id"].strip()))
                        or (isinstance(metrics_obj.get("test_case_ids"), list) and len(metrics_obj["test_case_ids"]) > 0)
                        or ((_as_nonneg_int(metrics_obj.get("total_cases")) or 0) > 0)
                    )
                    failed_present = "failed_cases" in metrics_obj
                    failed_cases = _as_nonneg_int(metrics_obj.get("failed_cases")) if failed_present else 0
                    if not run_id:
                        err_msg = "test_management receipt requires non-empty `test_run_id`"
                    elif not has_case:
                        err_msg = "test_management receipt requires test_case_id / test_case_ids / total_cases > 0"
                    elif failed_present and failed_cases is None:
                        err_msg = "test_management receipt `failed_cases` must be a non-negative integer"
                    elif failed_cases is not None and failed_cases > 0:
                        err_msg = "test_management receipt reports `failed_cases > 0`"
                    else:
                        pillar_name = "test_management"

            if err_msg is not None or pillar_name is None:
                reject(rec, err_msg or "validation failed")
                continue
            if art_hashes:
                verified_artifact_hashes[session_trimmed] = art_hashes
            accepted_slugs.append(slug)
            accepted_pillars[pillar_name] = accepted_pillars.get(pillar_name, 0) + 1
            accepted_oses[norm_os] = accepted_oses.get(norm_os, 0) + 1

        else:
            reject(
                rec,
                f"unsupported receipt kind '{kind}' (expected 'mobile_web', 'app_automate', 'desktop_web', 'accessibility', 'percy', 'load_test', or 'test_management')",
            )

    return {
        "accepted_count": len(accepted_slugs),
        "rejected_count": len(rejections),
        "accepted_slugs": accepted_slugs,
        "rejections": rejections,
        "accepted_pillars": accepted_pillars,
        "accepted_oses": accepted_oses,
        "verified_artifact_hashes": verified_artifact_hashes,
    }


def _is_valid_hex(s: Any) -> Optional[int]:
    if not isinstance(s, str) or len(s) % 2 != 0:
        return None
    if not all(ch in "0123456789abcdefABCDEF" for ch in s):
        return None
    return len(s) // 2


def audit_mobile_app_spec(
    spec: Dict[str, Any],
    selected: Sequence[MobileDeviceProfile],
) -> Dict[str, Any]:
    """Audit a `MobileAppAuditSpec` dict across `selected` devices (1:1 parity with Rust)."""
    global_errors: List[str] = []
    app_id = str(spec.get("app_id", ""))
    if not app_id.strip():
        global_errors.append("`app_id` must not be empty")

    for rt in spec.get("router_tools", []) or []:
        if rt not in FUNCTIONGEMMA_ROUTER_TOOLS:
            global_errors.append(f"unknown FunctionGemma router tool '{rt}'")

    ui_nodes = spec.get("ui_nodes", []) or []
    for node in ui_nodes:
        kind = str(node.get("kind", ""))
        if kind not in DECLARATIVE_UI_WIDGETS:
            global_errors.append(f"unsupported declarative UiNode widget '{kind}'")
        if node.get("respects_phi_safe_area") is False:
            global_errors.append(
                f"UiNode '{kind}' sets `respects_phi_safe_area: false` (violates Phi Orb `overlap == 0` invariant)"
            )

    for act in spec.get("swl_actions", []) or []:
        if act not in DECLARATIVE_SWL_ACTIONS:
            global_errors.append(f"unsupported declarative SwlAction '{act}'")

    for sf in spec.get("solana_features", []) or []:
        if sf not in VALID_SOLANA_FEATURES:
            global_errors.append(f"unknown Solana Mobile feature '{sf}'")

    fallbacks = list(spec.get("fallbacks", []) or [])
    for fb in fallbacks:
        if fb not in VALID_FALLBACKS:
            global_errors.append(f"unknown fallback identifier '{fb}'")

    model_tier = spec.get("model_tier")
    if model_tier is not None and model_tier not in VALID_MODEL_TIERS:
        global_errors.append(f"unknown mobile model tier '{model_tier}'")

    grants = list(spec.get("grants", []) or [])
    for g in grants:
        iface = g.get("interface", "")
        if iface not in ALL_PERIPHERAL_INTERFACES:
            global_errors.append(f"grant references unknown PeripheralInterface '{iface}'")

    app_in_foreground = spec.get("app_in_foreground", True)
    required_interfaces: List[str] = []
    needs_barometer = False
    needs_torch = False
    cmd_spec_by_name = {s["cmd"]: s for s in PERIPHERAL_COMMANDS_SPEC}

    for idx, cmd_val in enumerate(spec.get("peripheral_commands", []) or []):
        if not isinstance(cmd_val, dict) or not isinstance(cmd_val.get("cmd"), str):
            global_errors.append(f"peripheral_commands[{idx}] missing string tag `cmd`")
            continue
        cmd_name = cmd_val["cmd"]
        cmd_spec = cmd_spec_by_name.get(cmd_name)
        if cmd_spec is None:
            global_errors.append(f"peripheral_commands[{idx}] unknown command '{cmd_name}'")
            continue
        iface = cmd_spec["interface"]
        if iface not in required_interfaces:
            required_interfaces.append(iface)

        if not app_in_foreground and iface in FOREGROUND_ONLY_INTERFACES:
            global_errors.append(
                f"command '{cmd_name}' (`{iface}`) is foreground-only and blocked when `app_in_foreground` is false"
            )

        matching_grant = next((g for g in grants if g.get("interface") == iface), None)
        if iface in SENSITIVE_INTERFACES:
            if matching_grant is None:
                global_errors.append(
                    f"command '{cmd_name}' missing explicit `PeripheralGrant` for sensitive interface `{iface}`"
                )
            elif matching_grant.get("user_confirmed") is not True:
                global_errors.append(
                    f"command '{cmd_name}' requires `user_confirmed: true` on sensitive interface `{iface}`"
                )

        if cmd_name == "trigger_haptic":
            pat = cmd_val.get("pattern")
            if not isinstance(pat, str):
                global_errors.append("trigger_haptic missing `pattern`")
            elif pat not in VALID_HAPTIC_PATTERNS:
                global_errors.append(f"trigger_haptic invalid pattern '{pat}'")
            intensity = cmd_val.get("intensity")
            if isinstance(intensity, (int, float)) and not isinstance(intensity, bool):
                if not (0.0 <= float(intensity) <= 1.0):
                    global_errors.append(f"trigger_haptic `intensity` {intensity} out of range 0.0..=1.0")
            dur = cmd_val.get("duration_ms")
            if isinstance(dur, int) and not isinstance(dur, bool):
                if not (1 <= dur <= 5000):
                    global_errors.append(f"trigger_haptic `duration_ms` {dur} out of range 1..=5000")
        elif cmd_name == "read_imu":
            if cmd_val.get("include_barometer") is True:
                needs_barometer = True
        elif cmd_name == "ble_scan":
            timeout_ms = cmd_val.get("timeout_ms", 0)
            if not isinstance(timeout_ms, int) or isinstance(timeout_ms, bool) or not (100 <= timeout_ms <= 15000):
                global_errors.append(f"ble_scan `timeout_ms` {timeout_ms} out of bounds 100..=15000")
            uuids = [u for u in (cmd_val.get("service_uuids") or []) if isinstance(u, str)]
            if not uuids:
                global_errors.append("ble_scan requires non-empty `service_uuids` filter (unbounded scans prohibited)")
            elif matching_grant is not None:
                allowed = [a.lower() for a in (matching_grant.get("allowed_ble_services") or []) if isinstance(a, str)]
                for u in uuids:
                    if u.lower() not in allowed:
                        global_errors.append(f"ble_scan service UUID '{u}' is not allowlisted in `allowed_ble_services`")
        elif cmd_name == "ble_write_characteristic":
            if _is_valid_hex(cmd_val.get("payload_hex")) is None:
                global_errors.append("ble_write_characteristic requires valid even-length hex `payload_hex`")
        elif cmd_name == "usb_transfer":
            nbytes = _is_valid_hex(cmd_val.get("payload_hex"))
            if nbytes is None:
                global_errors.append("usb_transfer requires valid even-length hex `payload_hex`")
            elif nbytes > 4096:
                global_errors.append(f"usb_transfer payload ({nbytes} bytes) exceeds 4096-byte zero-trust cap")
            if matching_grant is not None and not (matching_grant.get("allowed_usb_vids") or []):
                global_errors.append("usb_transfer requires non-empty `allowed_usb_vids` on `usb_host` grant")
        elif cmd_name == "nfc_write_ndef":
            recs = cmd_val.get("records")
            if not isinstance(recs, list):
                global_errors.append("nfc_write_ndef requires `records` array")
            elif not recs:
                global_errors.append("nfc_write_ndef `records` must not be empty")
            else:
                total_bytes = 0
                for r in recs:
                    rk = r.get("kind", "") if isinstance(r, dict) else ""
                    if rk not in VALID_NDEF_RECORD_KINDS:
                        global_errors.append(f"nfc_write_ndef invalid record kind '{rk}'")
                    if isinstance(r, dict):
                        for fld in ("text", "uri", "data_hex"):
                            val = r.get(fld)
                            if isinstance(val, str):
                                total_bytes += len(val.encode("utf-8"))
                if total_bytes > 65536:
                    global_errors.append(f"nfc_write_ndef payload ({total_bytes} bytes) exceeds 65536-byte NDEF cap")
        elif cmd_name == "camera_local_capture":
            mode = cmd_val.get("mode", "")
            if mode not in VALID_CAMERA_MODES:
                global_errors.append(f"camera_local_capture invalid `mode` '{mode}'")
        elif cmd_name == "camera_torch":
            needs_torch = True
        elif cmd_name == "biometric_challenge":
            reason = cmd_val.get("reason")
            if not isinstance(reason, str) or not reason.strip():
                global_errors.append("biometric_challenge requires non-empty `reason`")
        elif cmd_name == "read_local_gnss":
            acc = cmd_val.get("accuracy", "")
            if acc not in VALID_GNSS_ACCURACIES:
                global_errors.append(f"read_local_gnss invalid `accuracy` '{acc}'")

    has_fb = lambda name: name in fallbacks
    device_verdicts: List[Dict[str, Any]] = []
    for dev in selected:
        active_services: List[str] = []
        active_fallbacks: List[str] = []
        blockers: List[str] = []

        for iface in required_interfaces:
            avail = dev.interface_availability(iface)
            if iface == "system_telemetry":
                effective = avail if dev.verified_live else "unmeasured"
                if effective == "hardware_absent":
                    blockers.append(f"interface `{iface}` is `hardware_absent` on {dev.slug}")
                else:
                    active_services.append(f"{iface}:{effective}")
                continue

            live_measured_ok = dev.verified_live and avail in ("available", "supported", "permission_required")
            if live_measured_ok:
                active_services.append(f"{iface}:{avail}")
            elif iface == "usb_host" and (has_fb("ble_gatt") or has_fb("nfc_ndef")):
                fb = "ble_gatt" if has_fb("ble_gatt") else "nfc_ndef"
                active_fallbacks.append(f"usb_host->{fb}")
            elif iface == "environment_sensors" and has_fb("barometer_optional"):
                active_fallbacks.append("environment_sensors->barometer_optional")
            elif iface == "biometric_hsm" and (has_fb("webauthn_passkeys") or has_fb("qr_barcode")):
                fb = "webauthn_passkeys" if has_fb("webauthn_passkeys") else "qr_barcode"
                active_fallbacks.append(f"biometric_hsm->{fb}")
            else:
                state_label = "unverified_unprobed" if (not dev.verified_live and avail != "hardware_absent") else avail
                blockers.append(
                    f"interface `{iface}` is `{state_label}` on {dev.slug} (verified_live={dev.verified_live}) and no fallback is declared"
                )

        baro_live_ok = dev.verified_live and dev.interface_availability("environment_sensors") in (
            "available",
            "supported",
            "permission_required",
        )
        if needs_barometer and not baro_live_ok:
            if has_fb("barometer_optional"):
                active_fallbacks.append("barometer->barometer_optional")
            else:
                blockers.append(
                    f"`read_imu(include_barometer=true)` requested, but barometer is `{dev.interface_availability('environment_sensors')}` on {dev.slug} (verified_live={dev.verified_live}); declare `barometer_optional` fallback"
                )

        torch_live_ok = (
            dev.verified_live
            and bool(dev.cameras.get("has_torch", False))
            and dev.interface_availability("camera_optical") in ("available", "supported", "permission_required")
        )
        if needs_torch and not torch_live_ok:
            if has_fb("torch_optional"):
                active_fallbacks.append("camera_torch->torch_optional")
            else:
                blockers.append(
                    f"`camera_torch` requested, but `cameras.has_torch` is {bool(dev.cameras.get('has_torch', False))} on {dev.slug} (verified_live={dev.verified_live}); declare `torch_optional` fallback"
                )

        for sf in spec.get("solana_features", []) or []:
            if sf == "seed_vault_tee":
                if dev.verified_live and dev.solana.seed_vault_tee == "available":
                    active_services.append("solana:seed_vault_tee")
                elif has_fb("biometric_challenge") or has_fb("webauthn_passkeys") or has_fb("qr_barcode"):
                    active_fallbacks.append("seed_vault_tee->biometric_or_passkey")
                else:
                    blockers.append(
                        f"`seed_vault_tee` is `{dev.solana.seed_vault_tee}` (verified_live={dev.verified_live}) on {dev.slug}; declare `biometric_challenge`, `webauthn_passkeys`, or `qr_barcode` fallback"
                    )
            elif sf == "mobile_wallet_adapter_2":
                if dev.verified_live and dev.solana.mobile_wallet_adapter_2 == "available":
                    active_services.append("solana:mobile_wallet_adapter_2")
                elif has_fb("webauthn_passkeys") or has_fb("qr_barcode") or has_fb("biometric_challenge"):
                    active_fallbacks.append(f"mwa2({dev.solana.mobile_wallet_adapter_2})->passkey_or_qr")
                else:
                    blockers.append(
                        f"`mobile_wallet_adapter_2` is `{dev.solana.mobile_wallet_adapter_2}` (verified_live={dev.verified_live}) on {dev.slug}; declare `webauthn_passkeys`, `qr_barcode`, or `biometric_challenge` fallback"
                    )
            elif sf == "seeker_genesis_token":
                if dev.verified_live and dev.solana.seeker_genesis_token == "available":
                    active_services.append("solana:seeker_genesis_token")
                elif has_fb("soft_perk_gate"):
                    active_fallbacks.append("seeker_genesis_token->soft_perk_gate")
                else:
                    blockers.append(
                        f"`seeker_genesis_token` is `{dev.solana.seeker_genesis_token}` (verified_live={dev.verified_live}) on {dev.slug}; declare `soft_perk_gate` so unverified/non-Seeker phones are not hard-blocked"
                    )
            elif sf == "solana_dapp_store":
                if dev.verified_live and dev.solana.solana_dapp_store is True:
                    active_services.append("solana:dapp_store")
                elif has_fb("soft_perk_gate"):
                    active_fallbacks.append("solana_dapp_store->soft_perk_gate")
                else:
                    blockers.append(
                        f"`solana_dapp_store` is unverified or absent on {dev.slug} (verified_live={dev.verified_live}); declare `soft_perk_gate`"
                    )

        w_px, h_px = dev.web.viewport_logical_px
        needs_compact_wrap = w_px < 390 or dev.web.viewport_class in ("compact", "foldable")
        if needs_compact_wrap:
            for node in ui_nodes:
                if node.get("kind") == "HStack" and (node.get("children_count") or 0) >= 3 and not node.get("wrap_on_compact", False):
                    blockers.append(
                        f"`HStack` with {node.get('children_count')} children lacks `wrap_on_compact: true` for {dev.slug} (`{dev.web.viewport_class}` viewport {w_px}x{h_px})"
                    )

        if model_tier is not None:
            ram_measured_live = dev.verified_live and dev.ram_measured
            if model_tier in ("tier1_router_only", "paired_lan_offload"):
                active_services.append(f"model_tier:{model_tier}")
            elif model_tier == "tier2_builder_1gb":
                if ram_measured_live and dev.ram_mib >= 5500:
                    active_services.append("model_tier:tier2_builder_1gb")
                elif has_fb("paired_lan_offload"):
                    active_fallbacks.append("tier2_builder_1gb->paired_lan_offload")
                else:
                    blockers.append(
                        f"`tier2_builder_1gb` requires live-measured >= 5500 MiB RAM (device {dev.slug} has {dev.ram_mib} MiB, verified_live={dev.verified_live}, measured={ram_measured_live}); declare `paired_lan_offload` fallback"
                    )
            elif model_tier == "tier2_builder_slq":
                if ram_measured_live and dev.ram_mib >= 11000:
                    active_services.append("model_tier:tier2_builder_slq")
                elif has_fb("paired_lan_offload"):
                    active_fallbacks.append("tier2_builder_slq->paired_lan_offload")
                else:
                    blockers.append(
                        f"`tier2_builder_slq` requires live-measured >= 11000 MiB RAM (device {dev.slug} has {dev.ram_mib} MiB, verified_live={dev.verified_live}, measured={ram_measured_live}); declare `paired_lan_offload` fallback"
                    )

        if blockers or global_errors:
            status = "blocked"
        elif active_fallbacks:
            status = "compatible_via_fallback"
        elif dev.verified_live:
            status = "supported_native"
        else:
            status = "unverified_reference"

        device_verdicts.append(
            {
                "slug": dev.slug,
                "display_name": dev.display_name,
                "platform": dev.platform,
                "verified_live": dev.verified_live,
                "measurement_source": dev.measurement_source,
                "status": status,
                "active_services": active_services,
                "active_fallbacks": active_fallbacks,
                "blockers": blockers,
            }
        )

    supported_native_count = sum(1 for v in device_verdicts if v["status"] == "supported_native")
    compatible_via_fallback_count = sum(1 for v in device_verdicts if v["status"] == "compatible_via_fallback")
    blocked_device_count = sum(1 for v in device_verdicts if v["status"] == "blocked")
    verified_live_device_count = sum(1 for v in device_verdicts if v["verified_live"])
    unprobed_device_count = len(device_verdicts) - verified_live_device_count

    return {
        "app_id": app_id,
        "overall_ok": (len(global_errors) == 0 and blocked_device_count == 0),
        "global_errors": global_errors,
        "device_count": len(device_verdicts),
        "supported_native_count": supported_native_count,
        "compatible_via_fallback_count": compatible_via_fallback_count,
        "blocked_device_count": blocked_device_count,
        "verified_live_device_count": verified_live_device_count,
        "unprobed_device_count": unprobed_device_count,
        "device_verdicts": device_verdicts,
    }


def build_native_alignment_bundle(
    engine_port: int = 8787,
    phi_port: int = 7777,
    model_path: Optional[str] = None,
) -> Dict[str, Any]:
    """Build zero-slack native inference + stdio MCP alignment bundle (1:1 parity with Rust)."""
    if not (1 <= engine_port <= 65535) or not (1 <= phi_port <= 65535):
        raise ValueError("engine_port and phi_port must be non-zero (1..=65535)")
    selfware_exe = "selfware"
    model_display = model_path if model_path else "<PATH_TO_COHORT_MODEL.gguf>"
    endpoint_v1 = f"http://127.0.0.1:{engine_port}/v1"

    selfware_toml_snippet = (
        "# Zero-slack native local inference profile (shared KV prefix cache)\n"
        f'endpoint = "{endpoint_v1}"\n'
        'model = "local-native"\n'
        "max_tokens = 4096\n"
        "temperature = 0.2\n\n"
        "[agent]\n"
        "streaming = true\n"
        "native_function_calling = true\n"
    )
    mcp_client_config = {
        "mcpServers": {
            "selfware": {
                "command": selfware_exe,
                "args": ["mcp-server"],
                "description": "Zero-middleware stdio JSON-RPC bridge exposing mobile_capability_matrix, mobile_app_compat_audit, and prompts/get(mobile_substrate_capabilities)",
            }
        }
    }
    return {
        "ok": True,
        "architecture": "zero_middleware_native_rust_stack",
        "engine_endpoint": endpoint_v1,
        "phi_companion_url": f"http://127.0.0.1:{phi_port}/phi/",
        "commands": {
            "1_host_native_gguf_server": f'{selfware_exe} engine serve "{model_display}" --host 127.0.0.1 --port {engine_port} --device metal --kv q8_0 --prefix-cache',
            "2_cli_mobile_profile_run": f'{selfware_exe} --profile mobile -p "<MOBILE_TASK>"',
            "3_seeker_usb_reverse_tunnel": f"{selfware_exe} mobile tunnel --engine-port {engine_port} --phi-port {phi_port}",
            "4_seeker_on_device_pair_call": f'pair_lan_node("{endpoint_v1}")',
        },
        "neon_and_peer_mcp_config": mcp_client_config,
        "selfware_toml_snippet": selfware_toml_snippet,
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
    p_prompt.add_argument("--include-live-adb", action="store_true", help="Merge live read-only `adb` telemetry from an attached Android / Solana Seeker")
    p_prompt.add_argument("--serial", default=None, help="Optional ADB device serial when --include-live-adb is set")
    p_prompt.add_argument("--json", action="store_true", help="Emit JSON metadata envelope instead of raw markdown")

    p_check = sub.add_parser("check-app", help="Audit a MobileAppAuditSpec JSON file (`-` for stdin) across devices")
    p_check.add_argument("spec_path", help="Path to MobileAppAuditSpec JSON file, or `-` for stdin")
    p_check.add_argument("--device", action="append", dest="devices", help="Filter by device slug (repeatable)")
    p_check.add_argument("--json", action="store_true", help="Output machine-readable MobileAppCompatReport JSON")

    p_ingest = sub.add_parser("ingest-browserstack", help="Validate BrowserStack session receipts JSON array (`-` for stdin)")
    p_ingest.add_argument("receipts_path", help="Path to JSON array of BrowserStackSessionReceipt objects, or `-` for stdin")
    p_ingest.add_argument(
        "--require-artifact-sha256",
        action="store_true",
        help="Require measured 64-hex SHA-256 digests (`artifacts` / `artifact_sha256`), session/target identity, and execution log SHA-256 on app_automate/mobile_web receipts",
    )
    p_ingest.add_argument(
        "--require-release-grade-evidence",
        action="store_true",
        help="Enforce full release-grade evidence (apk+android_test_apk on Android, ipa+xcframework on iOS, session_id, build_id/UDID/serial, session_log_sha256, and strict int > 0 test counts)",
    )
    p_ingest.add_argument(
        "--expected-artifact-sha256",
        action="append",
        dest="expected_artifact_sha256",
        default=[],
        metavar="KEY=SHA256",
        help="Pin expected 64-hex SHA-256 for artifact key (e.g. apk=<sha>, android_test_apk=<sha>, ipa=<sha>, xcframework=<sha>)",
    )
    p_ingest.add_argument("--json", action="store_true", help="Output machine-readable JSON")

    p_hash = sub.add_parser("hash-artifact", help="Measure fail-closed SHA-256 digest of an APK, IPA, or XCFramework directory")
    p_hash.add_argument("artifact_path", help="Path to regular artifact file or directory bundle")

    p_align = sub.add_parser("align", help="Emit zero-slack native inference & stdio MCP config snippets")
    p_align.add_argument("--engine-port", type=int, default=8787)
    p_align.add_argument("--phi-port", type=int, default=7777)
    p_align.add_argument("--model-path", default=None)
    p_align.add_argument("--json", action="store_true", help="Output machine-readable JSON")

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
        if args.include_live_adb:
            live = probe_android_device_via_adb(serial=args.serial)
            prof_dict = live.get("profile")
            if not live.get("ok") or not isinstance(prof_dict, dict):
                print(
                    json.dumps(
                        {
                            "ok": False,
                            "error": f"--include-live-adb requested, but ADB probe failed ({live.get('measurement_source', 'unknown')}): {live.get('error', 'no authorized device')}",
                        }
                    ),
                    file=sys.stderr,
                )
                return 1
            live_prof = MobileDeviceProfile(
                slug=prof_dict["slug"],
                display_name=prof_dict["display_name"],
                platform=prof_dict["platform"],
                os_version=prof_dict["os_version"],
                browserstack_device_name=prof_dict.get("browserstack_device_name"),
                browserstack_os_version=prof_dict.get("browserstack_os_version"),
                soc=prof_dict["soc"],
                cpu_simd=list(prof_dict["cpu_simd"]),
                gpu_backend=prof_dict["gpu_backend"],
                ram_mib=prof_dict["ram_mib"],
                recommended_model_tier=prof_dict["recommended_model_tier"],
                biometric_modality=prof_dict["biometric_modality"],
                strongbox_or_secure_enclave=bool(prof_dict["strongbox_or_secure_enclave"]),
                usb_host_supported=bool(prof_dict["usb_host_supported"]),
                cameras=dict(prof_dict["cameras"]),
                interfaces=dict(prof_dict["interfaces"]),
                solana=SolanaMobileCapabilities(**prof_dict["solana"]),
                web=WebCompanionCapabilities(**prof_dict["web"]),
                verified_live=bool(prof_dict.get("verified_live", True)),
                measurement_source=str(prof_dict.get("measurement_source", "adb_live_probe")),
                probed_at_ms=prof_dict.get("probed_at_ms"),
                ram_measured=bool(prof_dict.get("ram_measured", False)),
                airgap_verified=bool(prof_dict.get("airgap_verified", False)),
                hardware_biometric_enrolled=bool(prof_dict.get("hardware_biometric_enrolled", False)),
                notes=list(prof_dict.get("notes") or []),
            )
            fleet[live_prof.slug] = live_prof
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

    if args.subcommand == "check-app":
        try:
            raw = _read_cli_json_input(args.spec_path)
            spec = json.loads(raw)
        except (OSError, UnicodeDecodeError, ValueError, json.JSONDecodeError) as exc:
            print(json.dumps({"ok": False, "error": f"invalid MobileAppAuditSpec JSON: {exc}"}), file=sys.stderr)
            return 2
        if not isinstance(spec, dict):
            print(json.dumps({"ok": False, "error": "MobileAppAuditSpec must be a JSON object"}), file=sys.stderr)
            return 2
        if args.devices:
            selected: List[MobileDeviceProfile] = []
            for s in args.devices:
                if s not in fleet:
                    print(json.dumps({"ok": False, "error": f"unknown mobile device slug '{s}'"}), file=sys.stderr)
                    return 2
                selected.append(fleet[s])
        else:
            selected = list(fleet.values())
        report = audit_mobile_app_spec(spec, selected)
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            print(
                f"Mobile App Compatibility Audit for '{report['app_id']}' — overall_ok={report['overall_ok']} "
                f"(native={report['supported_native_count']}, fallback={report['compatible_via_fallback_count']}, blocked={report['blocked_device_count']})"
            )
            for ge in report["global_errors"]:
                print(f"  [GLOBAL BLOCK] {ge}", file=sys.stderr)
            for v in report["device_verdicts"]:
                print(
                    f"  - {v['slug']:<24} [{v['status']:<23}] services={len(v['active_services'])} fallbacks={len(v['active_fallbacks'])} blockers={len(v['blockers'])}"
                )
        return 0 if report["overall_ok"] else 1

    if args.subcommand == "ingest-browserstack":
        try:
            raw = _read_cli_json_input(args.receipts_path)
            receipts = json.loads(raw)
        except (OSError, UnicodeDecodeError, ValueError, json.JSONDecodeError) as exc:
            print(json.dumps({"ok": False, "error": f"invalid BrowserStackSessionReceipt JSON array: {exc}"}), file=sys.stderr)
            return 2
        if not isinstance(receipts, list):
            print(json.dumps({"ok": False, "error": "receipts payload must be a JSON array"}), file=sys.stderr)
            return 2
        expected_hashes: Dict[str, str] = {}
        for item in args.expected_artifact_sha256 or []:
            if "=" not in item:
                print(json.dumps({"ok": False, "error": f"expected KEY=SHA256 in --expected-artifact-sha256, got '{item}'"}), file=sys.stderr)
                return 2
            k, v = item.split("=", 1)
            k_clean = k.strip()
            v_norm = _is_valid_sha256_digest(v)
            if not k_clean or v_norm is None:
                print(json.dumps({"ok": False, "error": f"invalid KEY=SHA256 pair '{item}'"}), file=sys.stderr)
                return 2
            expected_hashes[k_clean] = v_norm
        ingestion = ingest_browserstack_receipts(
            fleet,
            receipts,
            require_artifact_hashes=bool(args.require_artifact_sha256 or args.require_release_grade_evidence),
            expected_artifact_hashes=expected_hashes or None,
            require_release_grade_evidence=bool(args.require_release_grade_evidence),
        )
        devices_map = {
            slug: fleet[slug].to_peripheral_inventory_json()
            for slug in ingestion["accepted_slugs"]
            if slug in fleet
        }
        out = {
            "ok": ingestion["rejected_count"] == 0 and ingestion["accepted_count"] > 0,
            "ingestion": ingestion,
            "verified_devices": devices_map,
        }
        if args.json:
            print(json.dumps(out, indent=2))
        else:
            print(f"BrowserStack receipt ingestion: accepted={ingestion['accepted_count']}, rejected={ingestion['rejected_count']}")
            for r in ingestion["rejections"]:
                print(f"  [REJECTED] {r['slug']} (session '{r['session_id']}'): {r['reason']}", file=sys.stderr)
        return 0 if (ingestion["rejected_count"] == 0 and ingestion["accepted_count"] > 0) else 1

    if args.subcommand == "hash-artifact":
        try:
            info = compute_artifact_sha256(args.artifact_path)
        except (OSError, ValueError) as exc:
            print(json.dumps({"ok": False, "error": str(exc)}), file=sys.stderr)
            return 1
        print(json.dumps({"ok": True, **info}, indent=2))
        return 0

    if args.subcommand == "align":
        try:
            bundle = build_native_alignment_bundle(
                engine_port=args.engine_port,
                phi_port=args.phi_port,
                model_path=args.model_path,
            )
        except ValueError as exc:
            print(json.dumps({"ok": False, "error": str(exc)}), file=sys.stderr)
            return 2
        if args.json:
            print(json.dumps(bundle, indent=2))
        else:
            print("# Zero-Slack Native Alignment (Selfware CLI + Neon + Solana Seeker)\n")
            print(f"1. Host Native Engine:\n   {bundle['commands']['1_host_native_gguf_server']}\n")
            print(f"2. CLI Mobile Profile Run:\n   {bundle['commands']['2_cli_mobile_profile_run']}\n")
            print(f"3. Solana Seeker Tunnel:\n   {bundle['commands']['3_seeker_usb_reverse_tunnel']}\n")
            print(f"4. Pair Call:\n   {bundle['commands']['4_seeker_on_device_pair_call']}\n")
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
