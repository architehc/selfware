#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave18_hardened_control_plane.py`.
"""
from __future__ import annotations

import ast
import json
import pathlib
import sys
import tempfile
import tokenize
import unittest
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave18_hardened_control_plane as wave18  # noqa: E402
import verify_mobile_artifact_bound_evidence as ms8  # noqa: E402


def _make_synthetic_ui_png(
    *,
    width: int = 140,
    height: int = 190,
    bg_rgb: Tuple[int, int, int] = (14, 18, 26),
    ink_rgb: Tuple[int, int, int] = (238, 242, 248),
    accent_rgb: Tuple[int, int, int] = (56, 139, 253),
    variant: int = 0,
    pillarbox_px: int = 0,
    blank: bool = False,
) -> bytes:
    """Create a deterministic pure-stdlib PNG with status bar, distinct cards & optional pillarbox."""
    c = wave9._Canvas(width, height, (0, 0, 0) if pillarbox_px > 0 else bg_rgb)
    x0 = pillarbox_px
    x1 = width - pillarbox_px
    if x1 <= x0 + 8:
        x0, x1 = 0, width
    c.fill_rect(x0, 0, x1, height, bg_rgb)
    if not blank:
        sb_h = max(6, int(height * 0.06))
        c.fill_rect(x0 + 6, 2, x0 + 28, max(4, sb_h - 1), ink_rgb)
        c.fill_rect(x1 - 28, 2, x1 - 6, max(4, sb_h - 1), ink_rgb)
        card_top = sb_h + 10 + (variant % 5) * 14
        card_bot = min(height - 16, card_top + 46)
        c.fill_rect(x0 + 8, card_top, x1 - 8, card_bot, accent_rgb)
        c.stroke_rect(x0 + 8, card_top, x1 - 8, card_bot, ink_rgb, t=2)
        low_y = min(height - 26, sb_h + 80 + ((variant * 17) % 42))
        c.fill_rect(x0 + 12 + (variant % 3) * 8, low_y, x1 - 12, low_y + 18, ink_rgb)
    return c.to_png_bytes()


def _make_wave18_logs(
    *,
    platform: str = "android",
    is_ipad: bool = False,
    assertion_overrides: Optional[Dict[str, Any]] = None,
    tx_delta_bytes: int = 0,
) -> List[str]:
    assertions: Dict[str, Any] = {k: True for k in wave18.REQUIRED_COMMON_ASSERTIONS}
    if is_ipad:
        for ik in wave18.REQUIRED_IPAD_ASSERTIONS:
            assertions[ik] = True
    if assertion_overrides:
        assertions.update(assertion_overrides)

    receipt: Dict[str, Any] = {
        "suite": f"Wave18HardenedControlPlane_{platform}",
        "testcase_name": "test01Wave18HardenedControlPlaneSixFramesZeroEgress",
        "wave": "wave18_hardened_control_plane",
        "platform": platform,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": tx_delta_bytes,
        "cloud_egress_bytes": tx_delta_bytes,
        "zero_egress_verified": tx_delta_bytes == 0,
        "violations": [],
        "assertions": assertions,
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": 0.14 + 0.01 * idx,
                "std_luminance": 0.18,
            }
            for idx, name in enumerate(wave18.EXPECTED_WAVE18_MILESTONES, 1)
        ],
    }
    newline = "\n"
    return [
        f"I/Wave18ControlPlane: TrafficStats UID TX delta={tx_delta_bytes} B (test01)"
        + newline
        + f"{wave18.RECEIPT_MARKER}{json.dumps(receipt)}"
        + newline
    ]


def _populate_audit_device_dir(
    dev_dir: pathlib.Path,
    *,
    slot: Any,
    blank_milestone: Optional[str] = None,
    freeze_pair: bool = False,
    assertion_overrides: Optional[Dict[str, Any]] = None,
    tx_delta_bytes: int = 0,
) -> None:
    shots_dir = dev_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    is_ipad = slot.platform == "ios" and slot.form_factor == "tablet"

    meta = {
        "slot_id": slot.slot_id,
        "platform": slot.platform,
        "form_factor": slot.form_factor,
        "device_group": slot.device_group,
        "device_key": slot.preferred,
        "role": slot.role,
    }
    (dev_dir / "device_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    logs = _make_wave18_logs(
        platform=slot.platform,
        is_ipad=is_ipad,
        assertion_overrides=assertion_overrides,
        tx_delta_bytes=tx_delta_bytes,
    )
    (dev_dir / "device.log").write_text("".join(logs), encoding="utf-8")

    pb = 16 if slot.platform == "android" else 0
    prev_png: Optional[bytes] = None
    for idx, ms_name in enumerate(wave18.EXPECTED_WAVE18_MILESTONES):
        if freeze_pair and idx == 1 and prev_png is not None:
            png_data = prev_png
        else:
            png_data = _make_synthetic_ui_png(
                variant=idx,
                pillarbox_px=pb,
                blank=(ms_name == blank_milestone),
            )
        (shots_dir / f"{ms_name}.png").write_bytes(png_data)
        prev_png = png_data


class Wave18HardenedControlPlaneRunnerTests(unittest.TestCase):
    def test_01_four_physical_slots_and_six_canonical_milestones(self) -> None:
        self.assertEqual(len(wave18.WAVE18_SLOTS), 4)
        self.assertEqual(
            {s.preferred for s in wave18.WAVE18_SLOTS},
            {
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
                "iPhone 16 Pro-18",
                "iPad Air 13 2025-18",
            },
        )
        self.assertEqual(
            wave18.EXPECTED_WAVE18_MILESTONES,
            (
                "01_hardened_hero_centered_shell",
                "02_control_plane_modes_pdvr_and_sandbox",
                "03_transactional_diff_sheet_fullpage_and_block",
                "04_models_zero_key_recipes_idiom_tier",
                "05_pinned_lan_pair_sheet_rebind_guard",
                "06_airgap_quiescence_and_honest_privacy_ledger",
            ),
        )
        self.assertEqual(wave18.MASTER_BOARD_FILENAME, "wave18_hardened_control_plane_board.png")

    def test_02_concurrency_cap_and_ios18_ppq_runner_trust_payloads(self) -> None:
        self.assertEqual(wave18.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave18.clamp_batch_size(0), 1)
        self.assertEqual(wave18.clamp_batch_size(10), 2)

        resolved = wave18.resolve_wave18_slots(
            wave18.WAVE18_SLOTS, None, allow_unverified=True
        )
        and_batches = wave18.plan_wave18_batches(resolved, "android", batch_size=8)
        ios_batches = wave18.plan_wave18_batches(resolved, "ios", batch_size=8)
        self.assertEqual([len(b) for b in and_batches], [2])
        self.assertEqual([len(b) for b in ios_batches], [1, 1])

        p_and = wave18.build_wave18_payload(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0", "Samsung Galaxy Tab A9 Plus-14.0"],
            app_url="bs://apk18",
            test_suite_url="bs://test18",
        )
        self.assertEqual(p_and["networkProfile"], "airplane-mode")
        self.assertEqual(p_and["class"], list(wave18.ANDROID_TEST_CLASSES))

        p_ios18 = wave18.build_wave18_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa18",
            test_suite_url="bs://runner18",
        )
        self.assertNotIn("networkProfile", p_ios18)
        self.assertEqual(p_ios18["only-testing"], list(wave18.IOS_ONLY_TESTING))

        p_ios17 = wave18.build_wave18_payload(
            platform="ios",
            devices=["iPhone 15 Pro-17"],
            app_url="bs://ipa18",
            test_suite_url="bs://runner18",
        )
        self.assertEqual(p_ios17["networkProfile"], "no-network")

    def test_03_parse_wave18_logs_chunked_reassembly_and_ipad_findings_gate(self) -> None:
        logs = _make_wave18_logs(platform="ios", is_ipad=True)
        parsed = wave18.parse_wave18_logs(logs, is_ipad_slot=True)
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave18_assertions_verified"])
        self.assertTrue(parsed["ipad_findings_abc_verified"])

        # Split receipt across SELFWARE_WAVE18_RECEIPT_PART chunks
        raw_json = logs[0].split(wave18.RECEIPT_MARKER, 1)[1].strip()
        half = len(raw_json) // 2
        chunked = [
            f"I/Wave18: {wave18.RECEIPT_PART_MARKER}1/2:{raw_json[:half]}",
            f"I/Wave18: {wave18.RECEIPT_PART_MARKER}2/2:{raw_json[half:]}",
        ]
        parsed_chunked = wave18.parse_wave18_logs(chunked, is_ipad_slot=True)
        self.assertTrue(parsed_chunked["all_wave18_assertions_verified"])

        # Missing Finding B on iPad fails closed
        bad_ipad = _make_wave18_logs(
            platform="ios",
            is_ipad=True,
            assertion_overrides={"finding_b_ipad_page_sheets_verified": False},
        )
        parsed_bad = wave18.parse_wave18_logs(bad_ipad, is_ipad_slot=True)
        self.assertFalse(parsed_bad["all_wave18_assertions_verified"])
        self.assertFalse(parsed_bad["ipad_findings_abc_verified"])

    def test_04_ms8_artifact_sha256_binding_and_offline_audit_dir_pass_and_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_w18_test_") as td:
            root = pathlib.Path(td)
            pkg = root / "pkg"
            pkg.mkdir()
            apk = pkg / "app-debug.apk"
            test_apk = pkg / "app-debug-androidTest.apk"
            ipa = pkg / "SelfwareSubstrate-ios-arm64.ipa"
            runner_zip = pkg / "SelfwareSubstrateRealDeviceUITests-Runner.zip"
            xcfw = pkg / "SelfwareCore.xcframework"
            (xcfw / "ios-arm64").mkdir(parents=True)
            apk.write_bytes(b"android-apk-v0917")
            test_apk.write_bytes(b"android-test-apk-v0917")
            ipa.write_bytes(b"ios-ipa-v0917")
            runner_zip.write_bytes(b"ios-runner-v0917")
            (xcfw / "Info.plist").write_bytes(b"<plist>wave18</plist>")
            (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"arm64-archive")

            audit_in = root / "audit_in"
            out_dir = root / "out_ok"
            for slot in wave18.WAVE18_SLOTS:
                _populate_audit_device_dir(audit_in / slot.slot_id, slot=slot)

            summary, _ = wave18.run_audit_dir_mode(
                audit_in,
                out_dir,
                android_apk=apk,
                android_test_apk=test_apk,
                ios_ipa=ipa,
                ios_runner_zip=runner_zip,
                xcframework=xcfw,
            )
            self.assertEqual(summary["trust_state"], "local_audit_verified")
            self.assertEqual(summary["devices_passing"], 4)
            self.assertEqual(summary["total_screenshots_pulled"], 24)
            self.assertTrue(summary["ipad_findings_abc_verified"])
            self.assertTrue((out_dir / wave18.MASTER_BOARD_FILENAME).is_file())

            # Verify direct MS8 compatibility with verify_mobile_artifact_bound_evidence.py!
            ms8_res = ms8.verify_receipt_bound_to_artifacts(
                summary,
                {
                    "apk": apk,
                    "android_test_apk": test_apk,
                    "ipa": ipa,
                    "xcframework": xcfw,
                },
            )
            self.assertTrue(ms8_res["ok"], f"MS8 verification failed: {ms8_res}")
            self.assertEqual(ms8_res["decision"], ms8.DECISION_CERTIFIED_RELEASE)

            # Frozen transition or non-zero egress fails closed
            bad_in = root / "audit_bad"
            out_bad = root / "out_bad"
            for idx, slot in enumerate(wave18.WAVE18_SLOTS):
                _populate_audit_device_dir(
                    bad_in / slot.slot_id,
                    slot=slot,
                    freeze_pair=(idx == 0),
                    tx_delta_bytes=(64 if idx == 1 else 0),
                )
            bad_summary, _ = wave18.run_audit_dir_mode(bad_in, out_bad)
            self.assertEqual(bad_summary["trust_state"], "fail_closed")
            self.assertLess(bad_summary["devices_passing"], 4)

    def test_05_python39_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        targets = (
            SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py",
            pathlib.Path(__file__).resolve(),
        )
        for fp in targets:
            src = fp.read_text(encoding="utf-8")
            ast.parse(src, filename=str(fp))
            with fp.open("rb") as fh:
                for tok in tokenize.tokenize(fh.readline):
                    if tok.type == tokenize.STRING:
                        s = tok.string
                        prefix = s.split('"', 1)[0].split("'", 1)[0].lower()
                        if "f" in prefix and "{" in s:
                            # Ensure zero backslashes inside {...} expressions for Python < 3.12
                            depth = 0
                            expr_chars: List[str] = []
                            for ch in s:
                                if ch == "{":
                                    depth += 1
                                elif ch == "}":
                                    depth = max(0, depth - 1)
                                elif depth > 0:
                                    expr_chars.append(ch)
                            self.assertNotIn(
                                chr(92),
                                "".join(expr_chars),
                                f"Python <3.12 forbidden backslash inside f-string expression in {fp.name}:{tok.start[0]}",
                            )


if __name__ == "__main__":
    unittest.main()
