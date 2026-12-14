#!/usr/bin/env python3
"""Comprehensive 100% stdlib-only bare-venv tests for the Sovereign Automation Dataflow Visualizer.

Verifies:
  - Single-file HTML5 + inline SVG + vanilla JS generation & atomic write
  - All 10 Sovereign Studios, all 12 `.swskill` packages (synced with canonical catalog),
    and all 12 interactive cross-studio automation pipelines (`SADG v1`)
  - Exact Kahn topological sort, BFS taint-fence, and Lean 4 `ADG1`–`ADG5` invariants
    under both nominal execution AND all 5 injected attacks + Global Kill-Switch
  - 16-Palette OKLCH Fresh Styles WCAG 2.1 AA/AAA contrast + 6 `SurfaceMaterial` toggles
  - Exact zero-egress CSP (`default-src 'none'; style-src 'unsafe-inline';
    script-src 'unsafe-inline'; img-src data:; connect-src 'none'`) and 0 external URLs
  - Direct invocation of `run_browserstack_realworld_conditions.audit_html_file(...,
    strict_headings=True)` asserting `passed=True`, `critical=0`, `high=0`, `moderate=0`,
    `zero_third_party_trackers_and_cdns=True`, and `has_zero_egress_csp=True`!
"""

from __future__ import annotations

import contextlib
import io
import json
import pathlib
import re
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_live_dataflow_visualizer as viz  # noqa: E402
import run_browserstack_realworld_conditions as bsrw  # noqa: E402
import sovereign_agent_skills_catalog as skills_cat  # noqa: E402


def _extract_embedded_payload(html_text: str) -> dict:
    m = re.search(
        r'<script\s+id="selfware-playground-data"\s+type="application/json">(.*?)</script>',
        html_text,
        flags=re.DOTALL,
    )
    assert m is not None, "Missing embedded selfware-playground-data JSON script"
    return json.loads(m.group(1).replace("<\\/", "</"))


