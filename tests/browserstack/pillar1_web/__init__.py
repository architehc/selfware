"""Pillar 1 — Web & Cross-Browser Testing harness (`Windows`, `OS X`, `iOS`, `Android`, `Linux (local/container)`)."""

from __future__ import annotations

from .linux_playwright import (
    discover_chromium_executable,
    playwright_installed,
    probe_evolve_and_native_apis,
    run_linux_playwright_suite,
)
from .matrix import (
    CSP_CLEAN_ROUTES,
    CSP_KNOWN_VIOLATION_ROUTES,
    FIVE_OS_FAMILIES,
    IOS_SAFARI_WEBDRIVER_WORKAROUNDS,
    build_devicecontrol_session_payload,
    build_five_os_web_matrix,
    build_web_receipt,
    evaluate_csp_console_errors,
    safari_safe_get_value,
    safari_safe_scroll_and_measure,
    safari_safe_submit,
    validate_web_probe_result,
)
from .proxy import LoopbackHostProxy, rewrite_loopback_headers

__all__ = [
    "CSP_CLEAN_ROUTES",
    "CSP_KNOWN_VIOLATION_ROUTES",
    "FIVE_OS_FAMILIES",
    "IOS_SAFARI_WEBDRIVER_WORKAROUNDS",
    "LoopbackHostProxy",
    "build_devicecontrol_session_payload",
    "build_five_os_web_matrix",
    "build_web_receipt",
    "discover_chromium_executable",
    "evaluate_csp_console_errors",
    "playwright_installed",
    "probe_evolve_and_native_apis",
    "rewrite_loopback_headers",
    "run_linux_playwright_suite",
    "safari_safe_get_value",
    "safari_safe_scroll_and_measure",
    "safari_safe_submit",
    "validate_web_probe_result",
]
