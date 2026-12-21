"""Pillar 1 Web & Cross-Browser 5-OS matrix, Safari workarounds, CSP assertions, and receipt builder.

Pure Python 3.9+ stdlib module (zero optional third-party dependencies).
"""

from __future__ import annotations

from pathlib import Path
import sys
import time
from typing import Any, Dict, List, Optional, Sequence, Tuple

REPO_ROOT = Path(__file__).resolve().parents[3]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import (  # noqa: E402
    MOBILE_WEB_CAPABILITY_PROBE_JS,
    MobileDeviceProfile,
    default_mobile_fleet,
)

FIVE_OS_FAMILIES: Tuple[str, ...] = (
    "Windows",
    "OS X",
    "iOS",
    "Android",
    "Linux (local/container)",
)

DEFAULT_WEB_MODEL_ID: str = "functiongemma-270m-it"
DEFAULT_WEB_MODEL_PROFILE: str = "awq_rco_mxfp4_emb_q4"
DEFAULT_GSQ_RCO_KV_PRECISION: str = "gsq_q4_0"

CSP_CLEAN_ROUTES: Tuple[str, ...] = (
    "/",
    "/phi/",
    "/phi/gallery.html",
)

# `src/evolve/web/phi/scenarios.html:42` embeds `<script type="module">`, which is blocked
# under `EvolveServer`'s `script-src 'self'` CSP header (`src/evolve/server.rs:53`).
CSP_KNOWN_VIOLATION_ROUTES: Dict[str, str] = {
    "/phi/scenarios.html": "src/evolve/web/phi/scenarios.html:42 inline <script type=\"module\"> violates script-src 'self'",
}

IOS_SAFARI_WEBDRIVER_WORKAROUNDS: Tuple[str, ...] = (
    "Use `get_element_attribute` (`name='value'`) instead of `get_element_property` (HTTP 405 on iOS Safari).",
    "Never submit forms with `\\n` in `send_keys` on iOS Safari; call `scroll_to_element` and click the submit button explicitly.",
    "Prefer `scroll_to_element` or `scroll_page(0)` before reading element coordinates or `phiOverlapPx`.",
)

VALID_DEVICECONTROL_DESKTOP_BROWSERS: Tuple[str, ...] = (
    "chrome",
    "chromeForTesting",
    "edge",
    "firefox",
    "ie",
    "opera",
    "safari",
)
VALID_DEVICECONTROL_MOBILE_BROWSERS: Tuple[str, ...] = (
    "iphone",
    "ipad",
    "android",
    "samsung",
    "chromium",
)


def _normalize_os_family(raw_os: str) -> str:
    low = raw_os.strip().lower()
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
    raise ValueError(f"Unsupported OS family '{raw_os}'; expected one of {FIVE_OS_FAMILIES}")


