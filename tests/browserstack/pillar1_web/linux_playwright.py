"""Local/container Linux Playwright Chromium runner for Pillar 1 (`Linux (local/container)`).

Top-level imports are strictly Python 3.9+ stdlib so `scripts/check_ci_parity.sh`
runs hermetically in a bare venv without `playwright` installed.
`playwright.sync_api` is lazy-imported strictly inside `run_linux_playwright_suite`.
"""

from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import shutil
import time
from typing import Any, Dict, List, Optional, Sequence, Tuple
import urllib.error
import urllib.request
import uuid

from .matrix import (
    CSP_CLEAN_ROUTES,
    CSP_KNOWN_VIOLATION_ROUTES,
    MOBILE_WEB_CAPABILITY_PROBE_JS,
    build_web_receipt,
    evaluate_csp_console_errors,
)

DEFAULT_CHROMIUM_CANDIDATES: Tuple[str, ...] = (
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
)


def discover_chromium_executable() -> Optional[str]:
    """Discover a local Chromium/Chrome binary for Playwright execution."""
    for env_key in (
        "SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH",
        "SELFWARE_CHROME_EXECUTABLE_PATH",
    ):
        val = os.environ.get(env_key, "").strip()
        if val and Path(val).is_file():
            return val

    for cache_root in (
        Path.home() / "Library" / "Caches" / "ms-playwright",
        Path.home() / ".cache" / "ms-playwright",
    ):
        if cache_root.is_dir():
            patterns = (
                "chromium-*/chrome-mac*/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
                "chromium-*/chrome-mac*/Chromium.app/Contents/MacOS/Chromium",
                "chromium-*/chrome-linux*/chrome",
                "chromium_headless_shell-*/chrome-linux*/headless_shell",
            )
            for pattern in patterns:
                matches = sorted(cache_root.glob(pattern))
                for match in matches:
                    if match.is_file():
                        return str(match)

    for static_path in DEFAULT_CHROMIUM_CANDIDATES:
        if Path(static_path).is_file():
            return static_path

    for bin_name in ("chromium", "chromium-browser", "google-chrome", "chrome"):
        found = shutil.which(bin_name)
        if found:
            return found
    return None


def playwright_installed() -> bool:
    return importlib.util.find_spec("playwright") is not None


def _http_get_json(url: str, headers: Optional[Dict[str, str]] = None, timeout: float = 5.0) -> Dict[str, Any]:
    req = urllib.request.Request(url, headers=headers or {"Accept": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return {
            "status": resp.status,
            "body": json.loads(resp.read().decode("utf-8")),
        }


def probe_evolve_and_native_apis(
    evolve_base_url: str,
    *,
    native_base_url: Optional[str] = None,
    timeout: float = 5.0,
) -> Dict[str, Any]:
    """Verify `/api/workspace`, authenticated `/api/graph` (`x-selfware-session`), and optional `:8787` APIs."""
    evolve_root = evolve_base_url.rstrip("/")
    ws = _http_get_json(f"{evolve_root}/api/workspace", timeout=timeout)
    ws_body = ws["body"]
    session_token = str(ws_body.get("session_token") or "")
    graph_headers = {"Accept": "application/json"}
    if session_token:
        graph_headers["x-selfware-session"] = session_token
    graph = _http_get_json(f"{evolve_root}/api/graph", headers=graph_headers, timeout=timeout)

    out: Dict[str, Any] = {
        "workspace_status": ws["status"],
        "has_session_token": bool(session_token),
        "graph_status": graph["status"],
        "native": None,
    }
    if native_base_url:
        native_root = native_base_url.rstrip("/")
        health = _http_get_json(f"{native_root}/health", timeout=timeout)
        models = _http_get_json(f"{native_root}/v1/models", timeout=timeout)
        out["native"] = {
            "health_status": health["status"],
            "health": health["body"],
            "models_status": models["status"],
            "models": models["body"],
        }
    return out


def run_linux_playwright_suite(
    evolve_base_url: str,
    *,
    native_base_url: Optional[str] = None,
    routes: Optional[Sequence[str]] = None,
    viewport: Optional[Dict[str, int]] = None,
    executable_path: Optional[str] = None,
    slug: str = "linux_local_container_chromium",
    session_id: Optional[str] = None,
) -> Dict[str, Any]:
    """Execute Pillar 1 Linux/local Chromium checks via Playwright and emit a `desktop_web` receipt."""
    if not playwright_installed():
        return {
            "ok": False,
            "skipped": True,
            "reason": "playwright_not_installed",
            "message": "Install Python `playwright` to run local/container Chromium checks.",
        }

    resolved_exe = executable_path or discover_chromium_executable()
    if not resolved_exe:
        return {
            "ok": False,
            "skipped": True,
            "reason": "chromium_executable_not_found",
            "message": "Set SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH or install Chromium/Chrome.",
        }

    from playwright.sync_api import sync_playwright  # type: ignore[import-not-found]

    vp = viewport or {"width": 1280, "height": 800}
    target_routes = list(routes or [*CSP_CLEAN_ROUTES, *CSP_KNOWN_VIOLATION_ROUTES.keys()])
    evolve_root = evolve_base_url.rstrip("/")

    api_probe: Optional[Dict[str, Any]] = None
    try:
        api_probe = probe_evolve_and_native_apis(evolve_base_url, native_base_url=native_base_url)
    except (urllib.error.URLError, OSError, json.JSONDecodeError) as exc:
        api_probe = {"error": str(exc)}

    route_reports: List[Dict[str, Any]] = []
    primary_probe: Optional[Dict[str, Any]] = None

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
                console_errors: List[str] = []
                page.on(
                    "console",
                    lambda msg, errs=console_errors: errs.append(msg.text)
                    if msg.type == "error"
                    else None,
                )
                page.on(
                    "pageerror",
                    lambda exc, errs=console_errors: errs.append(str(exc)),
                )
                resp = page.goto(f"{evolve_root}{route}", wait_until="domcontentloaded", timeout=15000)
                page.wait_for_timeout(150)
                probe_res = page.evaluate(MOBILE_WEB_CAPABILITY_PROBE_JS)
                if route == "/" or primary_probe is None:
                    primary_probe = probe_res
                csp_eval = evaluate_csp_console_errors(route, console_errors)
                route_reports.append(
                    {
                        "route": route,
                        "http_status": resp.status if resp is not None else None,
                        "csp": csp_eval,
                        "probe": probe_res,
                    }
                )
                page.close()
        finally:
            browser.close()

    clean_routes_ok = all(
        rep["csp"]["ok"]
        for rep in route_reports
        if rep["route"] in CSP_CLEAN_ROUTES
    )
    resolved_session = session_id or f"pw_linux_{uuid.uuid4().hex[:12]}"
    receipt: Optional[Dict[str, Any]] = None
    if clean_routes_ok and primary_probe is not None:
        receipt = build_web_receipt(
            slug=slug,
            session_id=resolved_session,
            os_name="Linux (local/container)",
            web_probe=primary_probe,
            probed_at_ms=int(time.time() * 1000),
            provenance="local_container",
            runner="local_or_container_playwright_chromium",
        )

    return {
        "ok": clean_routes_ok and receipt is not None,
        "skipped": False,
        "executable_path": resolved_exe,
        "api_probe": api_probe,
        "route_reports": route_reports,
        "receipt": receipt,
    }
