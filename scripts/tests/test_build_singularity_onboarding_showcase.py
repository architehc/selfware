#!/usr/bin/env python3
"""Hermetic Python 3.9+ stdlib-only unit tests for build_singularity_onboarding_showcase.py."""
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

import build_singularity_onboarding_showcase as showcase  # noqa: E402


class TestBuildSingularityOnboardingShowcase(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.html = showcase.build_showcase_html()
        cls.audit = showcase.audit_showcase_html(cls.html)

    def test_html_generation_and_audit_passes_cleanly(self) -> None:
        self.assertTrue(self.html.startswith("<!doctype html>"))
        self.assertTrue(self.audit["ok"], f"Unexpected violations: {self.audit['violations']}")
        self.assertEqual(self.audit["violations"], [])
        self.assertGreater(self.audit["html_bytes"], 20_000)

    def test_strict_csp_header_exact_and_tamper_rejected(self) -> None:
        self.assertIn(showcase.STRICT_CSP_META, self.html)
        self.assertTrue(self.audit["csp_exact"])
        weakened = self.html.replace("default-src 'none'", "default-src 'self'")
        bad_audit = showcase.audit_showcase_html(weakened)
        self.assertFalse(bad_audit["ok"])
        self.assertIn("missing_or_modified_strict_csp_meta", bad_audit["violations"])

    def test_zero_external_urls_cdns_protocol_relative_and_network_apis(self) -> None:
        self.assertEqual(self.audit["external_url_count"], 0)
        self.assertEqual(self.audit["double_slash_count"], 0)
        self.assertEqual(self.audit["url_func_count"], 0)
        self.assertNotIn("http://", self.html.lower())
        self.assertNotIn("https://", self.html.lower())
        self.assertNotIn("//", self.html)
        self.assertNotIn("url(", self.html.lower())
        for banned_snippet in (
            '<script src="https://cdn.example.com/app.js"></script>',
            '<div style="background:url(#grad)"></div>',
            "<script>fetch('/ping');</script>",
            '<img src="pixel.png">',
        ):
            tampered = self.html.replace("</body>", f"{banned_snippet}</body>")
            res = showcase.audit_showcase_html(tampered)
            self.assertFalse(res["ok"], f"Auditor failed to reject {banned_snippet}")

    def test_fox_wax_seal_12_lobe_geometry_and_solid_svg(self) -> None:
        self.assertEqual(showcase.SCALLOP_LOBES, 12)
        self.assertEqual(showcase.CONTOUR_SAMPLE_COUNT, 96)
        pts = showcase.wax_contour_points()
        self.assertEqual(len(pts), 96)
        for x, y in pts:
            self.assertGreater(x, 0.0)
            self.assertLess(x, 1.0)
            self.assertGreater(y, 0.0)
            self.assertLess(y, 1.0)
        svg = showcase.build_fox_wax_seal_svg(showcase.WAX_PALETTES[0])
        self.assertIn('class="fox-wax-svg"', svg)
        self.assertNotIn("url(", svg.lower())
        self.assertNotIn("http://", svg.lower())

    def test_strict_sequential_heading_hierarchy_h1_h2_h3(self) -> None:
        seq = self.audit["heading_sequence"]
        self.assertGreaterEqual(len(seq), 10)
        self.assertEqual(seq[0], "h1")
        self.assertEqual(seq.count("h1"), 1)
        self.assertIn("h2", seq)
        self.assertIn("h3", seq)
        levels = [int(h[1:]) for h in seq]
        for prev_lvl, curr_lvl in zip(levels, levels[1:]):
            self.assertLessEqual(curr_lvl, prev_lvl + 1)

        skipped = self.html.replace("<h1 id=\"h1-title\">", "<h1 id=\"h1-title\"></h1><h4>Skipped</h4><p>")
        bad = showcase.audit_showcase_html(skipped)
        self.assertFalse(bad["ok"])
        self.assertTrue(any("skipped_heading_level" in v for v in bad["violations"]))

    def test_wcag_contrast_ratios_aaa_primary_and_aa_interactive(self) -> None:
        self.assertGreaterEqual(self.audit["min_primary_aaa_contrast"], 7.0)
        self.assertGreaterEqual(self.audit["min_aa_contrast"], 4.5)
        self.assertEqual(len(self.audit["contrast_pairs"]), len(showcase.REQUIRED_CONTRAST_PAIRS))
        for pair in self.audit["contrast_pairs"]:
            self.assertTrue(pair["passed"], f"Contrast failed for {pair}")

        low_contrast = self.html.replace("--fg: #F2FBF7;", "--fg: #222830;")
        bad = showcase.audit_showcase_html(low_contrast)
        self.assertFalse(bad["ok"])
        self.assertTrue(any("wcag_contrast_below" in v for v in bad["violations"]))

    def test_keyboard_aria_and_reduced_motion_accessibility(self) -> None:
        self.assertIn('class="skip-link"', self.html)
        self.assertIn(":focus-visible", self.html)
        self.assertIn("prefers-reduced-motion: reduce", self.html)
        self.assertGreaterEqual(self.audit["status_regions"], 4)
        self.assertGreaterEqual(self.audit["aria_controls"], 20)


    def test_60_second_first_breath_onboarding_stepper_and_forgiving_intent(self) -> None:
        self.assertIn("1. Seal Your Bubble (0 B Cloud)", self.html)
        self.assertIn("2. Speak Any Natural Messy Intent", self.html)
        self.assertIn("3. Ceremonial Fox Wax Seal Stamp", self.html)
        self.assertIn("set tmrw 8am focus + block trackers", self.html)
        self.assertIn("btn-undo-intent", self.html)

        parsed = showcase.parse_messy_intent("set tmrw 8am focsu + blok trakers")
        self.assertEqual(parsed["egress_bytes"], 0)
        self.assertTrue(parsed["undo_ready"])
        self.assertIn("tomorrow", parsed["normalized"])
        self.assertIn("focus", parsed["normalized"])
        self.assertEqual(len(parsed["actions"]), 2)

    def test_all_seven_ranks_and_100_point_dual_score_totals(self) -> None:
        self.assertEqual(len(showcase.PRIVACY_PROOFS), 7)
        self.assertEqual(len(showcase.BUILDER_MILESTONES), 7)
        self.assertEqual(sum(p["points"] for p in showcase.PRIVACY_PROOFS), 100)
        self.assertEqual(sum(m["points"] for m in showcase.BUILDER_MILESTONES), 100)
        self.assertEqual(len(showcase.SINGULARITY_RANKS), 7)
        self.assertEqual(showcase.SINGULARITY_RANKS[0]["full_title"], "Lv.1 Awakened Guest")
        self.assertEqual(showcase.SINGULARITY_RANKS[-1]["full_title"], "Lv.7 Defining Self-Singularity")
        for rank in showcase.SINGULARITY_RANKS:
            self.assertIn(rank["full_title"], self.html)

    def test_honest_rule3_breach_cap_and_warden_recovery_logic(self) -> None:
        all_priv = [p["id"] for p in showcase.PRIVACY_PROOFS]
        all_build = [m["id"] for m in showcase.BUILDER_MILESTONES]

        breached = showcase.compute_singularity_state(all_priv, all_build, breach_active=True)
        self.assertEqual(breached["raw_privacy_score"], 100)
        self.assertLessEqual(breached["effective_privacy_score"], 40)
        self.assertEqual(breached["effective_privacy_score"], 40)
        self.assertLessEqual(breached["effective_rank_level"], 3)
        self.assertEqual(breached["effective_rank_code"], "Lv.3")
        self.assertFalse(breached["lv7_unlocked"])

        recovered = showcase.compute_singularity_state(all_priv, all_build, breach_active=False)
        self.assertEqual(recovered["effective_privacy_score"], 100)
        self.assertEqual(recovered["effective_rank_level"], 7)
        self.assertTrue(recovered["lv7_unlocked"])

        self.assertIn("Simulate Unboxed Faulty Model / Egress Breach", self.html)
        self.assertIn("Box in Warden Sandbox", self.html)
        self.assertIn('"breachPrivacyCap": 40', self.html)
        self.assertIn('"breachMaxRank": 3', self.html)

    def test_thirty_offline_rest_days_zero_streak_decay(self) -> None:
        all_priv = [p["id"] for p in showcase.PRIVACY_PROOFS]
        all_build = [m["id"] for m in showcase.BUILDER_MILESTONES]
        day0 = showcase.compute_singularity_state(all_priv, all_build, offline_rest_days=0)
        day30 = showcase.compute_singularity_state(all_priv, all_build, offline_rest_days=30)
        day180 = showcase.compute_singularity_state(all_priv, all_build, offline_rest_days=180)
        self.assertEqual(day30["streak_decay_points"], 0)
        self.assertEqual(day180["streak_decay_points"], 0)
        self.assertEqual(day0["effective_privacy_score"], day30["effective_privacy_score"])
        self.assertEqual(day0["builder_score"], day30["builder_score"])
        self.assertEqual(day0["effective_rank_level"], day30["effective_rank_level"])
        self.assertIn("btn-rest-30-days", self.html)
        self.assertIn("0 Streak Decay", self.html)

    def test_next_best_unlock_compass_concise_zero_jargon_bounds(self) -> None:
        states = [
            showcase.compute_singularity_state([], []),
            showcase.compute_singularity_state(["zero_cloud_bubble"], ["first_messy_intent"]),
            showcase.compute_singularity_state(
                [p["id"] for p in showcase.PRIVACY_PROOFS],
                [m["id"] for m in showcase.BUILDER_MILESTONES],
                breach_active=True,
            ),
            showcase.compute_singularity_state(
                [p["id"] for p in showcase.PRIVACY_PROOFS],
                [m["id"] for m in showcase.BUILDER_MILESTONES],
                breach_active=False,
            ),
        ]
        for st in states:
            steps = st["compass_steps"]
            self.assertGreaterEqual(len(steps), 1)
            self.assertLessEqual(len(steps), 3)
            for step in steps:
                self.assertLessEqual(len(step), 280)

    def test_lv7_defining_self_singularity_three_pillars_present(self) -> None:
        self.assertIn("Verified Achieved Capability Unlocks", self.html)
        self.assertIn("Compute &amp; Speed of Compute (4-Plane Heterogeneous Silicon)", self.html)
        self.assertIn("tok/s", self.html)
        self.assertIn("TTFT", self.html)
        self.assertEqual(len(showcase.SILICON_PLANES), 4)
        self.assertIn("Multidimensional Latent-Space Mechanistic Compute", self.html)
        for code in ("L=1", "L=2", "L=3", "L=4"):
            self.assertIn(code, self.html)
        self.assertIn("Participation Ratio", self.html)
        self.assertIn("Orthogonal LoRA Subspace Geometry", self.html)

    def test_cli_materializes_index_report_and_summary_json(self) -> None:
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
