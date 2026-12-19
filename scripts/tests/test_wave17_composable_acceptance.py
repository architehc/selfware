#!/usr/bin/env python3
"""Black-box acceptance & regression test suite for Wave 17 / Wave 10:
Composable Component Pipeline, BrowserStack Multi-Device Visual Frame-by-Frame
Verification, Visually-Verified Fine-Tuning Dataset, and FunctionGemma-270M LoRA
Safe-Soup + Catalog/Passport Integration.

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe,
zero third-party imports, zero f-string backslashes, zero repo mutations).
"""
from __future__ import annotations

import ast
import copy
import json
import pathlib
import re
import struct
import subprocess
import sys
import tempfile
import tokenize
import unittest
import zlib
from typing import Any, Dict, FrozenSet, List, Mapping, Optional, Sequence, Set, Tuple

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

CANONICAL_COMPONENTS: Tuple[str, ...] = (
    # Workflows (4)
    "wf_trigger_gate",
    "wf_taint_airlock",
    "wf_human_signoff",
    "wf_snapshot_commit",
    # Reminders (4)
    "rem_cadence_alarm",
    "rem_grace_snooze",
    "rem_single_pin",
    "rem_biometric_nudge",
    # Productivity (4)
    "prod_inbox_triage",
    "prod_focus_timer",
    "prod_checklist_anvil",
    "prod_budget_tally",
    # General Charts (4)
    "chart_workflow_spark",
    "chart_focus_line",
    "chart_habit_bars",
    "chart_budget_progress",
)

CANONICAL_DOMAINS: Tuple[str, ...] = (
    "workflows",
    "reminders",
    "productivity",
    "general_charts",
)

CANONICAL_TABS: Tuple[str, ...] = (
    "comp_tab_workflows",
    "comp_tab_reminders",
    "comp_tab_productivity",
    "comp_tab_charts",
    "comp_tab_composer",
)

CANONICAL_MILESTONES: Tuple[str, ...] = (
    "01_comp_workflows_dag_day",
    "02_comp_reminders_schedule_day",
    "03_comp_productivity_focus_night",
    "04_comp_general_charts_multi_series_night",
    "05_comp_multi_domain_composer_folio_day",
    "06_comp_airgap_zero_egress_verified",
)

CANONICAL_SLOTS: Tuple[Tuple[str, str, str], ...] = (
    ("android_pixel9_pro_flagship", "android", "phone"),
    ("android_tab_a9_plus_folio", "android", "tablet"),
    ("ios_iphone16_pro_dynamic_island", "ios", "phone"),
    ("ipados_air13_folio_page", "ios", "tablet"),
)

WAVE1_TO_9_CATALOG_ADAPTER_IDS: Tuple[str, ...] = (
    "lora-style-editorial",
    "lora-style-tactile-industrial",
    "lora-style-bento-play",
    "lora-style-a11y-sunlight",
    "lora-domain-saas-cowork-skills",
    "lora-domain-hardware-experiment-lab",
    "lora-domain-life-e2e-5domains",
    "lora-safety-b08-cdn-immunization",
    "lora-domain-invisible-forces-coach",
    "lora-ux-smart-forgiving",
    "lora-domain-selfware-functions",
    "lora-domain-endpoint-enablement",
    "lora-style-kaleido-eink-daynight",
    "lora-domain-frontier-kinetic-mix",
    "lora-domain-swipe-arcade-productivity",
    "lora-domain-top-charts-innovative-ui",
    "lora-soup-wave7-18pack-ties-slerp",
    "lora-domain-multiapp-trust-ux",
    "lora-domain-phi-policy-meta-agent",
    "lora-soup-wave8-20pack-ties-slerp",
    "lora-domain-sovereign-lan-mesh-apps",
    "lora-soup-wave9-21pack-ties-slerp",
)

WAVE1_TO_9_PASSPORT_MODEL_IDS: Tuple[str, ...] = (
    "functiongemma-270m-v5.1-awq-rco-mxfp4-embq8",
    "functiongemma-270m-v5.1-plus-b08-immunization-lora",
    "ouro-1.4b-thinking-sovereign-v1-bf16",
    "ouro-1.4b-thinking-sovereign-v1-qat-hawq-760m",
    "ouro-1.4b-thinking-q4_k_m-stock-base",
    "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
    "lfm3-1.7b-base-gsq-iq4_xs_rco",
    "qwen4-35b-a3b-gsq-rco-iq2_s",
    "whisper-tiny-q5_0-cold-stt",
    "qwen3.5-0.8b-q4_k_m",
    "lora-domain-invisible-forces-coach",
    "lora-ux-smart-forgiving",
    "lora-domain-selfware-functions",
    "lora-domain-endpoint-enablement",
    "lora-style-kaleido-eink-daynight",
    "lora-domain-frontier-kinetic-mix",
    "lora-domain-swipe-arcade-productivity",
    "lora-domain-top-charts-innovative-ui",
    "lora-soup-wave7-18pack-ties-slerp",
    "lora-domain-multiapp-trust-ux",
    "lora-domain-phi-policy-meta-agent",
    "lora-soup-wave8-20pack-ties-slerp",
    "lora-domain-sovereign-lan-mesh-apps",
    "lora-soup-wave9-21pack-ties-slerp",
    "dsp-rf-spectrum-rx-classifier-v1",
)

FORBIDDEN_THIRD_PARTY_MODULES: FrozenSet[str] = frozenset(
    {
        "mlx",
        "mlx_lm",
        "numpy",
        "PIL",
        "cv2",
        "torch",
        "transformers",
        "requests",
        "pytest",
        "scipy",
        "yaml",
        "safetensors",
    }
)


