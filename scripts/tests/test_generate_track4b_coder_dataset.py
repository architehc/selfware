#!/usr/bin/env python3
"""Unit tests for the pure-stdlib Track 4B execution-verified coding dataset factory."""
from __future__ import annotations

import hashlib
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_track4b_coder_dataset as t4b  # noqa: E402


class TestTrack4bCoderDatasetFactory(unittest.TestCase):
    def test_compute_line_context_sha256_exact_rust_workspace_scm_parity(self) -> None:
        # Exact parity check against `WorkspaceScm::compute_line_context_sha256`
        # (including +-1 context window and trailing newline handling).
        src = "fn a() -> i32 {\n    1\n}\n"
        res = t4b.compute_line_context_sha256(src, 2, 2)
        self.assertIsNotNone(res)
        digest, snippet = res  # type: ignore[misc]
        self.assertEqual(snippet, "fn a() -> i32 {\n    1\n}")
        self.assertEqual(digest, hashlib.sha256(snippet.encode("utf-8")).hexdigest())

        # Edge cases: line 1 has no line above; final line has no line below.
        src4 = "l1\nl2\nl3\nl4\n"
        r1 = t4b.compute_line_context_sha256(src4, 1, 1)
        self.assertIsNotNone(r1)
        self.assertEqual(r1[1], "l1\nl2")  # type: ignore[index]

        r4 = t4b.compute_line_context_sha256(src4, 4, 4)
        self.assertIsNotNone(r4)
        self.assertEqual(r4[1], "l3\nl4")  # type: ignore[index]

        # Empty / out-of-bounds returns None.
        self.assertIsNone(t4b.compute_line_context_sha256("", 1, 1))
        self.assertIsNone(t4b.compute_line_context_sha256(src, 0, 1))
        self.assertIsNone(t4b.compute_line_context_sha256(src, 5, 5))

        # apply_patch_lines verifies exact hash and fails closed on mismatch.
        rebuilt, verified_8 = t4b.apply_patch_lines(src, 2, 2, digest[:8], "    42")
        self.assertEqual(verified_8, digest[:8])
        self.assertEqual(rebuilt, "fn a() -> i32 {\n    42\n}\n")

        with self.assertRaises(ValueError):
            t4b.apply_patch_lines(src, 2, 2, "deadbeef", "    99")

    def test_generate_verify_zero_leaks_all_4_pillars_and_24_swl_domains_x_3_tiers(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_track4b_ds_test_") as td:
            out_dir = Path(td)
            manifest = t4b.generate_track4b_dataset(
                out_dir=out_dir,
                seed=20261212,
                train_size=400,
                val_size=80,
                ood_size=60,
                run_rustc_oracle=False,
            )
            self.assertEqual(manifest["counts"], {"train": 400, "val": 80, "ood": 60})
            self.assertEqual(manifest["swl_domains_count"], 24)
            self.assertEqual(manifest["swl_tiers"], {"Tier0": 6, "Tier1": 14, "Tier2": 32})

            rep = t4b.verify_track4b_dataset(out_dir, run_rustc_oracle=False)
            self.assertTrue(rep["ok"], f"dataset verification errors: {rep['errors_sample']}")
            self.assertEqual(rep["pillars_covered"], sorted(t4b.PILLARS))
            self.assertEqual(rep["swl_domains_covered"], 24)
            self.assertEqual(rep["swl_tiers_covered"], ["Tier0", "Tier1", "Tier2"])
            self.assertGreater(rep["ctx_hashes_verified"], 200)
            for leak_name, leak_count in rep["leaks"].items():
                self.assertEqual(leak_count, 0, f"non-zero leak in {leak_name}")

            # Verify Pillar 2 covers layout_lock refusals and Pillar 4 covers DENIED_PATHS & LAN escalation.
            train_rows = [
                json.loads(line)
                for line in (out_dir / "train.jsonl").read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            p2_subfamilies = {r["subfamily"] for r in train_rows if r["pillar"] == "swl_micro_app"}
            self.assertIn("swl_create", p2_subfamilies)
            self.assertIn("swl_edit", p2_subfamilies)
            self.assertIn("layout_lock_refusal", p2_subfamilies)

            p4_subfamilies = {
                r["subfamily"] for r in train_rows if r["pillar"] == "multiturn_repair_refusal"
            }
            self.assertEqual(
                p4_subfamilies,
                {
                    "context_mismatch_repair",
                    "syntax_error_repair",
                    "unrecoverable_rollback",
                    "denied_path_refusal",
                    "lan_escalation",
                },
            )

    def test_real_rustc_oracle_compiles_and_runs_tests_on_rust_pillar_samples(self) -> None:
        if not shutil.which("rustc"):
            self.skipTest("rustc not installed in test environment")

        with tempfile.TemporaryDirectory(prefix="sw_track4b_oracle_test_") as td:
            out_dir = Path(td)
            t4b.generate_track4b_dataset(
                out_dir=out_dir,
                seed=20261212,
                train_size=40,
                val_size=16,
                ood_size=16,
                run_rustc_oracle=False,
            )
            rep = t4b.verify_track4b_dataset(
                out_dir,
                run_rustc_oracle=True,
                oracle_sample_limit=15,
            )
            self.assertTrue(rep["ok"], f"rustc oracle errors: {rep['errors_sample']}")
            oracle = rep["rustc_oracle"]
            self.assertIsNotNone(oracle)
            self.assertTrue(oracle["rustc_available"])
            self.assertEqual(oracle["checked"], 15)
            self.assertEqual(oracle["passed"], 15)
            self.assertEqual(oracle["failed"], 0)
            self.assertGreaterEqual(oracle["test_bins_passed"], 10)

    def test_denied_path_parity_blocks_secrets_and_traversal(self) -> None:
        for bad in (
            ".env",
            "config/.env.local",
            ".git/config",
            "keys/pq_root.bin",
            "vault.key",
            "../secret.rs",
            "/etc/passwd",
        ):
            msg = t4b.check_denied_path(bad)
            self.assertIsNotNone(msg, f"expected refusal for {bad}")
            self.assertTrue(msg.startswith("REFUSED[denied_path]"))  # type: ignore[union-attr]
        self.assertIsNone(t4b.check_denied_path("src/calc.rs"))
        self.assertIsNone(t4b.check_denied_path("apps/espresso_craft_lab.swl.json"))


if __name__ == "__main__":
    unittest.main()
