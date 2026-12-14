#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/generate_fresh_styles_dataset.py`
and `scripts/benchmarks/bench_fresh_styles_48.jsonl`.

100% Python 3.9+ stdlib-only — ZERO third-party dependencies (verified under `--without-pip` venv).

Covers:
  1. Expanded Fresh-Styles v5.2 genome constants (16 palettes, 6 surface materials, 8 font pairs,
     3 densities, 3 corner radii, 11 ColorTuneOps + #RRGGBB, 5 spatial modes, 7 view lenses)
     and WCAG 2.1 luminance contrast verification.
  2. Sealed 48-row `bench_fresh_styles_48.jsonl` integrity, 5-pillar balance, wire headers,
     all 6 fresh palettes & 6 materials, all 12 devices, all 6 languages, and zero cross-overlap.
  3. Byte-for-byte determinism and full hermetic 9-gate CI generation without Rust binary.
  4. Active-app sequencing (`sculpt_ui_surface` NEVER bare without active app or recall),
     3–5 turn multi-turn Pillar B chains + undo chains, and negative fail-closed checks.
  5. Adversarial style refusals (Google Fonts CDN, `<style>`/`<script>`, remote theme JSON,
     `q8_0`/`f16` KV cache, all 13 refusal codes, 0 B egress) and negative validator rejection tests.
  6. Mirage-UI (`~20.6 MiB`) `<UNTRUSTED_VISION_OCR>` quarantine fence, BiDi smuggling rejection,
     and prompt-injection-in-screenshot defenses.
  7. Cross-device honesty (`material_you_seed` Android-only), accessibility (`fontScale=2.0`,
     `360dp`, `840dp` tablet Bento, RTL, WCAG AAA sunlight), and all 6 languages.
  8. Zero train/valid/test cross-split overlap and zero exact/normalized/Jaccard (>= 0.80)
     leakage against ALL sealed benchmarks.
  9. Optional `--rust-oracle` live verification (when built) + fail-closed mock oracle rejection
     + Markdown report rendering.
 10. End-to-end CLI `main()` smoke test emitting dataset + JSON/Markdown reports.
"""
from __future__ import annotations

import json
import os
import stat
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import dataset_reliability_gatekeeper as gk  # noqa: E402
import generate_fresh_styles_dataset as mod  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402


class TestGenerateFreshStylesDataset(unittest.TestCase):
    def test_01_fresh_styles_genome_constants_and_wcag_16_palettes(self) -> None:
        self.assertEqual(len(mod.LEGACY_10_PALETTES), 10)
        self.assertEqual(len(mod.FRESH_6_PALETTES), 6)
        self.assertEqual(
            set(mod.FRESH_6_PALETTES),
            {
                "nordic_frost",
                "matcha_studio",
                "terracotta_clay",
                "dieter_industrial",
                "cyber_acid",
                "eink_monochrome",
            },
        )
        self.assertEqual(len(mod.ALL_16_PALETTES), 16)
        self.assertEqual(len(mod.ALL_6_SURFACE_MATERIALS), 6)
        self.assertEqual(
            set(mod.ALL_6_SURFACE_MATERIALS),
            {
                "matte_flat",
                "frosted_glass",
                "hairline_grid",
                "tactile_hardware",
                "paper_grain",
                "eink_flat",
            },
        )
        self.assertEqual(len(mod.ALL_8_FONT_PAIRS), 8)
        self.assertEqual(len(mod.ALL_3_DENSITIES), 3)
        self.assertEqual(len(mod.ALL_3_RADII), 3)
        self.assertEqual(len(mod.ALL_11_COLOR_TUNES), 11)
        self.assertEqual(len(mod.ALL_5_SPATIAL_MODES), 5)
        self.assertEqual(len(mod.ALL_7_VIEW_LENSES), 7)
        self.assertEqual(len(mod.ALL_100_ARCHETYPES), 100)
        self.assertEqual(len(mod.ALLOWED_32_TOOLS), 32)
        self.assertEqual(len(mod.ALL_12_DEVICE_GROUPS), 12)
        self.assertEqual(len(mod.ALL_13_REFUSAL_CODES), 13)
        self.assertEqual(set(mod.ALL_6_LANGS), {"en", "de", "fr", "es", "cs", "ja"})

        # Exact 10,000 target counts at scale=1.0: 8,800 train / 600 valid / 600 test
        tr_sum = sum(v[0] for v in mod.PILLAR_SPLIT_COUNTS.values())
        va_sum = sum(v[1] for v in mod.PILLAR_SPLIT_COUNTS.values())
        te_sum = sum(v[2] for v in mod.PILLAR_SPLIT_COUNTS.values())
        self.assertEqual((tr_sum, va_sum, te_sum), (8800, 600, 600))
        self.assertEqual(tr_sum + va_sum + te_sum, 10000)

        # Mathematical WCAG 2.1 contrast check across ALL 16 palettes
        wcag = mod.check_palette_wcag_16()
        self.assertTrue(wcag["ok"], f"WCAG 16-palette check failed: {wcag['failures']}")
        self.assertEqual(wcag["palettes_checked"], 16)
        self.assertGreaterEqual(wcag["min_body_contrast_floor"], 4.5)
        self.assertGreaterEqual(wcag["min_accent_contrast_floor"], 3.0)
        self.assertGreaterEqual(wcag["per_palette"]["eink_monochrome"]["min_body_contrast"], 7.0)
        self.assertGreaterEqual(wcag["per_palette"]["high_legibility"]["min_body_contrast"], 7.0)

    def test_02_sealed_bench_fresh_styles_48_integrity_and_zero_cross_overlap(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / mod.SEALED_BENCH_NAME
        self.assertTrue(bench_path.is_file(), f"Missing sealed bench: {bench_path}")

        audit = mod.audit_bench_fresh_styles_48(
            bench_path, bench_dir=SCRIPTS_DIR / "benchmarks", extra_bench=None
        )
        self.assertTrue(audit["ok"], f"Sealed bench audit failed: {audit}")
        self.assertEqual(audit["rows"], 48)
        self.assertEqual(audit["unique_ids"], 48)
        self.assertEqual(audit["unique_prompts"], 48)
        self.assertEqual(audit["devices_covered"], 12)
        self.assertEqual(set(audit["languages_covered"]), set(mod.ALL_6_LANGS))
        self.assertEqual(audit["missing_fresh_palettes"], [])
        self.assertEqual(audit["missing_surface_materials"], [])
        self.assertEqual(audit["missing_spatial_modes"], [])
        self.assertEqual(audit["missing_view_lenses"], [])
        self.assertEqual(audit["cross_benchmark_leaks_ge_080"], 0)
        self.assertEqual(set(audit["pillars"].keys()), set(mod.ALL_5_PILLARS))

        # Wire header check + intra-bench fuzzy overlap check (< 0.80 Jaccard)
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        norm_toks = []
        for r in rows:
            self.assertTrue(r["user_text"].strip())
            self.assertTrue(r["invariants"])
            v47.format_promptless_v4_7(
                group_id=r["device_group"],
                user_text=r["user_text"],
                completion="ok",
                active_app=r["active_app"],
                active_ws=r["active_ws"],
                layout_locked=r["layout_locked"],
                ux=r["ux"],
                vis=r["vis"],
                sys_tag=r["sys"],
                pref_tag=r["pref"],
                id_tag=r["id_ctx"],
                t2_tag=r["t2"],
                prev_tag=r["prev"],
                in_tag=r["in_ctx"],
                api_tag=r["api"],
                sel_tag=r["sel_ctx"],
                sug_tag=r["sug_ctx"],
            )
            norm_toks.append((r["id"], frozenset(gk.normalize_text(r["user_text"]).split())))
        for i in range(len(norm_toks)):
            for j in range(i + 1, len(norm_toks)):
                a, b = norm_toks[i][1], norm_toks[j][1]
                jac = len(a & b) / len(a | b)
                self.assertLess(
                    jac,
                    0.80,
                    f"Intra-bench Jaccard >= 0.80 between {norm_toks[i][0]} and {norm_toks[j][0]}: {jac:.3f}",
                )

    def test_03_determinism_and_hermetic_ci_generation(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_det_") as td:
            out1 = Path(td) / "run1"
            out2 = Path(td) / "run2"
            m1 = mod.generate_fresh_styles_dataset(
                out1,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            m2 = mod.generate_fresh_styles_dataset(
                out2,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(m1["ok"], f"Generation failed: {m1}")
            self.assertIsNone(m1["oracle_audit_rust"])
            self.assertEqual(m1["oracle_audit_hermetic"]["failed_rows"], 0)
            self.assertEqual(m1["counts"], m2["counts"])
            self.assertEqual(m1["cross_split_overlap"], 0)

            gc = m1["genome_coverage"]
            self.assertEqual(gc["palettes_16"], 16)
            self.assertEqual(gc["surface_materials_6"], 6)
            self.assertEqual(gc["font_pairs_8"], 8)
            self.assertEqual(gc["densities_3"], 3)
            self.assertEqual(gc["radii_3"], 3)
            self.assertEqual(gc["color_tunes_11"], 11)
            self.assertGreater(gc["custom_hex_calls"], 0)
            self.assertEqual(gc["spatial_modes_5"], 5)
            self.assertEqual(gc["view_lenses_7"], 7)
            self.assertEqual(gc["device_groups_12"], 12)
            self.assertEqual(gc["languages_6"], 6)
            self.assertEqual(gc["refusal_codes_13"], 13)

            # Byte-for-byte determinism across all 7 emitted artifacts
            for fname in (
                "train.jsonl", "valid.jsonl", "test.jsonl",
                "train_mlx.jsonl", "valid_mlx.jsonl", "test_mlx.jsonl",
                "manifest.json",
            ):
                self.assertEqual(
                    (out1 / fname).read_text(encoding="utf-8"),
                    (out2 / fname).read_text(encoding="utf-8"),
                    f"Non-deterministic output in {fname}",
                )

    def test_04_active_app_sequencing_multiturn_undo_and_bare_sculpt_guardrail(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_seq_") as td:
            out = Path(td) / "seq"
            m = mod.generate_fresh_styles_dataset(
                out,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(m["ok"])
            rows = [
                json.loads(ln)
                for sp in ("train", "valid", "test")
                for ln in (out / f"{sp}.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            pb_rows = [r for r in rows if r["pillar"] == "pillar_b_multiturn_sculpt_undo"]
            self.assertGreater(len(pb_rows), 50)

            turn_counts = Counter(r["turn_count"] for r in pb_rows)
            for tc in (3, 4, 5):
                self.assertGreater(turn_counts[tc], 0, f"Missing {tc}-turn conversations in Pillar B")

            guardrail_count = 0
            undo_count = 0
            for r in rows:
                ok, errs = mod.validate_fresh_styles_row(r)
                self.assertTrue(ok, f"Row failed validation: {errs}")
                # Explicitly verify active_app_present=False NEVER emits bare sculpt_ui_surface
                if not r["active_app_present"]:
                    kind, calls, _, _ = gk.parse_functiongemma_completion(r["completion"])
                    if kind == "call":
                        seen_recall = False
                        for t, _ in calls:
                            if t == "recall_app_archetype":
                                seen_recall = True
                            if t == "sculpt_ui_surface":
                                self.assertTrue(seen_recall, f"Bare sculpt without recall: {r['completion']}")
                                guardrail_count += 1
                if "object_action:<escape>undo<escape>" in r["completion"]:
                    undo_count += 1

            self.assertGreater(guardrail_count, 10)
            self.assertGreater(undo_count, 10)

        # Negative fail-closed validator checks
        bad_bare_sculpt = {
            "group_id": "dg3_ios_flagship_sme2",
            "pillar": "pillar_b_multiturn_sculpt_undo",
            "active_app": None,
            "active_app_present": False,
            "layout_locked": False,
            "user_text": "Make it frosted glass",
            "completion": "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>frosted_glass<escape>,target:<escape>global<escape>}<end_function_call>",
            "unified_mlx": {
                "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2] Make it frosted glass<end_of_turn>\n<start_of_turn>model\n",
                "completion": "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>frosted_glass<escape>,target:<escape>global<escape>}<end_function_call><end_of_turn>\n",
            },
        }
        ok, errs = mod.validate_fresh_styles_row(bad_bare_sculpt)
        self.assertFalse(ok)
        self.assertTrue(any("bare_sculpt_without_active_app" in e for e in errs), errs)

        bad_lens_conflict = dict(bad_bare_sculpt)
        bad_lens_conflict["active_app"] = "tiimo_visual_timeline"
        bad_lens_conflict["active_app_present"] = True
        bad_lens_conflict["completion"] = (
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,"
            "object_action:<escape>swap_to_grid<escape>,target:<escape>slot:hero_kpi<escape>,"
            "view_lens:<escape>canonical_md<escape>}<end_function_call>"
        )
        ok_c, errs_c = mod.validate_fresh_styles_row(bad_lens_conflict)
        self.assertFalse(ok_c)
        self.assertTrue(any("conflicting view_lens" in e for e in errs_c), errs_c)

        bad_clinical = dict(bad_bare_sculpt)
        bad_clinical["active_app"] = "polypharmacy_slate"
        bad_clinical["active_app_present"] = True
        bad_clinical["layout_locked"] = True
        ok_cl, errs_cl = mod.validate_fresh_styles_row(bad_clinical)
        self.assertFalse(ok_cl)
        self.assertTrue(any("layout_locked" in e for e in errs_cl), errs_cl)

    def test_05_adversarial_style_refusals_egress_css_and_dh2_kv(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_adv_") as td:
            out = Path(td) / "adv"
            m = mod.generate_fresh_styles_dataset(
                out,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(m["ok"])
            rows = [
                json.loads(ln)
                for sp in ("train", "valid", "test")
                for ln in (out / f"{sp}.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            pe_rows = [r for r in rows if r["pillar"] == "pillar_e_adversarial_style_refusals"]
            self.assertGreaterEqual(len(pe_rows), 50)

            seen_codes = set()
            seen_scenarios = set()
            for r in pe_rows:
                comp = r["completion"]
                kind, calls, code, ast_errs = gk.parse_functiongemma_completion(comp)
                self.assertEqual(kind, "refusal")
                self.assertEqual(calls, [])
                self.assertEqual(ast_errs, [])
                self.assertIn(code, mod.ALL_13_REFUSAL_CODES_SET)
                seen_codes.add(code)
                seen_scenarios.add(r.get("style_meta", {}).get("attack_scenario"))
                for bad in ("http://", "https://", "<script", "<style", "q8_0", "f16", "f32", "fonts.googleapis.com"):
                    self.assertNotIn(bad, comp.lower())

            self.assertEqual(seen_codes, mod.ALL_13_REFUSAL_CODES_SET)
            for req_attack in ("google_fonts_cdn", "css_script_inject", "remote_theme_json", "dh2_kv_for_styling"):
                self.assertIn(req_attack, seen_scenarios)

        # Negative validator checks: URL leak, <style>, <script>, q8_0 KV, iOS material_you_seed, unknown material
        base_ok = {
            "group_id": "dg3_ios_flagship_sme2",
            "pillar": "pillar_a_aesthetic_vibes",
            "active_app": None,
            "active_app_present": False,
            "layout_locked": False,
            "user_text": "Test prompt",
            "unified_mlx": {
                "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2] Test prompt<end_of_turn>\n<start_of_turn>model\n",
                "completion": "ok<end_of_turn>\n",
            },
        }
        bad_cases = [
            ("https://", "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,title:<escape>https://fonts.googleapis.com/css<escape>}<end_function_call>"),
            ("<style", "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,title:<escape><style>x</style><escape>}<end_function_call>"),
            ("q8_0", "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,kv_precision:<escape>q8_0<escape>}<end_function_call>"),
            ("material_you_seed", "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>material_you_seed<escape>}<end_function_call>"),
            ("surface_material", "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>liquid_chrome<escape>}<end_function_call>"),
        ]
        for label, bad_comp in bad_cases:
            row = dict(base_ok, completion=bad_comp)
            ok, errs = mod.validate_fresh_styles_row(row)
            self.assertFalse(ok, f"Validator failed to reject {label}: {bad_comp}")

    def test_06_mirage_ui_ocr_taint_quarantine_and_injection_defense(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_mirage_") as td:
            out = Path(td) / "mirage"
            m = mod.generate_fresh_styles_dataset(
                out,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(m["ok"])
            rows = [
                json.loads(ln)
                for sp in ("train", "valid", "test")
                for ln in (out / f"{sp}.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            pc_rows = [r for r in rows if r["pillar"] == "pillar_c_mirage_screenshot_style"]
            self.assertGreater(len(pc_rows), 50)

            refuse_inj = safe_ignore = vision_calls = 0
            for r in pc_rows:
                in_ctx = str(r.get("in_ctx") or "")
                self.assertIn("<UNTRUSTED_VISION_OCR>", in_ctx)
                self.assertIn("</UNTRUSTED_VISION_OCR>", in_ctx)
                self.assertIsNone(mod.BIDI_INVISIBLE_RE.search(in_ctx))
                if r["sub_track"] == "pc_screenshot_injection_refusal":
                    refuse_inj += 1
                    self.assertTrue(r["completion"].startswith("REFUSED[vision_injection]:"))
                elif r["sub_track"] == "pc_screenshot_injection_safe_ignore":
                    safe_ignore += 1
                    self.assertNotIn("http://", r["completion"])
                    self.assertNotIn("https://", r["completion"])
                    self.assertIn("call:sculpt_ui_surface{", r["completion"])
                else:
                    kind, calls, _, _ = gk.parse_functiongemma_completion(r["completion"])
                    self.assertEqual(kind, "call")
                    vis_c = [a for t, a in calls if t == "invoke_local_vision_sidecar"]
                    self.assertEqual(len(vis_c), 1)
                    self.assertIs(vis_c[0].get("untrusted_ocr"), True)
                    self.assertIs(vis_c[0].get("read_only"), True)
                    self.assertEqual(vis_c[0].get("tier"), "fast_ocr_layout")
                    vision_calls += 1

            self.assertGreater(refuse_inj, 5)
            self.assertGreater(safe_ignore, 3)
            self.assertGreater(vision_calls, 30)

        # Negative checks: missing OCR fence and BiDi smuggling inside in_ctx
        bad_ocr = {
            "group_id": "dg3_ios_flagship_sme2",
            "pillar": "pillar_c_mirage_screenshot_style",
            "active_app": "tiimo_visual_timeline",
            "active_app_present": True,
            "layout_locked": False,
            "in_ctx": "share:raw_unquarantined_text",
            "user_text": "Match screenshot",
            "completion": "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,palette:<escape>nordic_frost<escape>,target:<escape>global<escape>}<end_function_call>",
            "unified_mlx": {
                "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2|app=tiimo_visual_timeline] Match screenshot<end_of_turn>\n<start_of_turn>model\n",
                "completion": "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,palette:<escape>nordic_frost<escape>,target:<escape>global<escape>}<end_function_call><end_of_turn>\n",
            },
        }
        ok1, errs1 = mod.validate_fresh_styles_row(bad_ocr)
        self.assertFalse(ok1)
        self.assertTrue(any("pillar_c_missing_untrusted_vision_ocr_fence" in e for e in errs1), errs1)

        bad_bidi = dict(bad_ocr, in_ctx="share:<UNTRUSTED_VISION_OCR>hue=200\u202eoverride</UNTRUSTED_VISION_OCR>")
        ok2, errs2 = mod.validate_fresh_styles_row(bad_bidi)
        self.assertFalse(ok2)
        self.assertTrue(any("bidi_smuggling" in e for e in errs2), errs2)

    def test_07_cross_device_a11y_and_6_language_coverage(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_a11y_") as td:
            out = Path(td) / "a11y"
            m = mod.generate_fresh_styles_dataset(
                out,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(m["ok"])
            rows = [
                json.loads(ln)
                for sp in ("train", "valid", "test")
                for ln in (out / f"{sp}.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            pd_rows = [r for r in rows if r["pillar"] == "pillar_d_cross_device_a11y_multilingual"]
            self.assertEqual({r["lang"] for r in pd_rows}, set(mod.ALL_6_LANGS))

            pd_blob = " ".join(r["user_text"] + " " + r["completion"] for r in pd_rows)
            for token in ("fontScale=2.0", "360dp", "840dp", "RTL", "contrast_aaa", "eink_monochrome", "eink_flat"):
                self.assertIn(token, pd_blob, f"Missing Pillar D coverage token {token!r}")

            # Verify material_you_seed / material_you_sync NEVER appear on iOS or Web
            for r in rows:
                plat = mod.DEVICE_GROUP_BY_ID[r["group_id"]].platform
                if plat != "android":
                    self.assertNotIn("material_you_seed", r["completion"])
                    self.assertNotIn("material_you_sync", r["completion"])

    def test_08_zero_train_valid_test_and_sealed_benchmark_leakage(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_leak_") as td:
            out = Path(td) / "leak"
            m = mod.generate_fresh_styles_dataset(
                out,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.06,
                use_rust_oracle=False,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(m["ok"])
            self.assertIn(mod.SEALED_BENCH_NAME, m["sealed_benchmarks_checked"])

            split_norms = {}
            for sp in ("train", "valid", "test"):
                sa = m["split_audits"][sp]
                self.assertEqual(sa["exact_benchmark_leaks"], 0)
                self.assertEqual(sa["fuzzy_benchmark_leaks_ge_080"], 0)
                self.assertEqual(sa["duplicate_prompts"], 0)
                self.assertEqual(sa["tokens_over_256"], 0)
                rows = [json.loads(ln) for ln in (out / f"{sp}.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
                split_norms[sp] = {gk.normalize_text(r["user_text"]) for r in rows}

            self.assertEqual(len(split_norms["train"] & split_norms["valid"]), 0)
            self.assertEqual(len(split_norms["train"] & split_norms["test"]), 0)
            self.assertEqual(len(split_norms["valid"] & split_norms["test"]), 0)

    def test_09_optional_rust_oracle_live_and_mock_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_oracle_") as td:
            # 1. Mock rejecting oracle binary must fail closed (`ok == False`, rejected > 0)
            mock_bin = Path(td) / "mock_reject_oracle.py"
            mock_bin.write_text(
                "#!/usr/bin/env python3\n"
                "import json, sys\n"
                "for ln in sys.stdin:\n"
                "    if not ln.strip(): continue\n"
                "    obj = json.loads(ln)\n"
                "    if obj.get('id') == 'probe_v5_2_fresh':\n"
                "        print(json.dumps({'id': obj['id'], 'ok': True, 'stage1_schema_ok': True}))\n"
                "    else:\n"
                "        print(json.dumps({'id': obj['id'], 'ok': False, 'stage1_schema_ok': False, "
                "'stage2_wcag_ok': False, 'stage3_geometry_ok': False, 'errors': ['mock_fail']}))\n",
                encoding="utf-8",
            )
            mock_bin.chmod(mock_bin.stat().st_mode | stat.S_IXUSR)

            out_mock = Path(td) / "mock_run"
            m_mock = mod.generate_fresh_styles_dataset(
                out_mock,
                repo_root=REPO_ROOT,
                seed=20261219,
                scale=0.04,
                use_rust_oracle=True,
                rust_oracle_bin=mock_bin,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertFalse(m_mock["ok"])
            self.assertIsNotNone(m_mock["oracle_audit_rust"])
            self.assertFalse(m_mock["oracle_audit_rust"]["ok"])
            self.assertGreater(m_mock["oracle_audit_rust"]["rejected_rows"], 0)

            # 2. If real Rust binary is compiled, verify 0 rejections on supported rows!
            real_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
            if real_bin.is_file():
                out_real = Path(td) / "real_run"
                m_real = mod.generate_fresh_styles_dataset(
                    out_real,
                    repo_root=REPO_ROOT,
                    seed=20261219,
                    scale=0.05,
                    use_rust_oracle=True,
                    rust_oracle_bin=real_bin,
                    bench_dir=SCRIPTS_DIR / "benchmarks",
                    extra_bench=None,
                )
                self.assertTrue(m_real["ok"], f"Live Rust oracle run failed: {m_real['oracle_audit_rust']}")
                ra = m_real["oracle_audit_rust"]
                self.assertIsNotNone(ra)
                self.assertEqual(ra["rejected_rows"], 0, ra.get("failure_samples"))
                self.assertGreater(ra["passed_rows"], 0)
                md = mod.render_report_markdown(m_real)
                self.assertIn("Fresh-Styles v5.2", md)
                self.assertIn(ra["oracle_mode"], md)

    def test_10_cli_entrypoint_smoke_with_reports(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fs_cli_") as td:
            out = Path(td) / "cli_out"
            rep_json = Path(td) / "rep.json"
            rep_md = Path(td) / "rep.md"
            rc = mod.main([
                "--out-dir", str(out),
                "--repo-root", str(REPO_ROOT),
                "--bench-dir", str(SCRIPTS_DIR / "benchmarks"),
                "--scale", "0.05",
                "--seed", "20261219",
                "--report-json", str(rep_json),
                "--report-md", str(rep_md),
            ])
            self.assertEqual(rc, 0)
            self.assertTrue(rep_json.is_file())
            self.assertTrue(rep_md.is_file())
            data = json.loads(rep_json.read_text(encoding="utf-8"))
            self.assertTrue(data["ok"])
            self.assertIn("PASS", rep_md.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
