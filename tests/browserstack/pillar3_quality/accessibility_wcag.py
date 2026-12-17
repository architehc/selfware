"""Pillar 3 WCAG 2.2 AA Accessibility scanner payloads, local Playwright DOM audit, and receipt builder.

Top-level imports are strictly Python 3.9+ stdlib (`playwright.sync_api` lazy-imported only
inside `run_local_playwright_wcag_audit`).
"""

from __future__ import annotations

import importlib.util
from pathlib import Path
import re
import sys
import time
from typing import Any, Dict, List, Optional, Sequence
import uuid

try:
    from ..pillar1_web.linux_playwright import discover_chromium_executable
except (ImportError, ValueError):
    _bs_root = str(Path(__file__).resolve().parents[1])
    if _bs_root not in sys.path:
        sys.path.insert(0, _bs_root)
    from pillar1_web.linux_playwright import discover_chromium_executable

WCAG_VERSION_DEFAULT: str = "wcag22aa"

WCAG_DOM_AUDIT_JS: str = """\
(() => {
  const doc = document;
  const html = doc.documentElement;
  const lang = (html && html.getAttribute('lang') || '').trim();
  const title = (doc.title || '').trim();

  const imgs = Array.from(doc.querySelectorAll('img'));
  const imagesMissingAlt = imgs
    .filter((el) => !el.hasAttribute('alt'))
    .map((el) => el.getAttribute('src') || '<img without src>');

  const buttons = Array.from(doc.querySelectorAll('button, [role="button"]'));
  const unnamedButtons = buttons.filter((el) => {
    const label = (el.getAttribute('aria-label') || '').trim();
    const labelledBy = (el.getAttribute('aria-labelledby') || '').trim();
    const titleAttr = (el.getAttribute('title') || '').trim();
    const text = (el.innerText || el.textContent || '').trim();
    return !(label || labelledBy || titleAttr || text);
  }).length;

  const inputs = Array.from(doc.querySelectorAll('input:not([type="hidden"]), select, textarea'));
  const unlabeledInputs = inputs.filter((el) => {
    const id = el.getAttribute('id');
    const hasForLabel = id ? Boolean(doc.querySelector(`label[for="${CSS.escape(id)}"]`)) : false;
    const wrappedLabel = Boolean(el.closest('label'));
    const aria = (el.getAttribute('aria-label') || el.getAttribute('aria-labelledby') || '').trim();
    const titleAttr = (el.getAttribute('title') || '').trim();
    return !(hasForLabel || wrappedLabel || aria || titleAttr);
  }).length;

  const landmarksCount = doc.querySelectorAll('main, [role="main"], header, nav, [role="navigation"]').length;

  const idCounts = new Map();
  for (const el of doc.querySelectorAll('[id]')) {
    const id = el.getAttribute('id');
    if (!id) continue;
    idCounts.set(id, (idCounts.get(id) || 0) + 1);
  }
  const duplicateIds = Array.from(idCounts.entries())
    .filter(([, cnt]) => cnt > 1)
    .map(([id]) => id);

  const vw = window.innerWidth || (html ? html.clientWidth : 0) || 0;
  const scrollW = html ? html.scrollWidth : 0;
  const horizontalOverflow = Boolean(vw > 0 && scrollW > vw);

  return {
    lang,
    title,
    imagesTotal: imgs.length,
    imagesMissingAlt,
    buttonsTotal: buttons.length,
    unnamedButtons,
    inputsTotal: inputs.length,
    unlabeledInputs,
    landmarksCount,
    duplicateIds,
    horizontalOverflow,
  };
})();
"""

