"""Pillar 4 Test Management (TM) canonical payloads and receipt builder.

Pure Python 3.9+ stdlib module (zero optional third-party dependencies).
"""

from __future__ import annotations

import time
from typing import Any, Dict, List, Optional, Sequence, Tuple

CANONICAL_PILLAR_TEST_CASES: Tuple[Dict[str, Any], ...] = (
    {
        "pillar": "pillar1_web",
        "name": "Pillar 1 Loopback Host Proxy & 5-OS Web Matrix",
        "priority": "High",
        "automation_status": "Automated",
        "tags": ["pillar1", "web", "evolve", "phi"],
        "steps": [
            {
                "step": "Start LoopbackHostProxy forwarding bs-local.com to EvolveServer 127.0.0.1:7777.",
                "result": "Proxy rewrites Host/Origin/Referer to loopback and preserves x-selfware-session (HTTP 200).",
            },
            {
                "step": "Run MOBILE_WEB_CAPABILITY_PROBE_JS and CSP console assertions on /, /phi/, /phi/gallery.html.",
                "result": "horizontalOverflow === false, phiOverlapPx === 0, zero CSP errors on clean routes.",
            },
        ],
    },
    {
        "pillar": "pillar2_mobile",
        "name": "Pillar 2 27-Widget Parity & 5 Real-World Device Conditions",
        "priority": "Critical",
        "automation_status": "Automated",
        "tags": ["pillar2", "appium", "mobile", "airgap"],
        "steps": [
            {
                "step": "Verify 27 declarative UiNodeKind widgets (excluding Grid) via XCUITest / UiAutomator2 / Appium.",
                "result": "All 27 widget selectors and interactive actions render cleanly with 0 B cloud egress.",
            },
            {
                "step": "Exercise biometric pass/fail, media:// camera injection, GPS, battery/thermal telemetry, and 2G-5G throttling.",
                "result": "Android displays AIR-GAP 0 B OK / OS TX UNSUPPORTED; iOS displays HARD-LOCKED (UNMEASURED).",
            },
        ],
    },
    {
        "pillar": "pillar3_quality",
        "name": "Pillar 3 Percy Visual, WCAG 2.2 AA & Load SLA Verification",
        "priority": "High",
        "automation_status": "Automated",
        "tags": ["pillar3", "percy", "wcag22aa", "load"],
        "steps": [
            {
                "step": "Capture Percy snapshots across 375/1280/1920 widths and run WCAG 2.2 AA DOM/cloud audit.",
                "result": "diff_count == 0 (approved) and critical_issues == 0, serious_issues == 0.",
            },
            {
                "step": "Benchmark /health, /v1/models, /api/workspace, and /api/graph.",
                "result": "requests_total > 0, error_rate_pct <= 5.0, finite p95_latency_ms > 0.",
            },
        ],
    },
    {
        "pillar": "pillar4_tm_ai",
        "name": "Pillar 4 Test Management Sync, TRA RCA & Advisory Self-Healing",
        "priority": "Medium",
        "automation_status": "Automated",
        "tags": ["pillar4", "tm", "tra", "rca", "self-healing"],
        "steps": [
            {
                "step": "Sync canonical test cases and test run results into BrowserStack Test Management.",
                "result": "test_run_id created with failed_cases == 0 and valid test_management receipt ingested.",
            },
            {
                "step": "Query TRA build insights/RCA (<= 3 numeric test IDs) and build read-only self-healing plan.",
                "result": "Advisory healing report produced without mutating tracked repository files.",
            },
        ],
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


def build_create_project_or_folder_payload(
    *,
    project_name: Optional[str] = None,
    project_identifier: Optional[str] = None,
    folder_name: Optional[str] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack TM MCP `createProjectOrFolder`."""
    if not (project_name and project_name.strip()) and not (project_identifier and project_identifier.strip()):
        raise ValueError("Provide project_name or project_identifier")
    payload: Dict[str, Any] = {}
    if project_name and project_name.strip():
        payload["project_name"] = project_name.strip()
    if project_identifier and project_identifier.strip():
        payload["project_identifier"] = project_identifier.strip()
    if folder_name and folder_name.strip():
        payload["folder_name"] = folder_name.strip()
    return payload


def build_create_test_case_payload(
    *,
    project_identifier: str,
    folder_id: str,
    name: str,
    steps: Sequence[Dict[str, str]],
    automation_status: str = "Automated",
    priority: str = "High",
    tags: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack TM MCP `createTestCase`."""
    proj = project_identifier.strip()
    if not proj.startswith("PR-"):
        raise ValueError(f"project_identifier must look like 'PR-...', got {project_identifier!r}")
    fld = str(folder_id).strip()
    if not fld:
        raise ValueError("folder_id must be non-empty")
    cleaned_name = name.strip()
    if not cleaned_name:
        raise ValueError("test case name must be non-empty")
    if not steps:
        raise ValueError("test_case_steps must be non-empty")
    normalized_steps: List[Dict[str, str]] = []
    for item in steps:
        st = str(item.get("step") or "").strip()
        res = str(item.get("result") or "").strip()
        if not st or not res:
            raise ValueError(f"Each test_case_step requires non-empty step and result: {item!r}")
        normalized_steps.append({"step": st, "result": res})

    return {
        "project_identifier": proj,
        "folder_id": fld,
        "name": cleaned_name,
        "test_case_steps": normalized_steps,
        "automation_status": automation_status.strip(),
        "priority": priority.strip(),
        "tags": [t.strip() for t in (tags or ()) if t.strip()],
    }


def build_create_test_run_payload(
    *,
    project_identifier: str,
    run_name: str,
    run_state: str = "In Progress",
    test_cases: Optional[Sequence[str]] = None,
    folder_ids: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack TM MCP `createTestRun`."""
    proj = project_identifier.strip()
    if not proj.startswith("PR-"):
        raise ValueError(f"project_identifier must look like 'PR-...', got {project_identifier!r}")
    cleaned_name = run_name.strip()
    if not cleaned_name:
        raise ValueError("test_run.name must be non-empty")
    cases_list = [c.strip() for c in (test_cases or ()) if c.strip()]
    folders_list = [str(f).strip() for f in (folder_ids or ()) if str(f).strip()]
    if not cases_list and not folders_list:
        raise ValueError("Provide at least one test_case or folder_id for createTestRun")

    return {
        "project_identifier": proj,
        "test_run": {
            "name": cleaned_name,
            "run_state": run_state.strip(),
            "test_cases": cases_list,
            "folder_ids": folders_list,
        },
    }


def build_add_test_result_payload(
    *,
    project_identifier: str,
    test_run_id: str,
    test_case_id: str,
    status: str = "passed",
    description: str = "",
) -> Dict[str, Any]:
    """Build payload matching BrowserStack TM MCP `addTestResult`."""
    proj = project_identifier.strip()
    run_id = test_run_id.strip()
    case_id = test_case_id.strip()
    if not proj.startswith("PR-"):
        raise ValueError(f"project_identifier must look like 'PR-...', got {project_identifier!r}")
    if not run_id.startswith("TR-"):
        raise ValueError(f"test_run_id must look like 'TR-...', got {test_run_id!r}")
    if not case_id.startswith("TC-"):
        raise ValueError(f"test_case_id must look like 'TC-...', got {test_case_id!r}")
    norm_status = status.strip().lower()
    if norm_status not in ("passed", "failed", "blocked", "retest", "skipped", "untested"):
        raise ValueError(f"Unsupported TM test_result status '{status}'")
    return {
        "project_identifier": proj,
        "test_run_id": run_id,
        "test_case_id": case_id,
        "test_result": {
            "status": norm_status,
            "description": description.strip(),
        },
    }


def build_test_management_receipt(
    *,
    slug: str,
    session_id: str,
    os_name: str,
    test_run_id: str,
    test_case_ids: Sequence[str],
    total_cases: Optional[int] = None,
    failed_cases: int = 0,
    status: str = "passed",
    probed_at_ms: Optional[int] = None,
    provenance: Optional[str] = None,
    runner: Optional[str] = None,
) -> Dict[str, Any]:
    """Build a fail-closed `"test_management"` `BrowserStackSessionReceipt`."""
    cleaned_slug = slug.strip()
    if not cleaned_slug:
        raise ValueError("slug must be non-empty")
    cleaned_session = session_id.strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be non-empty without whitespace/control characters")
    if status.strip().lower() != "passed":
        raise ValueError(f"build_test_management_receipt requires status='passed', got {status!r}")

    cleaned_run_id = test_run_id.strip()
    if not cleaned_run_id:
        raise ValueError("test_run_id must be non-empty")
    cleaned_cases = [c.strip() for c in test_case_ids if c.strip()]
    if not cleaned_cases:
        raise ValueError("test_case_ids must be non-empty")
    resolved_total = len(cleaned_cases) if total_cases is None else total_cases
    if isinstance(resolved_total, bool) or not isinstance(resolved_total, int) or resolved_total <= 0:
        raise ValueError(f"total_cases must be > 0, got {resolved_total!r}")
    if isinstance(failed_cases, bool) or not isinstance(failed_cases, int) or failed_cases != 0:
        raise ValueError(f"failed_cases must be 0 for passed test_management receipt, got {failed_cases!r}")

    norm_os = _normalize_os(os_name)
    ts = int(time.time() * 1000) if probed_at_ms is None else probed_at_ms
    if isinstance(ts, bool) or not isinstance(ts, int) or ts <= 0:
        raise ValueError(f"probed_at_ms must be > 0, got {probed_at_ms!r}")

    if norm_os == "Linux (local/container)":
        prov_val = (provenance or "local_container").strip()
        runner_val = (runner or "local_tm_sync_contract").strip()
        combined = f"{prov_val} {runner_val}".lower()
        if "browserstack" in combined:
            raise ValueError("Linux receipt cannot claim browserstack provenance")
        if not any(tok in combined for tok in ("local", "container", "playwright", "docker", "podman")):
            raise ValueError("Linux receipt must declare local_container provenance")
    else:
        prov_val = (provenance or "browserstack").strip()
        runner_val = (runner or "browserstack_test_management").strip()

    return {
        "slug": cleaned_slug,
        "session_id": cleaned_session,
        "kind": "test_management",
        "pillar": "test_management",
        "os": norm_os,
        "status": "passed",
        "probed_at_ms": ts,
        "metrics": {
            "test_run_id": cleaned_run_id,
            "test_case_ids": cleaned_cases,
            "total_cases": resolved_total,
            "failed_cases": 0,
            "probed_at_ms": ts,
        },
        "provenance": prov_val,
        "runner": runner_val,
    }