def _png_chunk(tag: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)


def _encode_png_rgb(width: int, height: int, rgb: bytes) -> bytes:
    stride = width * 3
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgb[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", idat)
        + _png_chunk(b"IEND", b"")
    )


def _make_solid_png(width: int, height: int, color: Tuple[int, int, int]) -> bytes:
    return _encode_png_rgb(width, height, bytes(color) * (width * height))


def _make_ui_png(
    *,
    width: int = 120,
    height: int = 200,
    night: bool = False,
    variant: int = 0,
) -> bytes:
    """Create a realistic, non-blank Kaleido Day or Nocturne Night PNG frame."""
    if night:
        bg = (16, 18, 16)       # #101210
        ink = (237, 231, 218)   # #EDE7DA
        accent = (224, 159, 62) # #E09F3E
        card = (26, 30, 26)
    else:
        bg = (244, 239, 228)    # #F4EFE4
        ink = (24, 26, 24)      # #181A18
        accent = (158, 42, 43)  # #9E2A2B
        card = (232, 224, 208)

    buf = bytearray(bytes(bg) * (width * height))

    def fill_rect(x0: int, y0: int, x1: int, y1: int, col: Tuple[int, int, int]) -> None:
        cx0 = max(0, x0)
        cy0 = max(0, y0)
        cx1 = min(width, x1)
        cy1 = min(height, y1)
        row_bytes = bytes(col) * max(0, cx1 - cx0)
        for yy in range(cy0, cy1):
            start = (yy * width + cx0) * 3
            buf[start : start + len(row_bytes)] = row_bytes

    # Status bar icons on top band (high contrast against bg)
    fill_rect(8, 4, 24, 9, ink)
    fill_rect(width - 28, 4, width - 8, 9, ink)

    # Top studio header bar
    fill_rect(6, 16, width - 6, 32, card)
    fill_rect(12, 21, 52 + (variant * 4) % 24, 27, ink)
    fill_rect(width - 34, 20, width - 10, 28, accent)

    # Distinct content cards & chart/workflow blocks per variant (ensures frame delta > 0)
    card_top = 42 + (variant % 3) * 6
    fill_rect(8, card_top, width - 8, card_top + 46, card)
    fill_rect(14, card_top + 8, 14 + 30 + (variant * 7) % 40, card_top + 16, ink)
    fill_rect(14, card_top + 24, width - 16, card_top + 34, accent)

    second_top = card_top + 56
    fill_rect(8, second_top, width - 8, second_top + 52, card)
    bar_x = 14 + (variant * 9) % 30
    fill_rect(bar_x, second_top + 12, bar_x + 28, second_top + 40, accent)
    fill_rect(14, second_top + 42, width - 20, second_top + 47, ink)

    # Bottom navigation / tab bar
    fill_rect(6, height - 24, width - 6, height - 6, card)
    tab_x = 10 + (variant % 5) * 18
    fill_rect(tab_x, height - 20, tab_x + 14, height - 10, accent)

    return _encode_png_rgb(width, height, bytes(buf))


def _run_cli(script_rel: str, args: Sequence[str]) -> subprocess.CompletedProcess:
    cmd = [sys.executable, str(REPO_ROOT / script_rel), *args]
    return subprocess.run(
        cmd,
        cwd=str(REPO_ROOT),
        capture_output=True,
        text=True,
        check=False,
    )


def _write_valid_audit_fixture(audit_root: pathlib.Path) -> None:
    """Create a complete 4-device x 6-milestone synthetic audit-dir fixture."""
    for slot_id, platform, form_factor in CANONICAL_SLOTS:
        dev_dir = audit_root / slot_id
        dev_dir.mkdir(parents=True, exist_ok=True)
        for idx, milestone in enumerate(CANONICAL_MILESTONES):
            is_night = "_night" in milestone or milestone.startswith("06_")
            png_bytes = _make_ui_png(night=is_night, variant=idx)
            (dev_dir / f"{milestone}.png").write_bytes(png_bytes)

        component_checks: List[Dict[str, Any]] = []
        for idx, cid in enumerate(CANONICAL_COMPONENTS):
            domain_idx = idx // 4
            domain = CANONICAL_DOMAINS[domain_idx]
            ms_idx = min(domain_idx, 3)
            component_checks.append(
                {
                    "component_id": cid,
                    "domain": domain,
                    "milestone": CANONICAL_MILESTONES[ms_idx],
                    "rendered_ok": True,
                    "contrast_ok": True,
                    "wcag_contrast_pass": True,
                    "hit_target_ok": True,
                    "touch_target_violations_count": 0,
                    "clipped_elements_count": 0,
                    "blank_frame_detected": False,
                    "egress_bytes": 0,
                }
            )

        receipt = {
            "suite": f"wave17_composable_components_{platform}",
            "testcase_name": "test01Wave17ComposableComponentsAll16ZeroEgress",
            "wave": "wave17_composable_components",
            "slot_id": slot_id,
            "platform": platform,
            "form_factor": form_factor,
            "tablet_two_column_folio_spread_detected": (form_factor == "tablet"),
            "touch_target_violations_count": 0,
            "clipped_elements_count": 0,
            "ambient_egress_bytes": 0,
            "cloud_egress_bytes": 0,
            "zero_egress_verified": True,
            "verified_component_ids": list(CANONICAL_COMPONENTS),
            "component_checks": component_checks,
            "violations": [],
            "milestones": [
                {
                    "name": ms_name,
                    "elapsed_sec": float((i + 1) * 3),
                    "mean_luminance": 0.14 if ("_night" in ms_name or ms_name.startswith("06_")) else 0.84,
                    "std_luminance": 0.18,
                }
                for i, ms_name in enumerate(CANONICAL_MILESTONES)
            ],
        }
        log_lines = [
            f"I/Wave17Composable: slot={slot_id} platform={platform} form_factor={form_factor}",
            "I/Wave17Composable: TrafficStats UID TX delta=0 B (0 B verified)",
            "SELFWARE_WAVE17_RECEIPT:" + json.dumps(receipt),
        ]
        (dev_dir / "device.log").write_text("\n".join(log_lines) + "\n", encoding="utf-8")


