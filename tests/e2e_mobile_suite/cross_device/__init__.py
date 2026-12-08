"""Cross-Device Peripherals, Workspace FS/SCM, Model Compatibility & Medical Micro-Apps E2E Suite.

Pure Python 3.9+ standard library (`unittest` + `ctypes`). Isolated from sibling
`tests/e2e_mobile_suite/*.py`, `tests/e2e_mobile_suite/medgemma/*`,
`scripts/run_layered_mobile_suite.py`, and `crates/selfware-mobile/tests/e2e_substrate_suite.rs`.
"""

from __future__ import annotations

from typing import Dict

SUITE_NAME = "cross-device-mobile-e2e-suite"
SCHEMA_VERSION = 1

# All 18 features from PROJECT.md § Feature Inventory & TEST_INFRA.md
FEATURES: Dict[str, str] = {
    "F01": "Multi-Target Capability Probing",
    "F02": "Dynamic Device-Specific Endpoint Prompt",
    "F03": "Interactive User Interface Toggles & Router Enforcement",
    "F04": "F5 Voice Budget & Offline TTS Guardrails",
    "F05": "Encrypted Virtual Workspace Filesystem",
    "F06": "Lightweight Vault SCM",
    "F07": "Workspace FS & SCM Bridges & Native UIs",
    "F08": "End-to-End Small-Model Micro-App Pipeline",
    "F09": "Medical Template: Clinical / Lab Vault",
    "F10": "Medical Template: Polypharmacy & Caregiver Slate",
    "F11": "Medical Template: 3 AM Pediatric Fever & Nursery Board",
    "F12": "Medical Template: Cardiometabolic & Bloodwork Vault",
    "F13": "Medical Template: Elder EOB / Scam Shield",
    "F14": "Medical Template: Burnable Confidant / Quiet Room",
    "F15": "Clinical Routing, HAI-DEF Guardrails & Multimodal Feasibility",
    "F16": "Pinned Model Catalog (4 GB + MedGemma 2 E4B + mmproj-F16)",
    "F17": "Live Device Model-Compatibility Checker",
    "F18": "Cross-Device E2E Verification & Release CI",
}

EXPECTED_TIER_MINS: Dict[int, int] = {
    1: 90,
    2: 90,
    3: 18,
    4: 9,
}

TOTAL_MIN_TESTS = sum(EXPECTED_TIER_MINS.values())  # 207