class TestLiveDataflowVisualizer(unittest.TestCase):
    """14 bare-venv stdlib tests for Selfware's Sovereign Dataflow & 10-Studio Visualizer."""

    def setUp(self) -> None:
        self._tmpdir = tempfile.TemporaryDirectory()
        self.tmp_path = pathlib.Path(self._tmpdir.name)
        self.out_html = self.tmp_path / "index.html"
        self.receipt = viz.write_live_dataflow_visualizer(self.out_html, run_audit=False)
        self.html_text = self.out_html.read_text(encoding="utf-8")
        self.payload = _extract_embedded_payload(self.html_text)

    def tearDown(self) -> None:
        self._tmpdir.cleanup()

    def test_01_html_generation_and_atomic_write_receipt(self) -> None:
        self.assertTrue(self.out_html.is_file())
        self.assertGreater(self.receipt["size_bytes"], 30_000)
        self.assertEqual(len(self.receipt["sha256"]), 64)
        self.assertEqual(self.receipt["studios_count"], 10)
        self.assertEqual(self.receipt["skills_count"], 12)
        self.assertEqual(self.receipt["pipelines_count"], 12)
        self.assertEqual(self.receipt["palettes_count"], 16)
        self.assertEqual(self.receipt["materials_count"], 6)
        self.assertEqual(self.receipt["invariants_count"], 5)
        self.assertTrue(self.html_text.startswith("<!DOCTYPE html>"))
        self.assertFalse(self.out_html.with_suffix(".html.tmp").exists())

    def test_02_all_10_sovereign_studios_present_and_composed(self) -> None:
        studios = self.payload["studios"]
        self.assertEqual(len(studios), 10)
        studio_ids = [s["studio_id"] for s in studios]
        self.assertEqual(len(set(studio_ids)), 10)
        self.assertEqual([s["number"] for s in studios], list(range(1, 11)))

        referenced_studios = {
            sid
            for pl in self.payload["pipelines"]
            for sid in pl["studios"]
        }
        self.assertEqual(
            referenced_studios,
            set(studio_ids),
            "Every single one of the 10 Sovereign Studios must be bridged by at least one pipeline.",
        )
        for st in studios:
            self.assertIn(st["studio_id"], self.html_text)
            self.assertIn(st["title"], self.html_text)

    def test_03_all_12_swskills_present_and_synced_with_catalog(self) -> None:
        skills = self.payload["skills"]
        self.assertEqual(len(skills), 12)
        skill_ids = {s["skill_id"] for s in skills}
        self.assertEqual(skill_ids, set(skills_cat.CANONICAL_12_SKILL_IDS))

        for sk in skills:
            self.assertEqual(sk["cloud_egress_bytes"], 0)
            self.assertGreaterEqual(sk["sadg_cooldown_sec"], 60)
            self.assertIn(sk["default_kv_precision"], ("turboquant_k3v2", "gsq_q4_0", "rotated_q4_0"))
            self.assertIn(f"{sk['skill_id']}.swskill", self.html_text)

    def test_04_all_12_pipelines_and_canonical_synergy_examples(self) -> None:
        pipelines = self.payload["pipelines"]
        self.assertEqual(len(pipelines), 12)
        codes = [p["code"] for p in pipelines]
        self.assertEqual(codes, [f"P{i:02d}" for i in range(1, 13)])

        # Verify 1-to-1 linkage with all 12 `.swskill` packages
        linked_skills = {p["skill_id"] for p in pipelines}
        self.assertEqual(linked_skills, set(skills_cat.CANONICAL_12_SKILL_IDS))

        # Verify all 5 canonical prompt examples appear clearly in rendered HTML
        expected_snippets = (
            "Camera Receipt",
            "Mirage-UI OCR Quarantine",
            "Sovereign Finance Integer-Cents Ledger",
            "Tax Export",
            "Offline Mic",
            "Moonshine STT",
            "Creative Studio",
            "Study FSRS",
            "GNSS Home Geofence",
            "RFC-1918 Matter Night Scene",
            "RTL-SDR NOAA RX",
            "Off-Grid Emergency Alert",
            "Burnable Vault Guard",
            "PQ Wallet Pre-Flight Percolator Guard",
            "Signed .swzip",
        )
        for snippet in expected_snippets:
            self.assertIn(snippet, self.html_text, f"Missing expected pipeline snippet: {snippet!r}")

    def test_05_nominal_sadg_invariants_pass_for_all_12_pipelines(self) -> None:
        for pl in viz.CROSS_STUDIO_12_PIPELINES:
            verdict = viz.verify_pipeline_sadg_invariants(
                pl, fault_mode="none", global_kill_switch=False
            )
            self.assertTrue(verdict["acyclic"], pl["pipeline_id"])
            self.assertLessEqual(verdict["max_depth"], viz.SADG_MAX_HOP_DEPTH, pl["pipeline_id"])
            self.assertGreaterEqual(verdict["effective_cooldown_sec"], 60, pl["pipeline_id"])
            self.assertTrue(verdict["taint_fence_closed"], pl["pipeline_id"])
            self.assertTrue(verdict["kv_4bit_locked"], pl["pipeline_id"])
            self.assertEqual(verdict["cloud_egress_bytes"], 0, pl["pipeline_id"])
            self.assertEqual(verdict["l3_disk_bytes_written"], 0, pl["pipeline_id"])
            self.assertTrue(verdict["adg1_pass"], pl["pipeline_id"])
            self.assertTrue(verdict["adg2_pass"], pl["pipeline_id"])
            self.assertTrue(verdict["adg3_pass"], pl["pipeline_id"])
            self.assertTrue(verdict["adg4_pass"], pl["pipeline_id"])
            self.assertTrue(verdict["adg5_pass"], pl["pipeline_id"])
            self.assertFalse(verdict["fail_closed"], pl["pipeline_id"])
            self.assertTrue(verdict["dispatch_allowed"], pl["pipeline_id"])

    def test_06_fault_attack_injector_fail_closed_all_modes(self) -> None:
        p01 = viz.CROSS_STUDIO_12_PIPELINES[0]
        attack_expectations = {
            "ocr_injection": ("adg3_pass", "vision_injection"),
            "cycle_injection": ("adg1_pass", "adg1_cycle_detected"),
            "cloud_exfil": ("adg2_pass", "airlock_egress_blocked"),
            "l3_disk_persist": ("adg4_pass", "ephemeral_persistence_blocked"),
            "cooldown_violation": ("adg5_pass", "adg1_cooldown_below_60s"),
        }
        for mode, (failed_key, expected_refusal) in attack_expectations.items():
            verdict = viz.verify_pipeline_sadg_invariants(p01, fault_mode=mode)
            self.assertTrue(verdict["fail_closed"], mode)
            self.assertFalse(verdict["dispatch_allowed"], mode)
            self.assertFalse(verdict[failed_key], f"{mode} should fail {failed_key}")
            self.assertEqual(verdict["refusal_code"], expected_refusal, mode)
            self.assertEqual(verdict["cloud_egress_bytes"], 0, mode)
            self.assertEqual(verdict["l3_disk_bytes_written"], 0, mode)

        # Global Kill-Switch (ADG5)
        ks_verdict = viz.verify_pipeline_sadg_invariants(p01, fault_mode="none", global_kill_switch=True)
        self.assertTrue(ks_verdict["fail_closed"])
        self.assertFalse(ks_verdict["dispatch_allowed"])
        self.assertFalse(ks_verdict["adg5_pass"])
        self.assertEqual(ks_verdict["refusal_code"], "adg5_global_kill_switch_active")

        # Interactive buttons rendered in HTML
        for label in (
            "Inject OCR Prompt Attack",
            "Inject Cycle",
            "Inject Cloud Exfil",
            "Inject L3 Disk Persist",
            "Inject Cooldown",
        ):
            self.assertIn(label, self.html_text)

    def test_07_16_oklch_fresh_styles_palettes_and_6_surface_materials(self) -> None:
        palettes = self.payload["palettes"]
        self.assertEqual(len(palettes), 16)
        palette_ids = {p["palette_id"] for p in palettes}
        required_named = {
            "midnight_emerald",
            "warm_paper",
            "dieter_industrial",
            "nordic_frost",
            "matcha_studio",
            "cyber_acid",
            "eink_monochrome",
        }
        self.assertTrue(required_named.issubset(palette_ids))

        polarities = {p["polarity"] for p in palettes}
        self.assertEqual(polarities, {"dark", "light"})

        for p in palettes:
            self.assertIn(f'[data-theme="{p["palette_id"]}"]', self.html_text)
            self.assertTrue(p["accent_oklch"].startswith("oklch("))
            self.assertGreaterEqual(p["contrast_text_ratio"], 4.5)
            self.assertGreaterEqual(p["contrast_muted_ratio"], 4.5)
            self.assertGreaterEqual(p["contrast_accent_ratio"], 3.0)

        materials = self.payload["materials"]
        self.assertEqual(len(materials), 6)
        for m in materials:
            self.assertIn(f'[data-material="{m["material_id"]}"]', self.html_text)
            self.assertIn(f'data-material-id="{m["material_id"]}"', self.html_text)

    def test_08_lean_adg1_to_adg5_verification_badges_present(self) -> None:
        for badge_text in (
            "ADG1",
            "ADG2",
            "ADG3",
            "ADG4",
            "ADG5",
            "Acyclic DAG",
            "0 B Cloud Egress",
            "Taint Quarantine",
            "L3_BURNABLE RAM-Only",
            "Cooldown &gt;= 60s" if "&gt;=" in self.html_text else "Cooldown >= 60s",
        ):
            self.assertIn(badge_text, self.html_text)

    def test_09_exact_zero_egress_csp_and_zero_external_urls(self) -> None:
        expected_csp_meta = (
            '<meta http-equiv="Content-Security-Policy" content="'
            "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; "
            "img-src data:; connect-src 'none'\">"
        )
        self.assertIn(expected_csp_meta, self.html_text)

        # Strictly zero http:// or https:// URLs anywhere in the generated single-file HTML
        found_urls = re.findall(r"https?://[^\s\"'<>]+", self.html_text, flags=re.IGNORECASE)
        self.assertEqual(found_urls, [], f"Unexpected external URLs in generated HTML: {found_urls}")

        # Zero known CDN or tracker host strings
        for host in bsrw.KNOWN_TRACKER_DOMAINS + bsrw.KNOWN_EXTERNAL_CDN_DOMAINS:
            self.assertNotIn(host, self.html_text.lower())

    def test_10_strict_browserstack_offline_wcag_and_privacy_audit_pass(self) -> None:
        audit = bsrw.audit_html_file(self.out_html, strict_headings=True)
        self.assertTrue(audit["passed"], json.dumps(audit["findings"], indent=2))
        self.assertEqual(audit["critical_count"], 0, audit["findings"])
        self.assertEqual(audit["high_count"], 0, audit["findings"])
        self.assertEqual(audit["moderate_advisories_count"], 0, audit["findings"])
        self.assertEqual(audit["trust_state"], "static_wcag_zero_tracker_verified")
        self.assertTrue(audit["html_lang_ok"])
        self.assertEqual(audit["html_lang"], "en")
        self.assertTrue(audit["title_ok"])
        self.assertTrue(audit["viewport_ok"])
        self.assertTrue(audit["has_zero_egress_csp"])
        self.assertTrue(audit["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])
        self.assertEqual(audit["privacy_zero_tracker"]["tracker_hits_count"], 0)
        self.assertEqual(audit["privacy_zero_tracker"]["external_cdn_hits_count"], 0)
        self.assertEqual(audit["privacy_zero_tracker"]["other_external_hits_count"], 0)
        self.assertEqual(audit["privacy_zero_tracker"]["inline_egress_hits_count"], 0)

        # Strict heading hierarchy: single h1, zero skipped levels, zero empty headings
        self.assertEqual(audit["headings"]["h1_count"], 1)
        self.assertEqual(audit["headings"]["level_skips_count"], 0)
        self.assertEqual(audit["headings"]["empty_count"], 0)

        # Semantic landmarks all present
        self.assertGreaterEqual(audit["landmarks"]["header_or_banner"], 1)
        self.assertGreaterEqual(audit["landmarks"]["nav_or_navigation"], 1)
        self.assertGreaterEqual(audit["landmarks"]["main"], 1)
        self.assertGreaterEqual(audit["landmarks"]["footer_or_contentinfo"], 1)

        # All 17 theme blocks (:root + 16 [data-theme]) x 9 pairs = 153 contrast checks passing
        ct = audit["color_contrast_tokens"]
        self.assertEqual(ct["pairs_failing"], 0, ct["violations"])
        self.assertGreaterEqual(ct["pairs_checked"], 153)
        self.assertEqual(ct["pairs_passing"], ct["pairs_checked"])

    def test_11_rgb_to_oklch_color_math_accuracy(self) -> None:
        blk_l, blk_c, _ = viz.rgb_to_oklch(0, 0, 0)
        self.assertAlmostEqual(blk_l, 0.0, places=3)
        self.assertAlmostEqual(blk_c, 0.0, places=3)

        wht_l, wht_c, _ = viz.rgb_to_oklch(255, 255, 255)
        self.assertAlmostEqual(wht_l, 1.0, places=2)
        self.assertAlmostEqual(wht_c, 0.0, places=3)

        # Midnight Emerald accent #34D399 should land in emerald-green hue (~150-175 deg)
        em_l, em_c, em_h = viz.rgb_to_oklch(*viz.parse_hex_rgb("#34D399"))
        self.assertGreater(em_l, 0.65)
        self.assertGreater(em_c, 0.10)
        self.assertGreaterEqual(em_h, 150.0)
        self.assertLessEqual(em_h, 180.0)

    def test_12_cli_main_with_audit_and_json_receipt(self) -> None:
        cli_out = self.tmp_path / "cli_playground.html"
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = viz.main(["--output", str(cli_out), "--audit", "--json"])
        self.assertEqual(rc, 0)
        data = json.loads(buf.getvalue())
        self.assertTrue(cli_out.is_file())
        self.assertIn("wcag_privacy_audit", data)
        aud = data["wcag_privacy_audit"]
        self.assertTrue(aud["passed"])
        self.assertEqual(aud["critical_count"], 0)
        self.assertEqual(aud["high_count"], 0)
        self.assertTrue(aud["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])

    def test_13_svg_dag_progressive_enhancement_and_keyboard_a11y(self) -> None:
        self.assertIn('<svg id="dag-svg" viewBox="0 0 1174 340" role="img"', self.html_text)
        self.assertIn('<title id="dag-svg-title">', self.html_text)
        self.assertIn('<desc id="dag-svg-desc">', self.html_text)
        self.assertIn('id="dag-edges-layer"', self.html_text)
        self.assertIn('id="dag-nodes-layer"', self.html_text)
        self.assertIn('id="dag-packet-layer"', self.html_text)
        self.assertIn('class="skip-link"', self.html_text)
        self.assertIn('aria-live="polite"', self.html_text)
        self.assertIn("prefers-reduced-motion", self.html_text)

    def test_14_deterministic_payload_structure_across_renders(self) -> None:
        html_a = viz.render_live_dataflow_html()
        html_b = viz.render_live_dataflow_html()
        self.assertEqual(_extract_embedded_payload(html_a), _extract_embedded_payload(html_b))
        # Mask UTC timestamp line to assert deterministic full HTML generation
        norm_a = re.sub(r"Built \d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", "Built <TS>", html_a)
        norm_b = re.sub(r"Built \d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", "Built <TS>", html_b)
        self.assertEqual(norm_a, norm_b)


if __name__ == "__main__":
    unittest.main()
