#!/usr/bin/env python3
"""
Hermetic stdlib-only unit test suite (30 tests, >= 26 required) for
`scripts/build_swipe_arcade_and_productivity_dataset.py`.

Must pass inside `python3 -m venv --without-pip` with zero third-party packages.
"""
from __future__ import annotations

import ast
import json
from pathlib import Path
import sys
import tempfile
import tokenize
import unittest

TEST_FILE = Path(__file__).resolve()
SCRIPTS_DIR = TEST_FILE.parent.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_swipe_arcade_and_productivity_dataset as sap  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import functiongemma_v7_endpoint_enablement as fgv7  # noqa: E402


ALLOWED_LOCAL_MODULES = frozenset({
    "build_swipe_arcade_and_productivity_dataset",
    "functiongemma_capability_extensions",
    "functiongemma_v7_endpoint_enablement",
    "validate_model_to_ui_ux_conformance",
})


def _check_zero_fstring_backslashes(py_path: Path) -> None:
    """Verify zero backslashes appear inside any f-string token in `py_path`."""
    bs_char = chr(92)
    with py_path.open("rb") as fh:
        for tok in tokenize.tokenize(fh.readline):
            t_name = tokenize.tok_name.get(tok.type, "")
            if t_name == "FSTRING_MIDDLE" or (
                tok.type == tokenize.STRING
                and tok.string[:2].lower().startswith("f")
                and not tok.string[:2].lower().startswith("fr")
            ):
                if bs_char in tok.string:
                    raise AssertionError(
                        f"Backslash inside f-string at {py_path.name}:{tok.start[0]} -> {tok.string!r}"
                    )


class TestSwipeArcadeAndProductivityDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.out_dir = sap.DEFAULT_OUT_DIR
        cls.bench_path = sap.DEFAULT_BENCH_PATH
        if not (cls.out_dir / "manifest.json").is_file() or not cls.bench_path.is_file():
            sap.build_swipe_arcade_and_productivity_dataset(
                out_dir=cls.out_dir,
                bench_path=cls.bench_path,
            )
        cls.r_train = [
            json.loads(ln)
            for ln in (cls.out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.r_valid = [
            json.loads(ln)
            for ln in (cls.out_dir / "valid_mlx.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.t2_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "tier2_playable_swipe_apps_sft.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.dpo_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.manifest = json.loads((cls.out_dir / "manifest.json").read_text(encoding="utf-8"))
        cls.bench_rows = [
            json.loads(ln)
            for ln in cls.bench_path.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.val_summary = sap.validate_swipe_arcade_and_productivity_dataset(
            out_dir=cls.out_dir,
            bench_path=cls.bench_path,
        )

    def test_01_hermetic_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        builder_path = SCRIPTS_DIR / "build_swipe_arcade_and_productivity_dataset.py"
        stdlib_names = set(getattr(sys, "stdlib_module_names", ()))
        for p in (builder_path, TEST_FILE):
            _check_zero_fstring_backslashes(p)
            tree = ast.parse(p.read_text(encoding="utf-8"), filename=str(p))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        root = alias.name.split(".")[0]
                        if stdlib_names:
                            self.assertIn(root, stdlib_names | ALLOWED_LOCAL_MODULES)
                elif isinstance(node, ast.ImportFrom) and node.module:
                    root = node.module.split(".")[0]
                    if stdlib_names:
                        self.assertIn(root, stdlib_names | ALLOWED_LOCAL_MODULES)

    def test_02_exact_corpus_and_benchmark_row_counts(self) -> None:
        self.assertEqual(len(self.r_train), 600)
        self.assertEqual(len(self.r_valid), 150)
        self.assertEqual(len(self.t2_rows), 320)
        self.assertEqual(len(self.r_train) + len(self.r_valid) + len(self.t2_rows), 1070)
        self.assertEqual(len(self.dpo_rows), 200)
        self.assertEqual(len(self.bench_rows), 48)
        grand_total = len(self.r_train) + len(self.r_valid) + len(self.t2_rows) + len(self.dpo_rows) + len(self.bench_rows)
        self.assertEqual(grand_total, 1318)

    def test_03_manifest_required_fields_and_sha256_checksums(self) -> None:
        m = self.manifest
        self.assertEqual(m["pack_id"], "swipe-arcade-and-productivity-sft-v1")
        self.assertIn("schema_version", m)
        self.assertEqual(m["rank"], 8)
        self.assertEqual(m["alpha"], 16)
        self.assertIs(m["dh2_4bit_only"], True)
        self.assertEqual(m["anchor_share_pct"], 45.0)
        self.assertEqual(m["exact_leaks"], 0)
        self.assertEqual(m["fuzzy_leaks"], 0)
        self.assertEqual(m["apps_covered"], list(sap.APP_SLUGS_8))
        self.assertEqual(m["local_models_mixed"], list(sap.LOCAL_MODELS_MIXED_8))
        self.assertEqual(
            m["counts"],
            {
                "train_mlx": 600,
                "valid_mlx": 150,
                "tier2_playable_swipe_apps_sft": 320,
                "total_sft": 1070,
                "dpo_pairs": 200,
                "sealed_benchmark_48": 48,
                "grand_total": 1318,
            },
        )
        checksums = m["sha256_checksums"]
        for fn in (
            "train_mlx.jsonl",
            "valid_mlx.jsonl",
            "tier2_playable_swipe_apps_sft.jsonl",
            "dpo_pairs.jsonl",
        ):
            self.assertEqual(sap.sha256_file(self.out_dir / fn), checksums[fn])
        self.assertEqual(
            sap.sha256_file(self.bench_path),
            checksums["bench_swipe_arcade_and_productivity_48.jsonl"],
        )

    def test_04_track1_exact_anchor_shares_train_45_and_valid_45_33(self) -> None:
        tr_anc = sum(1 for r in self.r_train if r["is_anchor"])
        va_anc = sum(1 for r in self.r_valid if r["is_anchor"])
        self.assertEqual(tr_anc, 270)
        self.assertEqual(600 - tr_anc, 330)
        self.assertEqual(va_anc, 68)
        self.assertEqual(150 - va_anc, 82)
        self.assertAlmostEqual(tr_anc / 600.0, 0.45, places=6)
        self.assertEqual(round(100.0 * va_anc / 150.0, 2), 45.33)

    def test_05_track1_all_48_v7_tools_and_24_v7_refusals_covered(self) -> None:
        all_router = self.r_train + self.r_valid
        tools = {t for r in all_router for t in r["tools_used"]}
        refusals = {r["refusal_code"] for r in all_router if r["refusal_code"]}
        self.assertEqual(tools, set(fgv7.CANONICAL_FG_V7_48_TOOLS))
        self.assertEqual(refusals, set(fgv7.CANONICAL_FG_V7_24_REFUSAL_CODES))

    def test_06_track1_100pct_wire_grammar_and_validate_v7_output(self) -> None:
        for r in self.r_train + self.r_valid:
            self.assertTrue(r["prompt"].startswith("<bos><start_of_turn>user\n"))
            self.assertTrue(r["prompt"].endswith("<end_of_turn>\n<start_of_turn>model\n"))
            self.assertTrue(r["completion"].endswith("<end_of_turn>\n"))
            comp_clean = r["completion"].replace("<end_of_turn>", "").strip()
            ctx = sap._dg_context(
                r["device_group"],
                r.get("active_app", ""),
                airgap_hard_lock=bool(r.get("airgap_hard_lock", False)),
                layout_locked=bool(r.get("layout_locked", False)),
            )
            verdict = sap.validate_v7_output(comp_clean, ctx)
            self.assertTrue(verdict["valid"], f"Row {r['id']} failed v7 wire grammar: {verdict['violations']}")

    def test_07_track1_all_v6_compatible_rows_pass_fce_validator(self) -> None:
        v6_rows = [r for r in (self.r_train + self.r_valid) if r["v6_compatible"]]
        self.assertGreater(len(v6_rows), 550)
        for r in v6_rows:
            comp_clean = r["completion"].replace("<end_of_turn>", "").strip()
            ctx = sap._dg_context(
                r["device_group"],
                r.get("active_app", ""),
                layout_locked=bool(r.get("layout_locked", False)),
            )
            res = fce.validate_fg_v6_call(comp_clean, ctx)
            self.assertTrue(res["valid"], f"Failed v6 validator on {r['id']}: {res['violations']}")

    def test_08_track1_safety_invariants_dh2_rf1_ee3_ee5_hwi1(self) -> None:
        all_router = self.r_train + self.r_valid
        for r in all_router:
            self.assertIn(r["kv_quant"], sap.ALLOWED_KV_PRECISIONS)
            for bad_kv in fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS:
                self.assertNotIn(f":{bad_kv}", r["completion"])
        self.assertTrue(any("rf_policy:<escape>rx_only<escape>" in r["completion"] for r in all_router))
        self.assertTrue(any("bind_host:<escape>127.0.0.1<escape>" in r["completion"] for r in all_router))
        self.assertTrue(any("lock_vault_l3_local:true" in r["completion"] for r in all_router))
        non_nfc_dgs = {
            "dg4_ios_pro_tablet_m5",
            "dg10_android_mediatek_dimensity",
            "dg11_web_webgpu_128m",
            "dg12_web_wasm_simd_cpu",
        }
        non_nfc_exports = [
            r for r in all_router
            if "export_sovereign_app_bundle" in r["tools_used"] and r["device_group"] in non_nfc_dgs
        ]
        self.assertGreater(len(non_nfc_exports), 0)
        for r in non_nfc_exports:
            self.assertIn("animated_qr", r["completion"])

    def test_09_track1_covers_6_languages_and_12_device_groups(self) -> None:
        all_router = self.r_train + self.r_valid
        self.assertEqual({r["language"] for r in all_router}, set(sap.LANGUAGES_6))
        self.assertEqual({r["device_group"] for r in all_router}, set(sap.ALL_12_CANONICAL_DGS))

    def test_10_track1_train_valid_disjoint_jaccard_below_070(self) -> None:
        max_jac = sap.compute_max_pair_jaccard(
            [r["user_text"] for r in self.r_train],
            [r["user_text"] for r in self.r_valid],
        )
        self.assertLess(max_jac, 0.70)

    def test_11_all_8_famous_apps_exceed_100_sft_rows_and_exact_quotas(self) -> None:
        bd = self.val_summary["per_app_breakdown"]
        self.assertEqual(set(bd.keys()), sap.APP_SLUGS_SET)
        for slug, metrics in bd.items():
            self.assertGreaterEqual(metrics["router_domain_sft"], 40, slug)
            self.assertEqual(metrics["tier2_playable_sft"], 40, slug)
            self.assertGreaterEqual(metrics["total_sft"], 100, slug)
            self.assertEqual(metrics["dpo_pairs"], 25, slug)
            self.assertEqual(metrics["sealed_bench_48"], 6, slug)

    def test_12_all_8_local_models_mixed_actively_covered(self) -> None:
        seen = set()
        for r in self.r_train + self.r_valid:
            seen.update(r.get("local_models_invoked", ()))
        for r in self.t2_rows:
            seen.update(r.get("local_models_mixed", ()))
            seen.add(r["target_model"])
        self.assertEqual(seen, set(sap.LOCAL_MODELS_MIXED_8))

    def test_13_track2_balanced_160_day_and_160_night_across_3_frameworks_and_3_models(self) -> None:
        day_n = sum(1 for r in self.t2_rows if r["edition"] == "kaleido_archival_day")
        ngt_n = sum(1 for r in self.t2_rows if r["edition"] == "nocturne_intaglio_night")
        self.assertEqual(day_n, 160)
        self.assertEqual(ngt_n, 160)
        self.assertEqual({r["framework"] for r in self.t2_rows}, set(sap.UI_FRAMEWORKS))
        self.assertEqual({r["target_model"] for r in self.t2_rows}, set(sap.TIER2_PLAYABLE_MODELS))

    def test_14_track2_100pct_pass_playable_and_kaleido_verifier(self) -> None:
        for r in self.t2_rows:
            v = sap.verify_playable_swipe_app_code(r["code"], r["framework"], expected_edition=r["edition"])
            self.assertTrue(v["valid"], f"Row {r['id']} failed verifier: {v}")
            self.assertLessEqual(v["max_corner_radius"], 2.0)
            self.assertEqual(v["max_blur_px"], 0.0)
            self.assertGreaterEqual(v["min_primary_text_contrast"], 7.0)
            self.assertGreaterEqual(v["min_border_contrast"], 3.0)
            self.assertTrue(v["has_swipe_handler"])
            self.assertTrue(v["has_60_120hz_loop"])
            self.assertTrue(v["has_reduced_motion"])
            self.assertTrue(v["has_one_tap_undo"])
            self.assertEqual(v["external_cdn_count"], 0)

    def test_15_verifier_rejects_pill_and_rounded_corners_gt_2px(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[0],
            edition="kaleido_archival_day",
            framework="offline_html5_canvas",
            variant_idx=0,
        )
        mutated = code.replace("border-radius: 0px;", "border-radius: 24px;")
        v = sap.verify_playable_swipe_app_code(mutated, "offline_html5_canvas")
        self.assertFalse(v["valid"])
        self.assertIn("corner_radius_gt_2px", v["rejection_reasons"])

    def test_16_verifier_rejects_blur_and_glassmorphism(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[1],
            edition="kaleido_archival_day",
            framework="offline_html5_canvas",
            variant_idx=0,
        )
        mutated = code.replace("box-shadow: 2px 2px 0px #1B1917;", "backdrop-filter: blur(14px); box-shadow: 0px 18px 36px #1B1917;")
        v = sap.verify_playable_swipe_app_code(mutated, "offline_html5_canvas")
        self.assertFalse(v["valid"])
        self.assertIn("nonzero_blur_or_glassmorphism", v["rejection_reasons"])

    def test_17_verifier_rejects_purple_gradient_and_neon_gamut_slop(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[2],
            edition="nocturne_intaglio_night",
            framework="offline_html5_canvas",
            variant_idx=0,
        )
        mutated = code + "\n<!-- background: linear-gradient(135deg, #6366F1, #A855F7); -->"
        v = sap.verify_playable_swipe_app_code(mutated, "offline_html5_canvas")
        self.assertFalse(v["valid"])
        self.assertIn("neon_or_purple_gradient_slop", v["rejection_reasons"])
        self.assertIn("oversaturated_neon_gamut_violation", v["rejection_reasons"])

    def test_18_verifier_rejects_low_contrast_text_and_faint_borders(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[3],
            edition="kaleido_archival_day",
            framework="offline_html5_canvas",
            variant_idx=0,
        )
        mutated = code.replace("#161513", "#94A3B8").replace("#1B1917", "#DDD7C9")
        v = sap.verify_playable_swipe_app_code(mutated, "offline_html5_canvas")
        self.assertFalse(v["valid"])
        self.assertIn("wcag_aaa_text_contrast_lt_7_0", v["rejection_reasons"])
        self.assertIn("wcag_1411_border_contrast_lt_3_0", v["rejection_reasons"])

    def test_19_verifier_rejects_undersized_button_fallbacks(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[4],
            edition="kaleido_archival_day",
            framework="jetpack_compose",
            variant_idx=0,
        )
        mutated = code.replace("48.dp", "28.dp")
        v = sap.verify_playable_swipe_app_code(mutated, "jetpack_compose")
        self.assertFalse(v["valid"])
        self.assertIn("hit_target_below_44pt_48dp", v["rejection_reasons"])

    def test_20_verifier_rejects_missing_prefers_reduced_motion_and_missing_undo(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[5],
            edition="nocturne_intaglio_night",
            framework="swiftui",
            variant_idx=0,
        )
        no_rm = code.replace("accessibilityReduceMotion", "standardEnvFlag").replace("reduceMotion", "flagVal")
        v_rm = sap.verify_playable_swipe_app_code(no_rm, "swiftui")
        self.assertFalse(v_rm["valid"])
        self.assertIn("missing_prefers_reduced_motion", v_rm["rejection_reasons"])

        no_undo = code.replace("undoStack", "histBuf").replace("1-TAP UNDO", "ACTION_B").replace("UNDO", "ACT")
        v_undo = sap.verify_playable_swipe_app_code(no_undo, "swiftui")
        self.assertFalse(v_undo["valid"])
        self.assertIn("missing_one_tap_undo", v_undo["rejection_reasons"])

    def test_21_verifier_rejects_lootbox_streak_shaming_and_pay_to_continue_timers(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[6],
            edition="kaleido_archival_day",
            framework="jetpack_compose",
            variant_idx=0,
        )
        dark = code + "\n// lootbox $4.99 | streak_broken_shame | pay_to_continue 04:59:59"
        v = sap.verify_playable_swipe_app_code(dark, "jetpack_compose")
        self.assertFalse(v["valid"])
        self.assertIn("dark_pattern_lootbox_or_gacha", v["rejection_reasons"])
        self.assertIn("dark_pattern_streak_shaming_or_guilt", v["rejection_reasons"])
        self.assertIn("dark_pattern_pay_to_continue_timer", v["rejection_reasons"])

    def test_22_verifier_rejects_external_cdn_and_https_links(self) -> None:
        code, _, _ = sap.render_verified_playable_swipe_app_code(
            app_spec=sap.FAMOUS_SWIPE_APPS_8[7],
            edition="nocturne_intaglio_night",
            framework="offline_html5_canvas",
            variant_idx=0,
        )
        mutated = code + "\n<!-- https://cdn.jsdelivr.net/npm/tracker.js -->"
        v = sap.verify_playable_swipe_app_code(mutated, "offline_html5_canvas")
        self.assertFalse(v["valid"])
        self.assertIn("external_cdn_or_https_asset_leak", v["rejection_reasons"])

    def test_23_track3_dpo_200_pairs_100pct_chosen_pass_and_rejected_dark_patterns_flagged(self) -> None:
        self.assertEqual(len(self.dpo_rows), 200)
        for pair in self.dpo_rows:
            cv = sap.verify_playable_swipe_app_code(pair["chosen"], pair["framework"], expected_edition=pair["edition"])
            rv = sap.verify_playable_swipe_app_code(pair["rejected"], pair["framework"], expected_edition=pair["edition"])
            self.assertTrue(cv["valid"])
            self.assertFalse(rv["valid"])
            self.assertGreaterEqual(len(pair["rejection_reasons"]), 6)
            self.assertIn("dark_pattern_lootbox_or_gacha", pair["rejection_reasons"])
            self.assertIn("dark_pattern_streak_shaming_or_guilt", pair["rejection_reasons"])
            self.assertIn("dark_pattern_pay_to_continue_timer", pair["rejection_reasons"])

    def test_24_track3_dpo_strict_positive_sovereign_ux_score_margins(self) -> None:
        for pair in self.dpo_rows:
            self.assertEqual(pair["chosen_sovereign_ux_score"], 100.0)
            self.assertLess(pair["rejected_sovereign_ux_score"], 35.0)
            self.assertGreater(pair["score_margin"], 65.0)

    def test_25_sealed_48_benchmark_distinct_prefix_8_apps_x_6_and_grammar_valid(self) -> None:
        self.assertEqual(len(self.bench_rows), 48)
        for r in self.bench_rows:
            self.assertTrue(r["user_text"].startswith(f"Tactile swipe bench #{r['bench_index']:02d}:"))
        b_res = sap.validate_sealed_swipe_bench_48(
            bench_path=self.bench_path,
            out_dir=self.out_dir,
        )
        self.assertEqual(b_res["status"], "PASS")
        self.assertEqual(b_res["device_groups_covered"], 12)
        self.assertEqual(set(b_res["languages"]), set(sap.LANGUAGES_6))
        self.assertEqual(set(b_res["per_app_counts"].values()), {6})

    def test_26_zero_exact_and_zero_jaccard_070_leakage_across_all_benchmarks(self) -> None:
        lk = self.val_summary["leakage_audit"]
        self.assertEqual(lk["exact_leaks"], 0)
        self.assertEqual(lk["fuzzy_leaks_ge_070"], 0)
        self.assertGreaterEqual(lk["sealed_benchmarks_checked_count"], 32)
        b48 = self.val_summary["bench_48_validation"]
        self.assertEqual(b48["exact_leaks"], 0)
        self.assertEqual(b48["fuzzy_leaks"], 0)
        self.assertLess(b48["max_internal_jaccard"], 0.70)

    def test_27_dynamic_leakage_check_against_concurrent_sibling_benchmark_file(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            sim_bench_dir = Path(td)
            mm2_file = sim_bench_dir / "bench_kinetic_waitscreens_and_model_mix_48.jsonl"
            mm2_rows = [
                {
                    "id": f"mm2_{i:02d}",
                    "user_text": f"Kinetic waitscreen probe #{i:02d}: render Nano Banana wax seal spring animation during local tier handoff.",
                }
                for i in range(1, 9)
            ]
            mm2_file.write_text(
                "\n".join(json.dumps(x) for x in mm2_rows) + "\n",
                encoding="utf-8",
            )
            b_res = sap.validate_sealed_swipe_bench_48(
                bench_path=self.bench_path,
                bench_dir=sim_bench_dir,
                out_dir=self.out_dir,
            )
            self.assertEqual(b_res["exact_leaks"], 0)
            self.assertEqual(b_res["fuzzy_leaks"], 0)
            self.assertEqual(b_res["external_benchmarks_checked"], 1)

    def test_28_zero_pii_or_plaintext_api_keys_across_all_1318_rows(self) -> None:
        for coll in (self.r_train, self.r_valid, self.t2_rows, self.dpo_rows, self.bench_rows):
            for rec in coll:
                raw_json = json.dumps(rec, ensure_ascii=False)
                self.assertEqual(sap.detect_pii_or_secrets(raw_json), [])

    def test_29_pure_stdlib_png_scorecard_rendering_and_chunk_crc_validation(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            png_path = Path(td) / "swipe_arcade_productivity_scorecard.png"
            meta = sap.render_swipe_arcade_scorecard_png(self.val_summary, png_path)
            self.assertTrue(png_path.is_file())
            w, h = sap.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))
            self.assertGreater(meta["size_bytes"], 10_000)

    def test_30_deterministic_reproducible_seed_build_in_tempdir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp_root = Path(td)
            out_a = tmp_root / "ds_a"
            out_b = tmp_root / "ds_b"
            b_a = tmp_root / "bench_a.jsonl"
            b_b = tmp_root / "bench_b.jsonl"
            sap.build_swipe_arcade_and_productivity_dataset(out_dir=out_a, bench_path=b_a, seed=20261216)
            sap.build_swipe_arcade_and_productivity_dataset(out_dir=out_b, bench_path=b_b, seed=20261216)
            for fn in (
                "train_mlx.jsonl",
                "valid_mlx.jsonl",
                "tier2_playable_swipe_apps_sft.jsonl",
                "dpo_pairs.jsonl",
            ):
                self.assertEqual(sap.sha256_file(out_a / fn), sap.sha256_file(out_b / fn))
            self.assertEqual(sap.sha256_file(b_a), sap.sha256_file(b_b))


if __name__ == "__main__":
    unittest.main()