def build_five_os_web_matrix(
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
    *,
    project_name: str = "Selfware-Pillar1-Web",
    build_name: str = "selfware-m2-3-pillar1-web",
) -> Dict[str, Any]:
    """Build the 5-OS Pillar 1 target matrix aligned with live BrowserStack catalog."""
    active_fleet = fleet if fleet is not None else default_mobile_fleet()
    desktop_targets: List[Dict[str, Any]] = [
        {
            "slug": "windows_11_chrome",
            "os": "Windows",
            "os_version": "11",
            "browser_name": "chrome",
            "browser_version": "latest",
            "resolution": "1920x1080",
            "browserstack_supported": True,
            "local": True,
            "provenance": "browserstack",
            "runner": "browserstack_automate",
        },
        {
            "slug": "windows_11_edge",
            "os": "Windows",
            "os_version": "11",
            "browser_name": "edge",
            "browser_version": "latest",
            "resolution": "1920x1080",
            "browserstack_supported": True,
            "local": True,
            "provenance": "browserstack",
            "runner": "browserstack_automate",
        },
        {
            "slug": "windows_10_firefox",
            "os": "Windows",
            "os_version": "10",
            "browser_name": "firefox",
            "browser_version": "latest",
            "resolution": "1920x1080",
            "browserstack_supported": True,
            "local": True,
            "provenance": "browserstack",
            "runner": "browserstack_automate",
        },
        {
            "slug": "osx_sequoia_safari",
            "os": "OS X",
            "os_version": "Sequoia",
            "browser_name": "safari",
            "browser_version": "latest",
            "resolution": "1920x1080",
            "browserstack_supported": True,
            "local": True,
            "provenance": "browserstack",
            "runner": "browserstack_automate",
        },
        {
            "slug": "osx_sonoma_chrome",
            "os": "OS X",
            "os_version": "Sonoma",
            "browser_name": "chrome",
            "browser_version": "latest",
            "resolution": "1920x1080",
            "browserstack_supported": True,
            "local": True,
            "provenance": "browserstack",
            "runner": "browserstack_automate",
        },
        {
            "slug": "linux_local_container_chromium",
            "os": "Linux (local/container)",
            "os_version": "local_or_container",
            "browser_name": "chromium",
            "resolution": "1920x1080",
            "browserstack_supported": False,
            "local": True,
            "provenance": "local_container",
            "runner": "local_or_container_playwright_chromium",
            "notes": "BrowserStack Automate has 0 Linux rows; executed via local/container Playwright Chromium.",
        },
    ]

    for row in desktop_targets:
        row["default_model_id"] = DEFAULT_WEB_MODEL_ID
        row["default_model_profile"] = DEFAULT_WEB_MODEL_PROFILE
        row["kv_cache_default_fallback"] = DEFAULT_GSQ_RCO_KV_PRECISION

    mobile_targets: List[Dict[str, Any]] = []
    for prof in active_fleet.values():
        if not prof.browserstack_device_name or not prof.browserstack_os_version:
            continue
        is_ios = prof.platform.strip().lower() == "ios"
        mobile_targets.append(
            {
                "slug": prof.slug,
                "os": "iOS" if is_ios else "Android",
                "device_name": prof.browserstack_device_name,
                "os_version": prof.browserstack_os_version,
                "browser_name": "iphone" if is_ios else "android",
                "real_mobile": "true",
                "browserstack_supported": True,
                "local": True,
                "provenance": "browserstack",
                "runner": "browserstack_automate",
                "safari_workarounds_required": is_ios,
                "default_model_id": DEFAULT_WEB_MODEL_ID,
                "default_model_profile": DEFAULT_WEB_MODEL_PROFILE,
                "kv_cache_default_fallback": DEFAULT_GSQ_RCO_KV_PRECISION,
            }
        )

    return {
        "project": project_name,
        "build": build_name,
        "default_model_id": DEFAULT_WEB_MODEL_ID,
        "default_model_profile": DEFAULT_WEB_MODEL_PROFILE,
        "kv_cache_default_fallback": DEFAULT_GSQ_RCO_KV_PRECISION,
        "os_families": list(FIVE_OS_FAMILIES),
        "desktop_targets": desktop_targets,
        "mobile_targets": mobile_targets,
        "ios_safari_workarounds": list(IOS_SAFARI_WEBDRIVER_WORKAROUNDS),
        "csp_clean_routes": list(CSP_CLEAN_ROUTES),
        "csp_known_violation_routes": dict(CSP_KNOWN_VIOLATION_ROUTES),
        "probe_script": MOBILE_WEB_CAPABILITY_PROBE_JS,
    }


