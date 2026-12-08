"""Pytest configuration & hooks for `pytest tests/e2e_mobile_suite` compatibility."""

from __future__ import annotations

import os
from typing import Any

import pytest

from .harness import PrereqMissingError


def pytest_addoption(parser: Any) -> None:
    parser.addoption(
        "--e2e-tier",
        action="store",
        choices=("1", "2", "3", "4", "all"),
        default="all",
        help="Tier filter: 1, 2, 3, 4, or all",
    )
    parser.addoption(
        "--strict-impl",
        action="store_true",
        default=False,
        help="Treat impl_milestone_pending PREREQ_MISSING as hard FAIL",
    )
    parser.addoption(
        "--live-seeker",
        action="store_true",
        default=False,
        help="Enable live physical Solana Seeker ADB verification checks",
    )
    parser.addoption(
        "--live-browserstack",
        action="store_true",
        default=False,
        help="Enable live BrowserStack device cloud checks when BS_USER/BS_KEY exist",
    )


def pytest_configure(config: Any) -> None:
    os.environ["SW_E2E_STRICT_IMPL"] = "1" if config.getoption("--strict-impl") else "0"
    os.environ["SW_E2E_LIVE_SEEKER"] = "1" if config.getoption("--live-seeker") else "0"
    os.environ["SW_E2E_LIVE_BROWSERSTACK"] = (
        "1" if config.getoption("--live-browserstack") else "0"
    )
    for mark_expr in (
        "tier1: Tier 1 isolated happy-path E2E tests",
        "tier2: Tier 2 boundary and negative E2E tests",
        "tier3: Tier 3 cross-feature pairwise E2E tests",
        "tier4: Tier 4 real-world application scenario E2E tests",
    ):
        config.addinivalue_line("markers", mark_expr)


def pytest_collection_modifyitems(config: Any, items: list) -> None:
    tier_opt = str(config.getoption("--e2e-tier")).strip().lower()
    if tier_opt in ("all", ""):
        return
    wanted = f"tier{tier_opt}"
    keep = []
    deselect = []
    for item in items:
        if wanted in item.keywords:
            keep.append(item)
        else:
            deselect.append(item)
    if deselect:
        config.hook.pytest_deselected(items=deselect)
        items[:] = keep


@pytest.hookimpl(tryfirst=True)
def pytest_runtest_makereport(item: Any, call: Any) -> Any:
    if call.when == "call" and call.excinfo is not None:
        exc = call.excinfo.value
        if isinstance(exc, PrereqMissingError):
            strict_impl = os.environ.get("SW_E2E_STRICT_IMPL") == "1"
            if strict_impl and exc.category == "impl_milestone_pending":
                return None  # Keep as FAIL
            pytest.skip(str(exc))
    return None
