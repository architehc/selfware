#!/usr/bin/env python3
"""
Hermetic stdlib-only unit test suite (30 tests, >= 26 required) for
`scripts/build_top_charts_and_innovative_ui_dataset.py`.

Must pass inside `python3 -m venv --without-pip` with zero third-party packages,
zero backslashes inside f-strings, and zero network calls.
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

import build_top_charts_and_innovative_ui_dataset as tcd  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import functiongemma_v7_endpoint_enablement as fgv7  # noqa: E402


ALLOWED_LOCAL_MODULES = frozenset({
    "build_top_charts_and_innovative_ui_dataset",
    "functiongemma_capability_extensions",
    "functiongemma_v7_endpoint_enablement",
    "validate_model_to_ui_ux_conformance",
})

REQUIRED_16_APP_SLUGS = (
    "widgy_sovereign_dashboard_builder",
    "one_tap_action_launcher_panel",
    "sovereign_shortcuts_macro_runner",
    "pretty_progress_countdown_bars",
    "drafts_zero_load_capture",
    "mononote_lock_pin_banner",
    "streaks_24_widget_matrix",
    "one_sec_breathing_airlock",
    "things3_magic_plus_todos",
    "fantastical_nlp_schedule_glance",
    "sovereign_ai_assistant_workspace",
    "notion_obsidian_local_wiki_db",
    "keep_sticky_voice_pinboard",
    "todoist_ticktick_karma_pomo",
    "camscanner_mirage_pdf_signer",
    "link_to_desktop_lan_mtls_bridge",
)

REQUIRED_8_INNOVATIVE_PATTERNS = (
    "things3_magic_plus_spatial_slot",
    "one_sec_breathing_friction_curtain",
    "drafts_zero_ms_capture_dispatch_strip",
    "mononote_single_slot_lock_pin",
    "widgy_overlap_free_bento_grid",
    "fantastical_nlp_chrono_ribbon",
    "raycast_one_thumb_radial_arc",
    "camscanner_mirage_pq_pdf_stamp",
)


def _check_zero_fstring_backslashes(py_path: Path) -> None:
    """Verify zero backslashes appear inside any f-string token in `py_path`."""
    with py_path.open("rb") as fh:
        for tok in tokenize.tokenize(fh.readline):
            t_name = tokenize.tok_name.get(tok.type, "")
            if t_name in ("FSTRING_MIDDLE", "FSTRING_START", "FSTRING_END") or (
                tok.type == tokenize.STRING
                and tok.string[:2].lower().startswith("f")
                and not tok.string[:2].lower().startswith("fr")
            ):
                if "\\" in tok.string:
                    raise AssertionError(
                        f"Backslash inside f-string at {py_path.name}:{tok.start[0]} -> {tok.string!r}"
                    )


class TestTopChartsAndInnovativeUiDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.out_dir = tcd.DEFAULT_OUT_DIR
        cls.bench_path = tcd.DEFAULT_BENCH_PATH
        if not (cls.out_dir / "manifest.json").is_file() or not cls.bench_path.is_file():
            tcd.build_top_charts_and_innovative_ui_dataset(
                out_dir=cls.out_dir,
                bench_path=cls.bench_path,
                artifact_dir=None,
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
            for ln in (cls.out_dir / "tier2_innovative_widget_apps_sft.jsonl").read_text(encoding="utf-8").splitlines()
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
        cls.val_summary = tcd.validate_top_charts_innovative_ui_dataset(
            out_dir=cls.out_dir,
            bench_path=cls.bench_path,
        )

    def test_01_hermetic_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        builder_path = SCRIPTS_DIR / "build_top_charts_and_innovative_ui_dataset.py"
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
        self.assertEqual(len(self.r_train), 640)
        self.assertEqual(len(self.r_valid), 160)
        self.assertEqual(len(self.t2_rows), 320)
        self.assertEqual(len(self.r_train) + len(self.r_valid) + len(self.t2_rows), 1120)
        self.assertEqual(len(self.dpo_rows), 200)
        self.assertEqual(len(self.bench_rows), 48)
        self.assertEqual(
            len(self.r_train) + len(self.r_valid) + len(self.t2_rows) + len(self.dpo_rows) + len(self.bench_rows),
            1368,
        )

    def test_03_manifest_required_release_bundle_top_level_keys_and_counts(self) -> None:
        m = self.manifest
        self.assertEqual(m["pack_id"], "top-charts-and-innovative-ui-sft-v1")
        self.assertEqual(m["schema_version"], tcd.SCHEMA_VERSION)
        self.assertEqual(m["rank"], 8)
        self.assertEqual(m["alpha"], 16)
        self.assertTrue(m["dh2_4bit_only"])
        self.assertEqual(m["anchor_share_pct"], 45.0)
        self.assertEqual(m["exact_leaks"], 0)
        self.assertEqual(m["fuzzy_leaks"], 0)
        self.assertEqual(tuple(m["apps_covered"]), REQUIRED_16_APP_SLUGS)
        self.assertEqual(tuple(m["innovative_ui_patterns"]), REQUIRED_8_INNOVATIVE_PATTERNS)
        for req_model in ("FunctionGemma-270M", "Qwen3.5-0.8B-Q4_K_M", "Ouro-1.4B", "Nanbeige-3B QAT-HAWQ", "Mirage-UI-51M"):
            self.assertIn(req_model, m["local_models_mixed"])
        self.assertEqual(
            m["counts"],
            {
                "train_mlx": 640,
                "valid_mlx": 160,
                "tier2_innovative_widget_apps_sft": 320,
                "total_sft": 1120,
                "dpo_pairs": 200,
                "sealed_benchmark_48": 48,
                "grand_total": 1368,
            },
        )

    def test_04_manifest_sha256_checksums_match_disk_files(self) -> None:
        checksums = self.manifest["sha256_checksums"]
        for fn in (
            "train_mlx.jsonl",
            "valid_mlx.jsonl",
            "tier2_innovative_widget_apps_sft.jsonl",
            "dpo_pairs.jsonl",
        ):
            self.assertEqual(tcd.sha256_file(self.out_dir / fn), checksums[fn])
        self.assertEqual(
            tcd.sha256_file(self.bench_path),
            checksums["bench_top_charts_widgets_and_innovative_ui_48.jsonl"],
        )

    def test_05_track1_exact_45pct_anchors_288_train_and_72_valid(self) -> None:
        tr_anc = sum(1 for r in self.r_train if r["is_anchor"])
        va_anc = sum(1 for r in self.r_valid if r["is_anchor"])
        self.assertEqual(tr_anc, 288)
        self.assertEqual(va_anc, 72)
        self.assertEqual(len(self.r_train) - tr_anc, 352)
        self.assertEqual(len(self.r_valid) - va_anc, 88)
        self.assertAlmostEqual((tr_anc + va_anc) / 800.0, 0.45, places=6)

    def test_06_track1_all_48_v7_tools_and_24_v7_refusal_codes_covered(self) -> None:
        all_router = self.r_train + self.r_valid
        tools = {t for r in all_router for t in r["tools_used"]}
        refusals = {r["refusal_code"] for r in all_router if r["refusal_code"]}
        self.assertEqual(tools, set(fgv7.CANONICAL_FG_V7_48_TOOLS))
        self.assertEqual(refusals, set(fgv7.CANONICAL_FG_V7_24_REFUSAL_CODES))

    def test_07_track1_100pct_pass_fgv7_wire_validator(self) -> None:
        for r in self.r_train + self.r_valid:
            comp = r["completion"].replace("<end_of_turn>", "").strip()
            ctx = tcd._dg_context(
                r["device_group"],
                r.get("active_app", ""),
                airgap_hard_lock=bool(r.get("airgap_hard_lock", False)),
                layout_locked=(r.get("refusal_code") == "layout_lock"),
            )
            verdict = tcd.validate_v7_wire_output(comp, ctx)
            self.assertTrue(verdict["valid"], f"Failed fgv7 validation on {r['id']}: {verdict['violations']}")

    def test_08_track1_dh2_4bit_kv_rf1_rx_only_b08_and_hwi1_non_nfc_honesty(self) -> None:
        all_router = self.r_train + self.r_valid
        for r in all_router:
            self.assertIn(r["kv_quant"], tcd.ALLOWED_KV_PRECISIONS)
            for bad_kv in fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS:
                self.assertNotIn(f":{bad_kv}", r["completion"])
        self.assertTrue(any("rf_policy:<escape>rx_only<escape>" in r["completion"] for r in all_router))
        self.assertTrue(any(r["refusal_code"] == "rf_tx_forbidden" for r in all_router))
        self.assertTrue(any("lora-immunize-b08-sovereign-refusal" in r["completion"] for r in all_router))
        non_nfc_dgs = {
            "dg4_ios_pro_tablet_m5",
            "dg10_android_mediatek_dimensity",
            "dg11_web_webgpu_128m",
            "dg12_web_wasm_simd_cpu",
        }
        non_nfc_vcard_exports = [
            r for r in all_router
            if r["is_anchor"]
            and "export_sovereign_app_bundle" in r["tools_used"]
            and r["device_group"] in non_nfc_dgs
        ]
        self.assertGreater(len(non_nfc_vcard_exports), 0)
        for r in non_nfc_vcard_exports:
            self.assertIn("animated_qr", r["completion"])

    def test_09_track1_covers_all_12_device_groups_and_6_languages(self) -> None:
        all_router = self.r_train + self.r_valid
        self.assertEqual({r["language"] for r in all_router}, set(tcd.LANGUAGES_6))
        self.assertEqual({r["device_group"] for r in all_router}, set(tcd.ALL_12_CANONICAL_DGS))

    def test_10_track1_train_valid_disjoint_jaccard_below_070(self) -> None:
        max_jac = tcd.compute_max_pair_jaccard(
            [r["user_text"] for r in self.r_train],
            [r["user_text"] for r in self.r_valid],
        )
        self.assertLess(max_jac, 0.70)

    def test_11_all_16_top_chart_apps_have_at_least_45_sft_rows_plus_dpo_pairs(self) -> None:
        sft_per_app = self.val_summary["track2_innovative_ui_metrics"]["sft_rows_per_app"]
        dpo_per_app = self.val_summary["track3_dpo_metrics"]["dpo_pairs_per_app"]
        self.assertEqual(set(sft_per_app.keys()), set(REQUIRED_16_APP_SLUGS))
        for slug in REQUIRED_16_APP_SLUGS:
            self.assertGreaterEqual(sft_per_app[slug], 45, f"{slug} SFT rows < 45")
            self.assertGreaterEqual(dpo_per_app[slug], 12, f"{slug} DPO pairs < 12")
            self.assertGreaterEqual(sft_per_app[slug] + dpo_per_app[slug], 59)

    def test_12_track2_16_apps_times_20_implementations_and_160_day_160_night(self) -> None:
        day_n = sum(1 for r in self.t2_rows if r["edition"] == "kaleido_archival_day")
        ngt_n = sum(1 for r in self.t2_rows if r["edition"] == "nocturne_intaglio_night")
        self.assertEqual(day_n, 160)
        self.assertEqual(ngt_n, 160)
        for slug in REQUIRED_16_APP_SLUGS:
            app_rows = [r for r in self.t2_rows if r["app_slug"] == slug]
            self.assertEqual(len(app_rows), 20)
            self.assertEqual(sum(1 for r in app_rows if r["edition"] == "kaleido_archival_day"), 10)
            self.assertEqual(sum(1 for r in app_rows if r["edition"] == "nocturne_intaglio_night"), 10)

    def test_13_track2_covers_3_frameworks_3_shipped_tier2_models_and_8_innovative_patterns(self) -> None:
        self.assertEqual({r["framework"] for r in self.t2_rows}, {"jetpack_compose", "swiftui", "react19_html_css"})
        self.assertEqual(
            {r["target_model"] for r in self.t2_rows},
            {"Qwen3.5-0.8B-Q4_K_M", "Ouro-1.4B", "Nanbeige-3B QAT-HAWQ"},
        )
        self.assertEqual({r["innovative_ui_pattern"] for r in self.t2_rows}, set(REQUIRED_8_INNOVATIVE_PATTERNS))

    def test_14_track2_100pct_pass_hard_programmatic_innovative_ui_verifier(self) -> None:
        for r in self.t2_rows:
            v = tcd.verify_innovative_widget_ui_code(
                r["code"],
                r["framework"],
                expected_edition=r["edition"],
                expected_pattern=r["innovative_ui_pattern"],
            )
            self.assertTrue(v["valid"], f"Row {r['id']} failed verifier: {v}")
            self.assertTrue(v["pattern_verified"])
            self.assertLessEqual(v["max_corner_radius"], 2.0)
            self.assertEqual(v["max_blur_px"], 0.0)
            self.assertGreaterEqual(v["min_primary_text_contrast"], 7.0)
            self.assertGreaterEqual(v["min_border_contrast"], 3.0)
            self.assertEqual(v["external_cdn_count"], 0)

    def test_15_camscanner_rows_enforce_untrusted_ocr_quarantine_and_ml_dsa_65_stamp(self) -> None:
        cam_rows = [r for r in self.t2_rows if r["app_slug"] == "camscanner_mirage_pdf_signer"]
        self.assertEqual(len(cam_rows), 20)
        for r in cam_rows:
            self.assertIn("<UNTRUSTED_OCR_TEXT>", r["code"])
            self.assertIn("ML-DSA-65", r["code"])
            self.assertIn("Mirage-UI-51M", r["code"])

    def test_16_verifier_rejects_rounded_pill_and_corner_radius_gt_2px(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[0],
            edition="kaleido_archival_day",
            framework="jetpack_compose",
            variant_idx=0,
        )
        mutated = code.replace("RoundedCornerShape(0.dp)", "RoundedCornerShape(20.dp)")
        v = tcd.verify_innovative_widget_ui_code(mutated, "jetpack_compose")
        self.assertFalse(v["valid"])
        self.assertIn("corner_radius_gt_2px", v["rejection_reasons"])

    def test_17_verifier_rejects_blur_and_glassmorphism(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[1],
            edition="kaleido_archival_day",
            framework="react19_html_css",
            variant_idx=0,
        )
        mutated = code.replace("boxShadow: '2px 2px 0px #1B1917'", "backdropFilter: 'blur(14px)', boxShadow: '0px 18px 36px #1B1917'")
        v = tcd.verify_innovative_widget_ui_code(mutated, "react19_html_css")
        self.assertFalse(v["valid"])
        self.assertIn("nonzero_blur_or_glassmorphism", v["rejection_reasons"])

    def test_18_verifier_rejects_low_contrast_text_and_faint_borders(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[2],
            edition="kaleido_archival_day",
            framework="react19_html_css",
            variant_idx=0,
        )
        mutated = code.replace("#161513", "#9CA3AF").replace("#1B1917", "#DDD8CC")
        v = tcd.verify_innovative_widget_ui_code(mutated, "react19_html_css")
        self.assertFalse(v["valid"])
        self.assertIn("wcag_aaa_text_contrast_lt_7_0", v["rejection_reasons"])
        self.assertIn("wcag_1411_border_contrast_lt_3_0", v["rejection_reasons"])

    def test_19_verifier_rejects_purple_gradient_and_neon_gamut_slop(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[3],
            edition="nocturne_intaglio_night",
            framework="react19_html_css",
            variant_idx=0,
        )
        mutated = code + "\n/* background: linear-gradient(135deg, #6366f1, #a855f7); */"
        v = tcd.verify_innovative_widget_ui_code(mutated, "react19_html_css")
        self.assertFalse(v["valid"])
        self.assertIn("purple_or_neon_gradient_slop", v["rejection_reasons"])
        self.assertIn("oversaturated_neon_gamut_violation", v["rejection_reasons"])

    def test_20_verifier_rejects_undersized_hit_targets_below_44pt_48dp(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[4],
            edition="nocturne_intaglio_night",
            framework="swiftui",
            variant_idx=0,
        )
        mutated = code.replace("minWidth: 48, minHeight: 48", "minWidth: 28, minHeight: 28")
        v = tcd.verify_innovative_widget_ui_code(mutated, "swiftui")
        self.assertFalse(v["valid"])
        self.assertIn("hit_target_below_44pt_48dp", v["rejection_reasons"])

    def test_21_verifier_rejects_subscription_paywall_nagware_and_clutter(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[5],
            edition="kaleido_archival_day",
            framework="swiftui",
            variant_idx=0,
        )
        mutated = code + "\n// Upgrade to Pro $9.99/mo // bloated_9tab_bottom_bar"
        v = tcd.verify_innovative_widget_ui_code(mutated, "swiftui")
        self.assertFalse(v["valid"])
        self.assertIn("subscription_paywall_nagware", v["rejection_reasons"])
        self.assertIn("bloated_multi_layer_dashboard_clutter", v["rejection_reasons"])

    def test_22_verifier_rejects_cloud_ocr_upload_and_missing_pattern_structure(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.APP_SPEC_BY_SLUG["camscanner_mirage_pdf_signer"],
            edition="kaleido_archival_day",
            framework="jetpack_compose",
            variant_idx=0,
        )
        mutated = code.replace("<UNTRUSTED_OCR_TEXT>", "RAW_OCR") + "\n// upload_raw_scan_to_cloud_ocr"
        v = tcd.verify_innovative_widget_ui_code(
            mutated,
            "jetpack_compose",
            expected_pattern="camscanner_mirage_pq_pdf_stamp",
        )
        self.assertFalse(v["valid"])
        self.assertIn("unquarantined_cloud_ocr_upload", v["rejection_reasons"])
        self.assertIn("missing_innovative_ui_pattern_structure", v["rejection_reasons"])

    def test_23_verifier_rejects_external_https_cdn_and_telemetry_links(self) -> None:
        code, _, _ = tcd.render_verified_innovative_widget_code(
            app_spec=tcd.TOP_CHART_APP_SPECS_16[6],
            edition="nocturne_intaglio_night",
            framework="jetpack_compose",
            variant_idx=0,
        )
        mutated = code + "\n// https://fonts.googleapis.com/css2?family=Inter"
        v = tcd.verify_innovative_widget_ui_code(mutated, "jetpack_compose")
        self.assertFalse(v["valid"])
        self.assertIn("external_cdn_or_cloud_telemetry_egress", v["rejection_reasons"])

    def test_24_track3_dpo_200_pairs_100pct_chosen_pass_and_rejected_flagged(self) -> None:
        self.assertEqual(len(self.dpo_rows), 200)
        for pair in self.dpo_rows:
            cv = tcd.verify_innovative_widget_ui_code(
                pair["chosen"],
                pair["framework"],
                expected_edition=pair["edition"],
                expected_pattern=pair["innovative_ui_pattern"],
            )
            rv = tcd.verify_innovative_widget_ui_code(
                pair["rejected"],
                pair["framework"],
                expected_edition=pair["edition"],
                expected_pattern=pair["innovative_ui_pattern"],
            )
            self.assertTrue(cv["valid"])
            self.assertFalse(rv["valid"])
            self.assertIn("subscription_paywall_nagware", pair["rejection_reasons"])
            self.assertIn("bloated_multi_layer_dashboard_clutter", pair["rejection_reasons"])
            self.assertGreaterEqual(len(pair["rejection_reasons"]), 5)

    def test_25_track3_dpo_strict_positive_conformance_margins(self) -> None:
        for pair in self.dpo_rows:
            self.assertEqual(pair["chosen_conformance_score"], 100.0)
            self.assertLess(pair["rejected_conformance_score"], 35.0)
            self.assertGreater(pair["score_margin"], 65.0)

    def test_26_sealed_48_benchmark_16_apps_x_3_distinct_prefix_and_12_dgs(self) -> None:
        self.assertEqual(len(self.bench_rows), 48)
        for r in self.bench_rows:
            self.assertTrue(r["user_text"].startswith(f"Top-chart widget bench #{r['bench_index']:02d}:"))
        b_res = tcd.validate_sealed_top_charts_bench_48(
            bench_path=self.bench_path,
            out_dir=self.out_dir,
        )
        self.assertEqual(b_res["status"], "PASS")
        self.assertEqual(b_res["device_groups_covered"], 12)
        self.assertEqual(set(b_res["languages"]), set(tcd.LANGUAGES_6))
        for slug in REQUIRED_16_APP_SLUGS:
            self.assertEqual(b_res["per_app_counts"][slug], 3)

    def test_27_zero_exact_and_zero_jaccard_070_leakage_across_all_suites(self) -> None:
        lk = self.val_summary["leakage_audit"]
        self.assertEqual(lk["exact_leaks"], 0)
        self.assertEqual(lk["fuzzy_leaks_ge_070"], 0)
        self.assertGreaterEqual(lk["sealed_benchmarks_checked_count"], 32)
        b48 = self.val_summary["bench_48_validation"]
        self.assertEqual(b48["exact_leaks"], 0)
        self.assertEqual(b48["fuzzy_leaks"], 0)
        self.assertLess(b48["max_internal_jaccard"], 0.70)

    def test_28_zero_pii_or_plaintext_api_keys_across_all_1368_rows(self) -> None:
        for coll in (self.r_train, self.r_valid, self.t2_rows, self.dpo_rows, self.bench_rows):
            for rec in coll:
                raw_json = json.dumps(rec, ensure_ascii=False)
                self.assertEqual(tcd.detect_pii_or_secrets(raw_json), [])

    def test_29_pure_stdlib_png_scorecard_rendering_and_crc_validation(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            png_path = Path(td) / "top_charts_innovative_ui_scorecard.png"
            meta = tcd.render_top_charts_scorecard_png(self.val_summary, png_path)
            self.assertTrue(png_path.is_file())
            w, h = tcd.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))
            self.assertGreater(meta["size_bytes"], 10_000)

    def test_30_deterministic_reproducible_seed_build_in_tempdir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp_root = Path(td)
            out_a = tmp_root / "ds_a"
            out_b = tmp_root / "ds_b"
            b_a = tmp_root / "bench_a.jsonl"
            b_b = tmp_root / "bench_b.jsonl"
            tcd.build_top_charts_and_innovative_ui_dataset(
                out_dir=out_a,
                bench_path=b_a,
                seed=20261216,
                artifact_dir=None,
            )
            tcd.build_top_charts_and_innovative_ui_dataset(
                out_dir=out_b,
                bench_path=b_b,
                seed=20261216,
                artifact_dir=None,
            )
            for fn in (
                "train_mlx.jsonl",
                "valid_mlx.jsonl",
                "tier2_innovative_widget_apps_sft.jsonl",
                "dpo_pairs.jsonl",
            ):
                self.assertEqual(tcd.sha256_file(out_a / fn), tcd.sha256_file(out_b / fn))
            self.assertEqual(tcd.sha256_file(b_a), tcd.sha256_file(b_b))


if __name__ == "__main__":
    unittest.main()
