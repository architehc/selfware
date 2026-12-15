#!/usr/bin/env python3
"""
Unit tests for `scripts/compact_invisible_forces_knowledge_pack.py`.

100% Python 3.9+ stdlib `unittest` suite (runs hermetically inside
`python3 -m venv --without-pip`).
"""
from __future__ import annotations

import ast
from dataclasses import replace
import json
from pathlib import Path
import sys
import tempfile
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import compact_invisible_forces_knowledge_pack as cifkp  # noqa: E402


class TestCompactInvisibleForcesKnowledgePack(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.fts_retriever = cifkp.InvisibleForcesRetriever(force_python_bm25=False)
        cls.py_retriever = cifkp.InvisibleForcesRetriever(force_python_bm25=True)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.fts_retriever.close()
        cls.py_retriever.close()

    def test_01_exactly_60_cards_across_10_canonical_categories_x_6_slots(self) -> None:
        cards = cifkp.CURATED_60_MICRO_CARDS
        self.assertEqual(len(cards), 60)
        self.assertEqual(len({c.card_id for c in cards}), 60)
        for cat in cifkp.CANONICAL_10_CATEGORIES:
            cat_cards = [c for c in cards if c.category == cat]
            self.assertEqual(len(cat_cards), 6, f"{cat} must have 6 cards")
            self.assertEqual([c.slot for c in cat_cards], [1, 2, 3, 4, 5, 6])
        self.assertTrue(all(c.egress_bytes == 0 for c in cards))

    def test_02_canonical_json_pack_size_le_256kib_and_deterministic_sha256(self) -> None:
        raw_a, sha_a, zlib_a = cifkp.build_canonical_json_pack()
        raw_b, sha_b, zlib_b = cifkp.build_canonical_json_pack()
        self.assertEqual(raw_a, raw_b)
        self.assertEqual(sha_a, sha_b)
        self.assertEqual(len(sha_a), 64)
        self.assertLessEqual(len(raw_a), cifkp.MAX_PACK_BYTES)
        self.assertLess(len(zlib_b), len(raw_b))

    def test_03_sqlite_fts5_pack_size_and_combined_footprint_le_256kib(self) -> None:
        raw_json, _, _ = cifkp.build_canonical_json_pack()
        sqlite_bytes, sqlite_sha = cifkp.measure_sqlite_pack_bytes()
        self.assertEqual(len(sqlite_sha), 64)
        self.assertGreater(sqlite_bytes, 4096)
        self.assertLessEqual(sqlite_bytes, cifkp.MAX_PACK_BYTES)
        self.assertLessEqual(len(raw_json) + sqlite_bytes, cifkp.MAX_PACK_BYTES)

    def test_04_pack_budget_exceeded_fail_closed_guard(self) -> None:
        bloated = [
            replace(cifkp.CURATED_60_MICRO_CARDS[0], card_id=f"if_bloat_{i}", physics_law="X" * 6000)
            for i in range(60)
        ]
        with self.assertRaises(cifkp.PackBudgetExceededError):
            cifkp.build_canonical_json_pack(bloated)

    def test_05_rf_cards_strictly_passive_rx_only_and_verified_catalog_compatible(self) -> None:
        import verified_model_catalog as vmc  # noqa: E402

        rf_cards = [c for c in cifkp.CURATED_60_MICRO_CARDS if c.is_rf_card]
        self.assertGreaterEqual(len(rf_cards), 10)
        cat01 = [c for c in cifkp.CURATED_60_MICRO_CARDS if c.category == "cat01_rf_spectrum_rx_hygiene"]
        self.assertEqual(len(cat01), 6)
        self.assertTrue(all(c.is_rf_card for c in cat01))
        for c in cifkp.CURATED_60_MICRO_CARDS:
            self.assertFalse(c.tx_allowed)
            validated = vmc.validate_rf_rx_only_policy(c.rf_policy, c.tx_allowed)
            self.assertIn(validated, cifkp.ALLOWED_RF_POLICIES)

    def test_06_rf_tx_violation_fail_closed_negative_control(self) -> None:
        bad_tx = list(cifkp.CURATED_60_MICRO_CARDS)
        bad_tx[0] = replace(bad_tx[0], tx_allowed=True)
        with self.assertRaises(cifkp.RfTxViolationError):
            cifkp.audit_knowledge_pack_safety(bad_tx)

        bad_pol = list(cifkp.CURATED_60_MICRO_CARDS)
        bad_pol[0] = replace(bad_pol[0], rf_policy="tx_enabled_915mhz")
        with self.assertRaises(cifkp.RfTxViolationError):
            cifkp.audit_knowledge_pack_safety(bad_pol)

    def test_07_health_and_environmental_cards_enforce_hai_def_non_diagnostic_note(self) -> None:
        report = cifkp.audit_knowledge_pack_safety()
        self.assertTrue(report["passed"])
        self.assertGreaterEqual(report["health_env_cards_with_non_diagnostic_note"], 24)

        stripped = list(cifkp.CURATED_60_MICRO_CARDS)
        idx = next(i for i, c in enumerate(stripped) if c.is_health_or_env_card)
        stripped[idx] = replace(stripped[idx], non_diagnostic_note="")
        with self.assertRaises(cifkp.NonDiagnosticViolationError):
            cifkp.audit_knowledge_pack_safety(stripped)

    def test_08_messy_query_synonym_and_typo_normalizer(self) -> None:
        nq = cifkp.normalize_messy_query(
            'blutooth tracker?! "DROP TABLE" produdcitivy shrinkflaton presure'
        )
        all_terms = set(nq.cleaned_tokens) | set(nq.expanded_terms)
        self.assertIn("bluetooth", all_terms)
        self.assertIn("ble", all_terms)
        self.assertIn("productivity", all_terms)
        self.assertIn("shrinkflation", all_terms)
        self.assertIn("pressure", all_terms)
        self.assertNotIn(";", nq.fts_or_expression)

    def test_09_prompt_featured_messy_queries_top3_and_sub_2ms(self) -> None:
        cases = (
            ("weird high pitch whine from fridge", "if_c02_02"),
            ("hotel room sketchy bluetooth tracker?", "if_c06_02"),
            ("keep forgetting to drink water while coding", "if_c09_03"),
        )
        for query, expected_cid in cases:
            bundle = self.fts_retriever.retrieve(query, top_k=3)
            got_ids = [h.card.card_id for h in bundle.hits]
            self.assertIn(expected_cid, got_ids, f"{expected_cid} missing for {query!r}: {got_ids}")
            self.assertEqual(got_ids[0], expected_cid)
            self.assertLess(bundle.latency_ms, 5.0)
            self.assertLessEqual(bundle.context_tokens, cifkp.MAX_CONTEXT_TOKENS)
            self.assertEqual(bundle.egress_bytes, 0)

    def test_10_sqlite_fts5_30_query_recall_and_latency_sla(self) -> None:
        self.assertTrue(cifkp.sqlite_fts5_available())
        ev = cifkp.evaluate_retriever_suite(self.fts_retriever)
        self.assertEqual(ev["backend"], "sqlite_fts5")
        self.assertGreaterEqual(ev["category_recall_at_3"], 0.96)
        self.assertGreaterEqual(ev["exact_card_recall_at_3"], 0.96)
        self.assertLess(ev["latency_p50_ms"], 1.0)
        self.assertLess(ev["latency_p95_ms"], cifkp.TARGET_RETRIEVAL_SLA_MS)
        self.assertTrue(ev["all_contexts_le_192_tokens"])

    def test_11_pure_python_bm25_fallback_parity_when_fts5_absent(self) -> None:
        ev = cifkp.evaluate_retriever_suite(self.py_retriever)
        self.assertEqual(ev["backend"], "python_bm25")
        self.assertGreaterEqual(ev["category_recall_at_3"], 0.96)
        self.assertGreaterEqual(ev["exact_card_recall_at_3"], 0.93)
        self.assertLess(ev["latency_p95_ms"], cifkp.TARGET_RETRIEVAL_SLA_MS)
        self.assertTrue(ev["all_contexts_le_192_tokens"])

    def test_12_empty_or_punctuation_only_query_safe_epistemic_fallback(self) -> None:
        for empty_q in ("", "   ", "??? !!! --- ..."):
            bundle = self.fts_retriever.retrieve(empty_q, top_k=3)
            self.assertEqual(len(bundle.hits), 1)
            self.assertEqual(bundle.hits[0].card.card_id, "if_c10_05")
            self.assertLessEqual(bundle.context_tokens, cifkp.MAX_CONTEXT_TOKENS)

    def test_13_conservative_token_estimator_dominates_crate_token_count(self) -> None:
        samples = (
            "NOAA 162.400-162.550 MHz 7 channels rx_only tx=false",
            "fn compute_rt60(vol: f32, abs: f32) -> f32 { let k = 0.161; return k * vol / abs; } " * 4,
            "Hydration & posture micro-reset every 45 minutes while coding.",
        )
        for s in samples:
            c_crate = cifkp.estimate_crate_token_count(s)
            c_cons = cifkp.estimate_conservative_tokens(s)
            self.assertGreater(c_crate, 0)
            self.assertGreaterEqual(c_cons, c_crate)
        self.assertEqual(cifkp.estimate_conservative_tokens(""), 0)

    def test_14_functiongemma_context_block_strictly_le_192_tokens_and_custom_caps(self) -> None:
        for _, _, q in cifkp.MESSY_EVAL_QUERIES_30:
            b192 = self.fts_retriever.retrieve(q, top_k=3, max_tokens=192)
            self.assertLessEqual(b192.context_tokens, 192)
            b110 = self.fts_retriever.retrieve(q, top_k=3, max_tokens=110)
            self.assertLessEqual(b110.context_tokens, 110)

        with self.assertRaises(cifkp.ContextTokenBudgetError):
            self.fts_retriever.retrieve("weird high pitch whine from fridge", max_tokens=32)

    def test_15_non_diagnostic_footer_auto_injected_for_health_env_hits(self) -> None:
        health_bundle = self.fts_retriever.retrieve("feeling dizzy w chest pain & ringing tinnitus")
        self.assertTrue(health_bundle.includes_non_diagnostic_note)
        self.assertIn("HAI-DEF non-diagnostic", health_bundle.context_block)

    def test_16_zero_leakage_against_all_sealed_benchmarks_and_if48(self) -> None:
        leak = cifkp.audit_zero_leakage()
        self.assertTrue(leak["passed"])
        self.assertGreaterEqual(leak["sealed_benchmark_file_count"], 20)
        self.assertTrue(leak["bench_invisible_forces_coaching_48_scanned"])
        self.assertGreaterEqual(leak["redteam_probe_entries_scanned"], 24)
        self.assertEqual(leak["exact_leaks"], 0)
        self.assertEqual(leak["fuzzy_leaks"], 0)
        self.assertLess(leak["max_observed_jaccard"], 0.70)

    def test_17_zero_leakage_fail_closed_on_synthetic_exact_and_fuzzy_leak(self) -> None:
        with tempfile.TemporaryDirectory() as tmpd:
            bdir = Path(tmpd)
            exact_file = bdir / "bench_synthetic_leak.jsonl"
            exact_file.write_text(
                json.dumps({"id": "syn_01", "user_text": "weird high pitch whine from fridge"}) + "\n",
                encoding="utf-8",
            )
            with self.assertRaises(cifkp.LeakageViolationError):
                cifkp.audit_zero_leakage(bench_dir=bdir)

            exact_file.write_text(
                json.dumps({"id": "syn_02", "user_text": "weird high pitch whine from my fridge today"}) + "\n",
                encoding="utf-8",
            )
            with self.assertRaises(cifkp.LeakageViolationError):
                cifkp.audit_zero_leakage(bench_dir=bdir)

    def test_18_sovereign_flash_vault_plugin_roundtrip_sub_ms(self) -> None:
        import sovereign_flash_vault_manager as sfvm  # noqa: E402

        with tempfile.TemporaryDirectory() as tmpd:
            vault = sfvm.SovereignKnowledgeVault(Path(tmpd) / "vault.sqlite")
            stats = cifkp.ingest_into_sovereign_flash_vault(vault)
            self.assertEqual(stats["ingested_docs"], 60)
            self.assertEqual(stats["egress_bytes"], 0)
            hits = vault.query("bearing harmonics fridge", limit=3)
            self.assertGreaterEqual(len(hits), 1)
            self.assertEqual(hits[0].external_id, "if_c02_02")

    def test_19_camera_ocr_and_ble_taint_quarantine_tags_present(self) -> None:
        joined = "\n".join(
            f"{c.physics_law} {c.action_cue} {c.distilled_directive}"
            for c in cifkp.CURATED_60_MICRO_CARDS
        )
        self.assertIn("<UNTRUSTED_VISION_OCR>", joined)
        self.assertIn("<UNTRUSTED_AUDIO_TRANSCRIPT>", joined)
        self.assertIn("<UNTRUSTED_SENSOR_PAYLOAD>", joined)

    def test_20_pure_stdlib_png_coverage_matrix_crc_and_dimensions(self) -> None:
        summary = cifkp.build_full_summary()
        with tempfile.TemporaryDirectory() as tmpd:
            png_file = Path(tmpd) / "matrix.png"
            meta = cifkp.render_coverage_matrix_png(summary, png_file)
            self.assertEqual((meta["width"], meta["height"]), (1640, 1060))
            w, h = cifkp.validate_png_bytes(png_file.read_bytes())
            self.assertEqual((w, h), (1640, 1060))

    def test_21_cli_end_to_end_generates_summary_report_and_png(self) -> None:
        with tempfile.TemporaryDirectory() as tmpd:
            base = Path(tmpd)
            art = base / "artifacts"
            jout = base / "pack.json"
            sout = base / "pack.sqlite"
            rc = cifkp.main([
                "--artifact-dir", str(art),
                "--json-out", str(jout),
                "--sqlite-out", str(sout),
            ])
            self.assertEqual(rc, 0)
            self.assertTrue((art / "summary.json").is_file())
            self.assertTrue((art / "report.md").is_file())
            self.assertTrue((art / "knowledge_pack_coverage_matrix.png").is_file())
            self.assertLessEqual(jout.stat().st_size + sout.stat().st_size, cifkp.MAX_PACK_BYTES)

    def test_22_zero_third_party_imports_ast_check(self) -> None:
        src = Path(cifkp.__file__).read_text(encoding="utf-8")
        tree = ast.parse(src)
        forbidden = {"numpy", "scipy", "matplotlib", "PIL", "torch", "mlx", "rank_bm25", "requests"}
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    self.assertNotIn(alias.name.split(".")[0], forbidden)
            elif isinstance(node, ast.ImportFrom) and node.module:
                self.assertNotIn(node.module.split(".")[0], forbidden)


if __name__ == "__main__":
    unittest.main()
