"""W3C Appium 2.19.0 + BrowserStack App Automate capabilities, condition executors, and receipt builders.

Zero external dependencies (pure Python 3.9+ stdlib) so offline contract tests run hermetically
under both `python3 -m unittest` and `python3 -m pytest`.
"""

from __future__ import annotations

import base64
import json
import math
import mimetypes
import os
from pathlib import Path
import sys
import time
from typing import Any, Dict, Iterable, List, Optional, Tuple
import urllib.error
import urllib.request
import uuid

REPO_ROOT = Path(__file__).resolve().parents[3]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import (  # noqa: E402
    ALL_PERIPHERAL_INTERFACES,
    MobileDeviceProfile,
    default_mobile_fleet,
    redact_secrets,
)

APPIUM_VERSION: str = "2.19.0"
BROWSERSTACK_HUB_URL: str = "https://hub-cloud.browserstack.com/wd/hub"
BROWSERSTACK_UPLOAD_MEDIA_URL: str = "https://api-cloud.browserstack.com/app-automate/upload-media"

DEFAULT_MOBILE_MODEL_ID: str = "functiongemma-270m-it"
DEFAULT_GSQ_RCO_KV_PRECISION: str = "gsq_q4_0"
KV_CACHE_FALLBACK_ORDER: Tuple[str, ...] = (
    "gsq_q4_0",
    "rotated_q4_0",
    "turboquant_k3v2",
)

