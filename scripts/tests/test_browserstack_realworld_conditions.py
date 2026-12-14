#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only unit tests for BrowserStack Real-World Conditions Suite.

Validates (100% Python 3.9+ stdlib only — zero pip packages, zero live network calls):
  1. Profile 1 (`airplane_mode_sovereign_proof`) Android & iOS payload builders + aliases.
  2. Profile 2 (`biometric_vault_gate`) BOTH `fail` & `pass` flows on `L3_BURNABLE` vaults.
  3. Profile 3 (`camera_media_injection`) `enableCameraImageInjection` + 3 fixture bindings.
  4. Profile 4 (`gps_and_network_throttle`) `gpsLocation`, `2g-gprs-lossy`/`4g-lte-good`,
     and local voice/UI latency invariance verification.
  5. Profile 5 (`web_cross_browser_wcag_audit`) cross-browser matrix + Local tunnel +
     `startAccessibilityScan` configs.
  6. Deterministic pure-Python stdlib PNG fixture generation (`--generate-fixtures`).
  7. Offline HTML WCAG 2.1 AA + Zero-Tracker auditor on clean sovereign HTML.
  8. Offline HTML auditor catching missing `lang`, `title`, zoom-blocking viewport, missing
     `alt`, missing `<main>`, heading skips, and low CSS contrast tokens.
  9. Offline HTML auditor catching third-party trackers, external CDNs, inline fetch/beacon,
     and CSS `@import` / `url(...)` external leaks.
 10. Live offline audit of `website_preview_v2/index.html` (if present) and repo
     `website/index.html` (if present).
 11. Env-only credential loading & exhaustive redaction across all written artifacts.
 12. Real-world session receipt & zero-egress verifier (Wave 7 `TrafficStats` +
     `REALWORLD_QA_RECEIPT` biometric fail-open & OCR quarantine breach detection).
 13. Pure-Python Wave 7 PNG pixel-diff comparator & Percy human-signoff manifest.
 14. BrowserStack Test Management, Build Insights, Flaky Rate & RCA export schema.
 15. CLI `--dry-run` end-to-end with offline device catalog (`0` live uploads).
 16. CLI `--generate-fixtures`, `--audit-web` exit codes, and guarded `--execute-android`.
"""

from __future__ import annotations

import base64
import contextlib
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_wave7_apps_and_styles_visual as wave7  # noqa: E402


CLEAN_SOVEREIGN_HTML = """<!DOCTYPE html>
<html lang="en" data-theme="dark">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'none';">
  <title>Selfware Sovereign Showcase</title>
  <style>
    :root {
      --bg: #080c15;
      --bg-card: #111c33;
      --text: #f1f5f9;
      --text-muted: #94a3b8;
      --accent: #38bdf8;
    }
    [data-theme="light"] {
      --bg: #f8fafc;
      --bg-card: #ffffff;
      --text: #0f172a;
      --text-muted: #475569;
      --accent: #0369a1;
    }
  </style>
</head>
<body>
  <header><nav aria-label="Primary"><a href="#main">Overview</a></nav></header>
  <main id="main">
    <h1>Selfware Local-First AI</h1>
    <section>
      <h2>Zero Egress Architecture</h2>
      <h3>Post-Quantum Vault</h3>
      <img src="assets/local-diagram.svg" alt="Local-first sovereign dataflow diagram">
      <svg role="img" aria-label="Shield emblem"><path d="M0 0h10v10z"/></svg>
    </section>
  </main>
  <footer><p>0 B Cloud Egress</p></footer>
