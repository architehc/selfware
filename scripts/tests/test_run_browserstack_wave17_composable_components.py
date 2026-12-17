#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave17_composable_components.py`.
"""
from __future__ import annotations

import ast
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import tokenize
import unittest
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave17_composable_components as wave17  # noqa: E402


def _make_synthetic_ui_png(
    *,
    width: int = 120,
    height: int = 180,
    bg_rgb: Tuple[int, int, int] = (244, 239, 228),
    ink_rgb: Tuple[int, int, int] = (24, 26, 24),
    accent_rgb: Tuple[int, int, int] = (158, 42, 43),
    variant: int = 0,
    pillarbox_px: int = 0,
    blank: bool = False,
    low_status_contrast: bool = False,
) -> bytes:
    """Create a deterministic pure-stdlib PNG with optional status bar, card geometry & pillarbox."""
    c = wave9._Canvas(width, height, (0, 0, 0) if pillarbox_px > 0 else bg_rgb)
    x0 = pillarbox_px
    x1 = width - pillarbox_px
    if x1 <= x0 + 8:
        x0, x1 = 0, width
    c.fill_rect(x0, 0, x1, height, bg_rgb)
    if not blank:
        sb_h = max(6, int(height * 0.06))
        sb_color = bg_rgb if low_status_contrast else ink_rgb
        if low_status_contrast:
            # Barely different grey on background -> contrast < 1.3
            sb_color = (
                max(0, min(255, bg_rgb[0] - 12 if bg_rgb[0] > 128 else bg_rgb[0] + 12)),
                max(0, min(255, bg_rgb[1] - 12 if bg_rgb[1] > 128 else bg_rgb[1] + 12)),
                max(0, min(255, bg_rgb[2] - 12 if bg_rgb[2] > 128 else bg_rgb[2] + 12)),
            )
        # Draw status bar indicators across top 6%
        c.fill_rect(x0 + 6, 2, x0 + 26, max(4, sb_h - 1), sb_color)
        c.fill_rect(x1 - 28, 2, x1 - 6, max(4, sb_h - 1), sb_color)

        # Draw distinct card layout varying by `variant` so transitions have clear pixel delta
        card_top = sb_h + 10 + (variant % 4) * 14
        card_bot = min(height - 14, card_top + 46)
        c.fill_rect(x0 + 8, card_top, x1 - 8, card_bot, accent_rgb)
        c.stroke_rect(x0 + 8, card_top, x1 - 8, card_bot, ink_rgb, t=2)
        c.fill_rect(x0 + 14, card_top + 8, x1 - 14, card_top + 20, ink_rgb)
        # Second lower band shifted by variant
        low_y = min(height - 26, sb_h + 78 + ((variant * 19) % 45))
        c.fill_rect(x0 + 12 + (variant % 3) * 8, low_y, x1 - 12, low_y + 18, ink_rgb)
    return c.to_png_bytes()


def _make_blank_with_intact_status_bar_png(
    *,
    width: int = 160,
    height: int = 240,
    bg_rgb: Tuple[int, int, int] = (244, 239, 228),
    ink_rgb: Tuple[int, int, int] = (24, 26, 24),
) -> bytes:
    """Create a blank crash frame (`std < 0.015` / `p99/p01 < 1.35`) with intact OS status bar."""
    c = wave9._Canvas(width, height, bg_rgb)
    # Small top-left & top-right status-bar indicators (<0.4% of total screen pixels)
    c.fill_rect(6, 2, 18, 5, ink_rgb)
    c.fill_rect(width - 18, 2, width - 6, 5, ink_rgb)
    return c.to_png_bytes()


def _make_full_component_checks(
    *,
    overrides: Optional[Dict[str, Dict[str, Any]]] = None,
    omit_id: Optional[str] = None,
) -> List[Dict[str, Any]]:
    checks: List[Dict[str, Any]] = []
    ov = overrides or {}
    for cid, domain, ms in wave17.CANONICAL_COMPONENTS_16:
        if cid == omit_id:
            continue
        row: Dict[str, Any] = {
            "component_id": cid,
            "domain": domain,
            "milestone": ms,
            "rendered_ok": True,
            "contrast_ok": True,
            "hit_target_ok": True,
            "touch_target_violations_count": 0,
            "clipped_elements_count": 0,
            "egress_bytes": 0,
        }
        if cid in ov:
            row.update(ov[cid])
        checks.append(row)
    return checks


def _make_full_passing_wave17_logs(
    *,
    platform: str = "android",
    tablet_spread: bool = True,
    component_overrides: Optional[Dict[str, Dict[str, Any]]] = None,
    omit_component: Optional[str] = None,
) -> List[str]:
    lum_profile = (0.85, 0.84, 0.12, 0.13, 0.83, 0.84)
    checks = _make_full_component_checks(
        overrides=component_overrides, omit_id=omit_component
    )
    receipt: Dict[str, Any] = {
        "suite": f"wave17_composable_components_{platform}",
        "testcase_name": "test01Wave17ComposableComponentsSixMilestonesZeroEgress",
        "wave": "wave17_composable_components",
        "platform": platform,
        "tablet_two_column_folio_spread_detected": tablet_spread,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": 0,
        "cloud_egress_bytes": 0,
        "zero_egress_verified": True,
        "violations": [],
        "verified_component_ids": [c["component_id"] for c in checks],
        "component_checks": checks,
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": lum_profile[idx - 1],
                "std_luminance": 0.18,
            }
            for idx, name in enumerate(wave17.EXPECTED_WAVE17_MILESTONES, 1)
        ],
    }
    return [
        "I/Wave17Composable: TrafficStats UID TX delta=0 B (test01)\n"
        + f"{wave17.RECEIPT_MARKER}{json.dumps(receipt)}"
        + "\n"
    ]


def _build_synthetic_mp4_from_pngs(
    png_bytes_list: List[bytes], out_mp4: pathlib.Path, *, fps: int = 1
) -> None:
    if shutil.which("ffmpeg") is None:
        raise unittest.SkipTest("ffmpeg binary not installed on bare CI runner")
    with tempfile.TemporaryDirectory(prefix="sw_w17_vid_") as td:
        td_p = pathlib.Path(td)
        for idx, data in enumerate(png_bytes_list, 1):
            (td_p / f"in_{idx:04d}.png").write_bytes(data)
        cmd = [
            "ffmpeg",
            "-y",
            "-v",
            "error",
            "-framerate",
            str(fps),
            "-i",
            str(td_p / "in_%04d.png"),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            str(out_mp4),
        ]
        proc = subprocess.run(cmd, capture_output=True, text=True)
        if proc.returncode != 0:
            # Fallback to mpeg4 if libx264 is unavailable
            cmd2 = [
                "ffmpeg",
                "-y",
                "-v",
                "error",
                "-framerate",
                str(fps),
                "-i",
                str(td_p / "in_%04d.png"),
                "-pix_fmt",
                "yuv420p",
                str(out_mp4),
            ]
            subprocess.run(cmd2, check=True, capture_output=True, text=True)


def _populate_audit_device_dir(
    dev_dir: pathlib.Path,
    *,
    slot: Any,
    blank_milestone: Optional[str] = None,
    force_all_day: bool = False,
    freeze_pair: bool = False,
    component_overrides: Optional[Dict[str, Dict[str, Any]]] = None,
    tx_delta_bytes: int = 0,
    tablet_spread: Optional[bool] = None,
) -> None:
    shots_dir = dev_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    is_tab = slot.form_factor == "tablet"
    spread_val = (is_tab if tablet_spread is None else tablet_spread)

    meta = {
        "slot_id": slot.slot_id,
        "platform": slot.platform,
        "form_factor": slot.form_factor,
        "device_group": slot.device_group,
        "device_key": slot.preferred,
        "role": slot.role,
    }
    (dev_dir / "device_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    logs = _make_full_passing_wave17_logs(
        platform=slot.platform,
        tablet_spread=spread_val,
        component_overrides=component_overrides,
    )
    if tx_delta_bytes > 0:
        logs.append(f"I/Wave17Composable: TrafficStats UID TX delta={tx_delta_bytes} B" + "\n")
    (dev_dir / "device.log").write_text("".join(logs), encoding="utf-8")

    pb = 16 if slot.platform == "android" else 0
    prev_png: Optional[bytes] = None
    for idx, ms_name in enumerate(wave17.EXPECTED_WAVE17_MILESTONES):
        is_night = (not force_all_day) and (ms_name in wave17.NIGHT_MILESTONES)
        is_blank = ms_name == blank_milestone
        if freeze_pair and idx == 1 and prev_png is not None:
            png_data = prev_png
        else:
            png_data = _make_synthetic_ui_png(
                width=140,
                height=190,
                bg_rgb=(16, 18, 16) if is_night else (244, 239, 228),
                ink_rgb=(237, 231, 218) if is_night else (24, 26, 24),
                accent_rgb=(224, 159, 62) if is_night else (158, 42, 43),
                variant=idx,
                pillarbox_px=pb,
                blank=is_blank,
            )
        (shots_dir / f"{ms_name}.png").write_bytes(png_data)
        prev_png = png_data


class Wave17ComposableComponentsRunnerTests(unittest.TestCase):
    def test_01_four_diverse_physical_slots_two_android_two_ios_and_tablets(self) -> None:
        self.assertEqual(len(wave17.WAVE17_SLOTS), 4)
        android_slots = [s for s in wave17.WAVE17_SLOTS if s.platform == "android"]
        ios_slots = [s for s in wave17.WAVE17_SLOTS if s.platform == "ios"]
        self.assertEqual(len(android_slots), 2)
        self.assertEqual(len(ios_slots), 2)
        self.assertEqual(sum(1 for s in android_slots if s.form_factor == "tablet"), 1)
        self.assertEqual(sum(1 for s in ios_slots if s.form_factor == "tablet"), 1)
        self.assertEqual(
            {s.preferred for s in wave17.WAVE17_SLOTS},
            {
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
                "iPhone 16 Pro-18",
                "iPad Air 13 2025-18",
            },
        )

    def test_02_sixteen_canonical_components_and_six_milestones(self) -> None:
        self.assertEqual(len(wave17.CANONICAL_COMPONENTS_16), 16)
        self.assertEqual(len(set(wave17.CANONICAL_COMPONENT_IDS)), 16)
        by_domain: Dict[str, int] = {}
        for _, dom, _ in wave17.CANONICAL_COMPONENTS_16:
            by_domain[dom] = by_domain.get(dom, 0) + 1
        self.assertEqual(
            by_domain,
            {"workflows": 4, "reminders": 4, "productivity": 4, "general_charts": 4},
        )
        self.assertEqual(len(wave17.EXPECTED_WAVE17_MILESTONES), 6)
        self.assertEqual(wave17.MASTER_BOARD_FILENAME, "master_contact_sheet.png")

    def test_03_clamp_batch_size_and_ipad_isolation(self) -> None:
        self.assertEqual(wave17.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave17.clamp_batch_size(0), 1)
        self.assertEqual(wave17.clamp_batch_size(9), 2)
        resolved = wave17.resolve_wave17_slots(
            wave17.WAVE17_SLOTS, None, allow_unverified=True
        )
        and_batches = wave17.plan_wave17_batches(resolved, "android", batch_size=5)
        ios_batches = wave17.plan_wave17_batches(resolved, "ios", batch_size=5)
        self.assertEqual([len(b) for b in and_batches], [2])
        self.assertEqual([len(b) for b in ios_batches], [1, 1])
        self.assertTrue(
            all("ipad" not in str(s["resolved_device"]).lower() for s in ios_batches[0])
        )
        self.assertTrue(
            all("ipad" in str(s["resolved_device"]).lower() for s in ios_batches[1])
        )

    def test_04_payload_network_profile_and_no_network_profile_handling(self) -> None:
        p_and = wave17.build_wave17_payload(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0", "Samsung Galaxy Tab A9 Plus-14.0"],
            app_url="bs://apk17",
            test_suite_url="bs://test17",
        )
        self.assertEqual(p_and["networkProfile"], "airplane-mode")
        self.assertEqual(p_and["class"], list(wave17.ANDROID_TEST_CLASSES))
        self.assertEqual(p_and["instrumentationParameters"]["SELFWARE_REQUIRE_ZERO_EGRESS"], "1")

        p_ios = wave17.build_wave17_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa17",
            test_suite_url="bs://runner17",
        )
        self.assertEqual(p_ios["networkProfile"], "no-network")
        self.assertEqual(p_ios["only-testing"], list(wave17.IOS_ONLY_TESTING))

        p_ipad = wave17.build_wave17_payload(
            platform="ios",
            devices=["iPad Air 13 2025-18"],
            app_url="bs://ipa17",
            test_suite_url="bs://runner17",
        )
        self.assertNotIn("networkProfile", p_ipad)

        p_none = wave17.build_wave17_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa17",
            test_suite_url="bs://runner17",
            network_profile=None,
        )
        self.assertNotIn("networkProfile", p_none)

    def test_05_match_receipt_to_testcase_by_name(self) -> None:
        tcs = [
            {"name": "helperSmokeTest", "video": "v#t=0,4"},
            {
                "name": "test01Wave17ComposableComponentsSixMilestonesZeroEgress",
                "video": "v#t=4,30",
            },
        ]
        matched = wave17.match_receipt_to_testcase(
            {"testcase_name": "test01Wave17ComposableComponentsSixMilestonesZeroEgress"},
            0,
            tcs,
        )
        self.assertIsNotNone(matched)
        assert matched is not None
        self.assertEqual(matched["video"], "v#t=4,30")

    def test_06_parse_wave17_logs_passes_all_16_components_and_zero_egress(self) -> None:
        parsed = wave17.parse_wave17_logs(
            _make_full_passing_wave17_logs(tablet_spread=True),
            require_tablet_folio_spread=True,
        )
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave17_assertions_verified"])
        self.assertTrue(parsed["all_16_components_checked"])
        self.assertTrue(parsed["all_6_milestones_logged"])
        self.assertEqual(len(parsed["verified_component_ids"]), 16)
        self.assertEqual(parsed["ambient_egress_bytes"], 0)
        self.assertEqual(parsed["violations"], [])

    def test_06b_parse_wave17_logs_reassembles_chunked_receipt_parts(self) -> None:
        full_log = _make_full_passing_wave17_logs(tablet_spread=True)[0]
        prefix, json_part = full_log.split(wave17.RECEIPT_MARKER, 1)
        json_str = json_part.strip()
        chunk_sz = 1200
        chunks = [json_str[i : i + chunk_sz] for i in range(0, len(json_str), chunk_sz)]
        part_lines = [
            f"I/Wave17Composable: SELFWARE_WAVE17_RECEIPT_PART:{idx}/{len(chunks)}:{ch}"
            for idx, ch in enumerate(chunks, 1)
        ]
        parsed = wave17.parse_wave17_logs([prefix + "\n" + "\n".join(part_lines)], require_tablet_folio_spread=True)
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_16_components_checked"])
        self.assertEqual(len(parsed["verified_component_ids"]), 16)

    def test_07_parse_wave17_logs_fails_closed_on_missing_or_violating_component(self) -> None:
        parsed_missing = wave17.parse_wave17_logs(
            _make_full_passing_wave17_logs(omit_component="chart_habit_bars")
        )
        self.assertFalse(parsed_missing["all_16_components_checked"])
        self.assertFalse(parsed_missing["zero_egress_verified"])
        self.assertIn("missing_component_check:chart_habit_bars", parsed_missing["violations"])

        parsed_clipped = wave17.parse_wave17_logs(
            _make_full_passing_wave17_logs(
                component_overrides={"rem_single_pin": {"clipped_elements_count": 2}}
            )
        )
        self.assertFalse(parsed_clipped["all_16_components_checked"])
        self.assertIn("component_clipped:rem_single_pin", parsed_clipped["violations"])

        parsed_egress = wave17.parse_wave17_logs(
            _make_full_passing_wave17_logs(
                component_overrides={"wf_taint_airlock": {"egress_bytes": 128}}
            )
        )
        self.assertFalse(parsed_egress["zero_egress_verified"])
        self.assertIn("component_egress_nonzero:wf_taint_airlock=128", parsed_egress["violations"])

    def test_08_parse_wave17_logs_fails_closed_on_tablet_missing_spread_and_trafficstats(self) -> None:
        logs = _make_full_passing_wave17_logs(tablet_spread=False)
        logs.append("I/Wave17Composable: TrafficStats UID TX delta=42 B\n")
        parsed = wave17.parse_wave17_logs(logs, require_tablet_folio_spread=True)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertIn("tablet_missing_two_column_folio_spread", parsed["violations"])
        self.assertTrue(any("TrafficStats" in v for v in parsed["violations"]))

    def test_09_pure_stdlib_png_frame_checks_day_night_blank_and_frozen(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            day_p = td_p / "01_comp_workflows_dag_day.png"
            night_p = td_p / "03_comp_productivity_focus_night.png"
            blank_p = td_p / "blank.png"
            low_sb_p = td_p / "low_sb.png"

            day_p.write_bytes(
                _make_synthetic_ui_png(
                    bg_rgb=(244, 239, 228),
                    ink_rgb=(24, 26, 24),
                    accent_rgb=(158, 42, 43),
                    variant=1,
                    pillarbox_px=12,
                )
            )
            night_p.write_bytes(
                _make_synthetic_ui_png(
                    bg_rgb=(16, 18, 16),
                    ink_rgb=(237, 231, 218),
                    accent_rgb=(224, 159, 62),
                    variant=3,
                    pillarbox_px=12,
                )
            )
            blank_p.write_bytes(_make_synthetic_ui_png(blank=True))
            low_sb_p.write_bytes(_make_synthetic_ui_png(low_status_contrast=True))

            a_day = wave17.analyze_wave17_frame(day_p, crop_pillarbox=True)
            a_night = wave17.analyze_wave17_frame(night_p, crop_pillarbox=True)
            a_blank = wave17.analyze_wave17_frame(blank_p, crop_pillarbox=False)
            a_low_sb = wave17.analyze_wave17_frame(low_sb_p, crop_pillarbox=False)

            self.assertEqual(a_day["cropped_width_px"], 96)
            self.assertFalse(a_day["blank_frame_detected"])
            self.assertTrue(a_day["status_bar_contrast_ok"])
            self.assertGreaterEqual(a_day["status_bar_contrast"], 3.0)

            self.assertFalse(a_night["blank_frame_detected"])
            self.assertTrue(a_night["status_bar_contrast_ok"])

            self.assertTrue(a_blank["blank_frame_detected"])
            self.assertFalse(a_blank["status_bar_contrast_ok"])
            self.assertFalse(a_low_sb["status_bar_contrast_ok"])

            ev_ok = wave17.evaluate_day_night_and_transitions([a_day, a_night], crop_pillarbox=True)
            self.assertTrue(ev_ok["day_night_delta_pass"])
            self.assertGreaterEqual(ev_ok["day_night_luminance_delta"], 0.25)
            self.assertFalse(ev_ok["frozen_ui_detected"])

            # Frozen identical transition detection
            day_copy = td_p / "02_comp_reminders_schedule_day.png"
            day_copy.write_bytes(day_p.read_bytes())
            a_day_copy = wave17.analyze_wave17_frame(day_copy, crop_pillarbox=True)
            ev_frozen = wave17.evaluate_day_night_and_transitions(
                [a_day, a_day_copy, a_night], crop_pillarbox=True
            )
            self.assertTrue(ev_frozen["frozen_ui_detected"])
            self.assertIn(
                "01_comp_workflows_dag_day->02_comp_reminders_schedule_day",
                ev_frozen["zero_change_transitions"],
            )

    def test_10_inspect_video_frame_by_frame_healthy_vs_frozen_vs_blank(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            day1 = _make_synthetic_ui_png(width=160, height=240, variant=0)
            day2 = _make_synthetic_ui_png(width=160, height=240, variant=2)
            night1 = _make_synthetic_ui_png(
                width=160,
                height=240,
                bg_rgb=(16, 18, 16),
                ink_rgb=(237, 231, 218),
                accent_rgb=(224, 159, 62),
                variant=3,
            )
            blank = _make_synthetic_ui_png(width=160, height=240, blank=True)

            healthy_mp4 = td_p / "healthy.mp4"
            _build_synthetic_mp4_from_pngs([day1, day2, night1], healthy_mp4, fps=1)
            m_ok = wave17.inspect_video_frame_by_frame(
                healthy_mp4,
                sample_fps=1.0,
                max_frames=10,
                frames_dir=td_p / "frames_ok",
                crop_pillarbox=False,
            )
            self.assertTrue(m_ok["all_frames_healthy"], msg=f"violations={m_ok['violations']}")
            self.assertGreaterEqual(m_ok["frames_extracted_count"], 3)
            self.assertGreaterEqual(m_ok["day_night_luminance_delta"], 0.25)
            self.assertFalse(m_ok["frozen_ui_detected"])
            self.assertEqual(m_ok["blank_frames_count"], 0)
            self.assertTrue((td_p / "frames_ok" / "frame_0001.png").is_file())

            frozen_mp4 = td_p / "frozen.mp4"
            _build_synthetic_mp4_from_pngs([day1, day1, day1], frozen_mp4, fps=1)
            m_frozen = wave17.inspect_video_frame_by_frame(
                frozen_mp4,
                sample_fps=1.0,
                max_frames=10,
                frames_dir=td_p / "frames_frozen",
                crop_pillarbox=False,
            )
            self.assertFalse(m_frozen["all_frames_healthy"])
            self.assertTrue(m_frozen["frozen_ui_detected"])
            self.assertFalse(m_frozen["day_night_delta_pass"])

            blank_mp4 = td_p / "blank.mp4"
            _build_synthetic_mp4_from_pngs([blank, blank], blank_mp4, fps=1)
            m_blank = wave17.inspect_video_frame_by_frame(
                blank_mp4,
                sample_fps=1.0,
                max_frames=10,
                frames_dir=td_p / "frames_blank",
                crop_pillarbox=False,
            )
            self.assertFalse(m_blank["all_frames_healthy"])
            self.assertGreater(m_blank["blank_frames_count"], 0)

            mid_crash_mp4 = td_p / "mid_crash.mp4"
            _build_synthetic_mp4_from_pngs([day1, blank, night1], mid_crash_mp4, fps=1)
            m_mid = wave17.inspect_video_frame_by_frame(
                mid_crash_mp4,
                sample_fps=1.0,
                max_frames=10,
                frames_dir=td_p / "frames_mid_crash",
                crop_pillarbox=False,
            )
            self.assertFalse(m_mid["all_frames_healthy"])
            self.assertEqual(m_mid["blank_frames_count"], 1)

    def test_10b_mid_run_blank_with_intact_status_bar_fails_while_leading_cold_start_passes(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            day_frames = [
                _make_synthetic_ui_png(width=160, height=240, variant=i % 4)
                for i in range(7)
            ]
            night_frames = [
                _make_synthetic_ui_png(
                    width=160,
                    height=240,
                    bg_rgb=(16, 18, 16),
                    ink_rgb=(237, 231, 218),
                    accent_rgb=(224, 159, 62),
                    variant=i % 4,
                )
                for i in range(6)
            ]
            blank_sb = _make_blank_with_intact_status_bar_png(width=160, height=240)

            # Verify blank_sb truly mimics intact OS status bar + blank content
            blank_sb_path = td_p / "blank_sb.png"
            blank_sb_path.write_bytes(blank_sb)
            b_audit = wave17.analyze_wave17_frame(blank_sb_path, crop_pillarbox=False)
            self.assertTrue(b_audit["status_bar_contrast_ok"])
            self.assertTrue(b_audit["blank_frame_detected"])

            # 1) Challenger mid-run crash: 7 Day frames -> blank@8 (t=7.0s) -> 6 Night frames
            mid_crash_mp4 = td_p / "challenger_mid_crash.mp4"
            _build_synthetic_mp4_from_pngs(
                day_frames + [blank_sb] + night_frames, mid_crash_mp4, fps=1
            )
            m_crash = wave17.inspect_video_frame_by_frame(
                mid_crash_mp4,
                sample_fps=1.0,
                max_frames=20,
                frames_dir=td_p / "frames_crash",
                crop_pillarbox=False,
            )
            self.assertFalse(m_crash["all_frames_healthy"])
            self.assertEqual(m_crash["blank_frames_count"], 1)
            self.assertEqual(m_crash["cold_start_splash_frames_count"], 0)
            rc_crash = wave17.main(
                ["--inspect-video", str(mid_crash_mp4), "--output-dir", str(td_p / "cli_crash")]
            )
            self.assertEqual(rc_crash, 1)

            # 2) True leading cold-start splash: [blank@1, active@2..14]
            leading_mp4 = td_p / "leading_cold_start.mp4"
            _build_synthetic_mp4_from_pngs(
                [blank_sb] + day_frames + night_frames, leading_mp4, fps=1
            )
            m_lead = wave17.inspect_video_frame_by_frame(
                leading_mp4,
                sample_fps=1.0,
                max_frames=20,
                frames_dir=td_p / "frames_lead",
                crop_pillarbox=False,
            )
            self.assertTrue(m_lead["all_frames_healthy"], msg=f"violations={m_lead['violations']}")
            self.assertEqual(m_lead["blank_frames_count"], 0)
            self.assertEqual(m_lead["cold_start_splash_frames_count"], 1)

    def test_11_dry_run_allow_unverified_emits_complete_plan_and_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td)
            rc = wave17.main(["--dry-run", "--allow-unverified", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["schema_version"], wave17.SCHEMA_VERSION)
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 4)
            self.assertEqual(
                summary["batch_plan"]["ios_batches"],
                [["iPhone 16 Pro-18"], ["iPad Air 13 2025-18"]],
            )
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / wave17.MASTER_BOARD_FILENAME).is_file())
            receipt = json.loads(
                (out_dir / wave17.VERIFIED_COMPONENTS_RECEIPT_FILENAME).read_text(encoding="utf-8")
            )
            self.assertEqual(receipt["trust_state"], "dry_run_plan_only")
            self.assertFalse(receipt["all_16_components_verified"])

    def test_12_audit_dir_and_inspect_video_full_pass_produces_verified_receipt(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            audit_in = td_p / "audit_in"
            out_dir = td_p / "audit_out"
            for slot in wave17.WAVE17_SLOTS:
                _populate_audit_device_dir(audit_in / slot.slot_id, slot=slot)

            mp4_path = td_p / "session_video.mp4"
            _build_synthetic_mp4_from_pngs(
                [
                    _make_synthetic_ui_png(width=160, height=240, variant=0),
                    _make_synthetic_ui_png(width=160, height=240, variant=1),
                    _make_synthetic_ui_png(
                        width=160,
                        height=240,
                        bg_rgb=(16, 18, 16),
                        ink_rgb=(237, 231, 218),
                        accent_rgb=(224, 159, 62),
                        variant=2,
                    ),
                ],
                mp4_path,
                fps=1,
            )

            rc = wave17.main(
                [
                    "--audit-dir",
                    str(audit_in),
                    "--inspect-video",
                    str(mp4_path),
                    "--output-dir",
                    str(out_dir),
                ]
            )
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "local_audit_verified")
            self.assertTrue(summary["all_16_components_verified"])
            self.assertTrue(summary["all_devices_zero_egress_verified"])
            self.assertTrue(summary["all_tablets_two_column_folio_spread_verified"])

            v_rec = json.loads(
                (out_dir / wave17.VERIFIED_COMPONENTS_RECEIPT_FILENAME).read_text(encoding="utf-8")
            )
            self.assertEqual(v_rec["trust_state"], "local_audit_verified")
            self.assertEqual(v_rec["verified_components_count"], 16)
            self.assertEqual(len(v_rec["verified_component_ids"]), 16)
            self.assertEqual(v_rec["failed_component_ids"], [])
            for cid in wave17.CANONICAL_COMPONENT_IDS:
                comp = v_rec["components"][cid]
                self.assertTrue(comp["verified"])
                self.assertEqual(comp["device_count"], 4)
                self.assertEqual(len(comp["frame_hashes"]), 4)
                self.assertFalse(comp["blank_frame_detected"])
                self.assertEqual(comp["clipped_elements_count"], 0)
                self.assertEqual(comp["touch_target_violations_count"], 0)
                self.assertEqual(comp["egress_bytes"], 0)

            self.assertTrue((out_dir / wave17.FRAME_MANIFEST_FILENAME).is_file())
            self.assertTrue((out_dir / wave17.MASTER_BOARD_FILENAME).is_file())
            self.assertTrue((out_dir / "report.md").is_file())

    def test_13_audit_dir_fails_closed_on_blank_frame_clipping_and_day_night_collapse(self) -> None:
        # 1) Blank frame on workflows milestone excludes all 4 wf_* components
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            audit_in = td_p / "audit_blank"
            out_dir = td_p / "out_blank"
            _populate_audit_device_dir(
                audit_in / wave17.WAVE17_SLOTS[0].slot_id,
                slot=wave17.WAVE17_SLOTS[0],
                blank_milestone="01_comp_workflows_dag_day",
            )
            rc = wave17.main(["--audit-dir", str(audit_in), "--output-dir", str(out_dir)])
            self.assertEqual(rc, 1)
            v_rec = json.loads(
                (out_dir / wave17.VERIFIED_COMPONENTS_RECEIPT_FILENAME).read_text(encoding="utf-8")
            )
            self.assertEqual(v_rec["trust_state"], "fail_closed")
            self.assertTrue(v_rec["components"]["wf_trigger_gate"]["blank_frame_detected"])
            self.assertFalse(v_rec["components"]["wf_trigger_gate"]["verified"])

        # 2) Clipped component + Day/Night collapse fails closed
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            audit_in = td_p / "audit_collapse"
            out_dir = td_p / "out_collapse"
            _populate_audit_device_dir(
                audit_in / wave17.WAVE17_SLOTS[0].slot_id,
                slot=wave17.WAVE17_SLOTS[0],
                force_all_day=True,
                component_overrides={"chart_focus_line": {"clipped_elements_count": 1}},
            )
            rc = wave17.main(["--audit-dir", str(audit_in), "--output-dir", str(out_dir)])
            self.assertEqual(rc, 1)
            v_rec = json.loads(
                (out_dir / wave17.VERIFIED_COMPONENTS_RECEIPT_FILENAME).read_text(encoding="utf-8")
            )
            self.assertEqual(v_rec["trust_state"], "fail_closed")
            self.assertFalse(v_rec["day_night_delta_pass"])
            self.assertEqual(v_rec["components"]["chart_focus_line"]["clipped_elements_count"], 1)
            self.assertFalse(v_rec["components"]["chart_focus_line"]["verified"])

    def test_14_source_hygiene_stdlib_only_no_fstring_backslashes_and_fallback(self) -> None:
        runner_path = SCRIPT_DIR / "run_browserstack_wave17_composable_components.py"
        src = runner_path.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(runner_path))
        self.assertIsNotNone(tree)
        self.assertNotIn("BROWSERSTACK_ACCESS_KEY=", src)

        forbidden_mods = {"PIL", "cv2", "numpy", "requests", "torch", "mlx"}
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    self.assertNotIn(alias.name.split(".")[0], forbidden_mods)
            elif isinstance(node, ast.ImportFrom) and node.module:
                self.assertNotIn(node.module.split(".")[0], forbidden_mods)

        with runner_path.open("rb") as fh:
            for tok in tokenize.tokenize(fh.readline):
                if tok.type == tokenize.STRING:
                    prefix = tok.string.split('"', 1)[0].split("'", 1)[0].lower()
                    if "f" in prefix:
                        self.assertNotIn(
                            "\\",
                            tok.string,
                            f"Forbidden backslash inside f-string at line {tok.start[0]}",
                        )

        fake_catalog = wave9.parse_devices_catalog(
            [
                {"device": "Google Pixel 9 Pro", "os": "android", "os_version": "15.0"},
                {"device": "Google Pixel 9", "os": "android", "os_version": "15.0"},
            ]
        )
        filtered = [
            d
            for d in fake_catalog
            if wave9.normalize_device_key(d.device_key)
            != wave9.normalize_device_key("Google Pixel 9 Pro-15.0")
        ]
        slot = [s for s in wave17.WAVE17_SLOTS if s.slot_id == "android_pixel9_pro_flagship"]
        resolved = wave17.resolve_wave17_slots(slot, filtered, allow_unverified=False)
        self.assertEqual(resolved[0]["resolved_device"], "Google Pixel 9-15.0")


if __name__ == "__main__":
    unittest.main()
