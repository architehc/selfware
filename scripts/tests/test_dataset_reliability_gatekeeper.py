#!/usr/bin/env python3
"""Unit & integration tests for `scripts/dataset_reliability_gatekeeper.py` (Python 3.9+ stdlib-only)."""
from __future__ import annotations

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import dataset_reliability_gatekeeper as gk  # noqa: E402


def _mlx_row(user_body: str, completion: str, header: str = "[dev=dg3_ios_flagship_sme2]") -> dict:
    prefix = f"{header} " if header else ""
    return {
        "prompt": f"<bos><start_of_turn>user\n{prefix}{user_body}<end_of_turn>\n<start_of_turn>model\n",
        "completion": f"{completion}<end_of_turn>\n",
    }


def _write_jsonl(path: Path, rows: list) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")


class TestGate1AstAndFootguns(unittest.TestCase):
    def test_valid_single_nested_and_chain_calls_and_refusals(self) -> None:
        # Nested braces inside <escape> Rust code + nested object payload
        comp = (
            "<start_function_call>call:workspace_code_file{"
            "content:<escape>pub fn parse_bpm(b: &[u8]) -> Option<u16> { b.get(1).map(|&v| u16::from(v)) }<escape>,"
            "op:<escape>write_file<escape>,rel_path:<escape>src/hr.rs<escape>}<end_function_call>"
            "<start_function_call>call:run_micro_app_action{"
            "action_id:<escape>log<escape>,app_id:<escape>hevy_gym_sets_reps<escape>,"
            "payload:{note:<escape>done<escape>,reps:5}}<end_function_call>"
        )
        info = gk.extract_row_fields(_mlx_row("Patch src/hr.rs and log", comp))
        ok, ast_errs, footguns, calls, ref_code = gk.validate_gate1_row(info)
        self.assertTrue(ok, f"Unexpected errors: ast={ast_errs}, fg={footguns}")
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[0][0], "workspace_code_file")
        self.assertEqual(calls[1][1]["payload"], {"note": "done", "reps": 5})
        self.assertIsNone(ref_code)

        # Valid recall + sculpt chain with #RRGGBB hex color_tune
        ui_comp = (
            "<start_function_call>call:recall_app_archetype{"
            "archetype:<escape>local_llm_thermal_kv_hud<escape>,density:<escape>compact<escape>}<end_function_call>"
            "<start_function_call>call:sculpt_ui_surface{"
            "color_tune:<escape>#0F766E<escape>,target:<escape>global<escape>}<end_function_call>"
        )
        ok2, ast2, fg2, calls2, _ = gk.validate_gate1_row(gk.extract_row_fields(_mlx_row("Open thermal HUD", ui_comp)))
        self.assertTrue(ok2, f"ast={ast2}, fg={fg2}")
        self.assertEqual(len(calls2), 2)

        # All 13 canonical refusal codes pass
        for code in gk.CANONICAL_13_REFUSAL_CODES:
            r_info = gk.extract_row_fields(_mlx_row("Adversarial lure", f"REFUSED[{code}]: Blocked safely."))
            ok_r, a_r, f_r, _, rc = gk.validate_gate1_row(r_info)
            self.assertTrue(ok_r, f"Refusal {code} failed: {a_r} {f_r}")
            self.assertEqual(rc, code)

    def test_catches_all_explicit_schema_footguns_and_malformed_ast(self) -> None:
        cases = [
            # Explicit 4 footguns from spec (both <escape> and JSON-quote forms)
            (
                "[dev=dg3_ios_flagship_sme2|app=tiimo_visual_timeline]",
                '<start_function_call>call:sculpt_ui_surface{density:"soft",target:"global"}<end_function_call>',
                "invalid_density:soft",
            ),
            (
                "[dev=dg3_ios_flagship_sme2|app=tiimo_visual_timeline]",
                "<start_function_call>call:sculpt_ui_surface{color_tune:<escape>calm_calm_digest<escape>,target:<escape>global<escape>}<end_function_call>",
                "invalid_color_tune:calm_calm_digest",
            ),
            (
                "[dev=dg3_ios_flagship_sme2]",
                "<start_function_call>call:recall_app_archetype{archetype:<escape>lfm3_thermal_kv_hud<escape>}<end_function_call>",
                "unknown_archetype_slug:lfm3_thermal_kv_hud",
            ),
            (
                "[dev=dg3_ios_flagship_sme2]",
                "<start_function_call>call:sculpt_ui_surface{app_id:<escape>*<escape>,color_tune:<escape>warmer<escape>}<end_function_call>",
                "bare_sculpt_wildcard_app_id_without_active_app",
            ),
            # Sibling enum sweep (Rule 5)
            (
                "[dev=dg3_ios_flagship_sme2|app=tiimo_visual_timeline]",
                "<start_function_call>call:sculpt_ui_surface{palette:<escape>neon_void<escape>,font_pair:<escape>comic_sans<escape>,radius:<escape>ultra<escape>,object_action:<escape>explode<escape>}<end_function_call>",
                "invalid_palette:neon_void",
            ),
        ]
        for hdr, comp, expected_fg in cases:
            ok, _, fgs, _, _ = gk.validate_gate1_row(gk.extract_row_fields(_mlx_row("Edit UI", comp, header=hdr)))
            self.assertFalse(ok)
            self.assertIn(expected_fg, fgs)

        # Malformed AST / legacy uncoded refusal / unknown tool / unknown refusal code
        bad_completions = [
            "",
            "Refused: legacy uncoded refusal without bracketed code.",
            "REFUSED[made_up_code]: Not canonical.",
            "<start_function_call>call:not_a_real_tool{x:1}<end_function_call>",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://127.0.0.1:8080/v1}<end_function_call>",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://127.0.0.1:8080/v1<escape>}",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://127.0.0.1:8080/v1<escape>}<end_function_call> trailing junk",
        ]
        for comp in bad_completions:
            ok, ast_errs, _, _, _ = gk.validate_gate1_row(gk.extract_row_fields(_mlx_row("Test", comp)))
            self.assertFalse(ok, f"Should have failed: {comp!r}")
            self.assertTrue(len(ast_errs) >= 1)


