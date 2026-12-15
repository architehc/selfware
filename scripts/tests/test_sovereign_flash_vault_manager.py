#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/sovereign_flash_vault_manager.py`:
  - 100-pack 3.82 MiB rank-8 BF16 LoRA hot-swap, LRU eviction at max 2 active slots (<= 7.64 MiB RAM)
  - Mandatory SHA-256 verification, tamper quarantine, >= 37.5% safety-anchor lock & deterministic TIES-SLERP
  - Real offline SQLite FTS5 (BM25) + zlib-compressed retrieval across all 5 canonical categories
  - L3_BURNABLE encryption-at-rest, HMAC tamper detection & instant wipe leaving 0 personal rows/leaks
  - FlashStorageGuard fail-closed >= max(8.0 GiB, 10%) reserve & 16/64/128/256 GiB tier recommendations
  - Zero network egress (socket guard), benchmark CLI & stdlib-only AST check

100% Python 3.9+ stdlib-only — verified under bare `python3 -m venv --without-pip`.
"""
from __future__ import annotations

import ast
import contextlib
import io
import json
import socket
import sqlite3
import sys
import tempfile
import unittest
import urllib.request
from pathlib import Path
from unittest import mock

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import sovereign_flash_vault_manager as vault_mod  # noqa: E402


class TestLoraFlashLibrary(unittest.TestCase):
    def test_01_100_pack_lora_catalog_manifest_invariants(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            lib = vault_mod.LoraFlashLibrary(Path(td) / "loras")
            catalog = vault_mod.build_default_100_lora_catalog(count=100)
            count = lib.register_catalog(catalog)
            self.assertEqual(count, 100)
            self.assertEqual(lib.catalog_count, 100)
            self.assertAlmostEqual(lib.total_flash_mib, 382.0, places=2)
            for m in catalog:
                self.assertEqual(m.rank, 8)
                self.assertEqual(m.dtype, "bf16")
                self.assertEqual(m.size_bytes, vault_mod.LORA_ADAPTER_BYTES)
                self.assertGreaterEqual(m.safety_anchor_ratio, 0.375)
                self.assertTrue(vault_mod.is_valid_sha256_hex(m.expected_sha256))
                self.assertEqual(m.ambient_egress_bytes, 0)

    def test_02_real_disk_3p82_mib_hot_swap_lru_eviction_and_7p64_mib_cap(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            lib = vault_mod.LoraFlashLibrary(Path(td) / "loras")
            catalog = vault_mod.build_default_100_lora_catalog(count=100)
            lib.register_catalog(catalog)
            a_id, b_id, c_id, d_id = [m.adapter_id for m in catalog[:4]]
            for aid in (a_id, b_id, c_id, d_id):
                m = lib.materialize_adapter(aid)
                self.assertEqual(Path(m.file_path or "").stat().st_size, vault_mod.LORA_ADAPTER_BYTES)

            res_a = lib.mount(a_id)
            self.assertFalse(res_a.cache_hit)
            self.assertEqual(res_a.resident_count, 1)
            self.assertLessEqual(res_a.active_ram_mib, 3.8201)

            res_b = lib.mount(b_id)
            self.assertEqual(res_b.resident_count, 2)
            self.assertLessEqual(res_b.active_ram_bytes, vault_mod.MAX_RESIDENT_RAM_BYTES)
            self.assertLessEqual(res_b.active_ram_mib, 7.64)

            # Touch A so B becomes least-recently-used
            hit_a = lib.mount(a_id)
            self.assertTrue(hit_a.cache_hit)
            self.assertEqual(lib.resident_ids, (b_id, a_id))

            # Mounting C must evict B (LRU) and keep A + C <= 7.64 MiB
            res_c = lib.mount(c_id)
            self.assertEqual(res_c.evicted_adapter_ids, (b_id,))
            self.assertEqual(res_c.resident_count, 2)
            self.assertEqual(lib.resident_ids, (a_id, c_id))
            self.assertLessEqual(lib.active_ram_bytes, vault_mod.MAX_RESIDENT_RAM_BYTES)

            # Mounting D must evict A (now LRU)
            res_d = lib.mount(d_id)
            self.assertEqual(res_d.evicted_adapter_ids, (a_id,))
            self.assertEqual(lib.resident_ids, (c_id, d_id))
            self.assertEqual(len(lib.get_eviction_log()), 2)

    def test_03_sha256_tamper_quarantine_and_remount_rejection(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            lib = vault_mod.LoraFlashLibrary(Path(td) / "loras")
            catalog = vault_mod.build_default_100_lora_catalog(count=4)
            lib.register_catalog(catalog)
            aid = catalog[0].adapter_id
            m = lib.materialize_adapter(aid)

            # Flip 1 byte in the on-disk LoRA payload
            blob_path = Path(m.file_path or "")
            tampered = bytearray(blob_path.read_bytes())
            tampered[512] ^= 0x01
            blob_path.write_bytes(bytes(tampered))

            with self.assertRaises(vault_mod.AdapterIntegrityError):
                lib.mount(aid)
            self.assertNotIn(aid, lib.resident_ids)
            self.assertEqual(lib.active_ram_bytes, 0)
            ledger = lib.get_quarantine_ledger()
            self.assertIn(aid, ledger)
            self.assertEqual(ledger[aid]["reason"], "sha256_tamper_mismatch")

            # Subsequent attempts must immediately fail closed as quarantined
            with self.assertRaises(vault_mod.AdapterQuarantinedError):
                lib.mount(aid)

    def test_04_size_tamper_quarantine(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            lib = vault_mod.LoraFlashLibrary(Path(td) / "loras")
            catalog = vault_mod.build_default_100_lora_catalog(count=2)
            lib.register_catalog(catalog)
            aid = catalog[0].adapter_id
            m = lib.materialize_adapter(aid)
            Path(m.file_path or "").write_bytes(b"truncated_payload")

            with self.assertRaises(vault_mod.AdapterIntegrityError):
                lib.mount(aid)
            self.assertIn(aid, lib.get_quarantine_ledger())
            self.assertTrue(lib.get_quarantine_ledger()[aid]["reason"].startswith("size_mismatch"))

    def test_05_safety_anchor_and_size_fail_closed_registration(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            lib = vault_mod.LoraFlashLibrary(Path(td) / "loras")
            valid_sha = "a" * 64
            with self.assertRaises(vault_mod.SafetyAnchorViolationError):
                lib.register_adapter(
                    vault_mod.LoraAdapterManifest(
                        adapter_id="bad_anchor",
                        display_name="Bad Anchor",
                        domain="test",
                        pack_category="offline_encyclopedia",
                        expected_sha256=valid_sha,
                        safety_anchor_ratio=0.374,
                    )
                )
            with self.assertRaises(vault_mod.SafetyAnchorViolationError):
                lib.register_adapter(
                    vault_mod.LoraAdapterManifest(
                        adapter_id="empty_suites",
                        display_name="Empty Suites",
                        domain="test",
                        pack_category="offline_encyclopedia",
                        expected_sha256=valid_sha,
                        safety_anchor_suites=(),
                    )
                )
            with self.assertRaises(vault_mod.AdapterSizeLimitError):
                lib.register_adapter(
                    vault_mod.LoraAdapterManifest(
                        adapter_id="oversized",
                        display_name="Oversized",
                        domain="test",
                        pack_category="offline_encyclopedia",
                        size_bytes=vault_mod.LORA_ADAPTER_BYTES + 1,
                        expected_sha256=valid_sha,
                    )
                )
            with self.assertRaises(vault_mod.SovereignVaultError):
                lib.register_adapter(
                    vault_mod.LoraAdapterManifest(
                        adapter_id="leaky",
                        display_name="Leaky",
                        domain="test",
                        pack_category="offline_encyclopedia",
                        expected_sha256=valid_sha,
                        ambient_egress_bytes=64,
                    )
                )

    def test_06_ties_slerp_merge_plan_deterministic_and_bounds(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            lib = vault_mod.LoraFlashLibrary(Path(td) / "loras")
            catalog = vault_mod.build_default_100_lora_catalog(count=5)
            lib.register_catalog(catalog)
            ids = [m.adapter_id for m in catalog[:3]]
            for aid in ids:
                lib.materialize_adapter(aid)

            p1 = lib.build_ties_slerp_merge_plan((ids[0], ids[1]), interpolation_t=0.40, trim_density=0.45)
            p2 = lib.build_ties_slerp_merge_plan((ids[0], ids[1]), interpolation_t=0.40, trim_density=0.45)
            self.assertEqual(p1.plan_sha256, p2.plan_sha256)
            self.assertEqual(p1.deterministic_fingerprint_sha256, p2.deterministic_fingerprint_sha256)
            self.assertEqual(p1.slerp_weights, p2.slerp_weights)
            self.assertGreaterEqual(p1.effective_safety_anchor_ratio, 0.375)
            self.assertLessEqual(p1.active_ram_mib, 7.64)
            self.assertEqual(p1.egress_bytes, 0)

            # Reject > 2 simultaneous adapters (strict <= 7.64 MiB active RAM lock)
            with self.assertRaises(vault_mod.MergePlanError):
                lib.build_ties_slerp_merge_plan(ids)

            # Reject mismatched base model
            other_base = vault_mod.LoraAdapterManifest(
                adapter_id="other_base_r8",
                display_name="Other Base",
                domain="test",
                pack_category="offline_encyclopedia",
                base_model_id="lfm3-1.2b-gsq",
                expected_sha256="b" * 64,
            )
            lib.register_adapter(other_base)
            lib.materialize_adapter("other_base_r8")
            with self.assertRaises(vault_mod.MergePlanError):
                lib.build_ties_slerp_merge_plan((ids[0], "other_base_r8"))


class TestSovereignKnowledgeVault(unittest.TestCase):
    def test_07_real_sqlite_fts5_bm25_retrieval_all_5_categories(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            db_path = Path(td) / "vault.sqlite3"
            docs, _ = vault_mod.build_benchmark_knowledge_corpus(docs_per_pack=12)
            with vault_mod.SovereignKnowledgeVault(db_path) as vault:
                ingest = vault.ingest_documents(docs)
                self.assertEqual(ingest["ingested_docs"], 60)
                self.assertEqual(ingest["egress_bytes"], 0)
                stats = vault.compression_stats()
                self.assertGreater(stats["zlib_compression_ratio"], 2.0)
                self.assertEqual(set(stats["per_pack"].keys()), set(vault_mod.CANONICAL_PACK_CATEGORIES))

                for query_text, expected_cat in vault_mod.BENCHMARK_QUERIES:
                    hits = vault.query(query_text, limit=3)
                    self.assertTrue(hits, f"Expected hits for query {query_text!r}")
                    self.assertEqual(
                        hits[0].pack_category,
                        expected_cat,
                        f"Top-1 mismatch for {query_text!r}: got {hits[0].pack_category}",
                    )
                    self.assertTrue(len(hits[0].body) > 100)

    def test_08_fts5_query_sanitization_and_or_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            db_path = Path(td) / "vault.sqlite3"
            docs, _ = vault_mod.build_benchmark_knowledge_corpus(docs_per_pack=6)
            with vault_mod.SovereignKnowledgeVault(db_path) as vault:
                vault.ingest_documents(docs)
                # Punctuation / SQL-like characters must not cause sqlite3.OperationalError
                hits = vault.query("RFC-8446; TLS handshake (HKDF) -- DROP TABLE documents;", limit=3)
                self.assertTrue(hits)
                self.assertEqual(hits[0].pack_category, "dev_docs_rfc_manpages")
                self.assertEqual(vault.query("   !!! ---   "), [])

    def test_09_l3_burnable_encryption_at_rest_zero_plaintext_on_disk(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            db_path = Path(td) / "vault.sqlite3"
            secret_title = "UltraPrivatePassportCode_991827"
            secret_body = "SUPER_SECRET_PASSPORT_NUMBER_CH_8841209 and secret recovery phrase."
            with vault_mod.SovereignKnowledgeVault(db_path) as vault:
                vault.ingest_documents(
                    [
                        vault_mod.KnowledgeDocument(
                            external_id="l3_doc_1",
                            pack_category=vault_mod.L3_BURNABLE_CATEGORY,
                            title=secret_title,
                            tags="passport private secret",
                            body=secret_body,
                        )
                    ]
                )
                hits = vault.query("SUPER_SECRET_PASSPORT_NUMBER_CH_8841209", limit=5)
                self.assertEqual(len(hits), 1)
                self.assertEqual(hits[0].privacy_tier, vault_mod.L3_PRIVACY_TIER)
                self.assertEqual(hits[0].encryption_tag, vault_mod.L3_ENCRYPTION_TAG)
                self.assertEqual(hits[0].title, secret_title)
                self.assertIn("CH_8841209", hits[0].body)

            raw_db = db_path.read_bytes()
            self.assertNotIn(secret_title.encode("utf-8"), raw_db)
            self.assertNotIn(b"SUPER_SECRET_PASSPORT_NUMBER_CH_8841209", raw_db)

    def test_10_l3_burnable_hmac_tamper_detection(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            db_path = Path(td) / "vault.sqlite3"
            with vault_mod.SovereignKnowledgeVault(db_path) as vault:
                vault.ingest_documents(
                    [
                        vault_mod.KnowledgeDocument(
                            external_id="l3_tamper_doc",
                            pack_category=vault_mod.L3_BURNABLE_CATEGORY,
                            title="Sensitive Key Note",
                            tags="tamper test",
                            body="Confidential biometric pin reminder ALPHA_9911.",
                        )
                    ]
                )
                row = vault._conn.execute(
                    "SELECT doc_id, body_blob FROM documents WHERE external_id = 'l3_tamper_doc'"
                ).fetchone()
                corrupted = bytearray(row["body_blob"])
                corrupted[0] ^= 0x80
                vault._conn.execute(
                    "UPDATE documents SET body_blob = ? WHERE doc_id = ?",
                    (bytes(corrupted), row["doc_id"]),
                )
                vault._conn.commit()
                with self.assertRaises(vault_mod.VaultIntegrityError):
                    vault.query("ALPHA_9911", categories=[vault_mod.L3_BURNABLE_CATEGORY])

    def test_11_l3_burnable_instant_wipe_leaves_zero_personal_rows_and_leaks(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            db_path = Path(td) / "vault.sqlite3"
            docs, l3_markers = vault_mod.build_benchmark_knowledge_corpus(docs_per_pack=10)
            with vault_mod.SovereignKnowledgeVault(db_path) as vault:
                vault.ingest_documents(docs)
                counts_before = vault.count_by_category()
                self.assertEqual(counts_before[vault_mod.L3_BURNABLE_CATEGORY], 10)

                receipt = vault.burn_l3_personal_memory(verify_secret_markers=l3_markers)
                self.assertEqual(receipt.wiped_documents, 10)
                self.assertEqual(receipt.remaining_l3_documents, 0)
                self.assertEqual(receipt.remaining_l3_fts_rows, 0)
                self.assertTrue(receipt.key_zeroized)
                self.assertEqual(receipt.raw_db_secret_leaks, 0)
                self.assertEqual(receipt.preserved_reference_documents, 40)
                self.assertEqual(receipt.egress_bytes, 0)

                self.assertEqual(vault.count_by_category()[vault_mod.L3_BURNABLE_CATEGORY], 0)
                self.assertEqual(
                    vault.query("passport consulate", categories=[vault_mod.L3_BURNABLE_CATEGORY]),
                    [],
                )
                self.assertEqual(vault.query("CONFIDENTIAL_L3_MARKER_PASSPORT"), [])
                # Reference packs remain fully intact & searchable
                self.assertTrue(vault.query("epinephrine anaphylaxis"))
                # New L3 ingest after burn must fail closed
                with self.assertRaises(vault_mod.VaultLockedError):
                    vault.ingest_documents(
                        [
                            vault_mod.KnowledgeDocument(
                                external_id="post_burn_l3",
                                pack_category=vault_mod.L3_BURNABLE_CATEGORY,
                                title="Blocked",
                                tags="blocked",
                                body="Should fail after zeroization",
                            )
                        ]
                    )

    def test_12_vault_rejects_unknown_pack_category(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            with vault_mod.SovereignKnowledgeVault(Path(td) / "v.db") as vault:
                with self.assertRaises(ValueError):
                    vault.ingest_documents(
                        [
                            vault_mod.KnowledgeDocument(
                                external_id="bad_cat",
                                pack_category="cloud_telemetry_upload",
                                title="Bad",
                                tags="bad",
                                body="Not allowed",
                            )
                        ]
                    )
                with self.assertRaises(ValueError):
                    vault.query("test", categories=["nonexistent_pack"])


class TestFlashStorageGuardAndCLI(unittest.TestCase):
    def test_13_flash_reserve_guard_8gib_and_10pct_fail_closed(self) -> None:
        guard = vault_mod.FlashStorageGuard()
        self.assertEqual(guard.required_reserve_gb(64.0), 8.0)
        self.assertEqual(guard.required_reserve_gb(80.0), 8.0)
        self.assertEqual(guard.required_reserve_gb(128.0), 12.8)
        self.assertEqual(guard.required_reserve_gb(256.0), 25.6)
        self.assertEqual(guard.required_reserve_gb(512.0), 51.2)

        # Exact boundary passes (16 - 8 = 8.0 >= 8.0)
        ok = guard.enforce_allocation(total_storage_gb=64.0, free_storage_gb=16.0, requested_pack_gb=8.0)
        self.assertTrue(ok.allowed)
        self.assertEqual(ok.post_install_free_gb, 8.0)

        # Even 0.01 GiB over reserve fails closed
        with self.assertRaises(vault_mod.FlashQuotaViolationError):
            guard.enforce_allocation(total_storage_gb=64.0, free_storage_gb=16.0, requested_pack_gb=8.01)

        # 10% rule on 256 GiB phone (reserve = 25.6 GiB)
        with self.assertRaises(vault_mod.FlashQuotaViolationError):
            guard.enforce_allocation(total_storage_gb=256.0, free_storage_gb=30.0, requested_pack_gb=4.5)

        # Invalid free > total fails closed
        with self.assertRaises(vault_mod.FlashQuotaViolationError):
            guard.evaluate_allocation(total_storage_gb=64.0, free_storage_gb=100.0, requested_pack_gb=1.0)

    def test_14_standard_tier_recommendations_16_64_128_256_gib(self) -> None:
        guard = vault_mod.FlashStorageGuard()
        recs = guard.recommend_standard_tiers()
        self.assertEqual([r.free_storage_gb for r in recs], [16.0, 64.0, 128.0, 256.0])
        self.assertEqual(
            [r.tier_label for r in recs],
            ["16GiB_free", "64GiB_free", "128GiB_free", "256GiB_free"],
        )
        for rec in recs:
            self.assertTrue(rec.includes_100_lora_library)
            self.assertEqual(set(rec.covered_categories), set(vault_mod.CANONICAL_PACK_CATEGORIES))
            self.assertGreaterEqual(rec.post_install_free_gb, rec.required_reserve_gb)
            self.assertGreater(rec.headroom_above_reserve_gb, 0.0)
            self.assertEqual(rec.egress_bytes, 0)

    def test_15_low_storage_graceful_degradation_never_breaches_reserve(self) -> None:
        guard = vault_mod.FlashStorageGuard()
        # 64 GiB phone with only 7.5 GiB free -> below 8.0 GiB OS/mmap reserve!
        with self.assertRaises(vault_mod.FlashQuotaViolationError):
            guard.recommend_bundle(free_storage_gb=7.5, total_storage_gb=64.0)

        # 64 GiB phone with 10.0 GiB free -> max 2.0 GiB installable, fits essential packs safely
        rec = guard.recommend_bundle(free_storage_gb=10.0, total_storage_gb=64.0)
        self.assertEqual(rec.tier_label, "constrained_essential")
        self.assertTrue(rec.includes_100_lora_library)
        self.assertLessEqual(rec.recommended_total_gb, 2.0)
        self.assertGreaterEqual(rec.post_install_free_gb, 8.0)

    def test_16_zero_network_egress_socket_guard(self) -> None:
        def _forbid_network(*args: object, **kwargs: object) -> object:
            raise AssertionError("NETWORK_EGRESS_FORBIDDEN_IN_SOVEREIGN_VAULT")

        with mock.patch.object(socket, "socket", side_effect=_forbid_network), mock.patch.object(
            urllib.request, "urlopen", side_effect=_forbid_network
        ):
            summary = vault_mod.run_full_benchmark(
                adapter_count=100,
                materialize_count=4,
                mount_trials=6,
                docs_per_pack=10,
                query_passes=1,
            )
            self.assertEqual(summary["egress_bytes"], 0)
            self.assertTrue(summary["all_gates_pass"])

    def test_17_benchmark_cli_json_and_artifact_files(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "artifacts"
            stdout_buf = io.StringIO()
            with contextlib.redirect_stdout(stdout_buf):
                rc = vault_mod.main(
                    [
                        "--run-benchmark",
                        "--out-dir",
                        str(out_dir),
                        "--json",
                        "--adapter-count",
                        "100",
                        "--materialize-count",
                        "4",
                        "--mount-trials",
                        "6",
                        "--docs-per-pack",
                        "12",
                        "--query-passes",
                        "2",
                    ]
                )
            self.assertEqual(rc, 0)
            parsed = json.loads(stdout_buf.getvalue())
            self.assertTrue(parsed["all_gates_pass"])
            self.assertEqual(parsed["egress_bytes"], 0)
            self.assertEqual(parsed["lora_flash_library"]["catalog_adapter_count"], 100)
            self.assertEqual(
                parsed["sovereign_knowledge_vault"]["l3_burn_receipt"]["remaining_l3_documents"], 0
            )

            summary_file = out_dir / "summary.json"
            report_file = out_dir / "report.md"
            self.assertTrue(summary_file.is_file())
            self.assertTrue(report_file.is_file())
            disk_summary = json.loads(summary_file.read_text(encoding="utf-8"))
            self.assertEqual(disk_summary["schema_version"], "sovereign_flash_vault_benchmark_v1")
            report_text = report_file.read_text(encoding="utf-8")
            self.assertIn("LoraFlashLibrary", report_text)
            self.assertIn("SovereignKnowledgeVault", report_text)
            self.assertIn("FlashStorageGuard", report_text)

    def test_18_stdlib_only_imports_no_third_party_deps(self) -> None:
        script_path = SCRIPTS_DIR / "sovereign_flash_vault_manager.py"
        tree = ast.parse(script_path.read_text(encoding="utf-8"))
        allowed_stdlib = {
            "__future__",
            "argparse",
            "collections",
            "dataclasses",
            "hashlib",
            "hmac",
            "json",
            "math",
            "os",
            "pathlib",
            "re",
            "secrets",
            "sqlite3",
            "statistics",
            "struct",
            "sys",
            "tempfile",
            "time",
            "typing",
            "zlib",
        }
        imported: set = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    imported.add(alias.name.split(".")[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                imported.add(node.module.split(".")[0])
        unexpected = imported - allowed_stdlib
        self.assertEqual(unexpected, set(), f"Unexpected non-stdlib imports: {unexpected}")


if __name__ == "__main__":
    unittest.main()