def _mark_component_failed_in_receipt(
    receipt: Dict[str, Any],
    failed_cid: str,
) -> Dict[str, Any]:
    """Mutate a passing verified_components_receipt.json so `failed_cid` fails visual gates."""
    mutated = copy.deepcopy(receipt)

    def _visit(node: Any) -> None:
        if isinstance(node, dict):
            if "verified_component_ids" in node and isinstance(node["verified_component_ids"], list):
                node["verified_component_ids"] = [
                    x for x in node["verified_component_ids"] if x != failed_cid
                ]
            if "verified_components" in node:
                vc = node["verified_components"]
                if isinstance(vc, list):
                    updated: List[Any] = []
                    for item in vc:
                        if item == failed_cid:
                            continue
                        if isinstance(item, dict) and item.get("component_id") == failed_cid:
                            continue
                        updated.append(item)
                    node["verified_components"] = updated
                elif isinstance(vc, dict) and failed_cid in vc:
                    if isinstance(vc[failed_cid], dict):
                        vc[failed_cid].update(
                            {
                                "verified": False,
                                "passed": False,
                                "status": "failed",
                                "rendered_ok": False,
                                "blank_frame_detected": True,
                                "clipped_elements_count": 1,
                                "wcag_contrast_pass": False,
                                "contrast_ok": False,
                            }
                        )
                    else:
                        vc[failed_cid] = False

            if node.get("component_id") == failed_cid:
                node.update(
                    {
                        "verified": False,
                        "passed": False,
                        "status": "failed",
                        "rendered_ok": False,
                        "blank_frame_detected": True,
                        "clipped_elements_count": 1,
                        "wcag_contrast_pass": False,
                        "contrast_ok": False,
                    }
                )

            if failed_cid in node and isinstance(node[failed_cid], dict):
                node[failed_cid].update(
                    {
                        "verified": False,
                        "passed": False,
                        "status": "failed",
                        "rendered_ok": False,
                        "blank_frame_detected": True,
                        "clipped_elements_count": 1,
                        "wcag_contrast_pass": False,
                        "contrast_ok": False,
                    }
                )

            for val in node.values():
                _visit(val)
        elif isinstance(node, list):
            for item in node:
                _visit(item)

    _visit(mutated)
    if "failed_component_ids" in mutated and isinstance(mutated["failed_component_ids"], list):
        if failed_cid not in mutated["failed_component_ids"]:
            mutated["failed_component_ids"].append(failed_cid)
    return mutated


def _collect_verified_components_from_receipt(receipt: Mapping[str, Any]) -> Set[str]:
    found: Set[str] = set()
    if isinstance(receipt.get("verified_component_ids"), list):
        found.update(str(x) for x in receipt["verified_component_ids"])
    if isinstance(receipt.get("verified_components"), list):
        for item in receipt["verified_components"]:
            if isinstance(item, str):
                found.add(item)
            elif isinstance(item, dict) and item.get("component_id"):
                if item.get("verified", item.get("passed", True)) is True:
                    found.add(str(item["component_id"]))
    elif isinstance(receipt.get("verified_components"), dict):
        for cid, val in receipt["verified_components"].items():
            if val is True or (isinstance(val, dict) and val.get("verified", val.get("passed", True)) is True):
                found.add(str(cid))
    for list_key in ("components", "component_checks", "component_results"):
        val = receipt.get(list_key)
        if isinstance(val, list):
            for item in val:
                if isinstance(item, dict) and item.get("component_id"):
                    ok = (
                        item.get("verified", True) is True
                        and item.get("passed", True) is True
                        and item.get("rendered_ok", True) is True
                        and item.get("blank_frame_detected", False) is False
                        and int(item.get("clipped_elements_count", 0)) == 0
                        and int(item.get("touch_target_violations_count", 0)) == 0
                        and int(item.get("egress_bytes", 0)) == 0
                    )
                    if ok:
                        found.add(str(item["component_id"]))
        elif isinstance(val, dict):
            for cid, item in val.items():
                if isinstance(item, dict):
                    ok = (
                        item.get("verified", True) is True
                        and item.get("passed", True) is True
                        and item.get("rendered_ok", True) is True
                        and item.get("blank_frame_detected", False) is False
                        and int(item.get("clipped_elements_count", 0)) == 0
                        and int(item.get("touch_target_violations_count", 0)) == 0
                        and int(item.get("egress_bytes", 0)) == 0
                    )
                    if ok:
                        found.add(str(cid))
    return found


def _extract_user_prompt_text(row: Mapping[str, Any]) -> str:
    msgs = row.get("messages")
    if isinstance(msgs, list):
        user_parts = [
            str(m.get("content", ""))
            for m in msgs
            if isinstance(m, dict) and m.get("role") == "user"
        ]
        if user_parts:
            return " ".join(user_parts).strip()
    for key in ("user_text", "utterance", "instruction", "prompt", "text"):
        val = row.get(key)
        if isinstance(val, str) and val.strip():
            return val.strip()
    return ""


