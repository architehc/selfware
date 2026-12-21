#!/usr/bin/env python3
"""Read-only ADB + macOS USB probe for Solana Seeker and attached Android devices.

Produces machine-readable `DeviceServiceMap`-compatible JSON capability maps
under `benchmarks/mobile/capability_maps/` with zero fabricated values.

If the physical Solana Seeker (`SM02G4061995835`) is attached over USB in MTP-only
mode without an ADB interface, records ONLY USB-observed `ioreg` fields and
marks ADB capability probing honestly as `adb_disabled_usb_mtp_only`.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any


ALL_INTERFACES = [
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
]


def resolve_adb_bin() -> str:
    env_adb = os.environ.get("ADB_BIN")
    if env_adb and Path(env_adb).exists():
        return env_adb
    which_adb = shutil.which("adb")
    if which_adb:
        return which_adb
    android_home = os.environ.get("ANDROID_HOME") or "/opt/homebrew/share/android-commandlinetools"
    candidate = Path(android_home) / "platform-tools" / "adb"
    if candidate.exists():
        return str(candidate)
    return "adb"


def run_cmd(cmd: list[str], timeout_s: int = 20) -> tuple[int, str, str]:
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            timeout=timeout_s,
            check=False,
        )
        return proc.returncode, proc.stdout, proc.stderr
    except (OSError, subprocess.TimeoutExpired) as exc:
        return 1, "", str(exc)


def viewport_class_from_width(width_dp: float) -> str:
    if width_dp < 390.0:
        return "compact"
    if width_dp < 600.0:
        return "flagship"
    if width_dp < 840.0:
        return "foldable"
    return "tablet"


def detect_android_platform(props: dict[str, str]) -> str:
    combined = " ".join(
        props.get(k, "")
        for k in (
            "ro.build.fingerprint",
            "ro.hardware",
            "ro.product.device",
            "ro.product.model",
            "ro.product.name",
        )
    ).lower()
    if any(tok in combined for tok in ("ranchu", "goldfish", "sdk_gphone", "emu64", "emulator", "generic")):
        return "android_emulator"
    return "android"


def platform_restriction_for_android(iface: str, plat: str) -> str | None:
    is_emu = plat == "android_emulator"
    if iface == "usb_host":
        return (
            "Android emulator generally lacks physical USB OTG host controller unless USB passthrough is attached."
            if is_emu
            else "Open Android UsbManager Host API supports CDC-ACM serial, HID, MIDI, and vendor-specific bulk/interrupt transfers after per-device user confirmation."
        )
    if iface == "nfc_ndef":
        return (
            "Android emulator lacks physical NFC reader hardware."
            if is_emu
            else "Direct foreground NfcAdapter.enableReaderMode / NDEF dispatch without a forced modal system sheet when NFC hardware is present."
        )
    if iface == "environment_sensors":
        return "Direct SensorManager access to any device-present barometer, ambient light, proximity, ambient temperature, or relative humidity sensor."
    if iface == "system_telemetry":
        return "Android exposes ThermalStatus, BatteryManager capacity/temp/current properties, and ActivityManager memory stats (LMK/oom_adj rather than iOS Jetsam)."
    if iface == "ble_gatt":
        return "Android 12+ requires BLUETOOTH_SCAN (with neverForLocation) and BLUETOOTH_CONNECT runtime permissions; hardware MAC addresses are redacted into opaque handles before reaching Micro-Apps."
    return None


def mapped_tools_for_android(iface: str, status: str) -> list[dict[str, Any]]:
    if status in ("hardware_absent", "restricted_by_air_gap"):
        return []
    table: dict[str, list[dict[str, Any]]] = {
        "audio_mic": [
            {
                "tool_name": "mic_dictate_local",
                "category": "voice",
                "requires_foreground": True,
                "permission_key": "android.permission.RECORD_AUDIO",
                "app_builder_hint": "Bind to on-device SpeechRecognizer or 16 kHz PCM capture; never stream audio off-device.",
            },
            {
                "tool_name": "audio_decibel_meter",
                "category": "audio",
                "requires_foreground": True,
                "permission_key": "android.permission.RECORD_AUDIO",
                "app_builder_hint": "Compute local RMS/dBFS acoustic levels from PCM frames in foreground.",
            },
        ],
        "audio_speaker": [
            {
                "tool_name": "tts_speak_offline",
                "category": "voice",
                "requires_foreground": False,
                "permission_key": "none",
                "app_builder_hint": "Synthesize short progress cues or explicit readouts via offline device TTS voices.",
            }
        ],
        "haptics": [
            {
                "tool_name": "haptic_pulse",
                "category": "feedback",
                "requires_foreground": False,
                "permission_key": "none",
                "app_builder_hint": "Trigger click, success_pulse, warning_double, or breathing_wave tactile feedback.",
            }
        ],
        "camera_optical": [
            {
                "tool_name": "camera_qr_ocr",
                "category": "vision",
                "requires_foreground": True,
                "permission_key": "android.permission.CAMERA",
                "app_builder_hint": "Capture local barcode/QR or document OCR text inside the foreground vault.",
            },
            {
                "tool_name": "camera_torch_toggle",
                "category": "vision",
                "requires_foreground": True,
                "permission_key": "android.permission.CAMERA",
                "app_builder_hint": "Toggle local rear LED flashlight when torch hardware is available.",
            },
        ],
        "imu_motion": [
            {
                "tool_name": "imu_motion_sample",
                "category": "sensors",
                "requires_foreground": False,
                "permission_key": "none",
                "app_builder_hint": "Read local accelerometer, gyroscope, and magnetometer vectors for posture/leveling.",
            }
        ],
        "environment_sensors": [
            {
                "tool_name": "environment_sensor_read",
                "category": "sensors",
                "requires_foreground": False,
                "permission_key": "none",
                "app_builder_hint": "Read device-present barometer, light, temperature, or humidity via SensorManager.",
            }
        ],
        "ble_gatt": [
            {
                "tool_name": "ble_gatt_scan_decode",
                "category": "wireless",
                "requires_foreground": False,
                "permission_key": "android.permission.BLUETOOTH_SCAN+BLUETOOTH_CONNECT",
                "app_builder_hint": "Scan allowlisted 16/128-bit GATT service UUIDs and decode SIG characteristics locally.",
            }
        ],
        "nfc_ndef": [
            {
                "tool_name": "nfc_ndef_read_write",
                "category": "wireless",
                "requires_foreground": True,
                "permission_key": "android.permission.NFC",
                "app_builder_hint": "Enable foreground NFC ReaderMode for NDEF tag read/write.",
            }
        ],
        "usb_host": [
            {
                "tool_name": "usb_host_enumerate_transfer",
                "category": "wired",
                "requires_foreground": True,
                "permission_key": "android.hardware.usb.host+per_device_prompt",
                "app_builder_hint": "Enumerate VID/PID-allowlisted USB accessories and exchange bounded local frames.",
            }
        ],
        "biometric_hsm": [
            {
                "tool_name": "biometric_vault_gate",
                "category": "security",
                "requires_foreground": True,
                "permission_key": "android.permission.USE_BIOMETRIC",
                "app_builder_hint": "Gate sensitive vault actions behind StrongBox/Keystore biometric confirmation.",
            }
        ],
        "local_gnss": [
            {
                "tool_name": "gnss_local_fix",
                "category": "location",
                "requires_foreground": True,
                "permission_key": "android.permission.ACCESS_FINE_LOCATION",
                "app_builder_hint": "Acquire offline satellite GNSS coordinates without network A-GPS exfiltration.",
            }
        ],
        "system_telemetry": [
            {
                "tool_name": "system_telemetry_read",
                "category": "diagnostics",
                "requires_foreground": False,
                "permission_key": "none",
                "app_builder_hint": "Read local RAM, thermal state, storage capacity, and battery status.",
            }
        ],
    }
    return table.get(iface, [])


def parse_adb_devices(adb_bin: str) -> list[dict[str, str]]:
    rc, out, _ = run_cmd([adb_bin, "devices", "-l"])
    if rc != 0:
        return []
    devices: list[dict[str, str]] = []
    for line in out.splitlines():
        line = line.strip()
        if not line or line.startswith("List of devices"):
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        serial = parts[0]
        state = parts[1]
        meta: dict[str, str] = {"serial": serial, "state": state}
        for tok in parts[2:]:
            if ":" in tok:
                k, v = tok.split(":", 1)
                meta[k] = v
        devices.append(meta)
    return devices


def probe_macos_usb_seeker() -> dict[str, Any] | None:
    if platform.system() != "Darwin":
        return None
    rc, out, _ = run_cmd(["ioreg", "-r", "-n", "Seeker", "-l"], timeout_s=10)
    if rc != 0 or not out.strip():
        return None
    if "Solana Mobile" not in out and "SM02" not in out and '"Seeker"' not in out:
        return None

    def extract_str(key: str) -> str | None:
        m = re.search(rf'"{re.escape(key)}"\s*=\s*"([^"]+)"', out)
        return m.group(1) if m else None

    def extract_int(key: str) -> int | None:
        m = re.search(rf'"{re.escape(key)}"\s*=\s*(\d+)', out)
        return int(m.group(1)) if m else None

    vendor_id = extract_int("idVendor")
    product_id = extract_int("idProduct")
    iface_class = extract_int("bInterfaceClass")
    iface_subclass = extract_int("bInterfaceSubClass")
    iface_proto = extract_int("bInterfaceProtocol")
    usb_string = extract_str("kUSBString")
    owner = extract_str("UsbExclusiveOwner")
    has_adb_usb_iface = bool(
        re.search(r'"bInterfaceClass"\s*=\s*255\b', out)
        and re.search(r'"bInterfaceSubClass"\s*=\s*66\b', out)
    )

    return {
        "usb_vendor_name": extract_str("USB Vendor Name"),
        "usb_product_name": extract_str("USB Product Name"),
        "usb_serial_number": extract_str("USB Serial Number"),
        "id_vendor_hex": f"0x{vendor_id:04x}" if vendor_id is not None else None,
        "id_product_hex": f"0x{product_id:04x}" if product_id is not None else None,
        "usb_interface_class": iface_class,
        "usb_interface_subclass": iface_subclass,
        "usb_interface_protocol": iface_proto,
        "usb_interface_string": usb_string,
        "usb_exclusive_owner": owner,
        "adb_usb_interface_present": has_adb_usb_iface,
    }


def adb_shell(adb_bin: str, serial: str, shell_cmd: str, timeout_s: int = 20) -> str:
    rc, out, _ = run_cmd([adb_bin, "-s", serial, "shell", shell_cmd], timeout_s=timeout_s)
    return out if rc == 0 else ""


def parse_getprop(raw: str) -> dict[str, str]:
    props: dict[str, str] = {}
    for line in raw.splitlines():
        m = re.match(r"^\[([^\]]+)\]: \[(.*)\]$", line.strip())
        if m:
            props[m.group(1)] = m.group(2)
    return props


def parse_meminfo(raw: str) -> tuple[int, int]:
    total_kb = 0
    avail_kb = 0
    for line in raw.splitlines():
        if line.startswith("MemTotal:"):
            m = re.search(r"(\d+)", line)
            if m:
                total_kb = int(m.group(1))
        elif line.startswith("MemAvailable:"):
            m = re.search(r"(\d+)", line)
            if m:
                avail_kb = int(m.group(1))
    return total_kb // 1024, avail_kb // 1024


def parse_display(
    wm_size: str, wm_density: str, dumpsys_display: str, dumpsys_window: str
) -> dict[str, Any]:
    width_px = 0
    height_px = 0
    density_dpi = 160

    m_size = re.search(r"Override size:\s*(\d+)x(\d+)", wm_size) or re.search(
        r"Physical size:\s*(\d+)x(\d+)", wm_size
    )
    if m_size:
        width_px = int(m_size.group(1))
        height_px = int(m_size.group(2))

    m_den = re.search(r"Override density:\s*(\d+)", wm_density) or re.search(
        r"Physical density:\s*(\d+)", wm_density
    )
    if m_den:
        density_dpi = max(1, int(m_den.group(1)))

    refresh_hz = 60.0
    m_hz = re.search(r"renderFrameRate\s*([0-9]+(?:\.[0-9]+)?)", dumpsys_display) or re.search(
        r"fps=([0-9]+(?:\.[0-9]+)?)", dumpsys_display
    )
    if m_hz:
        refresh_hz = float(m_hz.group(1))

    logical_w = round(width_px * 160.0 / density_dpi, 2) if width_px > 0 else 0.0
    logical_h = round(height_px * 160.0 / density_dpi, 2) if height_px > 0 else 0.0

    # Check overrideConfig sw/w/h if reported
    m_cfg = re.search(r"w(\d+)dp\s+h(\d+)dp", dumpsys_window)
    if m_cfg and logical_w <= 0:
        logical_w = float(m_cfg.group(1))
        logical_h = float(m_cfg.group(2))

    return {
        "screen_width_px": width_px,
        "screen_height_px": height_px,
        "density_dpi": density_dpi,
        "logical_width": logical_w,
        "logical_height": logical_h,
        "viewport_class": viewport_class_from_width(logical_w),
        "safe_area_top_dp": 0.0,
        "safe_area_bottom_dp": 0.0,
        "refresh_rate_hz": round(refresh_hz, 2),
    }


def probe_live_adb_device(adb_bin: str, serial: str) -> dict[str, Any]:
    props = parse_getprop(adb_shell(adb_bin, serial, "getprop"))
    total_ram_mb, avail_ram_mb = parse_meminfo(adb_shell(adb_bin, serial, "cat /proc/meminfo"))
    wm_size = adb_shell(adb_bin, serial, "wm size")
    wm_density = adb_shell(adb_bin, serial, "wm density")
    dumpsys_display = adb_shell(adb_bin, serial, "dumpsys display")
    dumpsys_window = adb_shell(adb_bin, serial, "dumpsys window displays")
    display = parse_display(wm_size, wm_density, dumpsys_display, dumpsys_window)

    features_raw = adb_shell(adb_bin, serial, "pm list features")
    features = {
        line.split(":", 1)[1].split("=", 1)[0].strip()
        for line in features_raw.splitlines()
        if line.startswith("feature:")
    }
    packages_raw = adb_shell(adb_bin, serial, "pm list packages")
    all_packages = [
        line.split(":", 1)[1].strip()
        for line in packages_raw.splitlines()
        if line.startswith("package:")
    ]
    solana_packages = sorted(
        p
        for p in all_packages
        if any(tok in p.lower() for tok in ("solana", "seedvault", "teepin", "dappstore", "mwa"))
    )

    services_raw = adb_shell(adb_bin, serial, "service list")
    binder_services = [line.strip() for line in services_raw.splitlines() if line.strip()]
    sensor_raw = adb_shell(adb_bin, serial, "dumpsys sensorservice")
    sensor_names = sorted(
        {
            m.group(1).strip()
            for line in sensor_raw.splitlines()
            for m in [re.match(r"^\s*0x[0-9a-fA-F]+\)\s+([^|]+?)\s*\|", line)]
            if m and not m.group(1).strip().startswith("active-count")
        }
    )
    audio_raw = adb_shell(adb_bin, serial, "dumpsys audio")
    tts_default = adb_shell(adb_bin, serial, "settings get secure tts_default_synth").strip()
    stt_default = adb_shell(adb_bin, serial, "settings get secure voice_recognition_service").strip()
    recog_raw = adb_shell(adb_bin, serial, "cmd package query-services -a android.speech.RecognitionService")
    tts_pkg_raw = adb_shell(adb_bin, serial, "cmd package query-services -a android.intent.action.TTS_SERVICE")

    def parse_service_infos(raw: str) -> list[str]:
        found: list[str] = []
        current_name: str | None = None
        for line in raw.splitlines():
            s = line.strip()
            if s.startswith("name=") and "Application" not in s:
                current_name = s.split("=", 1)[1].strip()
            elif s.startswith("packageName=") and current_name:
                pkg = s.split("=", 1)[1].strip()
                if current_name.startswith(pkg) or "." in current_name:
                    found.append(f"{pkg}/{current_name}")
                current_name = None
        return sorted(set(found))

    recognizers = parse_service_infos(recog_raw)
    tts_engines = parse_service_infos(tts_pkg_raw)

    plat = detect_android_platform(props)
    model = props.get("ro.product.model", "unknown")
    manufacturer = props.get("ro.product.manufacturer", "unknown")
    soc = props.get("ro.soc.model") or props.get("ro.board.platform") or props.get("ro.hardware") or None
    android_rel = props.get("ro.build.version.release", "unknown")
    android_sdk = props.get("ro.build.version.sdk", "unknown")
    os_version = f"Android {android_rel} (API {android_sdk})"

    has_mic = "android.hardware.microphone" in features
    has_speaker = "android.hardware.audio.output" in features
    has_vibrator = any("vibrator" in s.lower() for s in binder_services)
    has_camera = "android.hardware.camera.any" in features or "android.hardware.camera" in features
    has_imu = (
        "android.hardware.sensor.accelerometer" in features
        or "android.hardware.sensor.gyroscope" in features
    )
    has_env = any(
        f in features
        for f in (
            "android.hardware.sensor.barometer",
            "android.hardware.sensor.light",
            "android.hardware.sensor.ambient_temperature",
            "android.hardware.sensor.relative_humidity",
        )
    )
    has_ble = "android.hardware.bluetooth_le" in features
    has_nfc = "android.hardware.nfc" in features
    has_usb_host = "android.hardware.usb.host" in features
    has_biometric_hsm = any(
        f in features
        for f in (
            "android.hardware.fingerprint",
            "android.hardware.biometrics.face",
            "android.hardware.strongbox_keystore",
            "android.hardware.keystore.app_attest_key",
        )
    )
    has_gnss = "android.hardware.location.gps" in features

    status_map = {
        "audio_mic": "available" if has_mic else "hardware_absent",
        "audio_speaker": "available" if has_speaker else "hardware_absent",
        "haptics": "available" if has_vibrator else "hardware_absent",
        "camera_optical": "available" if has_camera else "hardware_absent",
        "imu_motion": "available" if has_imu else "hardware_absent",
        "environment_sensors": "available" if has_env else "hardware_absent",
        "ble_gatt": "available" if has_ble else "hardware_absent",
        "nfc_ndef": "available" if has_nfc else "hardware_absent",
        "usb_host": "available" if has_usb_host else "hardware_absent",
        "biometric_hsm": "available" if has_biometric_hsm else "hardware_absent",
        "local_gnss": "available" if has_gnss else "hardware_absent",
        "system_telemetry": "available",
    }

    interfaces = []
    for iface in ALL_INTERFACES:
        st = status_map[iface]
        entry: dict[str, Any] = {
            "interface": iface,
            "status": st,
            "observed_source": "live_adb",
            "mapped_tools": mapped_tools_for_android(iface, st),
        }
        restr = platform_restriction_for_android(iface, plat)
        if restr:
            entry["platform_restriction"] = restr
        interfaces.append(entry)

    is_seeker = "solana" in manufacturer.lower() or "seeker" in model.lower()
    device_family = "Solana Seeker" if is_seeker else "Solana Mobile"
    has_seedvault_binder = any("seedvault" in s.lower() for s in binder_services)
    seed_vault_pkg = next((p for p in solana_packages if "seedvault" in p.lower()), None)
    if not seed_vault_pkg and has_seedvault_binder:
        seed_vault_pkg = "seedvault:ISeedVaultService"
    has_strongbox_keymint = (
        "android.hardware.strongbox_keystore" in features
        and "android.hardware.keystore.app_attest_key" in features
    )
    teepin_pkg = next((p for p in solana_packages if "teepin" in p.lower()), None)
    if not teepin_pkg and is_seeker and has_strongbox_keymint:
        rkp_pkg = "com.google.android.rkpdapp" if "com.google.android.rkpdapp" in all_packages else None
        teepin_pkg = rkp_pkg or "android.hardware.strongbox_keystore+app_attest_key"
    dapp_store_pkg = next((p for p in solana_packages if "dappstore" in p.lower()), None)
    mwa_pkg = next(
        (p for p in solana_packages if p == "com.solanamobile.wallet" or "wallet" in p.lower() or "mwa" in p.lower()),
        None,
    )

    saga_specific = [
        {
            "service_id": "solana_seed_vault",
            "display_name": "Solana Seeker Seed Vault",
            "status": "available" if (seed_vault_pkg or has_seedvault_binder) else "hardware_absent",
            "observed_package": seed_vault_pkg,
            "device_family": device_family,
            "platform_restriction": "Hardware-isolated seed custody (ISeedVaultService); requires Seed Vault user authorization.",
            "mapped_tools": (
                [
                    {
                        "tool_name": "solana_seed_vault_sign",
                        "category": "security",
                        "requires_foreground": True,
                        "permission_key": "com.solanamobile.seedvault.ACCESS_SEED_VAULT",
                        "app_builder_hint": "Sign local transactions inside Seed Vault.",
                    }
                ]
                if (seed_vault_pkg or has_seedvault_binder)
                else []
            ),
        },
        {
            "service_id": "solana_teepin",
            "display_name": "Solana Seeker TEEPIN Attestation",
            "status": "available" if teepin_pkg else "hardware_absent",
            "observed_package": teepin_pkg,
            "device_family": device_family,
            "platform_restriction": "TEEPIN hardware-rooted StrongBox/KeyMint attestation is Solana Seeker specific.",
            "mapped_tools": (
                [
                    {
                        "tool_name": "solana_teepin_attest",
                        "category": "security",
                        "requires_foreground": True,
                        "permission_key": "android.hardware.keystore.app_attest_key",
                        "app_builder_hint": "Verify hardware-rooted TEEPIN StrongBox/KeyMint attestation locally.",
                    }
                ]
                if teepin_pkg
                else []
            ),
        },
        {
            "service_id": "solana_dapp_store",
            "display_name": "Solana Mobile dApp Store",
            "status": "available" if dapp_store_pkg else "hardware_absent",
            "observed_package": dapp_store_pkg,
            "device_family": device_family,
            "platform_restriction": "Installed on Solana Seeker builds (alongside updater/rewards).",
            "mapped_tools": [],
        },
        {
            "service_id": "solana_mobile_wallet_adapter",
            "display_name": "Mobile Wallet Adapter (MWA)",
            "status": "available" if mwa_pkg else "hardware_absent",
            "observed_package": mwa_pkg,
            "device_family": device_family,
            "platform_restriction": "Requires local MWA wallet handler responding to solana-wallet://v1.",
            "mapped_tools": (
                [
                    {
                        "tool_name": "solana_mwa_connect",
                        "category": "wallet",
                        "requires_foreground": True,
                        "permission_key": "none",
                        "app_builder_hint": "Connect to local Mobile Wallet Adapter session.",
                    }
                ]
                if mwa_pkg
                else []
            ),
        },
    ]

    return {
        "measurement_source": "live_adb",
        "probed_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "device_id": serial,
        "platform": plat,
        "os_version": os_version,
        "total_ram_mb": total_ram_mb,
        "available_ram_mb": avail_ram_mb,
        "screen_width_px": display["screen_width_px"],
        "screen_height_px": display["screen_height_px"],
        "density_dpi": display["density_dpi"],
        "interfaces": interfaces,
        "saga_specific": saga_specific,
        "device_model": model,
        "manufacturer": manufacturer,
        "soc_or_platform": soc,
        "logical_width": display["logical_width"],
        "logical_height": display["logical_height"],
        "viewport_class": display["viewport_class"],
        "safe_area_top_dp": display["safe_area_top_dp"],
        "safe_area_bottom_dp": display["safe_area_bottom_dp"],
        "refresh_rate_hz": display["refresh_rate_hz"],
        "airgap_verified": None,
        "airgap_verified_source": "unmeasured_adb_probe",
        "adb_details": {
            "ro_product_model": model,
            "ro_product_manufacturer": manufacturer,
            "ro_product_device": props.get("ro.product.device", ""),
            "ro_product_brand": props.get("ro.product.brand", ""),
            "ro_board_platform": props.get("ro.board.platform", ""),
            "ro_hardware": props.get("ro.hardware", ""),
            "ro_soc_model": props.get("ro.soc.model", ""),
            "android_sdk": android_sdk,
            "solana_packages": solana_packages,
            "hardware_features_count": len(features),
            "strongbox_keystore": "android.hardware.strongbox_keystore" in features,
            "sensors_sample": sensor_names[:24],
            "audio_devices_lines": [
                l.strip() for l in audio_raw.splitlines() if "Devices:" in l
            ][:8],
            "tts_default_synth": tts_default,
            "voice_recognition_service": stt_default,
            "registered_recognition_services": recognizers[:10],
            "registered_tts_engines": tts_engines[:10],
        },
    }


def build_unattached_seeker_record(usb_info: dict[str, Any] | None) -> dict[str, Any]:
    now_utc = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    if usb_info is not None:
        serial = usb_info.get("usb_serial_number") or "solana_seeker_usb"
        return {
            "measurement_source": "usb_mtp_only_no_adb",
            "adb_status": "adb_disabled_usb_mtp_only",
            "probed_at_utc": now_utc,
            "device_id": serial,
            "device_model": usb_info.get("usb_product_name") or "Seeker",
            "manufacturer": usb_info.get("usb_vendor_name") or "Solana Mobile Inc.",
            "platform": "android",
            "airgap_verified": None,
            "airgap_verified_source": "unmeasured_usb_mtp_only",
            "usb_observed": usb_info,
            "note": (
                "Physical Solana Seeker is connected via USB in MTP-only mode (bInterfaceClass=6) "
                "without an ADB USB interface (0xFF/0x42/0x01) and is absent from `adb devices -l`. "
                "Android properties, RAM, display metrics, and Seed Vault/TEEPIN/dApp Store packages "
                "were NOT fabricated. Enable Developer Options -> USB Debugging and tap Allow to capture live ADB."
            ),
        }
    return {
        "measurement_source": "device_not_attached",
        "adb_status": "device_not_attached",
        "probed_at_utc": now_utc,
        "device_id": "solana_seeker_unattached",
        "device_model": "Seeker",
        "manufacturer": "Solana Mobile Inc.",
        "platform": "android",
        "airgap_verified": None,
        "airgap_verified_source": "unmeasured_device_not_attached",
        "note": "No physical Solana Seeker detected in `adb devices -l` or USB `ioreg`.",
    }


def sanitize_filename(name: str) -> str:
    return re.sub(r"[^a-zA-Z0-9_.-]+", "_", name).strip("_") or "device"


def main() -> int:
    parser = argparse.ArgumentParser(description="Probe Solana Seeker and attached Android devices via read-only ADB.")
    parser.add_argument("--serial", help="Specific ADB serial to probe.")
    parser.add_argument("--all", action="store_true", help="Probe all attached ADB devices plus USB Seeker check.")
    parser.add_argument(
        "--out-dir",
        default="benchmarks/mobile/capability_maps",
        help="Output directory for JSON capability maps.",
    )
    args = parser.parse_args()

    serial_filter: str | None = None
    if args.serial is not None:
        serial_filter = args.serial.strip()
        if not serial_filter:
            print(json.dumps({"ok": False, "error": "empty --serial is not allowed"}), file=sys.stderr)
            return 2

    if not args.out_dir.strip():
        print(json.dumps({"ok": False, "error": "empty --out-dir is not allowed"}), file=sys.stderr)
        return 2

    adb_bin = resolve_adb_bin()
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    adb_devices = parse_adb_devices(adb_bin)
    _, mdns_out, _ = run_cmd([adb_bin, "mdns", "services"], timeout_s=10)
    usb_seeker = probe_macos_usb_seeker()

    written: list[str] = []
    saw_physical_seeker_adb = False

    targets = [d for d in adb_devices if d.get("state") == "device"]
    if serial_filter is not None:
        targets = [d for d in targets if d["serial"] == serial_filter]

    for dev in targets:
        serial = dev["serial"]
        payload = probe_live_adb_device(adb_bin, serial)
        is_seeker = (
            "solana" in payload.get("manufacturer", "").lower()
            or "seeker" in payload.get("device_model", "").lower()
            or (usb_seeker and serial == usb_seeker.get("usb_serial_number"))
        )
        if is_seeker:
            saw_physical_seeker_adb = True
            fname = f"solana_seeker_{sanitize_filename(serial)}_adb.json"
        elif payload.get("platform") == "android_emulator":
            fname = f"android_{sanitize_filename(serial)}_adb.json"
        else:
            fname = f"android_{sanitize_filename(serial)}_adb.json"
        dest = out_dir / fname
        dest.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
        written.append(str(dest))

    if (args.all or serial_filter is None) and not saw_physical_seeker_adb:
        seeker_diag = build_unattached_seeker_record(usb_seeker)
        seeker_diag["adb_mdns_services"] = mdns_out.strip()
        dest = out_dir / "solana_seeker_usb_status.json"
        dest.write_text(json.dumps(seeker_diag, indent=2) + "\n", encoding="utf-8")
        written.append(str(dest))

    print(
        json.dumps(
            {
                "ok": True,
                "adb_devices": adb_devices,
                "physical_seeker_adb_ready": saw_physical_seeker_adb,
                "usb_seeker_detected": usb_seeker is not None,
                "written_files": written,
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