def build_devicecontrol_session_payload(
    *,
    os_name: str,
    session_name: str,
    os_version: str,
    browser_name: str,
    device_name: Optional[str] = None,
    browser_version: Optional[str] = "latest",
    resolution: str = "1920x1080",
    project_name: str = "Selfware-Pillar1-Web",
    build_name: str = "selfware-m2-3-pillar1-web",
    console_logs: str = "errors",
    network_logs: bool = True,
    idle_timeout: int = 120,
) -> Dict[str, Any]:
    """Construct a BrowserStack `devicecontrol:create_session` payload matching MCP schema."""
    norm_os = _normalize_os_family(os_name)
    if norm_os == "Linux (local/container)":
        raise ValueError("BrowserStack devicecontrol does not support Linux; use linux_playwright.py")
    if idle_timeout <= 0 or idle_timeout > 300:
        raise ValueError(f"idle_timeout must be in 1..300, got {idle_timeout}")

    cleaned_browser = browser_name.strip()
    if norm_os in ("iOS", "Android"):
        if cleaned_browser not in VALID_DEVICECONTROL_MOBILE_BROWSERS:
            raise ValueError(
                f"Mobile devicecontrol browser_name must be one of {VALID_DEVICECONTROL_MOBILE_BROWSERS}, got '{browser_name}'"
            )
        if not device_name or not device_name.strip():
            raise ValueError("Mobile devicecontrol session requires non-empty `device_name`")
        return {
            "browser_name": cleaned_browser,
            "device_name": device_name.strip(),
            "os_version": os_version.strip(),
            "real_mobile": "true",
            "project_name": project_name,
            "build_name": build_name,
            "session_name": session_name,
            "console_logs": console_logs,
            "network_logs": bool(network_logs),
            "idle_timeout": idle_timeout,
        }

    if cleaned_browser not in VALID_DEVICECONTROL_DESKTOP_BROWSERS:
        raise ValueError(
            f"Desktop devicecontrol browser_name must be one of {VALID_DEVICECONTROL_DESKTOP_BROWSERS}, got '{browser_name}'"
        )
    payload: Dict[str, Any] = {
        "os": norm_os,
        "os_version": os_version.strip(),
        "browser_name": cleaned_browser,
        "resolution": resolution,
        "project_name": project_name,
        "build_name": build_name,
        "session_name": session_name,
        "console_logs": console_logs,
        "network_logs": bool(network_logs),
        "idle_timeout": idle_timeout,
    }
    if browser_version:
        payload["browser_version"] = browser_version.strip()
    return payload


def safari_safe_get_value(driver: Any, element: Any) -> Any:
    """Read an input's `value` attribute safely on iOS Safari (avoids `get_element_property` 405)."""
    if hasattr(driver, "get_element_attribute"):
        return driver.get_element_attribute(element, "value")
    if hasattr(element, "get_attribute"):
        return element.get_attribute("value")
    raise TypeError("Driver/element supports neither get_element_attribute nor get_attribute")


def safari_safe_submit(driver: Any, submit_element: Any) -> None:
    """Scroll submit button into view and click explicitly instead of sending `\\n` in `send_keys`."""
    if hasattr(driver, "scroll_to_element"):
        driver.scroll_to_element(submit_element)
    elif hasattr(driver, "execute_script"):
        driver.execute_script("arguments[0].scrollIntoView({block: 'center'});", submit_element)
    if hasattr(driver, "click_element"):
        driver.click_element(submit_element)
    elif hasattr(submit_element, "click"):
        submit_element.click()
    else:
        raise TypeError("Driver/element supports neither click_element nor click")


def safari_safe_scroll_and_measure(
    driver: Any,
    target_element: Optional[Any] = None,
    *,
    probe_script: str = MOBILE_WEB_CAPABILITY_PROBE_JS,
) -> Any:
    """Reset scroll or scroll element into view before executing capability/overlap measurement."""
    if target_element is not None and hasattr(driver, "scroll_to_element"):
        driver.scroll_to_element(target_element)
    elif hasattr(driver, "scroll_page"):
        driver.scroll_page(0)
    elif hasattr(driver, "execute_script"):
        driver.execute_script("window.scrollTo(0, 0);")
    return driver.execute_script(probe_script)


