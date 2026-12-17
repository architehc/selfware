"""Pillar 3 Visual Regression (Percy) manifest, MCP/CLI payload builders, and receipt builder.

Pure Python 3.9+ stdlib module (zero optional third-party dependencies).
"""

from __future__ import annotations

import os
import time
from typing import Any, Dict, List, Optional, Tuple

PERCY_ALLOWED_HOSTNAMES: Tuple[str, ...] = ("127.0.0.1", "localhost", "bs-local.com")
PERCY_SNAPSHOT_WIDTHS: Tuple[int, ...] = (375, 1280, 1920)

PERCY_SNAPSHOT_MANIFEST: Tuple[Dict[str, Any], ...] = (
    {
        "name": "selfware_evolve_home",
        "route": "/",
        "widths": list(PERCY_SNAPSHOT_WIDTHS),
        "csp_clean": True,
        "notes": "Main Evolve studio workspace surface",
    },
    {
        "name": "selfware_phi_companion",
        "route": "/phi/",
        "widths": list(PERCY_SNAPSHOT_WIDTHS),
        "csp_clean": True,
        "notes": "Phi parametric fox companion & caption surface",
    },
    {
        "name": "selfware_phi_gallery",
        "route": "/phi/gallery.html",
        "widths": list(PERCY_SNAPSHOT_WIDTHS),
        "csp_clean": True,
        "notes": "12-mood and 10-viseme Phi expression gallery",
    },
    {
        "name": "selfware_phi_scenarios",
        "route": "/phi/scenarios.html",
        "widths": list(PERCY_SNAPSHOT_WIDTHS),
        "csp_clean": False,
        "notes": "Situation validation surface (flags inline module CSP issue at line 42 under script-src 'self')",
    },
)


def _normalize_os(raw_os: str) -> str:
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
    raise ValueError(f"Unsupported OS '{raw_os}'")


def build_percy_integration_payload(
    *,
    project_name: str = "Selfware-Pillar3-Visual",
    detected_language: str = "python",
    automation_framework: str = "playwright",
    testing_framework: str = "pytest",
    integration_type: str = "web",
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `percyVisualTestIntegrationAgent`."""
    if integration_type not in ("web", "automate"):
        raise ValueError(f"integration_type must be 'web' or 'automate', got {integration_type!r}")
    if automation_framework not in ("playwright", "selenium"):
        raise ValueError(f"automation_framework must be 'playwright' or 'selenium', got {automation_framework!r}")
    return {
        "projectName": project_name.strip(),
        "detectedLanguage": detected_language.strip(),
        "detectedBrowserAutomationFramework": automation_framework,
        "detectedTestingFramework": testing_framework.strip(),
        "integrationType": integration_type,
    }


def build_percy_scan_payload(
    *,
    project_name: str = "Selfware-Pillar3-Visual",
    integration_type: str = "web",
    percy_run_command: Optional[str] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `runPercyScan`."""
    if integration_type not in ("web", "automate"):
        raise ValueError(f"integration_type must be 'web' or 'automate', got {integration_type!r}")
    payload: Dict[str, Any] = {
        "projectName": project_name.strip(),
        "integrationType": integration_type,
    }
    if percy_run_command:
        payload["percyRunCommand"] = percy_run_command.strip()
    return payload


def build_percy_approval_payload(build_id: str, action: str = "approve") -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `managePercyBuildApproval`."""
    cleaned_id = build_id.strip()
    if not cleaned_id:
        raise ValueError("build_id must be non-empty")
    if action not in ("approve", "unapprove", "reject"):
        raise ValueError(f"action must be approve|unapprove|reject, got {action!r}")
    return {
        "buildId": cleaned_id,
        "action": action,
    }


def percy_env_ready() -> Tuple[bool, Optional[str]]:
    """Report whether `PERCY_TOKEN` is set in environment without fabricating availability."""
    if not os.environ.get("PERCY_TOKEN", "").strip():
        return False, "PERCY_TOKEN not set in environment"
    return True, None


def build_percy_receipt(
    *,
    slug: str,
    session_id: str,
    os_name: str,
    snapshots_count: int,
    diff_count: int = 0,
    approved: bool = True,
    build_id: Optional[str] = None,
    routes: Optional[List[str]] = None,
    status: str = "passed",
    probed_at_ms: Optional[int] = None,
    provenance: Optional[str] = None,
    runner: Optional[str] = None,
) -> Dict[str, Any]:
    """Build a fail-closed `"percy"` `BrowserStackSessionReceipt`."""
    cleaned_slug = slug.strip()
    if not cleaned_slug:
        raise ValueError("slug must be non-empty")
    cleaned_session = session_id.strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be non-empty without whitespace/control characters")
    if status.strip().lower() != "passed":
        raise ValueError(f"build_percy_receipt requires status='passed', got {status!r}")
    if isinstance(snapshots_count, bool) or not isinstance(snapshots_count, int) or snapshots_count <= 0:
        raise ValueError(f"snapshots_count must be > 0, got {snapshots_count!r}")
    if isinstance(diff_count, bool) or not isinstance(diff_count, int) or diff_count != 0:
        raise ValueError(f"diff_count must be 0 for passed Percy receipt, got {diff_count!r}")
    if approved is not True:
        raise ValueError("approved must be True for passed Percy receipt")

    norm_os = _normalize_os(os_name)
    ts = int(time.time() * 1000) if probed_at_ms is None else probed_at_ms
    if isinstance(ts, bool) or not isinstance(ts, int) or ts <= 0:
        raise ValueError(f"probed_at_ms must be > 0, got {probed_at_ms!r}")

    if norm_os == "Linux (local/container)":
        prov_val = (provenance or "local_container").strip()
        runner_val = (runner or "local_percy_snapshot_capture").strip()
        combined = f"{prov_val} {runner_val}".lower()
        if "browserstack" in combined:
            raise ValueError("Linux receipt cannot claim browserstack provenance")
        if not any(tok in combined for tok in ("local", "container", "playwright", "docker", "podman")):
            raise ValueError("Linux receipt must declare local_container provenance")
    else:
        prov_val = (provenance or "browserstack").strip()
        runner_val = (runner or "browserstack_percy").strip()

    metrics: Dict[str, Any] = {
        "snapshots_count": snapshots_count,
        "diff_count": 0,
        "approved": True,
        "widths": list(PERCY_SNAPSHOT_WIDTHS),
        "routes": list(routes or [item["route"] for item in PERCY_SNAPSHOT_MANIFEST]),
        "probed_at_ms": ts,
    }
    if build_id:
        metrics["build_id"] = build_id.strip()

    return {
        "slug": cleaned_slug,
        "session_id": cleaned_session,
        "kind": "percy",
        "pillar": "percy",
        "os": norm_os,
        "status": "passed",
        "probed_at_ms": ts,
        "metrics": metrics,
        "provenance": prov_val,
        "runner": runner_val,
    }