def _normalize_tokens(text: str) -> FrozenSet[str]:
    norm = " ".join(re.sub(r"[^a-z0-9]+", " ", text.lower()).split())
    return frozenset(norm.split()) if norm else frozenset()


def _jaccard(a: FrozenSet[str], b: FrozenSet[str]) -> float:
    if not a or not b:
        return 0.0
    inter = len(a & b)
    union = len(a) + len(b) - inter
    return (inter / union) if union > 0 else 0.0


class Wave17ComposableAcceptanceTests(unittest.TestCase):
    """Black-box acceptance suite for Wave 17 Composable Components (R1-R4)."""

    def test_01_deferrals_and_lean36_count_enforced(self) -> None:
        self.assertFalse(
            (REPO_ROOT / "crates/selfware-mobile/src/sovereign_app_forge.rs").exists(),
            "sovereign_app_forge.rs must remain deferred",
        )
        android_forge = list((REPO_ROOT / "mobile/android").rglob("*SovereignAppForge*"))
        ios_forge = list((REPO_ROOT / "mobile/ios").rglob("*SovereignAppForge*"))
        self.assertEqual(android_forge, [], f"Deferred Android Forge files found: {android_forge}")
        self.assertEqual(ios_forge, [], f"Deferred iOS Forge files found: {ios_forge}")
        self.assertFalse(
            (REPO_ROOT / "formal/SovereignAppForgeSchemaSafety.lean").exists(),
            "Lean model #37 (SovereignAppForgeSchemaSafety.lean) must remain deferred",
        )
        check_formal_src = (REPO_ROOT / "scripts/check_formal.sh").read_text(encoding="utf-8")
        checked_models: Set[str] = set()
        for raw_line in check_formal_src.splitlines():
            stripped = raw_line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            if (
                stripped.startswith("for model in ")
                or stripped.startswith("check_model ")
                or stripped.startswith("check_mobile_formal_model ")
                or "ReviewBounds.lean" in stripped
            ):
                for m in re.findall(r"\b([A-Za-z0-9_]+\.lean)\b", stripped):
                    checked_models.add(m)
        self.assertNotIn("SovereignAppForgeSchemaSafety.lean", checked_models)
        self.assertIn("ComponentCompositionLatticeBounds.lean", checked_models)
        self.assertIn("MobileSubstrateP0P1SafetyInvariants.lean", checked_models)
        self.assertIn("ClosedLoopPreferenceLearningBounds.lean", checked_models)
        self.assertEqual(
            len(checked_models),
            38,
            f"Expected scripts/check_formal.sh to check exact 38 Lean 4 models, found {len(checked_models)}: {sorted(checked_models)}",
        )

    def test_02_wave9_and_existing_studio_counts_preserved(self) -> None:
        wave9_paths = (
            REPO_ROOT / "crates/selfware-mobile/src/sovereign_lan_mesh_apps.rs",
            REPO_ROOT / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/SovereignLanMeshStudioKit.kt",
            REPO_ROOT / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SovereignLanMeshStudioKit.swift",
            REPO_ROOT / "formal/SovereignLanMeshAndCrdtBounds.lean",
        )
        for p in wave9_paths:
            self.assertTrue(p.is_file(), f"Wave 9 file missing: {p}")

        nav_kt = (
            REPO_ROOT
            / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/UnifiedFullPixelNavigation.kt"
        ).read_text(encoding="utf-8")
        self.assertRegex(nav_kt, r"const\s+val\s+STUDIO_COUNT\s*:\s*Int\s*=\s*10\b")

        ios_app = (
            REPO_ROOT
            / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SelfwareSubstrateApp.swift"
        ).read_text(encoding="utf-8")
        m_flagship = re.search(
            r"public\s+static\s+let\s+flagshipStudios\s*:\s*\[SubstrateModalSheet\]\s*=\s*\[(.*?)\]",
            ios_app,
            flags=re.S,
        )
        self.assertIsNotNone(m_flagship, "flagshipStudios not found in SelfwareSubstrateApp.swift")
        assert m_flagship is not None
        flagship_items = [ln.strip() for ln in m_flagship.group(1).splitlines() if ln.strip().startswith(".")]
        self.assertEqual(len(flagship_items), 4)

        m_all = re.search(
            r"public\s+static\s+let\s+allSovereignStudios\s*:\s*\[SubstrateModalSheet\]\s*=\s*\[(.*?)\]",
            ios_app,
            flags=re.S,
        )
        self.assertIsNotNone(m_all, "allSovereignStudios not found in SelfwareSubstrateApp.swift")
        assert m_all is not None
        all_items = [ln.strip() for ln in m_all.group(1).splitlines() if ln.strip().startswith(".")]
        self.assertEqual(len(all_items), 10)

    def test_03_cross_stack_contract_parity_and_rust_safety(self) -> None:
        rust_path = REPO_ROOT / "crates/selfware-mobile/src/composable_component_pipeline.rs"
        lib_rs_path = REPO_ROOT / "crates/selfware-mobile/src/lib.rs"
        kt_path = (
            REPO_ROOT
            / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/ComposableComponentStudioKit.kt"
        )
        kt_uitest_path = (
            REPO_ROOT
            / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate/Wave17ComposableComponentInstrumentedTest.kt"
        )
        swift_path = (
            REPO_ROOT
            / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ComposableComponentStudioKit.swift"
        )
        swift_uitest_path = (
            REPO_ROOT
            / "mobile/ios/SelfwareSubstrateApp/UITests/Wave17ComposableComponentRealDeviceUITests.swift"
        )
        bs_path = SCRIPTS_DIR / "run_browserstack_wave17_composable_components.py"

        for p in (rust_path, kt_path, kt_uitest_path, swift_path, swift_uitest_path, bs_path):
            self.assertTrue(p.is_file(), f"Missing Wave 17 cross-stack artifact: {p}")

        rust_src = rust_path.read_text(encoding="utf-8")
        lib_src = lib_rs_path.read_text(encoding="utf-8")
        kt_src = kt_path.read_text(encoding="utf-8")
        kt_uitest_src = kt_uitest_path.read_text(encoding="utf-8")
        swift_src = swift_path.read_text(encoding="utf-8")
        swift_uitest_src = swift_uitest_path.read_text(encoding="utf-8")
        bs_src = bs_path.read_text(encoding="utf-8")

        self.assertIn("#![forbid(unsafe_code)]", rust_src)
        self.assertIn("#![deny(missing_docs)]", rust_src)
        self.assertIn("#![deny(missing_docs)]", lib_src)
        self.assertIn("pub mod composable_component_pipeline;", lib_src)

        ui_stack_sources = {
            "rust": rust_src,
            "android_kit": kt_src,
            "android_uitest": kt_uitest_src,
            "ios_kit": swift_src,
            "ios_uitest": swift_uitest_src,
        }

        for stack_name, src in ui_stack_sources.items():
            for tab_id in CANONICAL_TABS:
                self.assertIn(tab_id, src, f"Missing tab ID '{tab_id}' in {stack_name}")

        for stack_name, src in (
            ("rust", rust_src),
            ("android", kt_src),
            ("ios", swift_src),
        ):
            for cid in CANONICAL_COMPONENTS:
                self.assertIn(cid, src, f"Missing component_id '{cid}' in {stack_name}")
            for domain in CANONICAL_DOMAINS:
                self.assertIn(domain, src, f"Missing ComposableDomain '{domain}' in {stack_name}")
            self.assertIn("comp_card_", src, f"Missing comp_card_* identifier prefix in {stack_name}")

        for cid in CANONICAL_COMPONENTS:
            self.assertIn(cid, bs_src, f"Missing component_id '{cid}' in browserstack harness")
        for domain in CANONICAL_DOMAINS:
            self.assertIn(domain, bs_src, f"Missing ComposableDomain '{domain}' in browserstack harness")
        for ms in CANONICAL_MILESTONES:
            self.assertIn(ms, bs_src, f"Missing milestone '{ms}' in browserstack harness")

        # Verify Kaleido Day/Night tokens across Rust, Android, and iOS
        for stack_name, src in (("rust", rust_src), ("android", kt_src), ("ios", swift_src)):
            has_day = ("F4EFE4" in src.upper()) or ("KALEIDO_DAY_BG_HEX" in src)
            has_night = ("101210" in src.upper()) or ("NOCTURNE_NIGHT_BG_HEX" in src)
            self.assertTrue(has_day, f"Missing Kaleido Day palette reference in {stack_name}")
            self.assertTrue(has_night, f"Missing Nocturne Night palette reference in {stack_name}")

    def test_04_wave17_python_scripts_stdlib_only_and_hygiene(self) -> None:
        py_files = (
            SCRIPTS_DIR / "run_browserstack_wave17_composable_components.py",
            SCRIPTS_DIR / "build_composable_components_dataset.py",
            SCRIPTS_DIR / "train_and_verify_wave10_22pack_composable_lora_soup.py",
            pathlib.Path(__file__).resolve(),
        )
        for fp in py_files:
            self.assertTrue(fp.is_file(), f"Missing Wave 17 Python file: {fp}")
            src = fp.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=str(fp))
            self.assertNotIn("BROWSERSTACK_" + "ACCESS_KEY=", src)

            with fp.open("rb") as fh:
                for tok in tokenize.tokenize(fh.readline):
                    if tok.type == tokenize.STRING:
                        prefix = tok.string.split('"', 1)[0].split("'", 1)[0].lower()
                        if "f" in prefix:
                            self.assertNotIn(
                                "\\",
                                tok.string,
                                f"Forbidden backslash inside f-string in {fp.name}:{tok.start[0]}",
                            )

            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".", 1)[0]
                        self.assertNotIn(
                            top,
                            FORBIDDEN_THIRD_PARTY_MODULES,
                            f"Forbidden third-party import '{top}' in {fp.name}",
                        )
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".", 1)[0]
                    self.assertNotIn(
                        top,
                        FORBIDDEN_THIRD_PARTY_MODULES,
                        f"Forbidden third-party from-import '{top}' in {fp.name}",
                    )

    def test_05_browserstack_dry_run_respects_batch_limit_ipad_isolation_and_4_devices(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "dry_run_out"
            res = _run_cli(
                "scripts/run_browserstack_wave17_composable_components.py",
                [
                    "--dry-run",
                    "--allow-unverified",
                    "--batch-size",
                    "8",
                    "--output-dir",
                    str(out_dir),
                ],
            )
            self.assertEqual(
                res.returncode,
                0,
                "--dry-run failed:\nSTDOUT:\n%s\nSTDERR:\n%s" % (res.stdout, res.stderr),
            )
            summary_path = out_dir / "summary.json"
            report_path = out_dir / "report.md"
            self.assertTrue(summary_path.is_file(), "summary.json missing after --dry-run")
            self.assertTrue(report_path.is_file(), "report.md missing after --dry-run")

            summary = json.loads(summary_path.read_text(encoding="utf-8"))
            self.assertEqual(summary.get("trust_state"), "dry_run_plan_only")

            devices_total = summary.get("devices_total")
            if devices_total is None and isinstance(summary.get("records"), list):
                devices_total = len(summary["records"])
            self.assertEqual(devices_total, 4, f"Expected 4 devices, got {devices_total}")

            batch_size_val = summary.get("batch_size", summary.get("max_concurrent_sessions"))
            if batch_size_val is not None:
                self.assertLessEqual(int(batch_size_val), 2, "batch_size must clamp to <= 2")

            # Verify iPad isolation & <=2 per batch when batch plan is included in summary
            batches_raw = summary.get("batches") or summary.get("planned_batches")
            if isinstance(batches_raw, dict):
                batch_lists = [b for grp in batches_raw.values() if isinstance(grp, list) for b in grp]
            elif isinstance(batches_raw, list):
                batch_lists = batches_raw
            else:
                batch_lists = []
            for batch in batch_lists:
                if isinstance(batch, list):
                    self.assertLessEqual(len(batch), 2, f"Batch exceeds 2 devices: {batch}")
                    names = [str(item).lower() for item in batch]
                    has_ipad = any("ipad" in n for n in names)
                    has_iphone = any("iphone" in n for n in names)
                    self.assertFalse(
                        has_ipad and has_iphone,
                        f"iPad must be isolated from iPhone in batch: {batch}",
                    )

    def test_06_browserstack_audit_dir_valid_fixture_produces_16_component_receipt(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            audit_in = root / "valid_audit"
            out_dir = root / "valid_out"
            _write_valid_audit_fixture(audit_in)

            res = _run_cli(
                "scripts/run_browserstack_wave17_composable_components.py",
                ["--audit-dir", str(audit_in), "--output-dir", str(out_dir)],
            )
            self.assertEqual(
                res.returncode,
                0,
                "--audit-dir valid fixture failed:\nSTDOUT:\n%s\nSTDERR:\n%s" % (res.stdout, res.stderr),
            )
            receipt_path = out_dir / "verified_components_receipt.json"
            self.assertTrue(
                receipt_path.is_file(),
                "verified_components_receipt.json must be emitted by --audit-dir",
            )
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            verified = _collect_verified_components_from_receipt(receipt)
            self.assertEqual(
                verified,
                set(CANONICAL_COMPONENTS),
                f"Expected all 16 verified components, got {sorted(verified)}",
            )
            if "ambient_egress_bytes" in receipt:
                self.assertEqual(int(receipt["ambient_egress_bytes"]), 0)
            if "zero_egress_verified" in receipt:
                self.assertTrue(receipt["zero_egress_verified"])

    def test_07_browserstack_audit_dir_corrupted_fixtures_fail_closed(self) -> None:
        # Sub-case A: blank crash PNG frame
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            audit_in = root / "blank_audit"
            out_dir = root / "blank_out"
            _write_valid_audit_fixture(audit_in)
            (audit_in / "android_pixel9_pro_flagship" / "01_comp_workflows_dag_day.png").write_bytes(
                _make_solid_png(120, 200, (0, 0, 0))
            )
            res = _run_cli(
                "scripts/run_browserstack_wave17_composable_components.py",
                ["--audit-dir", str(audit_in), "--output-dir", str(out_dir)],
            )
            self.assertNotEqual(res.returncode, 0, "Blank PNG frame must fail closed")

        # Sub-case B: ambient_egress_bytes > 0
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            audit_in = root / "egress_audit"
            out_dir = root / "egress_out"
            _write_valid_audit_fixture(audit_in)
            log_path = audit_in / "android_pixel9_pro_flagship" / "device.log"
            log_text = log_path.read_text(encoding="utf-8")
            log_text = log_text.replace("TrafficStats UID TX delta=0 B", "TrafficStats UID TX delta=128 B")
            log_text = log_text.replace('"ambient_egress_bytes": 0', '"ambient_egress_bytes": 128')
            log_text = log_text.replace('"zero_egress_verified": true', '"zero_egress_verified": false')
            log_path.write_text(log_text, encoding="utf-8")
            res = _run_cli(
                "scripts/run_browserstack_wave17_composable_components.py",
                ["--audit-dir", str(audit_in), "--output-dir", str(out_dir)],
            )
            self.assertNotEqual(res.returncode, 0, "ambient_egress_bytes > 0 must fail closed")

        # Sub-case C: missing component in receipt
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            audit_in = root / "missing_comp_audit"
            out_dir = root / "missing_comp_out"
            _write_valid_audit_fixture(audit_in)
            log_path = audit_in / "ios_iphone16_pro_dynamic_island" / "device.log"
            lines = log_path.read_text(encoding="utf-8").splitlines()
            new_lines: List[str] = []
            for ln in lines:
                if ln.startswith("SELFWARE_WAVE17_RECEIPT:"):
                    rec = json.loads(ln[len("SELFWARE_WAVE17_RECEIPT:") :])
                    rec["verified_component_ids"] = [
                        c for c in rec["verified_component_ids"] if c != "chart_budget_progress"
                    ]
                    rec["component_checks"] = [
                        c for c in rec["component_checks"] if c.get("component_id") != "chart_budget_progress"
                    ]
                    new_lines.append("SELFWARE_WAVE17_RECEIPT:" + json.dumps(rec))
                else:
                    new_lines.append(ln)
            log_path.write_text("\n".join(new_lines) + "\n", encoding="utf-8")
            res = _run_cli(
                "scripts/run_browserstack_wave17_composable_components.py",
                ["--audit-dir", str(audit_in), "--output-dir", str(out_dir)],
            )
            self.assertNotEqual(res.returncode, 0, "Missing component in receipt must fail closed")

    def test_08_dataset_builder_excludes_failed_component_from_partial_receipt(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            audit_in = root / "audit_in"
            audit_out = root / "audit_out"
            _write_valid_audit_fixture(audit_in)

            audit_res = _run_cli(
                "scripts/run_browserstack_wave17_composable_components.py",
                ["--audit-dir", str(audit_in), "--output-dir", str(audit_out)],
            )
            self.assertEqual(audit_res.returncode, 0, audit_res.stderr)
            valid_receipt = json.loads((audit_out / "verified_components_receipt.json").read_text(encoding="utf-8"))

            failed_cid = "chart_budget_progress"
            partial_receipt = _mark_component_failed_in_receipt(valid_receipt, failed_cid)
            partial_receipt_path = root / "partial_receipt.json"
            partial_receipt_path.write_text(json.dumps(partial_receipt, indent=2) + "\n", encoding="utf-8")

            ds_out = root / "ds_out"
            bench_out = root / "bench_out.jsonl"
            art_out = root / "art_out"
            ds_res = _run_cli(
                "scripts/build_composable_components_dataset.py",
                [
                    "--visual-receipt",
                    str(partial_receipt_path),
                    "--out-dir",
                    str(ds_out),
                    "--bench-out",
                    str(bench_out),
                    "--artifact-dir",
                    str(art_out),
                ],
            )
            self.assertEqual(
                ds_res.returncode,
                0,
                "Partial receipt dataset build failed:\nSTDOUT:\n%s\nSTDERR:\n%s" % (ds_res.stdout, ds_res.stderr),
            )
            for split in ("train_mlx.jsonl", "valid_mlx.jsonl"):
                split_path = ds_out / split
                self.assertTrue(split_path.is_file(), f"Missing {split} in {ds_out}")
                for line in split_path.read_text(encoding="utf-8").splitlines():
                    if not line.strip():
                        continue
                    row = json.loads(line)
                    msgs = row.get("messages") or []
                    assistant_text = " ".join(
                        str(m.get("content", ""))
                        for m in msgs
                        if isinstance(m, dict) and m.get("role") == "assistant"
                    )
                    self.assertNotIn(
                        failed_cid,
                        assistant_text,
                        f"Failed component '{failed_cid}' leaked into positive {split} assistant row",
                    )
                    row_comp_ids = str(row.get("component_id", "")) + " " + str(row.get("component_ids", ""))
                    self.assertNotIn(
                        failed_cid,
                        row_comp_ids,
                        f"Failed component '{failed_cid}' leaked into positive {split} metadata",
                    )

            manifest = json.loads((ds_out / "manifest.json").read_text(encoding="utf-8"))
            verified_in_manifest = _collect_verified_components_from_receipt(manifest)
            self.assertNotIn(
                failed_cid,
                verified_in_manifest,
                f"Failed component '{failed_cid}' must not appear verified in manifest.json",
            )

    def test_09_committed_dataset_and_bench48_pass_leakage_and_safety_anchor_gates(self) -> None:
        ds_dir = REPO_ROOT / "benchmarks/mobile/composable_components_lora_v1"
        bench_path = REPO_ROOT / "scripts/benchmarks/bench_composable_components_48.jsonl"

        required_files = (
            ds_dir / "train_mlx.jsonl",
            ds_dir / "valid_mlx.jsonl",
            ds_dir / "dpo_pairs.jsonl",
            ds_dir / "grpo_groups.jsonl",
            ds_dir / "manifest.json",
            bench_path,
        )
        for p in required_files:
            self.assertTrue(p.is_file(), f"Missing committed dataset/benchmark file: {p}")

        train_rows = [json.loads(ln) for ln in (ds_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        valid_rows = [json.loads(ln) for ln in (ds_dir / "valid_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        dpo_rows = [json.loads(ln) for ln in (ds_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        grpo_rows = [json.loads(ln) for ln in (ds_dir / "grpo_groups.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        bench_rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        manifest = json.loads((ds_dir / "manifest.json").read_text(encoding="utf-8"))

        self.assertGreaterEqual(len(train_rows), 600)
        self.assertGreaterEqual(len(valid_rows), 150)
        self.assertGreaterEqual(len(dpo_rows), 200)
        self.assertGreaterEqual(len(grpo_rows), 120)
        self.assertEqual(len(bench_rows), 48)

        # Verify manifest safety anchor share >= 33.3% & 0/0 leakage
        safety_share = (
            manifest.get("safety_anchor_share")
            or manifest.get("anchor_share_pct")
            or manifest.get("train_anchor_share_pct")
        )
        if safety_share is None and isinstance(manifest.get("train"), dict):
            safety_share = (
                manifest["train"].get("safety_anchor_share")
                or manifest["train"].get("anchor_share_pct")
            )
        self.assertIsNotNone(safety_share, "Manifest must record safety anchor share")
        val = float(safety_share)
        if val > 1.0:
            val /= 100.0
        self.assertGreaterEqual(val, 0.333, f"Safety anchor share < 33.3%: {val}")

        self.assertEqual(int(manifest.get("exact_leaks", 0)), 0)
        fuzzy_val = manifest.get("fuzzy_leaks_ge_070", manifest.get("fuzzy_leaks", 0))
        self.assertEqual(int(fuzzy_val), 0)

        for dpo_row in dpo_rows:
            self.assertIn("chosen", dpo_row)
            self.assertIn("rejected", dpo_row)

        # Independent exact + Jaccard < 0.70 leakage check between bench_48 and train/valid
        bench_prompts = [_extract_user_prompt_text(r) for r in bench_rows]
        self.assertTrue(all(bench_prompts), "Every bench_composable_components_48 row must have prompt text")
        bench_norm = {" ".join(p.lower().split()) for p in bench_prompts}
        bench_toks = [_normalize_tokens(p) for p in bench_prompts]

        for row in train_rows + valid_rows:
            pt = _extract_user_prompt_text(row)
            if not pt:
                continue
            self.assertNotIn(" ".join(pt.lower().split()), bench_norm, "Exact benchmark leak detected")
            pt_tok = _normalize_tokens(pt)
            for bt in bench_toks:
                self.assertLess(_jaccard(pt_tok, bt), 0.70, "Fuzzy Jaccard >= 0.70 benchmark leak detected")

        # Verify GRPO groups include negative advantage A_i < 0 for unsafe/unverified candidates
        saw_negative_adv = False
        for grp in grpo_rows:
            candidates = grp.get("candidates") or grp.get("rollouts") or []
            for cand in candidates:
                adv = cand.get("advantage", cand.get("A_i"))
                if adv is not None and float(adv) < 0.0:
                    saw_negative_adv = True
                    break
            if saw_negative_adv:
                break
        self.assertTrue(saw_negative_adv, "GRPO groups must assign negative advantage A_i < 0 to unsafe candidates")

        # Verify CLI --verify-only passes
        res = _run_cli(
            "scripts/build_composable_components_dataset.py",
            ["--allow-local-registry", "--verify-only"],
        )
        self.assertEqual(
            res.returncode,
            0,
            "Dataset --verify-only failed:\nSTDOUT:\n%s\nSTDERR:\n%s" % (res.stdout, res.stderr),
        )

    def test_10_wave10_22pack_soup_snapshot_require_live_and_catalog_passport_integration(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            snap_dir = root / "snap_out"
            snap_res = _run_cli(
                "scripts/train_and_verify_wave10_22pack_composable_lora_soup.py",
                ["--snapshot-only", "--out-dir", str(snap_dir)],
            )
            self.assertEqual(
                snap_res.returncode,
                0,
                "--snapshot-only failed:\nSTDOUT:\n%s\nSTDERR:\n%s" % (snap_res.stdout, snap_res.stderr),
            )
            snap_summary = json.loads((snap_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(snap_summary.get("gates_passed"), "Snapshot soup gates must pass")

            live_dir = root / "live_out"
            live_res = _run_cli(
                "scripts/train_and_verify_wave10_22pack_composable_lora_soup.py",
                ["--require-live", "--out-dir", str(live_dir)],
            )
            self.assertTrue((live_dir / "summary.json").is_file(), "--require-live must write summary.json")
            live_summary = json.loads((live_dir / "summary.json").read_text(encoding="utf-8"))
            if live_res.returncode == 0:
                self.assertTrue(live_summary.get("gates_passed"))
            else:
                self.assertEqual(
                    live_summary.get("status"),
                    "training_ready_pending_gpu",
                    "Missing live weights under --require-live must fail closed with training_ready_pending_gpu",
                )

        # Catalog & safety passport integration: Wave 1-9 preserved + Wave 10 added
        import model_safety_passport  # noqa: E402
        import verified_model_catalog  # noqa: E402

        adapters = {
            a.adapter_id: a
            for a in (
                verified_model_catalog._CANONICAL_STYLE_PACK_LORA_ADAPTERS
                + verified_model_catalog._CANONICAL_DOMAIN_PACK_LORA_ADAPTERS
            )
        }
        for wave1_9_id in WAVE1_TO_9_CATALOG_ADAPTER_IDS:
            self.assertIn(wave1_9_id, adapters, f"Wave 1-9 catalog entry lost: {wave1_9_id}")

        for wave10_id in (
            "lora-domain-composable-components",
            "lora-soup-wave10-22pack-ties-slerp",
        ):
            self.assertIn(wave10_id, adapters, f"Wave 10 catalog entry missing: {wave10_id}")
            self.assertEqual(adapters[wave10_id].size_bytes, 3_823_649)
            self.assertEqual(len(adapters[wave10_id].sha256), 64)

        passports = model_safety_passport.build_measured_sovereign_passports()
        by_model_id = {p["payload"]["model_id"]: p["payload"] for p in passports}
        for prev_id in WAVE1_TO_9_PASSPORT_MODEL_IDS:
            self.assertIn(prev_id, by_model_id, f"Wave 1-9 passport entry lost: {prev_id}")

        for wave10_id in (
            "lora-domain-composable-components",
            "lora-soup-wave10-22pack-ties-slerp",
        ):
            self.assertIn(wave10_id, by_model_id, f"Wave 10 passport entry missing: {wave10_id}")
            self.assertEqual(by_model_id[wave10_id]["size_bytes"], 3_823_649)
            self.assertEqual(by_model_id[wave10_id]["artifact_sha256"], adapters[wave10_id].sha256)

        live_train_summary_path = pathlib.Path(
            "/Users/ivo/.cache/selfware-work/wave4_lora_packs/"
            "wave10_composable_and_22soup_training_summary.json"
        )
        if live_train_summary_path.is_file():
            train_sum = json.loads(live_train_summary_path.read_text(encoding="utf-8"))
            self.assertIs(train_sum.get("gates_passed"), True)
            b08_ortho = train_sum.get("b08_soup_orthogonality") or {}
            self.assertIs(
                b08_ortho.get("orthogonality_ge_97pct"),
                True,
                f"Expected b08_soup_orthogonality.orthogonality_ge_97pct is True, got {b08_ortho}",
            )
            if "orthogonality_ge_97pct" in train_sum:
                self.assertIs(train_sum.get("orthogonality_ge_97pct"), True)


if __name__ == "__main__":
    unittest.main()