def _validate_mobile_ua_and_platform(os_name: str, probe: Dict[str, Any]) -> None:
    ua = probe.get("userAgent")
    if isinstance(ua, str) and ua.strip():
        low = ua.strip().lower()
        if os_name == "iOS":
            if any(tok in low for tok in ("android", "linux", "windows")):
                raise ValueError(f"web_probe.userAgent '{ua.strip()}' mismatches iOS")
            if not any(tok in low for tok in ("iphone", "ipad", "ipod", "ios", "cpu os")):
                raise ValueError(f"web_probe.userAgent '{ua.strip()}' lacks iOS token")
        elif os_name == "Android":
            if any(tok in low for tok in ("iphone", "ipad", "ipod")):
                raise ValueError(f"web_probe.userAgent '{ua.strip()}' mismatches Android")
            if "android" not in low:
                raise ValueError(f"web_probe.userAgent '{ua.strip()}' lacks Android token")
    plat = probe.get("platform")
    if isinstance(plat, str) and plat.strip():
        low = plat.strip().lower()
        if os_name == "iOS" and any(tok in low for tok in ("android", "linux", "win")):
            raise ValueError(f"web_probe.platform '{plat.strip()}' mismatches iOS")
        if os_name == "Android":
            if any(tok in low for tok in ("iphone", "ipad", "ipod", "ios")):
                raise ValueError(f"web_probe.platform '{plat.strip()}' mismatches Android")
            if not any(tok in low for tok in ("linux", "android", "arm", "aarch64")):
                raise ValueError(f"web_probe.platform '{plat.strip()}' mismatches Android")


def validate_web_probe_result(
    probe: Dict[str, Any],
    *,
    os_name: str,
    require_passkeys: Optional[bool] = None,
) -> Dict[str, Any]:
    """Validate `MOBILE_WEB_CAPABILITY_PROBE_JS` output fail-closed."""
    if not isinstance(probe, dict):
        raise ValueError("web_probe must be a dict")
    norm_os = _normalize_os_family(os_name)
    is_mobile = norm_os in ("iOS", "Android")
    passkeys_required = is_mobile if require_passkeys is None else bool(require_passkeys)

    vp = probe.get("viewport")
    if not isinstance(vp, dict):
        raise ValueError("web_probe missing `viewport` dict")
    width = vp.get("width")
    height = vp.get("height")
    if isinstance(width, bool) or not isinstance(width, int) or width <= 0:
        raise ValueError(f"web_probe.viewport.width must be > 0, got {width!r}")
    if isinstance(height, bool) or not isinstance(height, int) or height <= 0:
        raise ValueError(f"web_probe.viewport.height must be > 0, got {height!r}")

    if probe.get("horizontalOverflow") is not False:
        raise ValueError(f"web_probe.horizontalOverflow must be False, got {probe.get('horizontalOverflow')!r}")
    phi_ov = probe.get("phiOverlapPx")
    if isinstance(phi_ov, bool) or not isinstance(phi_ov, int) or phi_ov != 0:
        raise ValueError(f"web_probe.phiOverlapPx must be 0, got {phi_ov!r}")

    caps = probe.get("capabilities")
    if not isinstance(caps, dict):
        raise ValueError("web_probe missing `capabilities` dict")
    if caps.get("webassembly") is not True:
        raise ValueError("web_probe.capabilities.webassembly must be True")
    if caps.get("webaudio_pcm") is not True:
        raise ValueError("web_probe.capabilities.webaudio_pcm must be True")
    if passkeys_required and caps.get("webauthn_passkeys") is not True:
        raise ValueError("web_probe.capabilities.webauthn_passkeys must be True for mobile_web")

    if is_mobile:
        _validate_mobile_ua_and_platform(norm_os, probe)

    return probe


