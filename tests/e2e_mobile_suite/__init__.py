"""Opaque-box 4-tier E2E test suite for the privacy-first mobile Speech-IDE stack (Feature F11)."""

from __future__ import annotations

SUITE_NAME = "selfware-mobile-e2e-suite"
SCHEMA_VERSION = 1
EXPECTED_TIER_COUNTS = {
    1: 50,
    2: 50,
    3: 12,
    4: 6,
}
TOTAL_EXPECTED_TESTS = 118