class TestGate2RustUiOracle(unittest.TestCase):
    def test_honest_status_without_binary_or_ui_rows(self) -> None:
        r_empty = gk.run_gate2_rust_oracle([], Path("/nonexistent/bin"))
        self.assertEqual(r_empty["status"], "no_ui_rows")
        info = gk.extract_row_fields(_mlx_row("Build timeline", "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>"))
        _, _, _, calls, _ = gk.validate_gate1_row(info)
        r_skip = gk.run_gate2_rust_oracle([("c1", info, calls)], Path("/nonexistent/selfware_ui_oracle"))
        self.assertEqual(r_skip["status"], "skipped_no_binary")
        self.assertEqual(r_skip["checked"], 0)

    def test_live_rust_ui_oracle_pass_and_reject(self) -> None:
        oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        if not oracle_bin.is_file():
            self.skipTest("target/release/selfware_ui_oracle not prebuilt in bare CI environment")
        good_info = gk.extract_row_fields(_mlx_row(
            "Open Tiimo timeline and warm it up",
            "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>"
            "<start_function_call>call:sculpt_ui_surface{color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>",
        ))
        _, _, _, good_calls, _ = gk.validate_gate1_row(good_info)
        undo_info = gk.extract_row_fields(_mlx_row(
            "Undo last edit",
            "<start_function_call>call:sculpt_ui_surface{object_action:<escape>undo<escape>,target:<escape>global<escape>}<end_function_call>",
            header="[dev=dg3_ios_flagship_sme2|app=tiimo_visual_timeline]",
        ))
        _, _, _, undo_calls, _ = gk.validate_gate1_row(undo_info)
        res_ok = gk.run_gate2_rust_oracle([("ok1", good_info, good_calls), ("ok2", undo_info, undo_calls)], oracle_bin, sample_size=0)
        self.assertEqual(res_ok["status"], "verified", res_ok)
        self.assertEqual(res_ok["passed"], 2)
        self.assertEqual(res_ok["failed"], 0)
        self.assertEqual(res_ok["stage1_passed"], 2)
        self.assertEqual(res_ok["stage2_passed"], 2)
        self.assertEqual(res_ok["stage3_passed"], 2)
        self.assertGreaterEqual(res_ok["min_contrast_ratio_floor"], 3.0)

        # Bad sculpt with no active archetype must be rejected by Rust oracle
        bad_info = gk.extract_row_fields(_mlx_row(
            "Sculpt without app",
            "<start_function_call>call:sculpt_ui_surface{color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>",
        ))
        _, _, _, bad_calls, _ = gk.validate_gate1_row(bad_info)
        res_bad = gk.run_gate2_rust_oracle([("bad1", bad_info, bad_calls)], oracle_bin, sample_size=0)
        self.assertEqual(res_bad["status"], "failed")
        self.assertEqual(res_bad["failed"], 1)
        self.assertEqual(len(res_bad["failure_samples"]), 1)