def evaluate_csp_console_errors(
    route: str,
    console_errors: Sequence[str],
) -> Dict[str, Any]:
    """Evaluate console/page CSP errors for a Selfware EvolveServer route."""
    csp_errors = [
        err
        for err in console_errors
        if "content security policy" in err.lower()
        or "content-security-policy" in err.lower()
        or "refused to execute inline script" in err.lower()
    ]
    non_csp_errors = [err for err in console_errors if err not in csp_errors]

    if route in CSP_KNOWN_VIOLATION_ROUTES:
        return {
            "route": route,
            "policy": "expected_known_inline_module_csp_violation",
            "known_defect": CSP_KNOWN_VIOLATION_ROUTES[route],
            "csp_errors": csp_errors,
            "non_csp_errors": non_csp_errors,
            "csp_violation_observed": len(csp_errors) > 0,
            "ok": len(non_csp_errors) == 0,
        }

    return {
        "route": route,
        "policy": "zero_csp_errors_required",
        "csp_errors": csp_errors,
        "non_csp_errors": non_csp_errors,
        "csp_violation_observed": len(csp_errors) > 0,
        "ok": len(csp_errors) == 0 and len(non_csp_errors) == 0,
    }


def build_web_receipt(
    *,
    slug: str,
    session_id: str,
    os_name: str,
    web_probe: Dict[str, Any],
    status: str = "passed",
    probed_at_ms: Optional[int] = None,
    provenance: Optional[str] = None,
    runner: Optional[str] = None,
    fleet: Optional[Dict[str, MobileDeviceProfile]] = None,
) -> Dict[str, Any]:
    """Build a fail-closed `desktop_web` or `mobile_web` `BrowserStackSessionReceipt`."""
    cleaned_slug = slug.strip()
    if not cleaned_slug:
        raise ValueError("slug must be non-empty")
    cleaned_session = session_id.strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be non-empty without whitespace/control characters")
    norm_status = status.strip().lower()
    if norm_status != "passed":
        raise ValueError(f"build_web_receipt requires status='passed', got {status!r}")

    norm_os = _normalize_os_family(os_name)
    ts = int(time.time() * 1000) if probed_at_ms is None else probed_at_ms
    if isinstance(ts, bool) or not isinstance(ts, int) or ts <= 0:
        raise ValueError(f"probed_at_ms must be > 0, got {probed_at_ms!r}")

    validated_probe = validate_web_probe_result(web_probe, os_name=norm_os)
    probe_copy = dict(validated_probe)
    probe_copy.setdefault("probed_at_ms", ts)

    if norm_os in ("iOS", "Android"):
        active_fleet = fleet if fleet is not None else default_mobile_fleet()
        prof = active_fleet.get(cleaned_slug)
        if prof is None:
            raise ValueError(f"mobile_web slug '{cleaned_slug}' is not in default_mobile_fleet()")
        expected_os = "iOS" if prof.platform == "ios" else "Android"
        if norm_os != expected_os:
            raise ValueError(f"slug '{cleaned_slug}' belongs to {expected_os}, not {norm_os}")
        return {
            "slug": cleaned_slug,
            "session_id": cleaned_session,
            "kind": "mobile_web",
            "pillar": "web_automate",
            "os": norm_os,
            "status": "passed",
            "probed_at_ms": ts,
            "horizontal_overflow": False,
            "phi_overlap_px": 0,
            "web_probe": probe_copy,
            "provenance": provenance or "browserstack",
            "runner": runner or "browserstack_automate",
        }

    if norm_os == "Linux (local/container)":
        prov_val = (provenance or "local_container").strip()
        runner_val = (runner or "local_or_container_playwright_chromium").strip()
        combined = f"{prov_val} {runner_val}".lower()
        if "browserstack" in combined:
            raise ValueError("Linux (local/container) receipt cannot claim browserstack provenance")
        if not any(tok in combined for tok in ("local", "container", "playwright", "docker", "podman")):
            raise ValueError("Linux (local/container) receipt must declare local_container provenance")
    else:
        prov_val = (provenance or "browserstack").strip()
        runner_val = (runner or "browserstack_automate").strip()

    return {
        "slug": cleaned_slug,
        "session_id": cleaned_session,
        "kind": "desktop_web",
        "pillar": "web_automate",
        "os": norm_os,
        "status": "passed",
        "probed_at_ms": ts,
        "horizontal_overflow": False,
        "phi_overlap_px": 0,
        "web_probe": probe_copy,
        "provenance": prov_val,
        "runner": runner_val,
    }
