#!/usr/bin/env python3
"""Hermetic bare-venv pure-stdlib unit tests for `scripts/audit_browserstack_visual_integrity.py`."""
from __future__ import annotations

import contextlib
import io
import json
import pathlib
import struct
import sys
import tempfile
from typing import List, Tuple
import unittest
import zlib

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import audit_browserstack_visual_integrity as vqa  # noqa: E402


def _make_raw_png_multi_idat(
    width: int,
    height: int,
    color_type: int,
    scanlines_with_filters: List[Tuple[int, bytes]],
) -> bytes:
    """Synthesize a valid multi-IDAT PNG directly via `struct` + `zlib`."""
    raw = bytearray()
    channels = {0: 1, 2: 3, 6: 4}[color_type]
    stride = width * channels
    prev = bytes(stride)
    for flt, row in scanlines_with_filters:
        assert len(row) == stride
        raw.append(flt)
        if flt == 0:
            raw.extend(row)
        elif flt == 1:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                raw.append((row[i] - left) & 0xFF)
        elif flt == 2:
            for i in range(stride):
                raw.append((row[i] - prev[i]) & 0xFF)
        elif flt == 3:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                raw.append((row[i] - ((left + prev[i]) >> 1)) & 0xFF)
        elif flt == 4:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                up = prev[i]
                ul = prev[i - channels] if i >= channels else 0
                raw.append((row[i] - vqa.paeth_predictor(left, up, ul)) & 0xFF)
        else:
            raise ValueError(f"Unsupported filter {flt}")
        prev = row

    comp = zlib.compress(bytes(raw), level=6)
    mid = max(1, len(comp) // 2)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)

    def chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    return (
        vqa.PNG_SIGNATURE
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", comp[:mid])
        + chunk(b"IDAT", comp[mid:])
        + chunk(b"IEND", b"")
    )


def _render_ui_surface_rgb(
    width: int,
    height: int,
    bg: Tuple[int, int, int],
    card: Tuple[int, int, int],
    fg: Tuple[int, int, int],
    accent: Tuple[int, int, int],
) -> bytes:
    """Build a synthetic structured UI canvas with header, cards, and text bars."""
    buf = bytearray(bytes(bg) * (width * height))

    def fill(x0: int, y0: int, x1: int, y1: int, col: Tuple[int, int, int]) -> None:
        xa, xb = max(0, x0), min(width, x1)
        ya, yb = max(0, y0), min(height, y1)
        if xa >= xb or ya >= yb:
            return
        row_bytes = bytes(col) * (xb - xa)
        for y in range(ya, yb):
            off = (y * width + xa) * 3
            buf[off : off + len(row_bytes)] = row_bytes

    # Header bar + title glyph blocks
    fill(0, 0, width, max(4, height // 7), card)
    for gx in range(4, width - 6, 7):
        fill(gx, 2, gx + 2, max(3, height // 12), fg)

    # Central UI cards + realistic-density text strokes + accent CTA button
    fill(2, height // 4, width - 2, (3 * height) // 5, card)
    for ty in range(height // 4 + 3, (3 * height) // 5 - 3, 6):
        for gx in range(5, width - 7, 7):
            fill(gx, ty, gx + 3, ty + 1, fg)

    fill(4, (2 * height) // 3, width - 4, (4 * height) // 5, accent)
    fill(8, (2 * height) // 3 + 2, width - 8, (2 * height) // 3 + 3, fg)
    return bytes(buf)


class AuditBrowserStackVisualIntegrityTests(unittest.TestCase):
    def test_01_png_decoder_all_five_filters_rgb_rgba_grayscale_and_crc(self) -> None:
        w, h = 19, 15
        # Deterministic textured RGB pattern exercising wrap-around arithmetic
        rgb_pixels = bytearray(w * h * 3)
        rgba_pixels = bytearray(w * h * 4)
        gray_pixels = bytearray(w * h)
        for y in range(h):
            for x in range(w):
                r = (x * 37 + y * 53 + 17) & 0xFF
                g = (x * 71 + y * 29 + 91) & 0xFF
                b = (x * 13 + y * 97 + 203) & 0xFF
                a = 255 - ((x + y) % 64)
                o3 = (y * w + x) * 3
                rgb_pixels[o3 : o3 + 3] = bytes((r, g, b))
                o4 = (y * w + x) * 4
                rgba_pixels[o4 : o4 + 4] = bytes((r, g, b, a))
                gray_pixels[y * w + x] = g

        for flt in (0, 1, 2, 3, 4):
            png_rgb = vqa.encode_png_bytes(w, h, bytes(rgb_pixels), color_type=2, filter_type=flt)
            dec_rgb = vqa.decode_png_bytes(png_rgb)
            self.assertEqual((dec_rgb.width, dec_rgb.height), (w, h))
            self.assertEqual(dec_rgb.rgb, bytes(rgb_pixels))
            self.assertEqual(dec_rgb.filter_counts[flt], h)

            png_rgba = vqa.encode_png_bytes(w, h, bytes(rgba_pixels), color_type=6, filter_type=flt)
            dec_rgba = vqa.decode_png_bytes(png_rgba)
            self.assertEqual(dec_rgba.rgb, bytes(rgb_pixels))
            self.assertIsNotNone(dec_rgba.alpha)
            self.assertEqual(dec_rgba.alpha, bytes(rgba_pixels[3::4]))

            png_gray = vqa.encode_png_bytes(w, h, bytes(gray_pixels), color_type=0, filter_type=flt)
            dec_gray = vqa.decode_png_bytes(png_gray)
            self.assertEqual(dec_gray.rgb[0::3], bytes(gray_pixels))
            self.assertEqual(dec_gray.rgb[1::3], bytes(gray_pixels))
            self.assertEqual(dec_gray.rgb[2::3], bytes(gray_pixels))

        # Mixed filter per scanline across split multi-IDAT chunks (including repeated identical rows)
        mixed_rows: List[Tuple[int, bytes]] = []
        expected_rgb = bytearray()
        for y in range(h):
            src_y = y - 1 if y in (5, 11) else y
            row = bytes(rgba_pixels[src_y * w * 4 : (src_y + 1) * w * 4])
            mixed_rows.append((y % 5, row))
            for x in range(w):
                expected_rgb.extend(row[x * 4 : x * 4 + 3])
        multi_png = _make_raw_png_multi_idat(w, h, 6, mixed_rows)
        dec_multi = vqa.decode_png_bytes(multi_png)
        self.assertEqual(dec_multi.rgb, bytes(expected_rgb))

        # Corrupted CRC32 must fail closed
        corrupted = bytearray(multi_png)
        corrupted[20] ^= 0xFF
        with self.assertRaises(ValueError):
            vqa.decode_png_bytes(bytes(corrupted), verify_crc=True)

    def test_02_blank_white_and_pillarboxed_blank_frames_fail_closed(self) -> None:
        # Pure #FFFFFF blank frame
        w, h = 32, 48
        blank_png = vqa.encode_png_bytes(
            w, h, b"\xff\xff\xff" * (w * h), color_type=2, filter_type=4
        )
        res = vqa.audit_png_bytes(blank_png, name="07_kaleido_archival_day_folio.png")
        self.assertAlmostEqual(res["mean_luminance"], 1.0, places=4)
        self.assertAlmostEqual(res["std_luminance"], 0.0, places=4)
        self.assertFalse(res["non_blank_healthy"])
        self.assertIn(vqa.GATE_BLANK_OR_SOLID, res["gate_failures"])

        # Square 240x240 frame with black side pillarboxes + Android 3-button gray nav bar + blank #FFFFFF body
        pw, ph = 240, 240
        pbuf = bytearray(b"\x00\x00\x00" * (pw * ph))
        vx0, vx1 = 66, 174  # 108x240 active viewport (pillarbox_ratio = 0.55)
        for y in range(ph):
            col = b"\x90\x90\x90" if y >= int(ph * 0.94) else b"\xff\xff\xff"
            for x in range(vx0, vx1):
                off = (y * pw + x) * 3
                pbuf[off : off + 3] = col
        pbox_png = vqa.encode_png_bytes(pw, ph, bytes(pbuf), color_type=2, filter_type=4)
        pres = vqa.audit_png_bytes(pbox_png, name="07_kaleido_archival_day_folio.png")
        self.assertAlmostEqual(pres["pillarbox_ratio"], 0.55, places=2)
        self.assertLess(pres["interior_std_luminance"], 0.02)
        self.assertFalse(pres["non_blank_healthy"])
        self.assertIn(vqa.GATE_BLANK_OR_SOLID, pres["gate_failures"])

    def test_03_theme_luma_polarity_mismatch_and_healthy_dark_light_frames(self) -> None:
        w, h = 40, 64
        # Light Kaleido Archival Day (#F4EFE4) UI surface mislabeled as nocturne_night
        light_rgb = _render_ui_surface_rgb(
            w,
            h,
            bg=(0xF4, 0xEF, 0xE4),
            card=(0xFF, 0xFD, 0xF8),
            fg=(0x16, 0x15, 0x13),
            accent=(0x1B, 0x49, 0x65),
        )
        light_png = vqa.encode_png_bytes(w, h, light_rgb, color_type=2, filter_type=3)

        mislabeled_night = vqa.audit_png_bytes(
            light_png, name="08_nocturne_intaglio_night_folio.png"
        )
        self.assertGreater(mislabeled_night["std_luminance"], 0.05)
        self.assertGreater(mislabeled_night["mean_luminance"], 0.30)
        self.assertFalse(mislabeled_night["non_blank_healthy"])
        self.assertIn(vqa.GATE_THEME_POLARITY, mislabeled_night["gate_failures"])
        self.assertNotIn(vqa.GATE_BLANK_OR_SOLID, mislabeled_night["gate_failures"])

        # Same light PNG properly labeled as kaleido_archival_day -> PASS
        healthy_day = vqa.audit_png_bytes(light_png, name="07_kaleido_archival_day_folio.png")
        self.assertTrue(healthy_day["non_blank_healthy"])
        self.assertEqual(healthy_day["gate_failures"], [])

        # Healthy dark (#0D1117) UI surface with crisp contrast
        dark_rgb = _render_ui_surface_rgb(
            w,
            h,
            bg=(0x0D, 0x11, 0x17),
            card=(0x16, 0x1B, 0x22),
            fg=(0xF0, 0xF6, 0xFC),
            accent=(0x23, 0x86, 0x36),
        )
        dark_png = vqa.encode_png_bytes(w, h, dark_rgb, color_type=2, filter_type=4)

        healthy_night = vqa.audit_png_bytes(dark_png, name="08_nocturne_intaglio_night_folio.png")
        self.assertGreater(healthy_night["std_luminance"], 0.05)
        self.assertLessEqual(healthy_night["mean_luminance"], 0.30)
        self.assertTrue(healthy_night["non_blank_healthy"])
        self.assertEqual(healthy_night["gate_failures"], [])

        # Dark PNG mislabeled as kaleido_archival_day -> FAIL
        mislabeled_day = vqa.audit_png_bytes(dark_png, name="07_kaleido_archival_day_folio.png")
        self.assertLess(mislabeled_day["mean_luminance"], 0.22)
        self.assertFalse(mislabeled_day["non_blank_healthy"])
        self.assertIn(vqa.GATE_THEME_POLARITY, mislabeled_day["gate_failures"])

    def test_04_bottom_strip_bleed_through_contrast_measurement(self) -> None:
        w, h = 60, 220
        dark_rgb = bytearray(
            _render_ui_surface_rgb(
                w,
                h,
                bg=(0x0D, 0x11, 0x17),
                card=(0x16, 0x1B, 0x22),
                fg=(0xE6, 0xED, 0xF3),
                accent=(0x1F, 0x6F, 0xEB),
            )
        )
        # Inject white bottom bleed-through strip with dark glyph ticks in bottom 4% rows
        for y in range(h - 8, h):
            for x in range(w):
                col = (0x11, 0x11, 0x11) if (x % 5 == 0 and y % 2 == 0) else (0xFA, 0xFA, 0xFA)
                off = (y * w + x) * 3
                dark_rgb[off : off + 3] = bytes(col)
        bleed_png = vqa.encode_png_bytes(w, h, bytes(dark_rgb), color_type=2, filter_type=2)
        res = vqa.audit_png_bytes(bleed_png, name="02_control_plane_modes_pdvr.png")
        self.assertGreater(res["bottom_strip_contrast"], 0.50)
        self.assertTrue(res["bottom_bleed_through_suspect"])

    def test_05_launcher_escape_via_hierarchy_xml_metadata_and_wallpaper_heuristics(self) -> None:
        w, h = 40, 64
        dark_rgb = _render_ui_surface_rgb(
            w,
            h,
            bg=(0x0D, 0x11, 0x17),
            card=(0x16, 0x1B, 0x22),
            fg=(0xF0, 0xF6, 0xFC),
            accent=(0x23, 0x86, 0x36),
        )
        png_bytes = vqa.encode_png_bytes(w, h, dark_rgb, color_type=2)

        # 1. Companion Hierarchy XML with NexusLauncher package
        launcher_xml = (
            '<?xml version="1.0" encoding="UTF-8"?>'
            '<hierarchy rotation="0">'
            '<node index="0" package="com.google.android.apps.nexuslauncher" '
            'resource-id="com.google.android.apps.nexuslauncher:id/workspace" />'
            "</hierarchy>"
        )
        res_xml_bad = vqa.audit_png_bytes(
            png_bytes,
            name="01_enablement_radar_airgap.png",
            hierarchy_xml_text=launcher_xml,
        )
        self.assertFalse(res_xml_bad["non_blank_healthy"])
        self.assertIn(vqa.GATE_LAUNCHER_ESCAPE, res_xml_bad["gate_failures"])

        # 2. Companion Hierarchy XML with Selfware Substrate package -> PASS
        selfware_xml = (
            '<?xml version="1.0" encoding="UTF-8"?>'
            '<hierarchy rotation="0">'
            '<node index="0" package="design.selfware.substrate" text="Endpoint Radar" />'
            "</hierarchy>"
        )
        res_xml_ok = vqa.audit_png_bytes(
            png_bytes,
            name="01_enablement_radar_airgap.png",
            hierarchy_xml_text=selfware_xml,
        )
        self.assertTrue(res_xml_ok["non_blank_healthy"])

        # 3. Metadata foreground_package launcher escape
        res_meta_bad = vqa.audit_png_bytes(
            png_bytes,
            name="01_enablement_radar_airgap.png",
            metadata={"foreground_package": "com.sec.android.app.launcher"},
        )
        self.assertFalse(res_meta_bad["non_blank_healthy"])
        self.assertIn(vqa.GATE_LAUNCHER_ESCAPE, res_meta_bad["gate_failures"])

        # 4. Mobile-viewport (200x360) vibrant gradient wallpaper escape without XML
        mw, mh = 200, 360
        wp = bytearray(mw * mh * 3)
        for y in range(mh):
            for x in range(mw):
                r = min(255, int(30 + (x / mw) * 190))
                g = min(255, int(15 + (y / mh) * 110))
                b = min(255, int(120 + ((x + y) / (mw + mh)) * 130))
                off = (y * mw + x) * 3
                wp[off : off + 3] = bytes((r, g, b))
        wp_png = vqa.encode_png_bytes(mw, mh, bytes(wp), color_type=2, filter_type=4)
        res_wp = vqa.audit_png_bytes(wp_png, name="01_invisible_forces_frame.png")
        self.assertFalse(res_wp["non_blank_healthy"])
        self.assertIn(vqa.GATE_LAUNCHER_ESCAPE, res_wp["gate_failures"])

    def test_06_suite_directory_audit_separates_fixture_vs_live_inference_sessions(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)

            # Suite A: UI fixture suite with 1 healthy frame, 1 blank frame, 1 XML launcher frame,
            # duplicate summary path, and 1 unlisted error device folder
            fixture_suite = root / "browserstack_wave13_fixture_sample"
            dev_ok = fixture_suite / "android_pixel_9_pro_15_0" / "screenshots"
            dev_err = fixture_suite / "ios_iphone_15_pro_17" / "screenshots"
            dev_ok.mkdir(parents=True)
            dev_err.mkdir(parents=True)

            healthy_rgb = _render_ui_surface_rgb(
                40, 64, (0x0D, 0x11, 0x17), (0x16, 0x1B, 0x22), (0xF0, 0xF6, 0xFC), (0x23, 0x86, 0x36)
            )
            p_healthy = dev_ok / "02_spawner_night.png"
            p_healthy.write_bytes(vqa.encode_png_bytes(40, 64, healthy_rgb))

            p_blank = dev_ok / "07_kaleido_archival_day.png"
            p_blank.write_bytes(vqa.encode_png_bytes(32, 48, b"\xff\xff\xff" * (32 * 48)))

            p_launch = dev_ok / "01_radar.png"
            p_launch.write_bytes(vqa.encode_png_bytes(40, 64, healthy_rgb))
            p_launch.with_suffix(".xml").write_text(
                '<hierarchy><node package="com.google.android.apps.nexuslauncher"/></hierarchy>',
                encoding="utf-8",
            )

            # Error orphan session
            (dev_err.parent / "session_detail.json").write_text(
                json.dumps({"status": "error"}), encoding="utf-8"
            )
            (dev_err / "01_invisible_forces_frame.png").write_bytes(
                vqa.encode_png_bytes(40, 64, healthy_rgb)
            )

            # Composite root board (should be skipped as composite contact sheet)
            (fixture_suite / "wave13_master_visual_board.png").write_bytes(
                vqa.encode_png_bytes(32, 32, b"\xff\xff\xff" * (32 * 32))
            )

            (fixture_suite / "summary.json").write_text(
                json.dumps(
                    {
                        "schema_version": "selfware-bs-wave13-test/1.0",
                        "trust_state": "live_real_device_verified",
                        "devices_total": 1,
                        "devices_passing": 1,
                        "total_screenshots_pulled": 4,
                        "devices": [
                            {
                                "slot_id": "android_pixel9",
                                "platform": "android",
                                "device_key": "Google Pixel 9 Pro-15.0",
                                "session_status": "passed",
                                "healthy_frames_count": 3,
                                "screenshot_paths": [
                                    str(p_launch),
                                    str(p_healthy),
                                    str(p_healthy),  # intentional duplicate entry
                                    str(p_blank),
                                ],
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )

            res_fix = vqa.audit_browserstack_suite_dir(fixture_suite)
            self.assertEqual(res_fix["session_scope_breakdown"]["ui_fixture_sessions_count"], 2)
            self.assertEqual(res_fix["session_scope_breakdown"]["live_inference_sessions_count"], 0)
            self.assertEqual(res_fix["metrics"]["duplicate_summary_screenshot_refs"], 1)
            self.assertEqual(res_fix["metrics"]["measured_referenced_screenshots_total"], 3)
            self.assertEqual(res_fix["metrics"]["measured_referenced_screenshots_healthy"], 1)
            self.assertEqual(res_fix["metrics"]["composite_contact_sheets_skipped"], 1)
            self.assertFalse(res_fix["suite_visual_gate_passed"])

            # Suite B: Live GGUF inference benchmark suite
            live_suite = root / "browserstack_real_device_benchmarks"
            live_suite.mkdir(parents=True)
            (live_suite / "report.md").write_text("# Benchmark Report\n", encoding="utf-8")
            (live_suite / "summary.json").write_text(
                json.dumps(
                    {
                        "schema_version": "selfware-bs-real-device-benchmarks/1.0",
                        "trust_state": "live_real_device_measured",
                        "devices_total": 1,
                        "devices_passing": 1,
                        "devices": [
                            {
                                "slot_id": "ios_iphone16pm",
                                "platform": "ios",
                                "device_key": "iPhone 16 Pro Max-18",
                                "session_status": "passed",
                                "q4_0_270m_tok_s": 251.9,
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            res_live = vqa.audit_browserstack_suite_dir(live_suite)
            self.assertEqual(res_live["session_scope_breakdown"]["live_inference_sessions_count"], 1)
            self.assertEqual(res_live["session_scope_breakdown"]["ui_fixture_sessions_count"], 0)
            self.assertTrue(res_live["suite_visual_gate_passed"])

            # CLI strict gate returns 1 on defective fixture suite and 0 on clean live suite
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(vqa.main(["--compact", "--strict", str(fixture_suite)]), 1)
                self.assertEqual(vqa.main(["--compact", "--strict", str(live_suite)]), 0)

    def test_07_tablet_centered_dark_modal_over_light_backdrop_passes_night_polarity(self) -> None:
        tw, th = 520, 680
        # Light dimmed iPad backdrop (#D6DCE5) with centered Nocturne (#101210) .page modal
        buf = bytearray(bytes((0xD6, 0xDC, 0xE5)) * (tw * th))
        mx0, mx1 = int(tw * 0.16), int(tw * 0.84)
        my0, my1 = int(th * 0.14), int(th * 0.86)
        dark_row = bytes((0x10, 0x12, 0x10)) * (mx1 - mx0)
        gold_row = bytes((0xC8, 0x9E, 0x4C)) * (mx1 - mx0 - 40)
        for y in range(my0, my1):
            off = (y * tw + mx0) * 3
            buf[off : off + len(dark_row)] = dark_row
            if y % 36 in (12, 13, 14):
                goff = (y * tw + mx0 + 20) * 3
                buf[goff : goff + len(gold_row)] = gold_row
        ipad_png = vqa.encode_png_bytes(tw, th, bytes(buf), color_type=2, filter_type=4)
        res = vqa.audit_png_bytes(ipad_png, name="03_comp_productivity_focus_night.png")
        self.assertTrue(res["is_tablet_centered_modal"])
        self.assertLessEqual(res["center_modal_luminance"], 0.30)
        self.assertTrue(res["non_blank_healthy"])
        self.assertEqual(res["gate_failures"], [])

    def test_08_stale_brain_uuid_summary_path_remapping_flagged_in_discrepancies(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            old_suite = root / "old_uuid" / "browserstack_wave17_sample"
            new_suite = root / "live_uuid" / "browserstack_wave17_sample"
            old_shots = old_suite / "ios_iphone_16_pro_18" / "screenshots"
            new_shots = new_suite / "ios_iphone_16_pro_18" / "screenshots"
            old_shots.mkdir(parents=True)
            new_shots.mkdir(parents=True)

            rgb = _render_ui_surface_rgb(
                40, 64, (0xF4, 0xEF, 0xE4), (0xFF, 0xFD, 0xF8), (0x16, 0x15, 0x13), (0x1B, 0x49, 0x65)
            )
            png = vqa.encode_png_bytes(40, 64, rgb)
            stale_png_path = old_shots / "01_comp_workflows_dag_day.png"
            live_png_path = new_shots / "01_comp_workflows_dag_day.png"
            stale_png_path.write_bytes(png)
            live_png_path.write_bytes(png)

            (new_suite / "report.md").write_text("# Report\n", encoding="utf-8")
            (new_suite / "summary.json").write_text(
                json.dumps(
                    {
                        "schema_version": "selfware-bs-wave17-test/1.0",
                        "trust_state": "live_real_device_verified",
                        "devices_total": 1,
                        "devices_passing": 1,
                        "total_screenshots_pulled": 1,
                        "devices": [
                            {
                                "slot_id": "ios_iphone16_pro",
                                "platform": "ios",
                                "device_key": "iPhone 16 Pro-18",
                                "session_status": "passed",
                                "healthy_frames_count": 1,
                                "screenshot_paths": [str(stale_png_path)],
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            res = vqa.audit_browserstack_suite_dir(new_suite)
            self.assertEqual(res["metrics"]["measured_referenced_screenshots_total"], 1)
            self.assertEqual(res["metrics"]["measured_referenced_screenshots_healthy"], 1)
            self.assertTrue(
                any("stale_path_prefix_in_summary_json:1_remapped" in d for d in res["receipt_discrepancies"])
            )


if __name__ == "__main__":
    unittest.main()