# Canonical 27 UiNodeKind widgets shared across Rust (`crates/selfware-mobile`), iOS, and Android.
# Intentionally excludes `Grid`.
CANONICAL_27_WIDGET_KINDS: Tuple[str, ...] = (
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

NETWORK_PROFILES: Dict[str, str] = {
    "2g": "2g-gprs-lossy",
    "2g-gprs-lossy": "2g-gprs-lossy",
    "3g": "3g-umts-good",
    "3g-umts-good": "3g-umts-good",
    "4g": "4g-lte-advanced-good",
    "4g-lte-advanced-good": "4g-lte-advanced-good",
    "5g": "5g",
    "offline": "offline",
    "reset": "reset",
}


def resolve_network_profile(profile_key: str) -> str:
    """Resolve a canonical shorthand (`2g`..`5g`, `offline`, `reset`) or BrowserStack profile name."""
    cleaned = profile_key.strip().lower()
    if cleaned not in NETWORK_PROFILES:
        raise ValueError(
            f"Unsupported network profile '{profile_key}'; expected one of {sorted(NETWORK_PROFILES)}"
        )
    return NETWORK_PROFILES[cleaned]


def resolve_device_kv_cache_plan(
    profile: MobileDeviceProfile,
    requested_kv: Optional[str] = None,
) -> Dict[str, Any]:
    """Resolve FunctionGemma-270M default model and GSQ-RCO KV-cache plan for a mobile device profile."""
    cleaned = (requested_kv or "").strip().lower()
    if not cleaned or cleaned == "auto":
        effective = (
            "turboquant_k3v2"
            if profile.ram_mib <= 4096
            else DEFAULT_GSQ_RCO_KV_PRECISION
        )
    elif cleaned in (
        "gsq_q4_0",
        "gsq-q4_0",
        "gsq-q4-0",
        "gsqq4_0",
        "gsq4",
        "gsq",
        "gsq_rco",
        "gsq-rco",
        "gsqrco",
        "rco_gsq",
        "rco",
        "q4_0",
    ):
        effective = DEFAULT_GSQ_RCO_KV_PRECISION
    elif cleaned in ("rotated_q4_0", "rotated-q4_0", "rotatedq4_0", "q4_rot"):
        effective = "rotated_q4_0"
    elif cleaned in (
        "turboquant_k3v2",
        "turboquant-k3v2",
        "turboquantk3v2",
        "turboquant",
        "k3v2",
    ):
        effective = "turboquant_k3v2"
    elif cleaned in ("q8_0", "q8", "int8"):
        effective = "q8_0"
    elif cleaned in ("f16", "fp16", "float16"):
        effective = "f16"
    else:
        effective = DEFAULT_GSQ_RCO_KV_PRECISION

    return {
        "default_model_id": DEFAULT_MOBILE_MODEL_ID,
        "default_kv_precision": DEFAULT_GSQ_RCO_KV_PRECISION,
        "effective_kv_precision": effective,
        "fallback_kv_precision": DEFAULT_GSQ_RCO_KV_PRECISION,
        "fallback_order": list(KV_CACHE_FALLBACK_ORDER),
    }


def build_appium_capabilities(
    profile: MobileDeviceProfile,
    *,
    app_url: Optional[str] = None,
    project_name: str = "Selfware-Phi-Mobile-Capability-Matrix",
    build_name: str = "selfware-m2-2-appium-real-device",
    session_name: Optional[str] = None,
    enable_biometric: bool = True,
    enable_camera_injection: bool = True,
    gps_location: Optional[str] = "37.7749,-122.4194",
    network_profile: Optional[str] = None,
    local: bool = True,
    accessibility: bool = True,
    extra_bstack_options: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Build W3C Appium 2.19.0 capabilities + `bstack:options` for a `MobileDeviceProfile`."""
    if not profile.browserstack_device_name or not profile.browserstack_os_version:
        raise ValueError(
            f"Device '{profile.slug}' has no BrowserStack cloud device/OS mapping (physical USB target only)"
        )

    platform = profile.platform.strip().lower()
    if platform not in ("android", "ios"):
        raise ValueError(f"Unsupported platform '{profile.platform}' for device '{profile.slug}'")

    automation_name = "UiAutomator2" if platform == "android" else "XCUITest"
    bstack_options: Dict[str, Any] = {
        "projectName": project_name,
        "buildName": build_name,
        "sessionName": session_name or f"{profile.slug}_27_widget_and_conditions",
        "deviceName": profile.browserstack_device_name,
        "osVersion": profile.browserstack_os_version,
        "appiumVersion": APPIUM_VERSION,
        "local": local,
        "accessibility": accessibility,
        "enableBiometric": enable_biometric,
        "enableCameraImageInjection": enable_camera_injection,
    }
    if gps_location:
        bstack_options["gpsLocation"] = gps_location
    if network_profile:
        bstack_options["networkProfile"] = resolve_network_profile(network_profile)
    if extra_bstack_options:
        bstack_options.update(extra_bstack_options)

    caps: Dict[str, Any] = {
        "platformName": platform,
        "appium:automationName": automation_name,
        "bstack:options": bstack_options,
    }
    if app_url:
        caps["appium:app"] = app_url
    if platform == "android":
        caps["appium:autoGrantPermissions"] = True
    return caps


def build_fleet_appium_capabilities(
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
    *,
    android_app_url: Optional[str] = None,
    ios_app_url: Optional[str] = None,
    project_name: str = "Selfware-Phi-Mobile-Capability-Matrix",
    build_name: str = "selfware-m2-2-appium-real-device",
    network_profile: Optional[str] = None,
) -> List[Tuple[str, Dict[str, Any]]]:
    """Build `(slug, capabilities)` pairs for all BrowserStack-supported profiles in the fleet."""
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    out: List[Tuple[str, Dict[str, Any]]] = []
    for slug, prof in active_fleet.items():
        if not prof.browserstack_device_name or not prof.browserstack_os_version:
            continue
        app_url = android_app_url if prof.platform == "android" else ios_app_url
        out.append(
            (
                slug,
                build_appium_capabilities(
                    prof,
                    app_url=app_url,
                    project_name=project_name,
                    build_name=build_name,
                    network_profile=network_profile,
                ),
            )
        )
    return out


def chunk_capability_batches(
    items: Iterable[Tuple[str, Dict[str, Any]]],
    max_batch_size: int = 3,
) -> List[List[Tuple[str, Dict[str, Any]]]]:
    """Chunk capability entries into batches of `<= 3` devices (BrowserStack MCP limit)."""
    step = max(1, min(max_batch_size, 3))
    seq = list(items)
    return [seq[i : i + step] for i in range(0, len(seq), step)]


def build_biometric_executor_payload(pass_auth: bool = True) -> Dict[str, Any]:
    """Build BrowserStack `browserstack_executor` JSON payload for biometric pass/fail simulation."""
    return {
        "action": "biometric",
        "arguments": {
            "biometricMatch": bool(pass_auth),
        },
    }


def build_camera_injection_executor_payload(media_url: str) -> Dict[str, Any]:
    """Build BrowserStack `browserstack_executor` JSON payload for camera image injection."""
    cleaned = media_url.strip()
    if not cleaned.startswith("media://") or len(cleaned) <= len("media://"):
        raise ValueError(f"Expected BrowserStack media://<id> URL, got '{media_url}'")
    return {
        "action": "cameraImageInjection",
        "arguments": {
            "imageUrl": cleaned,
        },
    }


def build_network_profile_executor_payload(profile_key: str) -> Dict[str, Any]:
    """Build BrowserStack `browserstack_executor` JSON payload for 2G-5G/offline throttling."""
    resolved = resolve_network_profile(profile_key)
    return {
        "action": "updateNetworkProfile",
        "arguments": {
            "networkProfile": resolved,
        },
    }


def build_gps_location_payload(
    latitude: float,
    longitude: float,
    altitude: float = 10.0,
) -> Dict[str, Any]:
    """Build W3C `set_location` + BrowserStack `gpsLocation` string representation."""
    if not (math.isfinite(latitude) and -90.0 <= latitude <= 90.0):
        raise ValueError(f"Latitude out of bounds [-90, 90]: {latitude}")
    if not (math.isfinite(longitude) and -180.0 <= longitude <= 180.0):
        raise ValueError(f"Longitude out of bounds [-180, 180]: {longitude}")
    if not math.isfinite(altitude):
        raise ValueError(f"Altitude must be finite: {altitude}")
    return {
        "latitude": float(latitude),
        "longitude": float(longitude),
        "altitude": float(altitude),
        "bstack_gps_location": f"{latitude:.6f},{longitude:.6f}",
    }


def build_battery_thermal_telemetry_spec(platform: str) -> Dict[str, Any]:
    """Return platform-specific battery & thermal telemetry verification contract."""
    norm = platform.strip().lower()
    if norm == "android":
        return {
            "platform": "android",
            "appium_script": "mobile: batteryInfo",
            "ui_card_id": "device_conditions_card",
            "airgap_badge_text": "AIR-GAP 0 B OK",
            "accepted_airgap_badge_texts": ["AIR-GAP 0 B OK", "OS TX UNSUPPORTED"],
            "expected_fields": ["level", "state", "thermalLevel", "uidTxBytes"],
        }
    if norm == "ios":
        return {
            "platform": "ios",
            "appium_script": "mobile: batteryInfo",
            "ui_card_id": "sw.deviceConditionsCard",
            "airgap_badge_text": "HARD-LOCKED (UNMEASURED)",
            "accepted_airgap_badge_texts": ["HARD-LOCKED (UNMEASURED)"],
            "cloud_bytes_id": "sw.privacy.cloudBytes",
            "expected_fields": ["level", "state", "thermalState"],
        }
    raise ValueError(f"Unsupported platform '{platform}'")


def format_executor_script(payload: Dict[str, Any]) -> str:
    """Format a BrowserStack `browserstack_executor: {...}` script string for `driver.execute_script`."""
    return f"browserstack_executor: {json.dumps(payload, separators=(',', ':'), sort_keys=True)}"


def upload_media(
    file_path: Path,
    username: Optional[str] = None,
    access_key: Optional[str] = None,
    timeout_secs: float = 30.0,
) -> Dict[str, Any]:
    """Upload a local image/QR fixture to BrowserStack `/app-automate/upload-media` via stdlib urllib."""
    path = Path(file_path)
    if not path.is_file():
        raise FileNotFoundError(f"Media fixture does not exist: {path}")

    user = (username or os.environ.get("BROWSERSTACK_USERNAME", "")).strip()
    key = (access_key or os.environ.get("BROWSERSTACK_ACCESS_KEY", "")).strip()
    if not user or not key:
        return {
            "ok": False,
            "reason": "missing_browserstack_env_credentials",
            "message": "Set BROWSERSTACK_USERNAME and BROWSERSTACK_ACCESS_KEY before uploading camera media.",
        }

    boundary = f"----SelfwareBoundary{uuid.uuid4().hex}"
    mime_type = mimetypes.guess_type(path.name)[0] or "application/octet-stream"
    file_bytes = path.read_bytes()
    body = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{path.name}"\r\n'
        f"Content-Type: {mime_type}\r\n\r\n"
    ).encode("utf-8") + file_bytes + f"\r\n--{boundary}--\r\n".encode("utf-8")

    token = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
    req = urllib.request.Request(
        BROWSERSTACK_UPLOAD_MEDIA_URL,
        data=body,
        method="POST",
        headers={
            "Authorization": f"Basic {token}",
            "Content-Type": f"multipart/form-data; boundary={boundary}",
            "Accept": "application/json",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout_secs) as resp:
            parsed = json.loads(resp.read().decode("utf-8"))
            media_url = parsed.get("media_url") or parsed.get("custom_id") or ""
            return {
                "ok": bool(media_url),
                "media_url": media_url,
                "raw": parsed,
            }
    except urllib.error.URLError as exc:
        return {
            "ok": False,
            "reason": "http_error",
            "error": redact_secrets(str(exc)),
        }
    except TimeoutError as exc:
        return {
            "ok": False,
            "reason": "timeout_error",
            "error": redact_secrets(str(exc)),
        }
    except json.JSONDecodeError as exc:
        return {
            "ok": False,
            "reason": "invalid_json_response",
            "error": redact_secrets(str(exc)),
        }
    except OSError as exc:
        return {
            "ok": False,
            "reason": "os_error",
            "error": redact_secrets(str(exc)),
        }


def build_app_automate_receipt(
    *,
    slug: str,
    session_id: str,
    status: str = "passed",
    profile: Optional[MobileDeviceProfile] = None,
    airgap_verified: bool = False,
    condition_results: Optional[Dict[str, Any]] = None,
    probed_at_ms: Optional[int] = None,
) -> Dict[str, Any]:
    """Emit a `BrowserStackSessionReceipt` JSON matching `src/tools/mobile_tools.rs`."""
    cleaned_session = session_id.strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be non-empty and contain no whitespace or control characters")

    fleet = default_mobile_fleet()
    resolved_profile = profile or fleet.get(slug)
    if resolved_profile is None:
        raise ValueError(f"Unknown mobile device slug '{slug}'")

    norm_status = status.strip().lower()
    if norm_status == "passed":
        if probed_at_ms is None:
            resolved_ts = int(time.time() * 1000)
        elif isinstance(probed_at_ms, bool) or not isinstance(probed_at_ms, int) or probed_at_ms <= 0:
            raise ValueError(f"probed_at_ms must be > 0 for passed receipts, got {probed_at_ms!r}")
        else:
            resolved_ts = probed_at_ms
    else:
        if probed_at_ms is not None:
            if isinstance(probed_at_ms, bool) or not isinstance(probed_at_ms, int) or probed_at_ms <= 0:
                raise ValueError(f"probed_at_ms must be > 0 when provided, got {probed_at_ms!r}")
            resolved_ts = probed_at_ms
        else:
            resolved_ts = 0

    inv = resolved_profile.to_peripheral_inventory_json()
    inv["probed_at_ms"] = resolved_ts
    inv["airgap_verified"] = bool(airgap_verified and resolved_profile.verified_live)
    inv["verified_live"] = bool(resolved_profile.verified_live and norm_status == "passed")
    inv["ram_measured"] = bool(resolved_profile.ram_measured)
    inv["measurement_source"] = (
        resolved_profile.measurement_source
        if resolved_profile.verified_live
        else f"receipt_ingested:browserstack_app:{cleaned_session}"
    )
    if condition_results is not None:
        inv["real_world_conditions"] = dict(condition_results)

    present_ifaces = {row.get("interface") for row in inv.get("interfaces", [])}
    missing = [name for name in ALL_PERIPHERAL_INTERFACES if name not in present_ifaces]
    if missing:
        raise RuntimeError(f"Incomplete 12-interface inventory: missing {missing}")

    expected_os = "iOS" if resolved_profile.platform.strip().lower() == "ios" else "Android"

    return {
        "slug": slug,
        "session_id": cleaned_session,
        "kind": "app_automate",
        "pillar": "app_automate",
        "os": expected_os,
        "status": norm_status,
        "probed_at_ms": resolved_ts,
        "peripheral_inventory": inv,
    }
