"""Pillar 3 — Visual Regression (Percy), WCAG 2.2 AA Accessibility, and Load/Performance."""

from __future__ import annotations

from .accessibility_wcag import (
    WCAG_DOM_AUDIT_JS,
    WCAG_VERSION_DEFAULT,
    build_accessibility_receipt,
    build_fetch_accessibility_issues_payload,
    build_start_accessibility_scan_payload,
    evaluate_wcag_dom_audit,
    run_local_playwright_wcag_audit,
)
from .load_bench import (
    DEFAULT_LOAD_TARGETS,
    build_create_load_test_payload,
    build_load_test_receipt,
    evaluate_load_sla,
    render_k6_script,
    render_locustfile,
    run_http_load_benchmark,
)
from .visual_percy import (
    PERCY_ALLOWED_HOSTNAMES,
    PERCY_SNAPSHOT_MANIFEST,
    PERCY_SNAPSHOT_WIDTHS,
    build_percy_approval_payload,
    build_percy_integration_payload,
    build_percy_receipt,
    build_percy_scan_payload,
    percy_env_ready,
)

__all__ = [
    "DEFAULT_LOAD_TARGETS",
    "PERCY_ALLOWED_HOSTNAMES",
    "PERCY_SNAPSHOT_MANIFEST",
    "PERCY_SNAPSHOT_WIDTHS",
    "WCAG_DOM_AUDIT_JS",
    "WCAG_VERSION_DEFAULT",
    "build_accessibility_receipt",
    "build_create_load_test_payload",
    "build_fetch_accessibility_issues_payload",
    "build_load_test_receipt",
    "build_percy_approval_payload",
    "build_percy_integration_payload",
    "build_percy_receipt",
    "build_percy_scan_payload",
    "build_start_accessibility_scan_payload",
    "evaluate_load_sla",
    "evaluate_wcag_dom_audit",
    "percy_env_ready",
    "render_k6_script",
    "render_locustfile",
    "run_http_load_benchmark",
    "run_local_playwright_wcag_audit",
]