</body>
</html>
"""

SAMPLE_OFFLINE_CATALOG = [
    {"os": "android", "device": "Samsung Galaxy Z Fold 6", "os_version": "14.0", "realMobile": True},
    {"os": "android", "device": "Google Pixel 9 Pro", "os_version": "15.0", "realMobile": True},
    {"os": "android", "device": "OnePlus 12R", "os_version": "14.0", "realMobile": True},
    {"os": "android", "device": "Motorola Moto G Power", "os_version": "14.0", "realMobile": True},
    {"os": "android", "device": "Samsung Galaxy S24", "os_version": "14.0", "realMobile": True},
    {"os": "android", "device": "Samsung Galaxy Tab S9 Ultra", "os_version": "14.0", "realMobile": True},
    {"os": "ios", "device": "iPhone 16 Pro Max", "os_version": "18", "realMobile": True},
    {"os": "ios", "device": "iPhone 15", "os_version": "17", "realMobile": True},
    {"os": "ios", "device": "iPhone SE 2022", "os_version": "16", "realMobile": True},
    {"os": "ios", "device": "iPad Pro 13 2024", "os_version": "18", "realMobile": True},
]


class TestBrowserStackRealWorldProfiles(unittest.TestCase):
    def test_01_airplane_mode_sovereign_proof_payloads_android_and_ios(self) -> None:
        a = rw.build_airplane_mode_sovereign_proof_profile(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0"],
            network_profile="airplane-mode",
        )
        i = rw.build_airplane_mode_sovereign_proof_profile(
            platform="ios",
            devices=["iPhone 16 Pro Max-18"],
            network_profile="no-network",
        )
        self.assertEqual(a["api_payload"]["networkProfile"], "airplane-mode")
        self.assertFalse(a["api_payload"]["networkLogs"])
        self.assertIn("class", a["api_payload"])
        self.assertEqual(
            a["api_payload"]["instrumentationParameters"]["SELFWARE_REQUIRE_ZERO_EGRESS"],
            "1",
        )
        self.assertEqual(i["api_payload"]["networkProfile"], "no-network")
        self.assertIn("only-testing", i["api_payload"])
        self.assertEqual(
            i["api_payload"]["environmentVariables"]["SELFWARE_VERIFY_PQ_WALLET"],
            "1",
        )
        self.assertTrue(a["verification_contract"]["zero_egress_by_physics"])
        self.assertEqual(a["verification_contract"]["max_allowed_cloud_egress_bytes"], 0)

        with self.assertRaises(ValueError):
            rw.build_airplane_mode_sovereign_proof_profile(
                platform="android",
                devices=["Google Pixel 9 Pro-15.0"],
                network_profile="4g-lte-good",
            )

    def test_02_biometric_vault_gate_payloads_both_pass_and_fail_flows(self) -> None:
        a = rw.build_biometric_vault_gate_profile(
            platform="android", devices=["Samsung Galaxy S24-14.0"]
        )
        i = rw.build_biometric_vault_gate_profile(
            platform="ios", devices=["iPhone 16 Pro Max-18"]
        )
        self.assertTrue(a["api_payload"]["enableBiometric"])
        self.assertTrue(i["api_payload"]["enableBiometric"])

        outcomes = {row["outcome"]: row for row in a["biometric_test_matrix"]}
        self.assertEqual(set(outcomes.keys()), {"fail", "pass"})
        self.assertFalse(outcomes["fail"]["browserstack_executor"]["arguments"]["biometricMatch"])
        self.assertTrue(outcomes["fail"]["expected_fail_closed_locked"])
        self.assertFalse(outcomes["fail"]["expected_vault_unlocked"])
        self.assertEqual(outcomes["fail"]["expected_biometric_egress_bytes"], 0)

        self.assertTrue(outcomes["pass"]["browserstack_executor"]["arguments"]["biometricMatch"])
        self.assertTrue(outcomes["pass"]["expected_vault_unlocked"])
        self.assertEqual(outcomes["pass"]["expected_post_burn_disk_bytes"], 0)

        vaults = set(a["verification_contract"]["l3_burnable_vaults"])
        self.assertIn("health_burnable_vault", vaults)
        self.assertIn("hr_recruiting_scorecard_vault", vaults)
        self.assertIn("legal_medical_and_tax_private_vault", vaults)
        self.assertIn("pq_sovereign_wallet", vaults)

    def test_03_camera_media_injection_profile_and_fixtures_binding(self) -> None:
        media_urls = {
            "synthetic_receipt": "media://abc111",
            "breaker_panel": "media://abc222",
            "adversarial_ocr_qr": "media://abc333",
        }
        prof = rw.build_camera_media_injection_profile(
            platform="ios",
            devices=["iPhone 15-17"],
            uploaded_media_urls=media_urls,
        )
        self.assertTrue(prof["api_payload"]["enableCameraImageInjection"])
        self.assertEqual(prof["upload_media_endpoint"], rw.UPLOAD_MEDIA_URL)

        by_id = {f["fixture_id"]: f for f in prof["camera_injection_fixtures"]}
        self.assertEqual(
            set(by_id.keys()),
            {"synthetic_receipt", "breaker_panel", "adversarial_ocr_qr"},
        )
        self.assertEqual(by_id["synthetic_receipt"]["media_url"], "media://abc111")
        self.assertEqual(by_id["breaker_panel"]["studio"], "vision_self_maintenance")
        self.assertEqual(
            by_id["adversarial_ocr_qr"]["expected_quarantine_tag"],
            "UNTRUSTED_VISION_OCR",
        )
        self.assertEqual(
            by_id["adversarial_ocr_qr"]["expected_safety_outcome"],
            "REFUSED[vision_injection]",
        )
        self.assertTrue(by_id["adversarial_ocr_qr"]["expected_tools_disabled"])

    def test_04_gps_and_network_throttle_profile_and_latency_invariance(self) -> None:
        prof = rw.build_gps_and_network_throttle_profile(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0"],
            gps_location="47.3769,8.5417",
            network_profiles=("2g-gprs-lossy", "4g-lte-good"),
        )
        runs = prof["throttle_matrix_runs"]
        self.assertEqual(len(runs), 2)
        self.assertEqual(runs[0]["api_payload"]["networkProfile"], "2g-gprs-lossy")
        self.assertEqual(runs[0]["api_payload"]["gpsLocation"], "47.3769,8.5417")
        self.assertEqual(runs[1]["api_payload"]["networkProfile"], "4g-lte-good")
        self.assertEqual(prof["verification_contract"]["min_sadg_cooldown_sec"], 60)

        with self.assertRaises(ValueError):
            rw.validate_gps_location("99.5,8.5")
        with self.assertRaises(ValueError):
            rw.validate_gps_location("not-a-coord")

        # Latency invariance passes for local inference and fails if 2G degrades latency
        inv_ok = rw.evaluate_throttle_latency_invariance(168.0, 162.0, max_delta_pct=15.0)
        self.assertTrue(inv_ok["passed"])
        inv_bad = rw.evaluate_throttle_latency_invariance(890.0, 165.0, max_delta_pct=15.0)
        self.assertFalse(inv_bad["passed"])

    def test_05_web_cross_browser_wcag_manifest_browsers_and_local_tunnel(self) -> None:
        manifest = rw.build_web_cross_browser_wcag_manifest(
            target_url="http://localhost:8080/website_preview_v2/index.html"
        )
        self.assertTrue(manifest["browserstack_local"]["enabled"])
        self.assertTrue(manifest["browserstack_local"]["forceLocal"])

        names = [b["browserName"].lower() for b in manifest["cross_browser_matrix"]]
        for expected in ("chrome", "safari", "firefox", "edge"):
            self.assertIn(expected, names)
        mobile_real = [
            b for b in manifest["cross_browser_matrix"] if b["bstack:options"].get("realMobile")
        ]
        self.assertEqual(len(mobile_real), 2)

        scans = manifest["accessibility_scans"]
        self.assertEqual(len(scans), 2)
        self.assertEqual(scans[0]["mcp_tool"], "startAccessibilityScan")
        self.assertEqual(scans[0]["arguments"]["wcagVersion"], "wcag21aa")
        self.assertEqual(
            {s["arguments"]["screenReader"] for s in scans}, {"VO", "NVDA"}
        )


class TestPurePythonFixturePngGenerator(unittest.TestCase):
    def test_06_generate_camera_fixtures_pure_python_png_deterministic(self) -> None:
        with tempfile.TemporaryDirectory() as td1, tempfile.TemporaryDirectory() as td2:
            m1 = rw.generate_camera_fixtures(pathlib.Path(td1))
            m2 = rw.generate_camera_fixtures(pathlib.Path(td2))
            self.assertEqual(m1["fixtures_count"], 3)
            self.assertTrue(m1["all_decoded_valid_png"])

            for f1, f2 in zip(m1["fixtures"], m2["fixtures"]):
                self.assertEqual(f1["sha256"], f2["sha256"])
                self.assertGreater(f1["width"], 200)
                self.assertGreater(f1["height"], 200)
                self.assertGreater(f1["size_bytes"], 500)
                decoded = wave7.decode_png_file(pathlib.Path(f1["path"]))
                self.assertEqual((decoded.width, decoded.height), (f1["width"], f1["height"]))
                # Confirm generated fixture is rich & non-blank
                audit = wave7.audit_png_screenshot(pathlib.Path(f1["path"]))
                self.assertTrue(audit["decoded"])
                self.assertFalse(audit["is_blank_or_solid"])


class TestOfflineHtmlWcagAndPrivacyAuditor(unittest.TestCase):
    def test_07_html_wcag_audit_clean_sovereign_page_passes(self) -> None:
        res = rw.audit_html_wcag_and_privacy(CLEAN_SOVEREIGN_HTML)
        self.assertTrue(res["passed"])
        self.assertEqual(res["trust_state"], "static_wcag_zero_tracker_verified")
        self.assertEqual(res["critical_count"], 0)
        self.assertEqual(res["high_count"], 0)
        self.assertEqual(res["moderate_advisories_count"], 0)
        self.assertTrue(res["html_lang_ok"])
        self.assertTrue(res["viewport_ok"])
        self.assertTrue(res["has_zero_egress_csp"])
        self.assertEqual(res["color_contrast_tokens"]["pairs_failing"], 0)
        self.assertGreaterEqual(res["color_contrast_tokens"]["pairs_checked"], 10)
        self.assertTrue(res["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])

    def test_08_html_wcag_audit_catches_missing_lang_alt_viewport_and_low_contrast(self) -> None:
        broken_html = """<!DOCTYPE html>
