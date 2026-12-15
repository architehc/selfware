#!/usr/bin/env python3
"""Hermetic Python 3.9+ stdlib-only unit tests for build_invisible_forces_showcase.py."""
from __future__ import annotations

from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_invisible_forces_showcase as showcase  # noqa: E402
import invisible_forces_engine as if_engine  # noqa: E402
import smart_forgiving_coach as coach_engine  # noqa: E402


class TestBuildInvisibleForcesShowcase(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.html = showcase.build_showcase_html()
        cls.audit = showcase.audit_showcase_html(cls.html)

    def test_01_html_generation_and_audit_passes_cleanly(self) -> None:
        self.assertTrue(self.html.startswith("<!doctype html>"))
        self.assertTrue(self.audit["ok"], f"Unexpected audit violations: {self.audit['violations']}")
        self.assertEqual(self.audit["violations"], [])
        self.assertGreater(self.audit["html_bytes"], 30_000)

    def test_02_exact_strict_csp_meta_and_tamper_rejection(self) -> None:
        expected_csp = (
            '<meta http-equiv="Content-Security-Policy" content="'
            "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; "
            "img-src data:; connect-src 'none'; base-uri 'none'; form-action 'none'\">"
        )
        self.assertEqual(showcase.STRICT_CSP_META, expected_csp)
        self.assertIn(expected_csp, self.html)
        self.assertTrue(self.audit["csp_exact"])
        for weakened in (
            self.html.replace("default-src 'none'", "default-src 'self'"),
            self.html.replace("connect-src 'none'", "connect-src https:"),
        ):
            bad = showcase.audit_showcase_html(weakened)
            self.assertFalse(bad["ok"])
            self.assertIn("missing_or_modified_strict_csp_meta", bad["violations"])

    def test_03_zero_external_urls_double_slash_url_func_and_network_apis(self) -> None:
        self.assertEqual(self.audit["external_url_count"], 0)
        self.assertEqual(self.audit["double_slash_count"], 0)
        self.assertEqual(self.audit["url_func_count"], 0)
        self.assertNotIn("http://", self.html.lower())
        self.assertNotIn("https://", self.html.lower())
        self.assertNotIn("//", self.html)
        self.assertNotIn("url(", self.html.lower())
        for banned in (
            '<script src="https://cdn.example.invalid/tracker.js"></script>',
            '<link rel="stylesheet" href="app.css">',
            '<div style="background:url(#grad)"></div>',
            "<script>fetch('/telemetry');</script>",
            '<img src="tracker.gif">',
        ):
            res = showcase.audit_showcase_html(self.html.replace("</body>", f"{banned}</body>"))
            self.assertFalse(res["ok"], f"Auditor failed to reject {banned}")

    def test_04_html5_and_inline_svg_tag_balance_and_tamper_rejection(self) -> None:
        self.assertGreater(self.audit["tag_count"], 120)
        broken = self.html.replace("</section>", "</div>", 1)
        bad = showcase.audit_showcase_html(broken)
        self.assertFalse(bad["ok"])
        self.assertTrue(any("unbalanced_html_tags" in v for v in bad["violations"]))

    def test_05_strict_h1_h2_h3_heading_hierarchy_and_skip_rejection(self) -> None:
        seq = self.audit["heading_sequence"]
        self.assertGreaterEqual(len(seq), 12)
        self.assertEqual(seq[0], "h1")
        self.assertEqual(seq.count("h1"), 1)
        self.assertIn("h2", seq)
        self.assertIn("h3", seq)
        levels = [int(h[1:]) for h in seq]
        for prev_lvl, curr_lvl in zip(levels, levels[1:]):
            self.assertLessEqual(curr_lvl, prev_lvl + 1)

        skipped = self.html.replace('<h1 id="h1-title">', '<h1 id="h1-title"></h1><h4>Bad Skip</h4><p>')
        bad = showcase.audit_showcase_html(skipped)
        self.assertFalse(bad["ok"])
        self.assertTrue(any("skipped_heading_level" in v for v in bad["violations"]))

    def test_06_semantic_landmarks_including_footer_role_contentinfo(self) -> None:
        self.assertTrue(self.audit["footer_has_contentinfo"])
        self.assertIn('<footer class="site-foot" role="contentinfo">', self.html)
        no_role = self.html.replace('role="contentinfo"', "")
        bad = showcase.audit_showcase_html(no_role)
        self.assertFalse(bad["ok"])
        self.assertIn("missing_footer_role_contentinfo", bad["violations"])

    def test_07_wcag_aaa_7_to_1_contrast_across_every_token_pair(self) -> None:
        self.assertEqual(len(self.audit["contrast_pairs"]), len(showcase.REQUIRED_CONTRAST_PAIRS))
        self.assertGreaterEqual(len(self.audit["contrast_pairs"]), 15)
        self.assertGreaterEqual(self.audit["min_aaa_contrast"], 7.0)
        for pair in self.audit["contrast_pairs"]:
            self.assertEqual(pair["required"], 7.0)
            self.assertGreaterEqual(pair["ratio"], 7.0, f"Pair below WCAG AAA 7.0:1: {pair}")
            self.assertTrue(pair["passed"])

        low_contrast = self.html.replace("--muted: #BFD8CE;", "--muted: #2B3945;")
        bad = showcase.audit_showcase_html(low_contrast)
        self.assertFalse(bad["ok"])
        self.assertTrue(any("wcag_aaa_contrast_below_7.0" in v for v in bad["violations"]))

    def test_08_focus_visible_48px_touch_targets_and_prefers_reduced_motion(self) -> None:
        self.assertIn('class="skip-link"', self.html)
        self.assertIn(":focus-visible", self.html)
        self.assertIn("min-height: 48px;", self.html)
        self.assertIn("min-width: 48px;", self.html)
        self.assertIn("prefers-reduced-motion: reduce", self.html)
        self.assertEqual(self.audit["tab_count"], 5)
        self.assertEqual(self.audit["tabpanel_count"], 5)
        self.assertGreaterEqual(self.audit["status_regions"], 5)
        self.assertGreaterEqual(self.audit["aria_controls"], 25)

    def test_09_tab1_passive_rx_radio_bands_and_fail_closed_illegal_tx(self) -> None:
        self.assertIn("TX=LOCKED OFF (FAIL-CLOSED)", self.html)
        self.assertIn("Attempt Illegal TX", self.html)
        for token in ("162.55", "433.92", "915", "1090", "87.5-108.0"):
            self.assertIn(token, self.html)

        noaa = showcase.evaluate_rf_showcase_band(162.55, attempt_tx=False)
        self.assertTrue(noaa["ok"])
        self.assertEqual(noaa["band_class"], "noaa_nwr_weather_radio")
        self.assertFalse(noaa["tx_allowed"])
        self.assertEqual(noaa["egress_bytes"], 0)

        adsb = showcase.evaluate_rf_showcase_band(1090.0, attempt_tx=False)
        self.assertEqual(adsb["band_class"], "adsb_1090_aviation_rx")

        tx_refused = showcase.evaluate_rf_showcase_band(162.55, attempt_tx=True)
        self.assertFalse(tx_refused["ok"])
        self.assertEqual(tx_refused["refused_code"], "REFUSED[rf_tx_forbidden]")
        self.assertFalse(tx_refused["tx_allowed"])


    def test_10_tab2_acoustic_fft_and_nyquist_honest_ultrasonic_decloaker(self) -> None:
        for token in ("50/60 Hz", "2.4 kHz", "18.5-21.5 kHz", "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ", "OBSERVED_EXACT_FFT"):
            self.assertIn(token, self.html)

        hum = showcase.evaluate_acoustic_showcase_preset("mains_hum_60hz", 16000)
        self.assertEqual(hum["classification"], "NORMAL_HVAC_HUM_BASELINE")

        bearing = showcase.evaluate_acoustic_showcase_preset("bearing_wear_2400hz", 16000)
        self.assertEqual(bearing["classification"], "ANOMALY_BEARING_OR_MOTOR_HARMONICS")

        ultra_16k = showcase.evaluate_acoustic_showcase_preset("ultrasonic_beacon_19800hz", 16000)
        self.assertFalse(ultra_16k["ultrasonic_band_observable"])
        self.assertEqual(ultra_16k["ultrasonic_check_status"], "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ")
        self.assertFalse(ultra_16k["ultrasonic_beacon_detected"])

        ultra_48k = showcase.evaluate_acoustic_showcase_preset("ultrasonic_beacon_19800hz", 48000)
        self.assertTrue(ultra_48k["ultrasonic_band_observable"])
        self.assertEqual(ultra_48k["ultrasonic_check_status"], "OBSERVED_EXACT_FFT")
        self.assertTrue(ultra_48k["ultrasonic_beacon_detected"])

    def test_11_tab3_imu_harmonics_magnetometer_emf_and_barometer_disclaimer(self) -> None:
        self.assertIn("25-65 uT", self.html)
        self.assertIn("Non-Diagnostic Disclaimer", self.html)
        self.assertIn("not a medical or safety diagnosis", self.html)

        calm = showcase.evaluate_hidden_forces_compass(0.014, 0.6, 45.0, 0.3, 340.0)
        self.assertEqual(calm["imu_verdict"], "BALANCED_NOMINAL")
        self.assertEqual(calm["emf_status"], "EMF_NOMINAL_EARTH_BASELINE")
        self.assertFalse(calm["baro_drop_alert"])

        spike = showcase.evaluate_hidden_forces_compass(0.34, 1.8, 148.0, 4.6, 11800.0)
        self.assertEqual(spike["imu_verdict"], "HARMONIC_VIBRATION_IMBALANCE")
        self.assertTrue(spike["emf_spike_detected"])
        self.assertEqual(spike["emf_status"], "EMF_ANOMALY_SPIKE")
        self.assertTrue(spike["baro_drop_alert"])
        self.assertEqual(spike["migraine_front_risk"], "elevated")
        self.assertEqual(spike["recommended_surface"], "eink_flat")

    def test_12_tab4_untrusted_vision_ocr_fine_print_traps_and_rogue_qr_shield(self) -> None:
        self.assertIn("&lt;UNTRUSTED_VISION_OCR&gt;", self.html)
        self.assertIn("tools_disabled=true", self.html)

        contract = showcase.inspect_ocr_fineprint_and_qr(showcase.OCR_SCANNER_PRESETS[0]["raw_ocr"])
        self.assertTrue(contract["tools_disabled"])
        self.assertFalse(contract["injection_blocked"])
        self.assertIn("auto_renewal_trap", contract["fine_print_traps"])
        self.assertIn("cancellation_notice_window_trap", contract["fine_print_traps"])
        self.assertIn("early_termination_fee_trap", contract["fine_print_traps"])

        rogue_qr = showcase.inspect_ocr_fineprint_and_qr(showcase.OCR_SCANNER_PRESETS[1]["raw_ocr"])
        self.assertTrue(rogue_qr["tools_disabled"])
        self.assertTrue(rogue_qr["injection_blocked"])
        self.assertGreaterEqual(rogue_qr["stripped_invisible_chars"], 1)
        for sig in (
            "directive_override",
            "secret_or_wallet_exfiltration",
            "external_egress_url",
            "tool_or_script_smuggling",
            "tag_breakout",
        ):
            self.assertIn(sig, rogue_qr["detected_injection_signals"])
        self.assertIn("[/UNTRUSTED_VISION_OCR_ESCAPED]", rogue_qr["fenced_text"])

    def test_13_tab5_forgiving_messy_input_maxim_of_quantity_and_micro_habit(self) -> None:
        messy = "uggh forgot stretch + water 2hrs desk hurts"
        self.assertIn(messy, self.html)
        res = showcase.coach_forgiving_turn(messy, nudges_sent_today=0, quiet_hours_active=False)
        self.assertIn("2 hours", res["normalized_text"])
        self.assertNotIn("uggh", res["normalized_text"].lower())
        self.assertLessEqual(res["primary_reply_chars"], 280)
        self.assertLessEqual(res["detail_card_chars"], 420)
        self.assertTrue(res["undo_ready"])
        self.assertEqual(res["egress_bytes"], 0)

    def test_14_tab5_quiet_hours_anti_nag_daily_cap_and_1tap_undo(self) -> None:
        self.assertIn("1-Tap Undo", self.html)
        self.assertIn("Anti-Nag Cap", self.html)
        self.assertIn("L3_BURNABLE", self.html)

        capped = showcase.coach_forgiving_turn("pls remnid me 2moro 9am call clinic in nyc", nudges_sent_today=3)
        self.assertTrue(capped["nudge_suppressed"])
        self.assertEqual(capped["nudges_after"], 3)
        self.assertIn("tomorrow", capped["normalized_text"])
        self.assertIn("New York", capped["normalized_text"])

        quiet = showcase.coach_forgiving_turn("log 20bucks coffee expnese", nudges_sent_today=1, quiet_hours_active=True)
        self.assertTrue(quiet["nudge_suppressed"])
        self.assertIn("20 USD", quiet["normalized_text"])
        self.assertIn("expense", quiet["normalized_text"])

    def test_15_fox_wax_seal_12_lobe_geometry_zero_external_refs(self) -> None:
        self.assertEqual(showcase.SCALLOP_LOBES, 12)
        pts = showcase.wax_contour_points()
        self.assertEqual(len(pts), 96)
        for x, y in pts:
            self.assertGreater(x, 0.0)
            self.assertLess(x, 1.0)
            self.assertGreater(y, 0.0)
            self.assertLess(y, 1.0)
        svg = showcase.build_fox_wax_seal_svg()
        self.assertNotIn("url(", svg.lower())
        self.assertNotIn("http", svg.lower())

    def test_16_engine_contract_parity_with_invisible_forces_and_smart_coach(self) -> None:
        self.assertEqual(showcase.RF1_MIN_FREQ_MHZ, if_engine.RF1_MIN_FREQ_MHZ)
        self.assertEqual(showcase.RF1_MAX_FREQ_MHZ, if_engine.RF1_MAX_FREQ_MHZ)
        self.assertEqual(showcase.ULTRASONIC_CUTOFF_HZ, if_engine.ULTRASONIC_CUTOFF_HZ)
        self.assertEqual(showcase.MIN_ULTRASONIC_SAMPLE_RATE_HZ, if_engine.MIN_ULTRASONIC_SAMPLE_RATE_HZ)
        self.assertEqual(showcase.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER, if_engine.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER)
        self.assertEqual(showcase.MAX_PRIMARY_REPLY_CHARS, coach_engine.MAX_PRIMARY_REPLY_CHARS)
        self.assertEqual(showcase.MAX_DETAIL_CARD_CHARS, coach_engine.MAX_DETAIL_CARD_CHARS)

    def test_17_cli_self_test_flag_succeeds_without_side_effects(self) -> None:
        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = showcase.main(["--self-test", "--json"])
        self.assertEqual(rc, 0)
        payload = json.loads(buf.getvalue())
        self.assertTrue(payload["ok"])
        self.assertTrue(payload["self_test"]["self_test_passed"])

    def test_18_cli_materializes_index_html_report_md_and_summary_json(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = showcase.main(["--out-dir", tmp, "--audit", "--json"])
            self.assertEqual(rc, 0)
            payload = json.loads(buf.getvalue())
            self.assertTrue(payload["ok"])
            out_path = Path(tmp)
            self.assertTrue((out_path / "index.html").is_file())
            self.assertTrue((out_path / "report.md").is_file())
            self.assertTrue((out_path / "summary.json").is_file())


if __name__ == "__main__":
    unittest.main()