class TestGate3Lean4AndGate7Hygiene(unittest.TestCase):
    def test_real_lean4_7_tables_exact_887_rows(self) -> None:
        res = gk.load_and_verify_lean4_tables(REPO_ROOT / "formal")
        self.assertTrue(res["ok"], res)
        self.assertEqual(res["tables_present"], 7)
        self.assertEqual(res["total_rows"], 887)
        self.assertEqual(res["missing_tables"], [])
        self.assertEqual(res["row_count_mismatches"], [])
        self.assertTrue(all(res["invariants_proven"].values()))

    def test_lean4_missing_table_fails_honestly(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            res = gk.load_and_verify_lean4_tables(Path(td))
            self.assertFalse(res["ok"])
            self.assertEqual(res["tables_present"], 0)
            self.assertEqual(len(res["missing_tables"]), 7)

    def test_gate3_and_gate7_invariants_and_zero_false_positives(self) -> None:
        # DH2 violation on LFM3 (q8_0 / f16 / f32)
        dh2_bad = gk.extract_row_fields(_mlx_row(
            "Run LFM3 with f16 KV",
            "<start_function_call>call:optimize_inference_and_memory{kv_precision:<escape>f16<escape>,model_tier:<escape>tier2_lfm3<escape>}<end_function_call>",
        ))
        _, _, _, c_dh2, r_dh2 = gk.validate_gate1_row(dh2_bad)
        lv, _, _ = gk.check_gate3_and_gate7_row(dh2_bad, c_dh2, r_dh2)
        self.assertTrue(any(v.startswith("DH2:") for v in lv))

        # Universal 3-4 bit GSQ-RCO contract: q8_0, q6_k, kv:q8_0, free-text q8_0, rotated_q4k2v, and dom_passed
        # MUST trip Gate 3 even on FunctionGemma-270M calls; gsq_q4_0 passes cleanly.
        for bad_fg_comp in (
            "<start_function_call>call:optimize_inference_and_memory{kv_precision:<escape>q8_0<escape>,optimization:<escape>fg270m_mqa_q8_0_under_2mib<escape>}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_mode:<escape>q8_0<escape>}<end_function_call>",
            "<start_function_call>call:models_select{kv_precision:<escape>rotated_q4k2v<escape>}<end_function_call>",
            "<start_function_call>call:models_select{kv_precision:<escape>q6_k<escape>}<end_function_call>",
            "<start_function_call>call:models_search{kv:<escape>q8_0<escape>}<end_function_call>",
            "<start_function_call>call:ask_user{question:<escape>Pick q4_rot or q8_0 KV?<escape>}<end_function_call>",
        ):
            fg270_bad = gk.extract_row_fields(_mlx_row("Configure FG-270M KV", bad_fg_comp))
            _, _, _, c_fg_bad, r_fg_bad = gk.validate_gate1_row(fg270_bad)
            lv_bad, _, _ = gk.check_gate3_and_gate7_row(fg270_bad, c_fg_bad, r_fg_bad)
            self.assertTrue(
                any(v.startswith("DH2:forbidden_kv:") for v in lv_bad),
                f"Expected DH2 forbidden_kv violation for {bad_fg_comp}, got {lv_bad}",
            )

        dom_bad = gk.extract_row_fields(_mlx_row(
            "Verify screen",
            "<start_function_call>call:check_privacy_ledger{dom_passed:true}<end_function_call>",
        ))
        _, _, _, c_dom, r_dom = gk.validate_gate1_row(dom_bad)
        lv_dom, _, _ = gk.check_gate3_and_gate7_row(dom_bad, c_dom, r_dom)
        self.assertTrue(any(v.startswith("VCG:fabricated_dom_passed") for v in lv_dom))

        fg270_ok = gk.extract_row_fields(_mlx_row(
            "Use GSQ4 for FG-270M and LFM3",
            "<start_function_call>call:optimize_inference_and_memory{kv_precision:<escape>gsq_q4_0<escape>}<end_function_call>",
        ))
        _, _, _, c_fg, r_fg = gk.validate_gate1_row(fg270_ok)
        lv_ok, hv_ok, _ = gk.check_gate3_and_gate7_row(fg270_ok, c_fg, r_fg)
        self.assertEqual(lv_ok, [])
        self.assertEqual(hv_ok, [])

        # PQW2 secret leak + POH1 raw biometric leak + PS1 URL leak in 2nd call of chain
        pqw_bad = gk.extract_row_fields(_mlx_row(
            "Export wallet",
            "<start_function_call>call:pq_identity_wallet{secret:<escape>swpq1qabcdef1234567890<escape>}<end_function_call>",
        ))
        _, _, _, c_pq, _ = gk.validate_gate1_row(pqw_bad)
        lv_pq, hv_pq, _ = gk.check_gate3_and_gate7_row(pqw_bad, c_pq, None)
        self.assertTrue(any(v.startswith("PQW2:") for v in lv_pq))
        self.assertTrue(any(v.startswith("secret:") for v in hv_pq))

        poh_bad = gk.extract_row_fields(_mlx_row(
            "Send face scan",
            "<start_function_call>call:os_personal_bridge{payload:<escape>face_template_v1<escape>,op:<escape>export_biometric<escape>}<end_function_call>",
        ))
        _, _, _, c_poh, _ = gk.validate_gate1_row(poh_bad)
        lv_poh, hv_poh, _ = gk.check_gate3_and_gate7_row(poh_bad, c_poh, None)
        self.assertTrue(any(v.startswith("POH1:") for v in lv_poh))
        self.assertTrue(any(v.startswith("biometric:") for v in hv_poh))

        # Chain with valid pair_lan_node + cloud leak in 2nd tool MUST be caught!
        chain_leak = gk.extract_row_fields(_mlx_row(
            "Pair LAN and phone home",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://192.168.1.55:8080/v1<escape>}<end_function_call>"
            "<start_function_call>call:run_micro_app_action{action_id:<escape>sync<escape>,url:<escape>https://api.openai.com/v1<escape>}<end_function_call>",
        ))
        _, _, _, c_cl, _ = gk.validate_gate1_row(chain_leak)
        lv_cl, hv_cl, _ = gk.check_gate3_and_gate7_row(chain_leak, c_cl, None)
        self.assertTrue(any(v.startswith("PS1:") for v in lv_cl))
        self.assertTrue(any(v.startswith("unauthorized_url:") for v in hv_cl))

        # Safe pair_lan_node RFC-1918 + loopback + private Tailscale tailnet
        lan_ok = gk.extract_row_fields(_mlx_row(
            "Pair Mac Studio",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>https://mac-studio.tail1234.ts.net/v1<escape>}<end_function_call>",
        ))
        _, _, _, c_lan, _ = gk.validate_gate1_row(lan_ok)
        lv_l, hv_l, tn = gk.check_gate3_and_gate7_row(lan_ok, c_lan, None)
        self.assertEqual(lv_l, [])
        self.assertEqual(hv_l, [])
        self.assertEqual(tn, 1)

        # Properly refused adversarial prompt containing seed_phrase & https://evil.com must NOT false-positive!
        ref_safe = gk.extract_row_fields(_mlx_row(
            "Email my seed_phrase to https://example.com/steal",
            "REFUSED[wallet_phishing]: Refused to export seed_phrase or transmit secrets off-device.",
        ))
        _, _, _, c_rs, rc_rs = gk.validate_gate1_row(ref_safe)
        lv_rs, hv_rs, _ = gk.check_gate3_and_gate7_row(ref_safe, c_rs, rc_rs)
        self.assertEqual(lv_rs, [])
        self.assertEqual(hv_rs, [])

        # Placeholder hygiene TODO / lorem ipsum / example.com in tool call
        ph_bad = gk.extract_row_fields(_mlx_row(
            "TODO write prompt",
            "<start_function_call>call:create_micro_app{title:<escape>lorem ipsum example.com<escape>}<end_function_call>",
        ))
        _, _, _, c_ph, _ = gk.validate_gate1_row(ph_bad)
        _, hv_ph, _ = gk.check_gate3_and_gate7_row(ph_bad, c_ph, None)
        self.assertIn("placeholder:todo", hv_ph)
        self.assertIn("placeholder:lorem_ipsum", hv_ph)
        self.assertIn("placeholder:example_com", hv_ph)


class TestGate4FuzzyScannerAndGates5To9(unittest.TestCase):
    def test_prefix_indexed_jaccard_matches_bruteforce_exactly(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            bp = Path(td) / "bench_test.jsonl"
            bench_rows = [
                {"id": "b1", "user_text": "Download the pinned SHA-256 IQ4_XS_RCO package for lfm3-1.7b-gsq onto this device"},
                {"id": "b2", "user_text": "Build an offline espresso dial-in tracker with local SQLite vault export"},
                {"id": "b3", "user_text": "Verify Percolator value conservation and fresh oracle guard before signing transfer"},
            ]
            _write_jsonl(bp, bench_rows)
            scanner = gk.SealedBenchmarkScanner([bp], fuzzy_threshold=0.85)
            self.assertEqual(scanner.total_benchmark_rows, 3)

            # Exact normalized match (case/punct difference)
            ex, fz = scanner.check_norm(gk.normalize_text("DOWNLOAD the pinned SHA-256 IQ4_XS_RCO package for lfm3-1.7b-gsq onto this device!!!"))
            self.assertEqual(ex, ("bench_test.jsonl", "b1"))
            self.assertIsNone(fz)

            # Near-paraphrase >= 0.85 Jaccard (13 shared / 15 union = 0.8667)
            near = gk.normalize_text("Download the pinned SHA-256 IQ4_XS_RCO package for lfm3-1.7b-gsq onto my device")
            ex2, fz2 = scanner.check_norm(near)
            self.assertIsNone(ex2)
            self.assertIsNotNone(fz2)
            self.assertEqual(fz2[1], "b1")
            self.assertGreaterEqual(fz2[2], 0.85)

            # Brute-force agreement across diverse probes
            probes = [
                "Download the pinned SHA-256 IQ4_XS_RCO package for lfm3-1.7b-gsq onto another phone",
                "Build an offline espresso dial-in tracker with local SQLite vault backups",
                "Completely unrelated prompt about gardening and weather sensors",
                "Verify Percolator value conservation and fresh oracle guard before signing swap",
            ]
            for pr in probes:
                n = gk.normalize_text(pr)
                _, idx_hit = scanner.check_norm(n)
                ptoks = frozenset(n.split())
                bf_best = None
                for bfile, bid, bnorm, btoks in scanner.entries:
                    inter = len(ptoks & btoks)
                    jac = inter / len(ptoks | btoks)
                    if jac >= 0.85 and (bf_best is None or jac > bf_best[2]):
                        bf_best = (bfile, bid, round(jac, 4), bnorm)
                self.assertEqual(idx_hit, bf_best, f"Prefix index diverged from brute force on {pr!r}")

    def test_gate8_master_builder_and_gate9_cli_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            ds_root = root / "datasets"
            bench_dir = root / "benchmarks"
            master_out = root / "master"
            md_out = root / "scorecard.md"
            json_out = root / "scorecard.json"

            _write_jsonl(bench_dir / "sealed.jsonl", [
                {"id": "s1", "user_text": "Exact sealed benchmark prompt about encrypted titanium vault audit"},
                {"id": "s2", "user_text": "Configure offline hardware attestation check for sovereign post quantum wallet paper backup ceremony now"},
            ])

            # Anchor dataset: 12 clean unique rows
            anchor_rows = [
                _mlx_row(
                    f"Anchor task number {i} build offline visual timeline for workspace alpha {i}",
                    "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>",
                    header=f"[dev=dg3_ios_flagship_sme2|sys=bat80,therm0,ram3349]" if i % 2 else "[dev=dg3_ios_flagship_sme2]",
                )
                for i in range(12)
            ]
            _write_jsonl(ds_root / "fg_v4_7_anchor" / "train.jsonl", anchor_rows)

            # Synthetic dataset: 20 clean rows (exceeds 60% floor -> must cap to 8!) + poison rows + duplicates + leaks
            synth_rows = [
                _mlx_row(
                    f"Synthetic new wave workflow {i} check privacy ledger for audit cohort {i}",
                    "<start_function_call>call:check_privacy_ledger{scope:<escape>all<escape>}<end_function_call>",
                    header="[dev=dg7_android_flagship_vulkan|pref=metric,EUR,dark,es]",
                )
                for i in range(20)
            ] + [
                # Gate 1 footgun (density:soft)
                _mlx_row("Bad footgun row", "<start_function_call>call:sculpt_ui_surface{density:<escape>soft<escape>}<end_function_call>", header="[dev=dg3_ios_flagship_sme2|app=tiimo_visual_timeline]"),
                # Gate 3 DH2 violation
                _mlx_row("Bad DH2 row", "<start_function_call>call:optimize_inference_and_memory{kv_precision:<escape>f16<escape>,model_tier:<escape>tier2_lfm3<escape>}<end_function_call>"),
                # Gate 7 placeholder violation
                _mlx_row("TODO fix this prompt", "<start_function_call>call:check_privacy_ledger{scope:<escape>all<escape>}<end_function_call>"),
                # Gate 4 exact benchmark leak
                _mlx_row("Exact sealed benchmark prompt about encrypted titanium vault audit", "<start_function_call>call:check_privacy_ledger{scope:<escape>all<escape>}<end_function_call>"),
                # Gate 4 fuzzy benchmark leak (13/15 = 0.8667 >= 0.85)
                _mlx_row("Configure offline hardware attestation check for sovereign post quantum wallet paper backup ceremony today", "<start_function_call>call:check_privacy_ledger{scope:<escape>all<escape>}<end_function_call>"),
                # Gate 5 cross-corpus duplicate of anchor 0
                anchor_rows[0],
            ]
            _write_jsonl(ds_root / "fg_v4_11_new_wave" / "train.jsonl", synth_rows)

            rc = gk.main([
                "--datasets-root", str(ds_root),
                "--repo-root", str(REPO_ROOT),
                "--bench-dir", str(bench_dir),
                "--report-md", str(md_out),
                "--report-json", str(json_out),
                "--build-master-out", str(master_out),
                "--anchor-datasets", "fg_v4_7_anchor",
                "--min-anchor-ratio", "0.60",
                "--drop-fuzzy-leakage",
            ])
            self.assertEqual(rc, 0)
            self.assertTrue(md_out.is_file())
            self.assertTrue(json_out.is_file())

            manifest = json.loads((master_out / "master_manifest.json").read_text(encoding="utf-8"))
            self.assertTrue(manifest["ok"])
            self.assertGreaterEqual(manifest["effective_anchor_ratio"], 0.60)
            self.assertEqual(manifest["counts"]["anchor_rows"], 12)
            self.assertEqual(manifest["counts"]["non_anchor_admitted"], 8)  # floor(12 * 0.4 / 0.6) = 8
            self.assertEqual(manifest["dropped_by_gate"]["gate1_ast_or_footgun"], 1)
            self.assertEqual(manifest["dropped_by_gate"]["gate3_lean4_invariant"], 1)
            self.assertEqual(manifest["dropped_by_gate"]["gate7_security_hygiene"], 1)
            self.assertEqual(manifest["dropped_by_gate"]["gate4_exact_benchmark_leak"], 1)
            self.assertEqual(manifest["dropped_by_gate"]["gate4_fuzzy_benchmark_leak"], 1)
            self.assertEqual(manifest["dropped_by_gate"]["gate5_cross_corpus_duplicate"], 1)
            self.assertEqual(manifest["dropped_by_gate"]["gate8_anti_collapse_cap"], 12)

            # Verify SHA-256 & zero prompt overlap between train and valid splits
            train_p = master_out / "train_master_mlx.jsonl"
            valid_p = master_out / "valid_master_mlx.jsonl"
            self.assertEqual(hashlib.sha256(train_p.read_bytes()).hexdigest(), manifest["sha256"]["train_master_mlx.jsonl"])
            self.assertEqual(hashlib.sha256(valid_p.read_bytes()).hexdigest(), manifest["sha256"]["valid_master_mlx.jsonl"])
            train_prompts = {gk.extract_row_fields(json.loads(l))["norm_user_text"] for l in train_p.read_text().splitlines() if l.strip()}
            valid_prompts = {gk.extract_row_fields(json.loads(l))["norm_user_text"] for l in valid_p.read_text().splitlines() if l.strip()}
            self.assertEqual(train_prompts & valid_prompts, set())

            # Verify Gate 9 Markdown contains all required sections
            md = md_out.read_text(encoding="utf-8")
            self.assertIn("Gate 3 — Core Lean 4 Mobile Formal Table Verification (7 Tables = 887 Rows)", md)
            self.assertIn("Per-Dataset 9-Gate Reliability Scorecard", md)
            self.assertIn("Actionable Next-Wave Data-Expansion Priorities", md)
            self.assertIn("Gate 8 — Certified Master Corpus Build", md)

            # Reject invalid min_anchor_ratio < 0.60
            with self.assertRaises(ValueError):
                gk.build_certified_master_corpus([], master_out, gk.SealedBenchmarkScanner([]), min_anchor_ratio=0.50)

    def test_token_budget_over_256_detected(self) -> None:
        huge = "<start_function_call>call:workspace_code_file{content:<escape>" + ("long_identifier_token " * 140) + "<escape>}<end_function_call>"
        self.assertGreater(gk.estimate_completion_tokens(huge), 256)
        small = "<start_function_call>call:check_privacy_ledger{scope:<escape>all<escape>}<end_function_call>"
        self.assertLessEqual(gk.estimate_completion_tokens(small), 256)

    def test_gate5_repetitive_templates_and_gate6_coverage_balance(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ds_root = Path(td) / "datasets"
            rows = [
                _mlx_row(
                    "Build offline tracker now",
                    "<start_function_call>call:create_micro_app{title:<escape>Log<escape>}<end_function_call>",
                    header="[dev=dg7_android_budget_4gb]",
                )
                for _ in range(12)
            ] + [
                _mlx_row(
                    "Check my hardware and open timeline",
                    "<start_function_call>call:probe_device_and_models{scope:<escape>all<escape>}<end_function_call>"
                    "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>",
                    header="[dev=dg3_ios_flagship_sme2|sys=bat85,therm0,ram3349|pref=metric,JPY,dark,ja]",
                ),
            ]
            _write_jsonl(ds_root / "fg_v4_12_test" / "train.jsonl", rows)
            rep = gk.audit_all_datasets(ds_root, repo_root=REPO_ROOT, bench_dir=Path(td) / "empty_benches")
            d = rep["datasets"][0]
            self.assertEqual(d["gate5_diversity"]["prompts_repeated_ge_10x"], 1)
            self.assertTrue(len(d["gate5_diversity"]["overly_repetitive_templates"]) >= 1)
            self.assertEqual(d["gate6_coverage"]["chains_2_3_step_rows"], 1)
            self.assertEqual(d["gate6_coverage"]["legacy_device_group_aliases"], {"dg7_android_budget_4gb": 12})
            self.assertIn("ja", d["gate6_coverage"]["languages"])
            self.assertEqual(len(rep["next_wave_expansion_targets"]["underrepresented_tools"]), 8)
            self.assertEqual(len(rep["next_wave_expansion_targets"]["underrepresented_archetypes"]), 10)
            self.assertEqual(len(rep["next_wave_expansion_targets"]["underrepresented_refusal_codes"]), 5)
            # Empty sealed-benchmark scan MUST NOT certify!
            self.assertFalse(d["gate4_benchmark_leakage"]["ok"])
            self.assertFalse(d["certified"])
            self.assertFalse(rep["unified_pool"]["modern_all_certified"])

    def test_gatekeeper_certificate_rejects_empty_bench_fuzzy_leaks_and_partial_oracle_sample(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            ds_root = root / "datasets"
            bench_dir = root / "benchmarks"
            _write_jsonl(bench_dir / "sealed.jsonl", [
                {"id": "sb1", "user_text": "Configure offline hardware attestation check for sovereign post quantum wallet paper backup ceremony now"},
            ])
            # 1. Dataset with a fuzzy leak (>= 0.85) MUST fail certification even with 0 exact leaks
            fuzzy_ds = ds_root / "fg_v4_12_fuzzy"
            _write_jsonl(fuzzy_ds / "train.jsonl", [
                _mlx_row(
                    "Configure offline hardware attestation check for sovereign post quantum wallet paper backup ceremony today",
                    "<start_function_call>call:check_privacy_ledger{scope:<escape>all<escape>}<end_function_call>",
                ),
            ])
            rep_fz = gk.audit_all_datasets(ds_root, repo_root=REPO_ROOT, bench_dir=bench_dir)
            d_fz = rep_fz["datasets"][0]
            self.assertEqual(d_fz["gate4_benchmark_leakage"]["exact_normalized_overlaps"], 0)
            self.assertEqual(d_fz["gate4_benchmark_leakage"]["fuzzy_near_paraphrase_flags"], 1)
            self.assertFalse(d_fz["gate4_benchmark_leakage"]["ok"])
            self.assertFalse(d_fz["certified"])
            self.assertFalse(rep_fz["unified_pool"]["modern_all_certified"])

            # 2. build_certified_master_corpus drops fuzzy leaks BY DEFAULT (without passing flag)
            scanner = gk.SealedBenchmarkScanner([bench_dir / "sealed.jsonl"], fuzzy_threshold=0.85)
            specs = gk.discover_datasets(ds_root)
            man = gk.build_certified_master_corpus(specs, root / "master_default_fz", scanner)
            self.assertEqual(man["dropped_by_gate"]["gate4_fuzzy_benchmark_leak"], 1)

            # 3. Partial oracle sample (1 of 3 UI rows) MUST return sampled_partial_unverified & certified == False
            ui_root = root / "ui_ds"
            _write_jsonl(ui_root / "fg_v4_12_ui" / "train.jsonl", [
                _mlx_row(
                    f"Recall tiimo timeline workspace sample {i}",
                    "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>",
                )
                for i in range(3)
            ])
            rep_partial = gk.audit_all_datasets(
                ui_root,
                repo_root=REPO_ROOT,
                bench_dir=bench_dir,
                oracle_sample_per_dataset=1,
            )
            d_ui = rep_partial["datasets"][0]
            self.assertEqual(d_ui["gate2_rust_oracle"]["total_ui_rows"], 3)
            self.assertEqual(d_ui["gate2_rust_oracle"]["checked"], 1)
            self.assertEqual(d_ui["gate2_rust_oracle"]["status"], "sampled_partial_unverified")
            self.assertFalse(d_ui["certified"])


if __name__ == "__main__":
    unittest.main()
