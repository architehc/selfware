#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only unit tests for Wave 7 BrowserStack visual harness.

Tests:
  1. Pure-Python PNG decoder & encoder across filters (None/Sub/Up/Paeth), color types
     (Grayscale 0, RGB 2, Indexed PLTE 3, RGBA 6), and Adam7 interlacing.
  2. Corrupt/truncated/bad-CRC PNG handling without uncaught exceptions.
  3. Blank / solid-color crash screen detection vs rich rendered UI frames.
  4. Light-mode status-bar white-on-white regression detector (and passing dark-ink fix).
  5. Dark-mode status-bar dark-on-dark regression detector (and passing light-ink fix).
  6. Fresh Styles Dark (`dieter_industrial`) vs Light (`nordic_frost` / `eink_monochrome`)
     luminance differentiation (`Delta Y >= 0.25`) pass & fail verification.
  7. Cross-studio frozen/duplicate navigation detection.
  8. Strict 0 B external cloud TX egress verification (Android TrafficStats, iOS receipts,
     non-zero violations, and missing-proof honesty per AGENTS.md Rule 3).
  9. Dynamic device availability resolver across Android & iOS catalogs (OS floor
     enforcement rejecting iPhone SE 2022-15, deduplication, dynamic foldable matching,
     and honest catalog-gap notes).
 10. Framework-specific `/espresso/v2/devices` & `/xcuitest/v2/devices` endpoint query
     with `/devices.json` fallback and credential scrubbing.
 11. Honest failure harvesting into FunctionGemma RSI counterexample JSONL rows.
 12. CLI `--audit-dir` end-to-end passing and defect-failing sweeps.
 13. CLI `--dry-run` report generation (both offline-catalog-resolved and plan-only).
 14. Strict env-var-only credential loading and comprehensive secret redaction.