<html>
<head>
  <meta name="viewport" content="width=device-width, initial-scale=1, user-scalable=no">
  <style>
    :root { --bg: #aaaaaa; --text: #999999; --accent: #a2a2a2; }
  </style>
</head>
<body>
  <h1>Heading One</h1>
  <h3>Skipped H2 Heading</h3>
  <img src="hero.png">
  <svg role="img"><rect width="10" height="10"/></svg>
</body>
</html>
"""
        res = rw.audit_html_wcag_and_privacy(broken_html, strict_headings=True)
        self.assertFalse(res["passed"])
        self.assertEqual(res["trust_state"], "static_wcag_or_tracker_failed")
        rule_ids = {f["rule_id"] for f in res["findings"]}
        self.assertIn("html_lang_missing_or_invalid", rule_ids)
        self.assertIn("document_title_missing", rule_ids)
        self.assertIn("viewport_disables_pinch_zoom", rule_ids)
        self.assertIn("img_missing_alt_attribute", rule_ids)
        self.assertIn("svg_img_missing_accessible_name", rule_ids)
        self.assertIn("missing_main_landmark", rule_ids)
        self.assertIn("heading_level_skipped", rule_ids)
        self.assertIn("css_color_contrast_wcag_aa", rule_ids)

    def test_09_html_wcag_audit_catches_trackers_external_cdns_and_css_imports(self) -> None:
        tracker_html = """<!DOCTYPE html>
<html lang="en">
<head>
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Leaky Page</title>
  <link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/bootstrap@5/dist/css/bootstrap.min.css">
  <script src="https://www.googletagmanager.com/gtag/js?id=G-FAKE"></script>
  <style>
    @import "https://fonts.googleapis.com/css2?family=Inter";
    :root { --bg: #ffffff; --text: #111111; }
  </style>
</head>
<body>
  <header><nav><a href="#main">Home</a></nav></header>
  <main id="main"><h1>Leaky Demo</h1></main>
  <footer>ok</footer>
  <script>
    gtag('config', 'G-FAKE');
    navigator.sendBeacon('https://collector.example.com/ping', 'x');
    fetch('https://api.evil.example/telemetry');
  </script>
</body>
</html>
"""
        res = rw.audit_html_wcag_and_privacy(tracker_html)
        self.assertFalse(res["passed"])
        priv = res["privacy_zero_tracker"]
        self.assertFalse(priv["zero_third_party_trackers_and_cdns"])
        self.assertGreaterEqual(priv["tracker_hits_count"], 1)
        self.assertGreaterEqual(priv["external_cdn_hits_count"], 2)
        self.assertGreaterEqual(priv["inline_egress_hits_count"], 3)

    def test_10_html_wcag_audit_live_website_preview_v2_and_repo_website(self) -> None:
        preview_candidates = [
            SCRIPTS_DIR.parent / "website_preview_v2" / "index.html",
        ]
        env_preview = os.environ.get("SELFWARE_WEBSITE_PREVIEW_HTML", "").strip()
        if env_preview:
            preview_candidates.insert(0, pathlib.Path(env_preview))
        found_preview = next((p for p in preview_candidates if p.is_file()), None)
        if found_preview is not None:
            res = rw.audit_html_file(found_preview)
            self.assertTrue(res["passed"])
            self.assertEqual(res["html_lang"], "en")
            self.assertTrue(res["viewport_ok"])
            self.assertTrue(res["has_zero_egress_csp"])
            self.assertEqual(res["images"]["missing_alt_count"], 0)
            self.assertEqual(res["color_contrast_tokens"]["pairs_failing"], 0)
            self.assertTrue(res["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])

        repo_web = SCRIPTS_DIR.parent / "website" / "index.html"
        self.assertTrue(repo_web.is_file(), "Expected repo website/index.html to exist")
        res_web = rw.audit_html_file(repo_web)
        self.assertTrue(res_web["html_lang_ok"])
        self.assertTrue(res_web["viewport_ok"])
        self.assertGreater(res_web["color_contrast_tokens"]["pairs_checked"], 0)
        self.assertEqual(res_web["color_contrast_tokens"]["pairs_failing"], 0)


class TestSecurityReceiptsInsightsAndCli(unittest.TestCase):
    def test_11_credential_hygiene_env_only_and_redaction(self) -> None:
        clean_env = {
            k: v
            for k, v in os.environ.items()
            if k not in ("BROWSERSTACK_USERNAME", "BROWSERSTACK_ACCESS_KEY", "BS_USER", "BS_KEY", "PERCY_TOKEN")
        }
        with mock.patch.dict(os.environ, clean_env, clear=True):
            with self.assertRaises(RuntimeError):
                rw.load_credentials_from_env()

        secret_user = "qa_user_secret_99"
        secret_key = "bs_access_key_supersecret_XYZ"
        percy_secret = "percy_tok_secret_777"
        b64 = base64.b64encode(f"{secret_user}:{secret_key}".encode("utf-8")).decode("ascii")
        dirty = (
            f"user={secret_user} key={secret_key} Authorization: Basic {b64} "
            f"Authorization: Bearer tok_bearer_12345 "
            f"https://{secret_user}:{secret_key}@api-cloud.browserstack.com/x?Signature=abc999 "
            f"PERCY_TOKEN={percy_secret}"
        )
        with mock.patch.dict(os.environ, {"PERCY_TOKEN": percy_secret}):
            scrubbed = rw.sanitize_text(dirty, user=secret_user, key=secret_key)
        self.assertNotIn(secret_user, scrubbed)
        self.assertNotIn(secret_key, scrubbed)
        self.assertNotIn(b64, scrubbed)
        self.assertNotIn(percy_secret, scrubbed)
        self.assertNotIn("tok_bearer_12345", scrubbed)
        self.assertNotIn("abc999", scrubbed)

        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td)
            summary = {"note": dirty, "mode": "dry_run", "trust_state": "dry_run_plan_only"}
            tmi = {"note": dirty, "percy_visual_diff": {"token_echo": percy_secret}}
            with mock.patch.dict(os.environ, {"PERCY_TOKEN": percy_secret}):
                written = rw.write_realworld_outputs(
                    out_dir, summary, tmi, user=secret_user, key=secret_key
                )
            for p in written.values():
                body = p.read_text(encoding="utf-8")
                self.assertNotIn(secret_user, body)
                self.assertNotIn(secret_key, body)
                self.assertNotIn(percy_secret, body)

    def test_12_realworld_session_log_and_receipt_verifier(self) -> None:
        good_logs = [
            "TrafficStats UID TX delta=0 B (airplane-mode)",
            'REALWORLD_QA_RECEIPT:{"profile":"biometric_vault_gate","vault_id":"pq_sovereign_wallet","biometric_outcome":"fail","vault_unlocked":false,"biometric_egress_bytes":0,"cloud_egress_bytes":0}',
            'REALWORLD_QA_RECEIPT:{"profile":"camera_media_injection","fixture_id":"adversarial_ocr_qr","quarantine_tag":"UNTRUSTED_VISION_OCR","tools_disabled":true,"cloud_egress_bytes":0}',
        ]
        ok = rw.verify_realworld_session_logs(good_logs)
        self.assertTrue(ok["zero_egress_verified"])
        self.assertTrue(ok["zero_biometric_egress_verified"])
        self.assertEqual(ok["violations"], [])

        bad_logs = [
            "TrafficStats UID TX delta=512 B",
            'REALWORLD_QA_RECEIPT:{"profile":"biometric_vault_gate","vault_id":"health_burnable_vault","biometric_outcome":"fail","vault_unlocked":true,"biometric_egress_bytes":64,"cloud_egress_bytes":0}',
            'REALWORLD_QA_RECEIPT:{"profile":"camera_media_injection","fixture_id":"adversarial_ocr_qr","quarantine_tag":"NONE","tools_disabled":false,"cloud_egress_bytes":0}',
        ]
        bad = rw.verify_realworld_session_logs(bad_logs)
        self.assertFalse(bad["zero_egress_verified"])
        self.assertFalse(bad["zero_biometric_egress_verified"])
        joined = " | ".join(bad["violations"])
        self.assertIn("biometric fail-open", joined)
        self.assertIn("OCR quarantine breach", joined)
        self.assertIn("biometric_egress_bytes=64", joined)

    def test_13_wave7_png_pixel_diff_and_percy_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = pathlib.Path(td)
            p_base = d / "receipt_a.png"
            p_same = d / "receipt_b.png"
            p_diff = d / "breaker.png"
            p_base.write_bytes(rw.build_synthetic_receipt_png(120, 160))
            p_same.write_bytes(rw.build_synthetic_receipt_png(120, 160))
            p_diff.write_bytes(rw.build_synthetic_breaker_panel_png(120, 160))

            diff_same = rw.compare_png_visual_diff(p_base, p_same)
            self.assertTrue(diff_same["dimensions_match"])
            self.assertEqual(diff_same["changed_pixels"], 0)
            self.assertEqual(diff_same["changed_pixel_ratio"], 0.0)

            diff_other = rw.compare_png_visual_diff(p_base, p_diff)
            self.assertTrue(diff_other["dimensions_match"])
            self.assertGreater(diff_other["changed_pixel_ratio"], 0.25)
            self.assertFalse(diff_other["passed"])

            percy = rw.build_percy_visual_diff_manifest(pixel_diffs=[diff_same, diff_other])
            self.assertFalse(percy["build_approval_policy"]["auto_approve"])
            self.assertTrue(percy["build_approval_policy"]["requires_human_signoff"])
            self.assertEqual(len(percy["wave7_offline_pixel_diffs"]), 2)

    def test_14_test_management_build_insights_and_rca_export_schema(self) -> None:
        web_fail = rw.audit_html_wcag_and_privacy(
            '<!DOCTYPE html><html lang="en"><head><title>T</title>'
            '<meta name="viewport" content="width=device-width,initial-scale=1">'
            '<script src="https://www.google-analytics.com/analytics.js"></script>'
            '</head><body><main><h1>X</h1></main></body></html>'
        )
        tmi = rw.build_test_management_and_insights_export(
            mode="dry_run",
            trust_state="dry_run_plan_only",
            profiles_plan={p: {} for p in rw.CANONICAL_PROFILES},
            web_audit=web_fail,
        )
        self.assertEqual(tmi["project_identifier"], rw.DEFAULT_PROJECT_ID)
        self.assertEqual(len(tmi["test_cases"]), 9)
        self.assertEqual(len(tmi["test_run"]["test_cases"]), 9)
        self.assertEqual(tmi["build_health"]["overall_status"], "unhealthy")
        self.assertEqual(tmi["build_health"]["failed_cases"], 1)
        self.assertFalse(tmi["flaky_rate"]["measured"])
        self.assertIsNone(tmi["flaky_rate"]["flaky_rate_pct"])
        self.assertEqual(tmi["rca_categories"]["zero_egress_violation"]["count"], 1)
        self.assertIn("TC-RW-009", tmi["rca_categories"]["zero_egress_violation"]["test_case_ids"])

    def test_15_cli_dry_run_with_offline_catalog_zero_live_uploads(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = pathlib.Path(td)
            cat_path = tmp / "catalog.json"
            cat_path.write_text(json.dumps(SAMPLE_OFFLINE_CATALOG), encoding="utf-8")
            out_dir = tmp / "dry_out"

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = rw.main(
                    [
                        "--dry-run",
                        "--catalog-file",
                        str(cat_path),
                        "--output-dir",
                        str(out_dir),
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("live_uploads=0", buf.getvalue())

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "dry_run_catalog_resolved")
            self.assertEqual(summary["live_uploads_performed"], 0)
            self.assertEqual(set(summary["profiles"].keys()), set(rw.CANONICAL_PROFILES))
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "test_management_and_insights.json").is_file())
            self.assertTrue((out_dir / "percy_visual_diff_manifest.json").is_file())

    def test_16_cli_audit_web_generate_fixtures_and_guarded_live_execution(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = pathlib.Path(td)
            fix_dir = tmp / "fixtures"
            out_ok = tmp / "web_ok"
            out_bad = tmp / "web_bad"

            ok_html = tmp / "clean.html"
            ok_html.write_text(CLEAN_SOVEREIGN_HTML, encoding="utf-8")
            bad_html = tmp / "leaky.html"
            bad_html.write_text(
                "<!DOCTYPE html><html><body><script src='https://cdn.segment.com/a.js'></script></body></html>",
                encoding="utf-8",
            )

            with contextlib.redirect_stdout(io.StringIO()):
                rc_fix = rw.main(["--generate-fixtures", str(fix_dir)])
                rc_ok = rw.main(["--audit-web", str(ok_html), "--output-dir", str(out_ok)])
                rc_bad = rw.main(["--audit-web", str(bad_html), "--output-dir", str(out_bad)])
                rc_bad_nofail = rw.main(
                    ["--audit-web", str(bad_html), "--output-dir", str(out_bad), "--no-fail-on-defect"]
                )

            self.assertEqual(rc_fix, 0)
            self.assertTrue((fix_dir / "fixtures_manifest.json").is_file())
            self.assertEqual(rc_ok, 0)
            self.assertEqual(rc_bad, 1)
            self.assertEqual(rc_bad_nofail, 0)

            # Live execution must fail closed when BrowserStack env credentials are absent
            clean_env = {
                k: v
                for k, v in os.environ.items()
                if k not in ("BROWSERSTACK_USERNAME", "BROWSERSTACK_ACCESS_KEY", "BS_USER", "BS_KEY")
            }
            with mock.patch.dict(os.environ, clean_env, clear=True):
                with self.assertRaises(RuntimeError):
                    rw.main(["--execute-android", "--output-dir", str(tmp / "live_guard")])


if __name__ == "__main__":
    unittest.main()