_BUILD_ID_RE = re.compile(r"^[a-z0-9]{40}$")
_UUID_RE = re.compile(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")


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


def build_start_accessibility_scan_payload(
    *,
    name: str,
    page_url: str,
    wcag_version: str = WCAG_VERSION_DEFAULT,
    local_identifier: Optional[str] = None,
    best_practices: bool = True,
    needs_review: bool = False,
    advanced_rules: bool = True,
    experimental_rules: bool = False,
    screen_reader: Optional[str] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `startAccessibilityScan`."""
    cleaned_name = name.strip()
    cleaned_url = page_url.strip()
    if not cleaned_name:
        raise ValueError("Accessibility scan `name` must be non-empty")
    if not (cleaned_url.startswith("http://") or cleaned_url.startswith("https://")):
        raise ValueError(f"Accessibility scan `page_url` must be http(s), got {page_url!r}")
    payload: Dict[str, Any] = {
        "name": cleaned_name,
        "pageURL": cleaned_url,
        "wcagVersion": wcag_version.strip() or WCAG_VERSION_DEFAULT,
        "bestPractices": bool(best_practices),
        "needsReview": bool(needs_review),
        "advancedRules": bool(advanced_rules),
        "experimentalRules": bool(experimental_rules),
    }
    if local_identifier and local_identifier.strip():
        payload["localIdentifier"] = local_identifier.strip()
    if screen_reader is not None:
        if screen_reader not in ("NVDA", "VO"):
            raise ValueError(f"screenReader must be 'NVDA' or 'VO', got {screen_reader!r}")
        payload["screenReader"] = screen_reader
    return payload


def build_fetch_accessibility_issues_payload(
    *,
    scan_id: Optional[str] = None,
    scan_run_id: Optional[str] = None,
    build_id: Optional[str] = None,
    app_report_id: Optional[str] = None,
    report_url: Optional[str] = None,
    fix_workflow: bool = False,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `fetchAccessibilityIssues`."""
    payload: Dict[str, Any] = {"fixWorkflow": bool(fix_workflow)}
    if scan_id:
        payload["scanId"] = scan_id.strip()
    if scan_run_id:
        payload["scanRunId"] = scan_run_id.strip()
    if build_id:
        cleaned_build = build_id.strip()
        if not _BUILD_ID_RE.match(cleaned_build):
            raise ValueError(f"buildId must match ^[a-z0-9]{{40}}$, got {build_id!r}")
        payload["buildId"] = cleaned_build
    if app_report_id:
        cleaned_app = app_report_id.strip()
        if not _UUID_RE.match(cleaned_app):
            raise ValueError(f"appReportId must be a UUID, got {app_report_id!r}")
        payload["appReportId"] = cleaned_app
    if report_url:
        payload["reportUrl"] = report_url.strip()

    if not any(k in payload for k in ("scanId", "scanRunId", "buildId", "appReportId", "reportUrl")):
        raise ValueError("Provide at least one of scan_id, scan_run_id, build_id, app_report_id, or report_url")
    return payload


def evaluate_wcag_dom_audit(audit: Dict[str, Any]) -> Dict[str, Any]:
    """Evaluate raw DOM accessibility telemetry against critical/serious WCAG rules."""
    if not isinstance(audit, dict):
        raise ValueError("audit must be a dict")
    critical = 0
    serious = 0
    findings: List[str] = []

    if not str(audit.get("lang") or "").strip():
        serious += 1
        findings.append("missing <html lang>")
    if not str(audit.get("title") or "").strip():
        serious += 1
        findings.append("missing <title>")

    missing_alt = audit.get("imagesMissingAlt") or []
    if missing_alt:
        critical += len(missing_alt)
        findings.append(f"images missing alt attribute: {len(missing_alt)}")

    unnamed_btns = int(audit.get("unnamedButtons") or 0)
    if unnamed_btns > 0:
        critical += unnamed_btns
        findings.append(f"unnamed interactive buttons: {unnamed_btns}")

    unlabeled_inputs = int(audit.get("unlabeledInputs") or 0)
    if unlabeled_inputs > 0:
        critical += unlabeled_inputs
        findings.append(f"unlabeled form inputs: {unlabeled_inputs}")

    dup_ids = audit.get("duplicateIds") or []
    if dup_ids:
        serious += len(dup_ids)
        findings.append(f"duplicate DOM ids: {dup_ids}")

    if int(audit.get("landmarksCount") or 0) <= 0:
        serious += 1
        findings.append("missing landmark region (main/header/nav)")

    if audit.get("horizontalOverflow") is True:
        serious += 1
        findings.append("horizontal overflow detected")

    return {
        "wcag_passed": critical == 0 and serious == 0,
        "critical_issues": critical,
        "serious_issues": serious,
        "findings": findings,
    }


def run_local_playwright_wcag_audit(
    base_url: str,
    *,
    routes: Optional[Sequence[str]] = None,
    viewport: Optional[Dict[str, int]] = None,
    executable_path: Optional[str] = None,
    slug: str = "linux_local_container_wcag",
    session_id: Optional[str] = None,
) -> Dict[str, Any]:
    """Run local Chromium Playwright DOM WCAG audit across routes and emit an `accessibility` receipt."""
    if importlib.util.find_spec("playwright") is None:
        return {"ok": False, "skipped": True, "reason": "playwright_not_installed"}
    resolved_exe = executable_path or discover_chromium_executable()
    if not resolved_exe:
        return {"ok": False, "skipped": True, "reason": "chromium_executable_not_found"}

    from playwright.sync_api import sync_playwright  # type: ignore[import-not-found]

    root = base_url.rstrip("/")
    target_routes = list(routes or ("/", "/phi/", "/phi/gallery.html"))
    vp = viewport or {"width": 1280, "height": 800}

    route_results: List[Dict[str, Any]] = []
    total_critical = 0
    total_serious = 0

    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path=resolved_exe,
            headless=True,
            args=["--no-sandbox", "--disable-dev-shm-usage"],
        )
        try:
            context = browser.new_context(viewport=vp)
            for route in target_routes:
                page = context.new_page()
                page.goto(f"{root}{route}", wait_until="domcontentloaded", timeout=15000)
                page.wait_for_timeout(120)
                dom_audit = page.evaluate(WCAG_DOM_AUDIT_JS)
                evaluated = evaluate_wcag_dom_audit(dom_audit)
                total_critical += evaluated["critical_issues"]
                total_serious += evaluated["serious_issues"]
                route_results.append({"route": route, "dom_audit": dom_audit, "evaluation": evaluated})
                page.close()
        finally:
            browser.close()

    wcag_ok = total_critical == 0 and total_serious == 0
    receipt: Optional[Dict[str, Any]] = None
    if wcag_ok:
        receipt = build_accessibility_receipt(
            slug=slug,
            session_id=session_id or f"a11y_pw_{uuid.uuid4().hex[:12]}",
            os_name="Linux (local/container)",
            critical_issues=0,
            serious_issues=0,
            wcag_passed=True,
            wcag_version=WCAG_VERSION_DEFAULT,
            routes=target_routes,
            probed_at_ms=int(time.time() * 1000),
            provenance="local_container",
            runner="local_or_container_playwright_wcag_audit",
        )

    return {
        "ok": wcag_ok,
        "skipped": False,
        "critical_issues": total_critical,
        "serious_issues": total_serious,
        "route_results": route_results,
        "receipt": receipt,
    }


def build_accessibility_receipt(
    *,
    slug: str,
    session_id: str,
    os_name: str,
    critical_issues: int = 0,
    serious_issues: int = 0,
    wcag_passed: bool = True,
    wcag_version: str = WCAG_VERSION_DEFAULT,
    routes: Optional[List[str]] = None,
    status: str = "passed",
    probed_at_ms: Optional[int] = None,
    provenance: Optional[str] = None,
    runner: Optional[str] = None,
) -> Dict[str, Any]:
    """Build a fail-closed `"accessibility"` `BrowserStackSessionReceipt`."""
    cleaned_slug = slug.strip()
    if not cleaned_slug:
        raise ValueError("slug must be non-empty")
    cleaned_session = session_id.strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be non-empty without whitespace/control characters")
    if status.strip().lower() != "passed":
        raise ValueError(f"build_accessibility_receipt requires status='passed', got {status!r}")
    if wcag_passed is not True:
        raise ValueError("wcag_passed must be True")
    if isinstance(critical_issues, bool) or not isinstance(critical_issues, int) or critical_issues != 0:
        raise ValueError(f"critical_issues must be 0, got {critical_issues!r}")
    if isinstance(serious_issues, bool) or not isinstance(serious_issues, int) or serious_issues != 0:
        raise ValueError(f"serious_issues must be 0, got {serious_issues!r}")

    norm_os = _normalize_os(os_name)
    ts = int(time.time() * 1000) if probed_at_ms is None else probed_at_ms
    if isinstance(ts, bool) or not isinstance(ts, int) or ts <= 0:
        raise ValueError(f"probed_at_ms must be > 0, got {probed_at_ms!r}")

    if norm_os == "Linux (local/container)":
        prov_val = (provenance or "local_container").strip()
        runner_val = (runner or "local_or_container_playwright_wcag_audit").strip()
        combined = f"{prov_val} {runner_val}".lower()
        if "browserstack" in combined:
            raise ValueError("Linux receipt cannot claim browserstack provenance")
        if not any(tok in combined for tok in ("local", "container", "playwright", "docker", "podman")):
            raise ValueError("Linux receipt must declare local_container provenance")
    else:
        prov_val = (provenance or "browserstack").strip()
        runner_val = (runner or "browserstack_accessibility").strip()

    return {
        "slug": cleaned_slug,
        "session_id": cleaned_session,
        "kind": "accessibility",
        "pillar": "accessibility",
        "os": norm_os,
        "status": "passed",
        "probed_at_ms": ts,
        "metrics": {
            "wcag_passed": True,
            "wcag_version": wcag_version,
            "critical_issues": 0,
            "serious_issues": 0,
            "routes": list(routes or ["/", "/phi/", "/phi/gallery.html"]),
            "probed_at_ms": ts,
        },
        "provenance": prov_val,
        "runner": runner_val,
    }
