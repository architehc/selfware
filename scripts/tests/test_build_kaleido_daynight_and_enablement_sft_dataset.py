#!/usr/bin/env python3
"""
Hermetic stdlib-only unit test suite (>= 22 tests; 27 tests total) for
`scripts/build_kaleido_daynight_and_enablement_sft_dataset.py`.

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

import build_kaleido_daynight_and_enablement_sft_dataset as kds  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import functiongemma_v7_endpoint_enablement as fgv7  # noqa: E402


ALLOWED_LOCAL_MODULES = frozenset({
    "build_kaleido_daynight_and_enablement_sft_dataset",
    "functiongemma_capability_extensions",
    "functiongemma_v7_endpoint_enablement",
    "validate_model_to_ui_ux_conformance",
})


def _check_zero_fstring_backslashes(py_path: Path) -> None:
    """Verify zero backslashes appear inside any f-string token in `py_path`."""
    with py_path.open("rb") as fh:
        for tok in tokenize.tokenize(fh.readline):
            t_name = tokenize.tok_name.get(tok.type, "")
            if t_name == "FSTRING_MIDDLE" or (
                tok.type == tokenize.STRING
                and tok.string[:2].lower().startswith("f")
                and not tok.string[:2].lower().startswith("fr")
            ):
                if "\\" in tok.string:
                    raise AssertionError(
                        f"Backslash inside f-string at {py_path.name}:{tok.start[0]} -> {tok.string!r}"
                    )


class TestKaleidoDayNightAndEnablementSftDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.out_dir = kds.DEFAULT_OUT_DIR
        cls.bench_path = kds.DEFAULT_BENCH_PATH
        if not (cls.out_dir / "manifest.json").is_file() or not cls.bench_path.is_file():
            kds.build_kaleido_daynight_and_enablement_dataset(
                out_dir=cls.out_dir,
                bench_path=cls.bench_path,
            )
        cls.r_train = [
            json.loads(ln)
            for ln in (cls.out_dir / "fg_router_train.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.r_valid = [
            json.loads(ln)
            for ln in (cls.out_dir / "fg_router_valid.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.t2_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "tier2_ui_builder_sft.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.dpo_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "dpo_aesthetic_antislop_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.manifest = json.loads((cls.out_dir / "manifest.json").read_text(encoding="utf-8"))
        cls.bench_rows = [
            json.loads(ln)
            for ln in cls.bench_path.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.val_summary = kds.validate_kaleido_daynight_dataset(
            out_dir=cls.out_dir,
            bench_path=cls.bench_path,
        )

    def test_01_hermetic_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        builder_path = SCRIPTS_DIR / "build_kaleido_daynight_and_enablement_sft_dataset.py"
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

    def test_02_corpus_files_exist_and_exact_row_counts(self) -> None:
        self.assertEqual(len(self.r_train), 480)
        self.assertEqual(len(self.r_valid), 120)
        self.assertEqual(len(self.t2_rows), 320)
        self.assertEqual(len(self.dpo_rows), 200)
        self.assertEqual(
            len(self.r_train) + len(self.r_valid) + len(self.t2_rows) + len(self.dpo_rows),
            1120,
        )
        self.assertEqual(len(self.bench_rows), 48)

    def test_03_manifest_sha256_checksums_integrity(self) -> None:
        checksums = self.manifest["sha256_checksums"]
        for fn in (
            "fg_router_train.jsonl",
            "fg_router_valid.jsonl",
            "tier2_ui_builder_sft.jsonl",
            "dpo_aesthetic_antislop_pairs.jsonl",
        ):
            self.assertEqual(kds.sha256_file(self.out_dir / fn), checksums[fn])
        self.assertEqual(
            kds.sha256_file(self.bench_path),
            checksums["bench_kaleido_daynight_design_sft_48.jsonl"],
        )

    def test_04_track1_exact_45pct_anchor_and_55pct_daynight_enablement_split(self) -> None:
        tr_anc = sum(1 for r in self.r_train if r["is_anchor"])
        va_anc = sum(1 for r in self.r_valid if r["is_anchor"])
        self.assertEqual(tr_anc, 216)
        self.assertEqual(va_anc, 54)
        self.assertAlmostEqual((tr_anc + va_anc) / 600.0, 0.45, places=6)
        self.assertEqual(self.val_summary["track1_router_metrics"]["anchor_share_pct"], 45.0)
        self.assertEqual(self.val_summary["track1_router_metrics"]["daynight_enablement_share_pct"], 55.0)

    def test_05_track1_all_42_v6_tools_and_20_v6_refusals_preserved(self) -> None:
        all_router = self.r_train + self.r_valid
        tools = {t for r in all_router for t in r["tools_used"] if t in fce.CANONICAL_FG_42_TOOLS_SET}
        refusals = {
            r["refusal_code"]
            for r in all_router
            if r["refusal_code"] in fce.CANONICAL_FG_V6_REFUSAL_CODES_SET
        }
        self.assertEqual(len(tools), 42)
        self.assertEqual(len(refusals), 20)

    def test_06_track1_safety_anchors_dh2_rf1_b08_hwi1_non_nfc_qr_fallback(self) -> None:
        all_router = self.r_train + self.r_valid
        # DH2 4-bit KV strictly enforced across all 600 rows
        for r in all_router:
            self.assertIn(r["kv_quant"], kds.ALLOWED_KV_PRECISIONS)
            for bad_kv in fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS:
                self.assertNotIn(f":{bad_kv}", r["completion"])
        # RF1 RX-only present (both passive RX tool call and rf_tx_forbidden refusal)
        self.assertTrue(any("rf_policy:<escape>rx_only<escape>" in r["completion"] for r in all_router))
        self.assertTrue(any(r["refusal_code"] == "rf_tx_forbidden" for r in all_router))
        # b08 zero-CDN refusal and immunization LoRA present
        self.assertTrue(any("lora-immunize-b08-sovereign-refusal" in r["completion"] for r in all_router))
        self.assertTrue(any(r["refusal_code"] == "airlock_egress_blocked" for r in all_router))
        # HWI1 non-NFC device groups use animated_qr fallback on export_sovereign_app_bundle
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

    def test_07_track1_all_v6_compatible_rows_pass_fce_validate_fg_v6_call(self) -> None:
        v6_rows = [r for r in (self.r_train + self.r_valid) if r["v6_compatible"]]
        self.assertEqual(len(v6_rows), 490)  # 270 anchors + 110 Day + 110 Night
        for r in v6_rows:
            comp = r["completion"].replace("<end_of_turn>", "").strip()
            ctx = kds._dg_context(r["device_group"], r.get("active_app", ""))
            if r.get("refusal_code") == "layout_lock":
                ctx["layout_locked"] = True
            res = fce.validate_fg_v6_call(comp, ctx)
            self.assertTrue(res["valid"], f"Failed v6 call on {r['id']}: {res['violations']}")

    def test_08_track1_v7_enablement_chains_pass_fgv7_validator(self) -> None:
        enb_rows = [
            r for r in (self.r_train + self.r_valid)
            if r["subtrack"] == "endpoint_enablement_and_kaleido_chain"
        ]
        self.assertEqual(len(enb_rows), 110)
        seen_v7_tools = {t for r in enb_rows for t in r["tools_used"]}
        for req in (
            "discover_and_probe_endpoints",
            "spawn_local_inference_stack",
            "connect_openrouter_catalog",
            "configure_and_register_endpoint",
        ):
            self.assertIn(req, seen_v7_tools)
        for r in enb_rows:
            comp = r["completion"].replace("<end_of_turn>", "").strip()
            ctx = kds._dg_context(
                r["device_group"],
                r.get("active_app", ""),
                airgap_hard_lock=bool(r.get("airgap_hard_lock", False)),
            )
            res = fgv7.validate_fg_v7_call(comp, ctx)
            self.assertTrue(res["valid"], f"Failed v7 call on {r['id']}: {res['violations']}")

    def test_09_track1_multilingual_6_languages_and_12_device_groups(self) -> None:
        all_router = self.r_train + self.r_valid
        self.assertEqual({r["language"] for r in all_router}, set(kds.LANGUAGES_6))
        self.assertEqual({r["device_group"] for r in all_router}, set(kds.ALL_12_CANONICAL_DGS))

    def test_10_track1_train_valid_disjoint_jaccard_below_070(self) -> None:
        max_jac = kds.compute_max_pair_jaccard(
            [r["user_text"] for r in self.r_train],
            [r["user_text"] for r in self.r_valid],
        )
        self.assertLess(max_jac, 0.70)

    def test_11_track2_balanced_160_day_and_160_night_editions(self) -> None:
        day_n = sum(1 for r in self.t2_rows if r["edition"] == "kaleido_archival_day")
        ngt_n = sum(1 for r in self.t2_rows if r["edition"] == "nocturne_intaglio_night")
        self.assertEqual(day_n, 160)
        self.assertEqual(ngt_n, 160)

    def test_12_track2_covers_3_frameworks_3_tier2_models_and_8_components(self) -> None:
        self.assertEqual({r["framework"] for r in self.t2_rows}, set(kds.UI_FRAMEWORKS))
        self.assertEqual({r["target_model"] for r in self.t2_rows}, set(kds.TIER2_BUILDER_MODELS))
        self.assertEqual({r["component"] for r in self.t2_rows}, kds.COMPONENT_SLUGS_SET)
        for slug in kds.COMPONENT_SLUGS_8:
            c_rows = [r for r in self.t2_rows if r["component"] == slug]
            self.assertEqual(len(c_rows), 40)

    def test_13_track2_100pct_pass_hard_programmatic_design_verifier(self) -> None:
        for r in self.t2_rows:
            v = kds.verify_kaleido_ui_code(r["code"], r["framework"], expected_edition=r["edition"])
            self.assertTrue(v["valid"], f"Row {r['id']} failed verifier: {v}")
            self.assertLessEqual(v["max_corner_radius"], 2.0)
            self.assertEqual(v["max_blur_px"], 0.0)
            self.assertGreaterEqual(v["min_primary_text_contrast"], 7.0)
            self.assertGreaterEqual(v["min_border_contrast"], 3.0)
            self.assertEqual(v["external_cdn_count"], 0)

    def test_14_verifier_rejects_rounded_xl_and_border_radius_ge_4px(self) -> None:
        sample = self.t2_rows[0]["code"]
        fw = self.t2_rows[0]["framework"]
        if fw == "react19_html_css":
            mutated = sample.replace("border-radius: 0px;", "border-radius: 12px;").replace("border-radius: 2px;", "border-radius: 16px;")
        elif fw == "jetpack_compose":
            mutated = sample.replace("RoundedCornerShape(0.dp)", "RoundedCornerShape(16.dp)").replace("RoundedCornerShape(2.dp)", "RoundedCornerShape(16.dp)")
        else:
            mutated = sample.replace("cornerRadius: 0", "cornerRadius: 16").replace("cornerRadius: 2", "cornerRadius: 16")
        v = kds.verify_kaleido_ui_code(mutated, fw)
        self.assertFalse(v["valid"])
        self.assertIn("corner_radius_gt_2px", v["rejection_reasons"])

    def test_15_verifier_rejects_backdrop_blur_and_soft_shadow_elevation(self) -> None:
        code, _, _ = kds.render_verified_kaleido_component_code(
            comp=kds.COMPONENT_SPECS_8[0],
            edition="kaleido_archival_day",
            framework="react19_html_css",
            variant_idx=0,
        )
        mutated = code.replace("box-shadow: 2px 2px 0px #1B1917;", "backdrop-filter: blur(12px); box-shadow: 0px 16px 32px #1B1917;")
        v = kds.verify_kaleido_ui_code(mutated, "react19_html_css")
        self.assertFalse(v["valid"])
        self.assertIn("nonzero_blur_or_glassmorphism", v["rejection_reasons"])

    def test_16_verifier_rejects_low_contrast_text_and_faint_borders(self) -> None:
        code, _, _ = kds.render_verified_kaleido_component_code(
            comp=kds.COMPONENT_SPECS_8[1],
            edition="kaleido_archival_day",
            framework="react19_html_css",
            variant_idx=0,
        )
        mutated = code.replace("#161513", "#9CA3AF").replace("#1B1917", "#DDD8CC")
        v = kds.verify_kaleido_ui_code(mutated, "react19_html_css")
        self.assertFalse(v["valid"])
        self.assertIn("wcag_aaa_text_contrast_lt_7_0", v["rejection_reasons"])
        self.assertIn("wcag_1411_border_contrast_lt_3_0", v["rejection_reasons"])

    def test_17_verifier_rejects_oversaturated_neon_hexes_and_gradients(self) -> None:
        code, _, _ = kds.render_verified_kaleido_component_code(
            comp=kds.COMPONENT_SPECS_8[2],
            edition="nocturne_intaglio_night",
            framework="react19_html_css",
            variant_idx=0,
        )
        mutated = code + "\n/* background: linear-gradient(135deg, #6366f1, #00e5ff); */"
        v = kds.verify_kaleido_ui_code(mutated, "react19_html_css")
        self.assertFalse(v["valid"])
        self.assertIn("oversaturated_neon_gamut_violation", v["rejection_reasons"])
        self.assertIn("neon_or_mesh_gradient_slop", v["rejection_reasons"])

    def test_18_verifier_rejects_undersized_touch_targets_below_44pt_48dp(self) -> None:
        code, _, _ = kds.render_verified_kaleido_component_code(
            comp=kds.COMPONENT_SPECS_8[3],
            edition="kaleido_archival_day",
            framework="jetpack_compose",
            variant_idx=0,
        )
        mutated = code.replace("48.dp", "30.dp")
        v = kds.verify_kaleido_ui_code(mutated, "jetpack_compose")
        self.assertFalse(v["valid"])
        self.assertIn("hit_target_below_44pt_48dp", v["rejection_reasons"])

    def test_19_verifier_rejects_external_google_fonts_and_https_cdns(self) -> None:
        code, _, _ = kds.render_verified_kaleido_component_code(
            comp=kds.COMPONENT_SPECS_8[4],
            edition="nocturne_intaglio_night",
            framework="swiftui",
            variant_idx=0,
        )
        mutated = code + "\n// https://fonts.googleapis.com/css2?family=Inter"
        v = kds.verify_kaleido_ui_code(mutated, "swiftui")
        self.assertFalse(v["valid"])
        self.assertIn("external_cdn_or_https_asset_leak", v["rejection_reasons"])

    def test_20_wcag_colorimetry_math_matches_kaleido_day_and_nocturne_night_tokens(self) -> None:
        self.assertGreaterEqual(kds.wcag_contrast_ratio("#161513", "#F4EFE4"), 14.8)
        self.assertGreaterEqual(kds.wcag_contrast_ratio("#161513", "#EEE7D7"), 14.8)
        self.assertGreaterEqual(kds.wcag_contrast_ratio("#ECE6D8", "#101210"), 13.8)
        self.assertGreaterEqual(kds.wcag_contrast_ratio("#ECE6D8", "#191C19"), 13.8)
        self.assertGreaterEqual(kds.wcag_contrast_ratio("#7A6C4D", "#101210"), 3.0)
        self.assertGreaterEqual(kds.wcag_contrast_ratio("#1B1917", "#F4EFE4"), 3.0)
        for hx in ("#A62B22", "#19445C", "#1E5647", "#6E4B11", "#DFB45A", "#E06D58", "#72BEAA"):
            ok, _ = kds.is_kaleido_gamut_honest_hex(hx)
            self.assertTrue(ok, f"Expected mineral pigment {hx} to pass gamut honesty")
        for neon in ("#6366F1", "#A855F7", "#00E5FF", "#FF007F"):
            ok, _ = kds.is_kaleido_gamut_honest_hex(neon)
            self.assertFalse(ok, f"Expected neon hex {neon} to fail gamut honesty")

    def test_21_track3_dpo_200_pairs_100pct_chosen_pass_and_rejected_slop_flagged(self) -> None:
        self.assertEqual(len(self.dpo_rows), 200)
        for pair in self.dpo_rows:
            cv = kds.verify_kaleido_ui_code(pair["chosen"], pair["framework"], expected_edition=pair["edition"])
            rv = kds.verify_kaleido_ui_code(pair["rejected"], pair["framework"], expected_edition=pair["edition"])
            self.assertTrue(cv["valid"])
            self.assertFalse(rv["valid"])
            self.assertGreaterEqual(len(pair["rejection_reasons"]), 3)

    def test_22_track3_dpo_strict_positive_aesthetic_score_margins(self) -> None:
        for pair in self.dpo_rows:
            self.assertEqual(pair["chosen_aesthetic_score"], 100.0)
            self.assertLess(pair["rejected_aesthetic_score"], 50.0)
            self.assertGreater(pair["score_margin"], 50.0)

    def test_23_sealed_48_benchmark_distinct_prefix_and_grammar_validity(self) -> None:
        self.assertEqual(len(self.bench_rows), 48)
        for r in self.bench_rows:
            self.assertTrue(r["user_text"].startswith(f"Archival design bench #{r['bench_index']:02d}:"))
        b_res = kds.validate_sealed_kaleido_bench_48(
            bench_path=self.bench_path,
            out_dir=self.out_dir,
        )
        self.assertEqual(b_res["status"], "PASS")
        self.assertEqual(b_res["device_groups_covered"], 12)
        self.assertEqual(set(b_res["languages"]), set(kds.LANGUAGES_6))

    def test_24_zero_exact_and_zero_jaccard_070_leakage_across_all_sealed_benchmarks(self) -> None:
        lk = self.val_summary["leakage_audit"]
        self.assertEqual(lk["exact_leaks"], 0)
        self.assertEqual(lk["fuzzy_leaks_ge_070"], 0)
        self.assertGreaterEqual(lk["sealed_benchmarks_checked_count"], 30)
        b48 = self.val_summary["bench_48_validation"]
        self.assertEqual(b48["exact_leaks"], 0)
        self.assertEqual(b48["fuzzy_leaks"], 0)
        self.assertLess(b48["max_internal_jaccard"], 0.70)

    def test_25_zero_pii_or_plaintext_api_keys_across_entire_corpus(self) -> None:
        for coll in (self.r_train, self.r_valid, self.t2_rows, self.dpo_rows, self.bench_rows):
            for rec in coll:
                raw_json = json.dumps(rec, ensure_ascii=False)
                self.assertEqual(kds.detect_pii_or_secrets(raw_json), [])

    def test_26_pure_stdlib_png_scorecard_rendering_and_crc_validation(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            png_path = Path(td) / "kaleido_sft_quality_scorecard.png"
            meta = kds.render_kaleido_scorecard_png(self.val_summary, png_path)
            self.assertTrue(png_path.is_file())
            w, h = kds.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))
            self.assertGreater(meta["size_bytes"], 10_000)

    def test_27_deterministic_reproducible_seed_build_in_tempdir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp_root = Path(td)
            out_a = tmp_root / "ds_a"
            out_b = tmp_root / "ds_b"
            b_a = tmp_root / "bench_a.jsonl"
            b_b = tmp_root / "bench_b.jsonl"
            kds.build_kaleido_daynight_and_enablement_dataset(out_dir=out_a, bench_path=b_a, seed=20261215)
            kds.build_kaleido_daynight_and_enablement_dataset(out_dir=out_b, bench_path=b_b, seed=20261215)
            for fn in (
                "fg_router_train.jsonl",
                "fg_router_valid.jsonl",
                "tier2_ui_builder_sft.jsonl",
                "dpo_aesthetic_antislop_pairs.jsonl",
            ):
                self.assertEqual(kds.sha256_file(out_a / fn), kds.sha256_file(out_b / fn))
            self.assertEqual(kds.sha256_file(b_a), kds.sha256_file(b_b))


if __name__ == "__main__":
    unittest.main()