"""

from __future__ import annotations

import base64
import contextlib
import io
import json
import os
import pathlib
import struct
import sys
import tempfile
import unittest
import zlib
from typing import List, Optional, Tuple
from unittest import mock

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_wave7_apps_and_styles_visual as wave7  # noqa: E402


# ---------------------------------------------------------------------------
# Synthetic Pure-Python PNG Fixture Builders (Zero External Dependencies)
# ---------------------------------------------------------------------------


def make_solid_png(width: int, height: int, rgb: Tuple[int, int, int]) -> bytes:
    pixel = bytes(rgb)
    raw = pixel * (width * height)
    return wave7.encode_png_rgb(width, height, raw, filter_type=0, color_type=2)


def make_ui_screen_png(
    width: int,
    height: int,
    *,
    bg_rgb: Tuple[int, int, int],
    card_rgb: Tuple[int, int, int],
    accent_rgb: Tuple[int, int, int],
    text_rgb: Tuple[int, int, int],
    status_bar_icon_rgb: Tuple[int, int, int],
    layout_variant: int = 0,
    filter_type: int = 0,
    as_rgba: bool = False,
) -> bytes:
    """Render a realistic synthetic mobile UI screenshot (status bar + cards + text + CTA)."""
    buf = bytearray(width * height * (4 if as_rgba else 3))
    stride_px = 4 if as_rgba else 3

    def set_px(x: int, y: int, rgb: Tuple[int, int, int]) -> None:
        if 0 <= x < width and 0 <= y < height:
            idx = (y * width + x) * stride_px
            buf[idx] = rgb[0]
            buf[idx + 1] = rgb[1]
            buf[idx + 2] = rgb[2]
            if as_rgba:
                buf[idx + 3] = 255

    def fill_rect(x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        for yy in range(max(0, y0), min(height, y1)):
            row = yy * width * stride_px
            for xx in range(max(0, x0), min(width, x1)):
                idx = row + xx * stride_px
                buf[idx] = rgb[0]
                buf[idx + 1] = rgb[1]
                buf[idx + 2] = rgb[2]
                if as_rgba:
                    buf[idx + 3] = 255

    # Fill base canvas
    fill_rect(0, 0, width, height, bg_rgb)

    # Top status bar (top 5%): draw clock on left + signal/battery bars on right (~4% area)
    top_h = max(6, int(round(height * 0.05)))
    bar_y0 = max(1, top_h // 4)
    bar_y1 = max(bar_y0 + 2, (top_h * 3) // 4)
    fill_rect(max(2, width // 16), bar_y0, max(6, width // 5), bar_y1, status_bar_icon_rgb)
    fill_rect(width - max(8, width // 5), bar_y0, width - max(2, width // 16), bar_y1, status_bar_icon_rgb)

    # Header bar + title stroke
    hdr_y0 = top_h + 4
    hdr_y1 = hdr_y0 + max(8, height // 12)
    fill_rect(6, hdr_y0, width - 6, hdr_y1, card_rgb)
    fill_rect(12, hdr_y0 + 3, width // 2, hdr_y0 + 6, text_rgb)
    fill_rect(width - width // 4, hdr_y0 + 2, width - 10, hdr_y1 - 2, accent_rgb)

    # Distinct content layout per studio variant
    body_top = hdr_y1 + 6
    if layout_variant == 0:
        # Stacked cards
        fill_rect(8, body_top, width - 8, body_top + height // 4, card_rgb)
        fill_rect(14, body_top + 6, width - 20, body_top + 10, text_rgb)
        fill_rect(14, body_top + 14, width // 2, body_top + 18, accent_rgb)
        card2_y = body_top + height // 4 + 8
        fill_rect(8, card2_y, width - 8, min(height - 12, card2_y + height // 4), card_rgb)
        fill_rect(14, card2_y + 6, width - 16, card2_y + 10, text_rgb)
    elif layout_variant == 1:
        # 2-column Bento grid with large accent hero block on right
        mid_x = width // 2
        fill_rect(6, body_top, mid_x - 3, height - 18, card_rgb)
        fill_rect(mid_x + 3, body_top, width - 6, body_top + height // 3, accent_rgb)
        fill_rect(mid_x + 3, body_top + height // 3 + 6, width - 6, height - 18, text_rgb)
    else:
        # Bottom heavy dashboard with diagonal chart bars
        fill_rect(8, body_top, width - 8, body_top + height // 6, accent_rgb)
        chart_y = body_top + height // 6 + 8
        for col in range(5):
            cx0 = 10 + col * max(6, (width - 20) // 5)
            bar_h = max(8, ((col + 1) * (height // 12)))
            fill_rect(cx0, max(chart_y, height - 10 - bar_h), cx0 + max(4, width // 10), height - 10, text_rgb)

    # Extra crisp pixel edges for text texture
    for i in range(0, min(width - 16, 40), 4):
        set_px(10 + i, min(height - 4, body_top + 2), text_rgb)

    return wave7.encode_png_rgb(
        width,
        height,
        bytes(buf),
        filter_type=filter_type,
        color_type=6 if as_rgba else 2,
    )


def make_indexed_plte_png(width: int, height: int) -> bytes:
    """Build a valid 8-bit indexed color_type=3 PNG with PLTE chunk."""
    palette = bytes([10, 12, 15, 240, 244, 248, 37, 99, 235])  # 3 colors
    raw_lines = bytearray()
    for y in range(height):
        raw_lines.append(0)  # Filter None
        for x in range(width):
            raw_lines.append((x + y) % 3)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 3, 0, 0, 0)
    return (
        wave7.PNG_SIGNATURE
        + wave7._make_png_chunk(b"IHDR", ihdr)
        + wave7._make_png_chunk(b"PLTE", palette)
        + wave7._make_png_chunk(b"IDAT", zlib.compress(bytes(raw_lines)))
        + wave7._make_png_chunk(b"IEND", b"")
    )


def make_grayscale_png(width: int, height: int) -> bytes:
    """Build a valid 8-bit grayscale color_type=0 PNG."""
    raw_lines = bytearray()
    for y in range(height):
        raw_lines.append(0)
        for x in range(width):
            raw_lines.append((x * 13 + y * 7) & 0xFF)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)
    return (
        wave7.PNG_SIGNATURE
        + wave7._make_png_chunk(b"IHDR", ihdr)
        + wave7._make_png_chunk(b"IDAT", zlib.compress(bytes(raw_lines)))
        + wave7._make_png_chunk(b"IEND", b"")
    )


def make_adam7_interlaced_rgb_png(width: int, height: int) -> Tuple[bytes, bytes]:
    """Build a valid Adam7 interlaced RGB PNG and return (png_bytes, expected_rgb)."""
    expected = bytearray(width * height * 3)
    for y in range(height):
        for x in range(width):
            idx = (y * width + x) * 3
            expected[idx] = (x * 17) & 0xFF
            expected[idx + 1] = (y * 23) & 0xFF
            expected[idx + 2] = ((x + y) * 11) & 0xFF

    stream = bytearray()
    for x0, y0, dx, dy in wave7._ADAM7_PASSES:
        pass_w = (width - x0 + dx - 1) // dx if width > x0 else 0
        pass_h = (height - y0 + dy - 1) // dy if height > y0 else 0
        if pass_w <= 0 or pass_h <= 0:
            continue
        for py in range(pass_h):
            stream.append(0)  # Filter None
            dst_y = y0 + py * dy
            for px in range(pass_w):
                dst_x = x0 + px * dx
                src = (dst_y * width + dst_x) * 3
                stream.extend(expected[src : src + 3])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 1)
    png_bytes = (
        wave7.PNG_SIGNATURE
        + wave7._make_png_chunk(b"IHDR", ihdr)
        + wave7._make_png_chunk(b"IDAT", zlib.compress(bytes(stream)))
        + wave7._make_png_chunk(b"IEND", b"")
    )
    return png_bytes, bytes(expected)


# ---------------------------------------------------------------------------
# Unit Tests
# ---------------------------------------------------------------------------


class TestPurePythonPngDecoder(unittest.TestCase):
    def test_pure_python_png_decoder_all_filters_and_color_types(self) -> None:
        w, h = 24, 20
        rgb_src = bytes(((x * 19 + y * 5) & 0xFF, (y * 13) & 0xFF, (x * 7) & 0xFF)[c] for y in range(h) for x in range(w) for c in range(3))
        rgba_src = bytearray()
        for i in range(0, len(rgb_src), 3):
            rgba_src.extend(rgb_src[i : i + 3])
            rgba_src.append(255)

        for ftype in (0, 1, 2, 3, 4):
            with self.subTest(filter_type=ftype, color_type=2):
                encoded = wave7.encode_png_rgb(w, h, rgb_src, filter_type=ftype, color_type=2)
                decoded = wave7.decode_png_bytes(encoded)
                self.assertEqual((decoded.width, decoded.height), (w, h))
                self.assertEqual(decoded.rgb_bytes, rgb_src)

            with self.subTest(filter_type=ftype, color_type=6):
                encoded_rgba = wave7.encode_png_rgb(w, h, bytes(rgba_src), filter_type=ftype, color_type=6)
                decoded_rgba = wave7.decode_png_bytes(encoded_rgba)
                self.assertEqual(decoded_rgba.rgb_bytes, rgb_src)

        # Indexed PLTE PNG (color_type=3)
        idx_png = make_indexed_plte_png(12, 10)
        dec_idx = wave7.decode_png_bytes(idx_png)
        self.assertEqual(dec_idx.pixel_rgb(0, 0), (10, 12, 15))
        self.assertEqual(dec_idx.pixel_rgb(1, 0), (240, 244, 248))
        self.assertEqual(dec_idx.pixel_rgb(2, 0), (37, 99, 235))

        # Grayscale PNG (color_type=0)
        gray_png = make_grayscale_png(10, 8)
        dec_gray = wave7.decode_png_bytes(gray_png)
        r, g, b = dec_gray.pixel_rgb(3, 2)
        self.assertEqual((r, g, b), ((3 * 13 + 2 * 7) & 0xFF,) * 3)

        # Adam7 Interlaced PNG (interlace=1)
        interlaced_png, expected_rgb = make_adam7_interlaced_rgb_png(17, 13)
        dec_interlaced = wave7.decode_png_bytes(interlaced_png)
        self.assertEqual(dec_interlaced.rgb_bytes, expected_rgb)

    def test_corrupt_png_and_bad_crc_rejected_cleanly(self) -> None:
        with self.assertRaises(wave7.PngDecodeError):
            wave7.decode_png_bytes(b"NOT_A_PNG_AT_ALL_12345678901234567890")

        valid = make_solid_png(16, 16, (20, 30, 40))
        # Flip last byte of IHDR CRC (offset 8 + 4 + 4 + 13 + 3 = 32)
        corrupted = bytearray(valid)
        corrupted[32] ^= 0xFF
        with self.assertRaises(wave7.PngDecodeError):
            wave7.decode_png_bytes(bytes(corrupted))

        with tempfile.TemporaryDirectory() as tmp:
            bad_path = pathlib.Path(tmp) / "corrupt.png"
            bad_path.write_bytes(bytes(corrupted))
            rep = wave7.audit_png_screenshot(bad_path)
            self.assertFalse(rep["decoded"])
            self.assertFalse(rep["passed"])
            self.assertEqual(rep["defects"][0]["violation_kind"], "corrupt_or_unreadable_png")


class TestVisualDefectDetectors(unittest.TestCase):
    def test_blank_and_solid_color_crash_screen_detector(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)
            for name, rgb in (
                ("black_crash.png", (0, 0, 0)),
                ("white_blank.png", (255, 255, 255)),
                ("solid_blue.png", (37, 99, 235)),
            ):
                p = tmp_dir / name
                p.write_bytes(make_solid_png(80, 140, rgb))
                rep = wave7.audit_png_screenshot(p)
                self.assertTrue(rep["is_blank_or_solid"], f"{name} should be detected as blank")
                self.assertFalse(rep["passed"])
                kinds = [d["violation_kind"] for d in rep["defects"]]
                self.assertIn("blank_or_solid_screen", kinds)

            # Rich UI screen passes
            rich_path = tmp_dir / "rich_screen.png"
            rich_path.write_bytes(
                make_ui_screen_png(
                    100,
                    180,
                    bg_rgb=(248, 249, 250),
                    card_rgb=(255, 255, 255),
                    accent_rgb=(37, 99, 235),
                    text_rgb=(15, 23, 42),
                    status_bar_icon_rgb=(15, 23, 42),
                )
            )
            rep_rich = wave7.audit_png_screenshot(rich_path)
            self.assertFalse(rep_rich["is_blank_or_solid"])
            self.assertTrue(rep_rich["passed"], f"Unexpected defects: {rep_rich['defects']}")

    def test_status_bar_white_on_white_light_mode_regression_caught(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)
            # Regressed Light-mode frame: white/faint icons (#F4F6F8) on light background (#F8F9FA)
            bad_light = tmp_dir / "05_sculptor_style_light_nordic_frost.png"
            bad_light.write_bytes(
                make_ui_screen_png(
                    120,
                    200,
                    bg_rgb=(248, 249, 250),
                    card_rgb=(255, 255, 255),
                    accent_rgb=(37, 99, 235),
                    text_rgb=(15, 23, 42),
                    status_bar_icon_rgb=(255, 255, 255),  # White-on-white bug!
                )
            )
            rep_bad = wave7.audit_png_screenshot(bad_light)
            self.assertFalse(rep_bad["status_bar_contrast_ok"])
            self.assertLess(rep_bad["top_band_contrast_ratio"], 3.0)
            self.assertIn(
                "status_bar_light_mode_contrast_defect",
                [d["violation_kind"] for d in rep_bad["defects"]],
            )

            # Fixed Light-mode frame: dark ink icons (#0F172A) on light background (#F8F9FA)
            good_light = tmp_dir / "05_sculptor_style_light_nordic_frost_fixed.png"
            good_light.write_bytes(
                make_ui_screen_png(
                    120,
                    200,
                    bg_rgb=(248, 249, 250),
                    card_rgb=(255, 255, 255),
                    accent_rgb=(37, 99, 235),
                    text_rgb=(15, 23, 42),
                    status_bar_icon_rgb=(15, 23, 42),
                )
            )
            rep_good = wave7.audit_png_screenshot(good_light)
            self.assertTrue(rep_good["status_bar_contrast_ok"])
            self.assertGreater(rep_good["top_band_contrast_ratio"], 10.0)
            self.assertTrue(rep_good["passed"])

    def test_status_bar_dark_on_dark_regression_caught(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)
            bad_dark = tmp_dir / "04_sculptor_style_dark_dieter_industrial.png"
            bad_dark.write_bytes(
                make_ui_screen_png(
                    120,
                    200,
                    bg_rgb=(10, 12, 15),
                    card_rgb=(18, 22, 28),
                    accent_rgb=(52, 211, 153),
                    text_rgb=(240, 244, 248),
                    status_bar_icon_rgb=(20, 24, 30),  # Dark-on-dark bug!
                )
            )
            rep_bad = wave7.audit_png_screenshot(bad_dark)
            self.assertFalse(rep_bad["status_bar_contrast_ok"])
            self.assertIn(
                "status_bar_dark_mode_contrast_defect",
                [d["violation_kind"] for d in rep_bad["defects"]],
            )

            good_dark = tmp_dir / "04_sculptor_style_dark_dieter_industrial_fixed.png"
            good_dark.write_bytes(
                make_ui_screen_png(
                    120,
                    200,
                    bg_rgb=(10, 12, 15),
                    card_rgb=(18, 22, 28),
                    accent_rgb=(52, 211, 153),
                    text_rgb=(240, 244, 248),
                    status_bar_icon_rgb=(240, 244, 248),
                )
            )
            rep_good = wave7.audit_png_screenshot(good_dark)
            self.assertTrue(rep_good["status_bar_contrast_ok"])
            self.assertGreater(rep_good["top_band_contrast_ratio"], 10.0)
            self.assertTrue(rep_good["passed"])

    def test_fresh_styles_dark_vs_light_luminance_differentiation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pass_dir = pathlib.Path(tmp) / "pass_dev"
            pass_dir.mkdir()
            (pass_dir / "04_sculptor_style_dark_dieter_industrial.png").write_bytes(
                make_ui_screen_png(
                    100,
                    180,
                    bg_rgb=(10, 12, 15),
                    card_rgb=(18, 22, 28),
                    accent_rgb=(16, 185, 129),
                    text_rgb=(240, 244, 248),
                    status_bar_icon_rgb=(240, 244, 248),
                    as_rgba=True,
                )
            )
            (pass_dir / "05_sculptor_style_light_nordic_frost.png").write_bytes(
                make_ui_screen_png(
                    100,
                    180,
                    bg_rgb=(244, 247, 250),
                    card_rgb=(255, 255, 255),
                    accent_rgb=(37, 99, 235),
                    text_rgb=(15, 23, 42),
                    status_bar_icon_rgb=(15, 23, 42),
                    as_rgba=True,
                )
            )
            (pass_dir / "06_sculptor_style_light_eink_monochrome.png").write_bytes(
                make_ui_screen_png(
                    100,
                    180,
                    bg_rgb=(248, 248, 246),
                    card_rgb=(255, 255, 255),
                    accent_rgb=(24, 24, 27),
                    text_rgb=(9, 9, 11),
                    status_bar_icon_rgb=(9, 9, 11),
                )
            )
            (pass_dir / "device.log").write_text(
                "Wave7VisualE2E: TrafficStats UID TX delta=0 B (0 B verified, SDK=35)\n",
                encoding="utf-8",
            )
            res_pass = wave7.audit_device_directory("Google Pixel 9 Pro-15.0", pass_dir)
            self.assertEqual(res_pass["status"], "passed", f"Defects: {res_pass['defects']}")
            self.assertTrue(res_pass["palette_differentiation"]["checked"])
            self.assertTrue(res_pass["palette_differentiation"]["passed"])
            self.assertGreaterEqual(res_pass["palette_differentiation"]["luminance_delta"], 0.55)

            # Fail case: light style failed to apply and stayed nearly identical dark luminance
            fail_dir = pathlib.Path(tmp) / "fail_dev"
            fail_dir.mkdir()
            (fail_dir / "04_sculptor_style_dark_dieter_industrial.png").write_bytes(
                make_ui_screen_png(
                    100,
                    180,
                    bg_rgb=(15, 18, 22),
                    card_rgb=(25, 30, 36),
                    accent_rgb=(52, 211, 153),
                    text_rgb=(240, 244, 248),
                    status_bar_icon_rgb=(240, 244, 248),
                )
            )
            (fail_dir / "05_sculptor_style_light_nordic_frost.png").write_bytes(
                make_ui_screen_png(
                    100,
                    180,
                    bg_rgb=(30, 34, 40),
                    card_rgb=(42, 48, 56),
                    accent_rgb=(96, 165, 250),
                    text_rgb=(240, 244, 248),
                    status_bar_icon_rgb=(240, 244, 248),
                )
            )
            (fail_dir / "device.log").write_text(
                "Wave7VisualE2E: TrafficStats UID TX delta=0 B (0 B verified, SDK=35)\n",
                encoding="utf-8",
            )
            res_fail = wave7.audit_device_directory("Google Pixel 9 Pro-15.0", fail_dir)
            self.assertEqual(res_fail["status"], "failed")
            self.assertFalse(res_fail["palette_differentiation"]["passed"])
            defect_kinds = {d["violation_kind"] for d in res_fail["defects"]}
            self.assertIn("palette_luminance_delta_below_threshold", defect_kinds)

    def test_cross_studio_frozen_navigation_detector(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            d = pathlib.Path(tmp)
            identical = make_ui_screen_png(
                100,
                180,
                bg_rgb=(248, 249, 250),
                card_rgb=(255, 255, 255),
                accent_rgb=(37, 99, 235),
                text_rgb=(15, 23, 42),
                status_bar_icon_rgb=(15, 23, 42),
                layout_variant=0,
            )
            (d / "02_studio_automation_dataflow.png").write_bytes(identical)
            (d / "03_studio_vision_self_maintenance.png").write_bytes(identical)
            (d / "device.log").write_text(
                "TrafficStats UID TX delta=0 B (0 B verified, SDK=35)\n", encoding="utf-8"
            )
            res_frozen = wave7.audit_device_directory("OnePlus 12R-14.0", d)
            self.assertEqual(res_frozen["status"], "failed")
            self.assertFalse(res_frozen["studio_differentiation"]["passed"])
            self.assertIn(
                "studio_navigation_frozen",
                [x["violation_kind"] for x in res_frozen["defects"]],
            )

            # Now replace Vision screenshot with distinct studio layout
            distinct = make_ui_screen_png(
                100,
                180,
                bg_rgb=(240, 245, 248),
                card_rgb=(255, 255, 255),
                accent_rgb=(5, 150, 105),
                text_rgb=(15, 23, 42),
                status_bar_icon_rgb=(15, 23, 42),
                layout_variant=1,
            )
            (d / "03_studio_vision_self_maintenance.png").write_bytes(distinct)
            res_ok = wave7.audit_device_directory("OnePlus 12R-14.0", d)
            self.assertTrue(res_ok["studio_differentiation"]["passed"])
            self.assertEqual(res_ok["status"], "passed")


class TestZeroEgressAndDeviceResolver(unittest.TestCase):
    def test_zero_egress_verifier_android_ios_violation_and_missing(self) -> None:
        ok_android = wave7.verify_zero_egress_from_logs(
            ["01-01 12:00:00 I Wave7VisualE2E: TrafficStats UID TX delta=0 B (0 B verified, SDK=35)"]
        )
        self.assertTrue(ok_android["zero_egress_verified"])
        self.assertEqual(ok_android["max_observed_tx_bytes"], 0)

        ok_ios = wave7.verify_zero_egress_from_logs(
            [
                'SELFWARE_IOS_VISUAL_E2E_RECEIPT:{"cloud_egress_bytes":0,"suite":"wave7_fresh_styles"}'
            ]
        )
        self.assertTrue(ok_ios["zero_egress_verified"])
        self.assertEqual(len(ok_ios["receipts"]), 1)

        bad_leak = wave7.verify_zero_egress_from_logs(
            ["TrafficStats UID TX delta=2048 B (leaked!)"]
        )
        self.assertFalse(bad_leak["zero_egress_verified"])
        self.assertEqual(bad_leak["max_observed_tx_bytes"], 2048)
        self.assertTrue(bad_leak["violations"])

        missing = wave7.verify_zero_egress_from_logs(["Normal UI log without egress counters"])
        self.assertFalse(missing["zero_egress_verified"])
        self.assertFalse(missing["has_egress_proof"])

    def test_device_availability_resolver_fallbacks_foldables_and_ios_floor(self) -> None:
        # Catalog mimicking live account where Z Fold 6, Moto G Power, Tab S9 Ultra, SE 2022-16,
        # and iPad Pro 13 2024-18 are absent, while SE 2022-15 (below iOS 16 floor!) IS present.
        raw_catalog = [
            {"device": "Google Pixel 9 Pro", "os": "android", "os_version": "15.0", "realMobile": True},
            {"device": "OnePlus 12R", "os": "android", "os_version": "14.0", "realMobile": True},
            {"device": "Motorola Moto G71 5G", "os": "android", "os_version": "11.0", "realMobile": True},
            {"device": "Samsung Galaxy S24", "os": "android", "os_version": "14.0", "realMobile": True},
            {"device": "Samsung Galaxy S26 Ultra", "os": "android", "os_version": "16.0", "realMobile": True},
            {"device": "Samsung Galaxy Tab S12 Plus", "os": "android", "os_version": "17.0", "realMobile": True},
            {"device": "iPhone 16 Pro Max", "os": "ios", "os_version": "18", "realMobile": True},
            {"device": "iPhone 15", "os": "ios", "os_version": "17", "realMobile": True},
            {"device": "iPhone SE 2022", "os": "ios", "os_version": "15", "realMobile": True},
            {"device": "iPhone 16e", "os": "ios", "os_version": "18", "realMobile": True},
            {"device": "iPad Air 13 2025", "os": "ios", "os_version": "18", "realMobile": True},
        ]
        android_avail = wave7.parse_available_devices_payload(raw_catalog, "android")
        ios_avail = wave7.parse_available_devices_payload(raw_catalog, "ios")

        res_android = wave7.resolve_target_devices(
            wave7.WAVE7_ANDROID_SLOTS, android_avail, platform="android"
        )
        by_slot_a = {r["slot_id"]: r for r in res_android}
        self.assertEqual(by_slot_a["android_flagship_google"]["resolved_device"], "Google Pixel 9 Pro-15.0")
        self.assertTrue(by_slot_a["android_flagship_google"]["exact_match"])
        self.assertEqual(by_slot_a["android_fresh_oem_oneplus"]["resolved_device"], "OnePlus 12R-14.0")
        self.assertEqual(by_slot_a["android_budget_fresh_oem"]["resolved_device"], "Motorola Moto G71 5G-11.0")
        self.assertEqual(by_slot_a["android_large_tablet"]["resolved_device"], "Samsung Galaxy Tab S12 Plus-17.0")
        self.assertEqual(by_slot_a["android_foldable"]["resolved_device"], "Samsung Galaxy S26 Ultra-16.0")
        self.assertIn("0 eligible physical foldables", by_slot_a["android_foldable"]["catalog_gap_note"])
        # All resolved Android devices must be unique
        resolved_a_names = [r["resolved_device"] for r in res_android]
        self.assertEqual(len(resolved_a_names), len(set(resolved_a_names)))

        res_ios = wave7.resolve_target_devices(wave7.WAVE7_IOS_SLOTS, ios_avail, platform="ios")
        by_slot_i = {r["slot_id"]: r for r in res_ios}
        self.assertEqual(by_slot_i["ios_flagship_xl"]["resolved_device"], "iPhone 16 Pro Max-18")
        self.assertEqual(by_slot_i["ios_standard"]["resolved_device"], "iPhone 15-17")
        # Must NOT pick iPhone SE 2022-15 (iOS 15 < deployment target 16)!
        self.assertEqual(by_slot_i["ios_compact"]["resolved_device"], "iPhone 16e-18")
        self.assertEqual(by_slot_i["ios_tablet_large"]["resolved_device"], "iPad Air 13 2025-18")

        # Dynamic foldable test: when a live foldable appears, resolver promotes it automatically!
        raw_with_fold = list(raw_catalog) + [
            {"device": "Honor Magic V3", "os": "android", "os_version": "14.0", "realMobile": True}
        ]
        avail_fold = wave7.parse_available_devices_payload(raw_with_fold, "android")
        res_fold = wave7.resolve_target_devices(
            wave7.WAVE7_ANDROID_SLOTS, avail_fold, platform="android"
        )
        fold_row = next(r for r in res_fold if r["slot_id"] == "android_foldable")
        self.assertEqual(fold_row["resolved_device"], "Honor Magic V3-14.0")
        self.assertEqual(fold_row["resolution_status"], "dynamic_foldable_match")

    def test_fetch_available_devices_live_fallback_and_string_list_format(self) -> None:
        calls: List[str] = []

        def fake_get(url: str, hdrs: dict, timeout: int) -> Tuple[int, str]:
            calls.append(url)
            self.assertIn("Authorization", hdrs)
            if url == wave7.ESPRESSO_DEVICES_URL:
                return 404, '{"error": "endpoint deprecated"}'
            return 200, json.dumps(["Google Pixel 9 Pro-15.0", "OnePlus 12R-14.0", "iPhone 16 Pro Max-18"])

        devices, src = wave7.fetch_available_devices_live(
            "android", "fakeuser", "fakekey", http_get=fake_get
        )
        self.assertEqual(calls, [wave7.ESPRESSO_DEVICES_URL, wave7.DEVICES_FALLBACK_URL])
        self.assertEqual(src, wave7.DEVICES_FALLBACK_URL)
        self.assertEqual(
            {d.device_key for d in devices},
            {"Google Pixel 9 Pro-15.0", "OnePlus 12R-14.0"},
        )


class TestCounterexamplesCliAndSecurity(unittest.TestCase):
    def test_counterexample_harvester_emits_pii_redacted_rsi_rows(self) -> None:
        fake_records = {
            "Samsung Galaxy S24-14.0": {
                "platform": "android",
                "status": "failed",
                "defects": [
                    {
                        "violation_kind": "status_bar_light_mode_contrast_defect",
                        "severity": "high",
                        "screenshot": "05_sculptor_style_light_nordic_frost.png",
                        "studio_id": "live_ui_sculptor",
                        "detail": (
                            "White-on-white status bar reported by alice@example.com "
                            "key=SUPER_SECRET_BS_KEY_999"
                        ),
                    },
                    {
                        "violation_kind": "blank_or_solid_screen",
                        "severity": "critical",
                        "screenshot": "03_studio_vision_self_maintenance.png",
                        "studio_id": "vision_self_maintenance",
                        "detail": "Solid black screen std_lum=0.0000",
                    },
                ],
            }
        }
        rows = wave7.harvest_visual_counterexamples(
            fake_records, user="ivo_bs", key="SUPER_SECRET_BS_KEY_999"
        )
        self.assertEqual(len(rows), 2)
        first = rows[0]
        self.assertTrue(first["counterexample_id"].startswith("cx_layer4_native_visual_and_a11y_"))
        self.assertEqual(first["sensory_layer"], "layer4_native_visual_and_a11y")
        self.assertEqual(first["target_invariant"], "layer4_light_mode_status_bar_wcag_contrast")
        self.assertTrue(first["pii_redacted"])
        detail = first["parametric_template"]["failure_detail"]
        self.assertNotIn("alice@example.com", detail)
        self.assertNotIn("SUPER_SECRET_BS_KEY_999", detail)
        self.assertIn("[REDACTED_EMAIL]", detail)
        self.assertIn("[REDACTED_KEY]", detail)

    def test_cli_audit_dir_pass_and_fail_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            # 1. Passing multi-device fixture (Android + iOS)
            pass_in = root / "pass_capture"
            a_dir = pass_in / "google_pixel_9_pro_15_0"
            i_dir = pass_in / "iphone_16_pro_max_18"
            a_dir.mkdir(parents=True)
            i_dir.mkdir(parents=True)

            for d_dir, log_line in (
                (a_dir, "Wave7VisualE2E: TrafficStats UID TX delta=0 B (0 B verified, SDK=35)\n"),
                (i_dir, 'SELFWARE_IOS_VISUAL_E2E_RECEIPT:{"suite":"wave7","cloud_egress_bytes":0}\n'),
            ):
                (d_dir / "02_studio_automation_dataflow.png").write_bytes(
                    make_ui_screen_png(
                        90, 160,
                        bg_rgb=(248, 249, 250), card_rgb=(255, 255, 255),
                        accent_rgb=(37, 99, 235), text_rgb=(15, 23, 42),
                        status_bar_icon_rgb=(15, 23, 42), layout_variant=0,
                    )
                )
                (d_dir / "03_studio_vision_self_maintenance.png").write_bytes(
                    make_ui_screen_png(
                        90, 160,
                        bg_rgb=(242, 246, 250), card_rgb=(255, 255, 255),
                        accent_rgb=(5, 150, 105), text_rgb=(15, 23, 42),
                        status_bar_icon_rgb=(15, 23, 42), layout_variant=1,
                    )
                )
                (d_dir / "04_sculptor_style_dark_dieter_industrial.png").write_bytes(
                    make_ui_screen_png(
                        90, 160,
                        bg_rgb=(10, 12, 15), card_rgb=(18, 22, 28),
                        accent_rgb=(52, 211, 153), text_rgb=(240, 244, 248),
                        status_bar_icon_rgb=(240, 244, 248), layout_variant=2,
                    )
                )
                (d_dir / "05_sculptor_style_light_nordic_frost.png").write_bytes(
                    make_ui_screen_png(
                        90, 160,
                        bg_rgb=(245, 248, 252), card_rgb=(255, 255, 255),
                        accent_rgb=(37, 99, 235), text_rgb=(15, 23, 42),
                        status_bar_icon_rgb=(15, 23, 42), layout_variant=2,
                    )
                )
                (d_dir / "device.log").write_text(log_line, encoding="utf-8")

            pass_out = root / "out_pass"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = wave7.main(["--audit-dir", str(pass_in), "--output-dir", str(pass_out)])
            self.assertEqual(rc, 0, buf.getvalue())
            summary = json.loads((pass_out / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "offline_png_audit_verified")
            self.assertEqual(summary["devices_passing"], 2)
            self.assertTrue(summary["all_devices_zero_cloud_egress_verified"])
            self.assertEqual(summary["harvested_counterexamples_count"], 0)
            self.assertTrue((pass_out / "report.md").is_file())
            self.assertEqual((pass_out / "rsi_counterexamples.jsonl").read_text(encoding="utf-8"), "")

            # 2. Failing device fixture (blank crash screen + missing egress proof)
            fail_in = root / "fail_capture" / "broken_device_14_0"
            fail_in.mkdir(parents=True)
            (fail_in / "01_crash_blank.png").write_bytes(make_solid_png(80, 140, (0, 0, 0)))

            fail_out = root / "out_fail"
            buf2 = io.StringIO()
            with contextlib.redirect_stdout(buf2):
                rc2 = wave7.main(
                    ["--audit-dir", str(root / "fail_capture"), "--output-dir", str(fail_out)]
                )
            self.assertEqual(rc2, 1)
            fail_summary = json.loads((fail_out / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(fail_summary["trust_state"], "failed_with_defects")
            self.assertGreaterEqual(fail_summary["harvested_counterexamples_count"], 2)
            cx_lines = [
                json.loads(line)
                for line in (fail_out / "rsi_counterexamples.jsonl").read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            cx_kinds = {row["violation_kind"] for row in cx_lines}
            self.assertIn("blank_or_solid_screen", cx_kinds)
            self.assertIn("missing_zero_egress_proof", cx_kinds)

    def test_cli_dry_run_offline_catalog_and_plan_only(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            cat_path = root / "catalog.json"
            cat_path.write_text(
                json.dumps(
                    [
                        {"device": "Samsung Galaxy Z Fold 6", "os": "android", "os_version": "14.0", "realMobile": True},
                        {"device": "Google Pixel 9 Pro", "os": "android", "os_version": "15.0", "realMobile": True},
                        {"device": "OnePlus 12R", "os": "android", "os_version": "14.0", "realMobile": True},
                        {"device": "Xiaomi Redmi Note 13", "os": "android", "os_version": "14.0", "realMobile": True},
                        {"device": "Samsung Galaxy S24", "os": "android", "os_version": "14.0", "realMobile": True},
                        {"device": "Samsung Galaxy Tab S9 Ultra", "os": "android", "os_version": "14.0", "realMobile": True},
                        {"device": "iPhone 16 Pro Max", "os": "ios", "os_version": "18", "realMobile": True},
                        {"device": "iPhone 15", "os": "ios", "os_version": "17", "realMobile": True},
                        {"device": "iPhone SE 2022", "os": "ios", "os_version": "16", "realMobile": True},
                        {"device": "iPad Pro 13 2024", "os": "ios", "os_version": "18", "realMobile": True},
                    ]
                ),
                encoding="utf-8",
            )
            out_resolved = root / "dry_resolved"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = wave7.main(
                    [
                        "--dry-run",
                        "--catalog-file",
                        str(cat_path),
                        "--output-dir",
                        str(out_resolved),
                    ]
                )
            self.assertEqual(rc, 0)
            s = json.loads((out_resolved / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(s["trust_state"], "dry_run_catalog_resolved")
            self.assertEqual(len(s["device_resolution"]["android"]), 6)
            self.assertEqual(len(s["device_resolution"]["ios"]), 4)
            report_text = (out_resolved / "report.md").read_text(encoding="utf-8")
            self.assertIn("Samsung Galaxy Z Fold 6-14.0", report_text)
            self.assertIn("iPad Pro 13 2024-18", report_text)

            # Plan-only mode (no catalog, no credentials required)
            out_plan = root / "dry_plan"
            with contextlib.redirect_stdout(io.StringIO()):
                rc_plan = wave7.main(["--dry-run", "--output-dir", str(out_plan)])
            self.assertEqual(rc_plan, 0)
            s_plan = json.loads((out_plan / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(s_plan["trust_state"], "dry_run_plan_only")
            self.assertFalse(s_plan["all_devices_zero_cloud_egress_verified"])

    def test_env_credentials_only_and_secret_sanitization(self) -> None:
        with mock.patch.dict(os.environ, {}, clear=True):
            with self.assertRaises(RuntimeError):
                wave7.load_credentials_from_env()

        with mock.patch.dict(
            os.environ,
            {
                "BROWSERSTACK_USERNAME": "ci_user_1",
                "BROWSERSTACK_ACCESS_KEY": "secret_key_xyz/42",
            },
            clear=True,
        ):
            u, k = wave7.load_credentials_from_env()
            self.assertEqual((u, k), ("ci_user_1", "secret_key_xyz/42"))

        b64 = base64.b64encode(b"ci_user_1:secret_key_xyz/42").decode("ascii")
        raw = (
            f"https://ci_user_1:secret_key_xyz/42@api-cloud.browserstack.com "
            f"Basic {b64} ?X-Amz-Signature=deadbeef1234&auth_token=tok999"
        )
        redacted = wave7.sanitize_text(raw, "ci_user_1", "secret_key_xyz/42")
        self.assertNotIn("secret_key_xyz/42", redacted)
        self.assertNotIn("ci_user_1", redacted)
        self.assertNotIn(b64, redacted)
        self.assertNotIn("deadbeef1234", redacted)
        self.assertNotIn("tok999", redacted)


if __name__ == "__main__":
    unittest.main()
