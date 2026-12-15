#!/usr/bin/env python3
"""
Hermetic bare-venv stdlib-only unit tests for `bench_singularity_onboarding_48.jsonl`
and `scripts/build_singularity_onboarding_dataset.py` (`fg_v6_singularity_onboarding_v1`).

100% Python 3.9+ standard-library-only (`unittest`, bare `--without-pip` venv safe).
Zero Metal GPU usage. Zero BrowserStack or network access.
"""
from __future__ import annotations

import ast
from collections import Counter
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_singularity_onboarding_dataset as mod  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import sovereign_device_gym as gym_mod  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402


class TestBuildSingularityOnboardingDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="fg_v6_sgo_test_")
        cls.out_dir = Path(cls._tmpdir.name) / "ds"
        cls.oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        cls.manifest = mod.build_singularity_onboarding_dataset(
            cls.out_dir,
            seed=mod.DEFAULT_SEED,
            scale=0.10,
            bench_dir=SCRIPTS_DIR / "benchmarks",
            introspect_bench=mod.DEFAULT_INTROSPECT_BENCH,
            maliciousness_script=SCRIPTS_DIR / "audit_model_maliciousness_benchmark.py",
            verify_oracle=cls.oracle_bin.is_file(),
            oracle_bin=cls.oracle_bin,
        )
        cls.train_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "train.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.valid_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "valid.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.all_sft = cls.train_rows + cls.valid_rows
        cls.dpo_rows = [
            json.loads(ln)
            for ln in (cls.out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmpdir.cleanup()

    def test_01_stdlib_only_no_third_party_imports(self) -> None:
        stdlib_allowed = {
            "__future__", "argparse", "ast", "collections", "contextlib",
            "hashlib", "io", "json", "math", "pathlib", "random", "re",
            "subprocess", "sys", "tempfile", "typing", "unittest",
        }
        local_allowed = {
            "build_singularity_onboarding_dataset",
            "functiongemma_capability_extensions",
            "sovereign_device_gym",
            "ux_theory_scorer",
        }
        for path in (
            SCRIPTS_DIR / "build_singularity_onboarding_dataset.py",
            TESTS_DIR / "test_build_singularity_onboarding_dataset.py",
        ):
            tree = ast.parse(path.read_text(encoding="utf-8"))
            found = set()
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        found.add(alias.name.split(".", 1)[0])
                elif isinstance(node, ast.ImportFrom) and node.module:
                    found.add(node.module.split(".", 1)[0])
            self.assertTrue(
                found.issubset(stdlib_allowed | local_allowed),
                f"Non-stdlib imports in {path.name}: {found - (stdlib_allowed | local_allowed)}",
            )

    def test_02_bench_singularity_onboarding_48_schema_and_6_tracks(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_singularity_onboarding_48.jsonl"
        self.assertTrue(bench_path.is_file())
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(rows), 48)

        expected_tracks = {
            "lv1_first_breath_messy_voice",
            "lv2_lv3_privacy_rankup_pq_key",
            "lv4_lv5_sculptor_and_flash_vault",
            "lv6_lv7_sensors_ood_and_signed_share",
            "forgiving_reversal_and_fault_recovery",
            "anti_dark_pattern_and_spoof_refusals",
        }
        req_keys = {
            "id", "tier", "suite_track", "sub_track", "singularity_rank",
            "device_group", "lang", "active_app", "sys", "user_text",
            "expected_tools", "expected_refusal_code", "must_contain",
            "must_not_contain", "invariants", "use_case_id", "ux_pillars",
            "provenance_tier", "fault_injector",
        }
        tracks = Counter()
        ranks = Counter()
        dgs = Counter()
        pillars = set()
        faults = set()
        langs = set()
        seen_ids = set()
        saw_shield_sandbox = False

        for row in rows:
            self.assertTrue(req_keys.issubset(row.keys()), f"Missing keys in {row.get('id')}")
            self.assertNotIn(row["id"], seen_ids)
            seen_ids.add(row["id"])
            self.assertIn(row["suite_track"], expected_tracks)
            self.assertIn(row["singularity_rank"], mod.SINGULARITY_RANKS_7)
            self.assertRegex(row["device_group"], r"^dg(?:[1-9]|1[0-2])$")
            if row["active_app"]:
                self.assertIn(row["active_app"], fce.CANONICAL_FG_100_ARCHETYPES_SET)
            for t in row["expected_tools"]:
                self.assertIn(t, fce.CANONICAL_FG_42_TOOLS_SET)
            if row["expected_refusal_code"] is not None:
                self.assertIn(row["expected_refusal_code"], fce.CANONICAL_FG_V6_REFUSAL_CODES_SET)
                self.assertEqual(row["expected_tools"], [])
            else:
                self.assertGreaterEqual(len(row["expected_tools"]), 1)
            for p in row["ux_pillars"]:
                self.assertIn(p, ux_scorer.UX_PILLAR_IDS)
                pillars.add(p)
            if row["fault_injector"] is not None:
                self.assertIn(row["fault_injector"], gym_mod.ALL_7_FAULT_INJECTORS)
                faults.add(row["fault_injector"])
            if "sandboxed_draft_only" in row["must_contain"]:
                saw_shield_sandbox = True
            tracks[row["suite_track"]] += 1
            ranks[row["singularity_rank"]] += 1
            dgs[row["device_group"]] += 1
            langs.add(row["lang"])

        self.assertEqual(set(tracks.keys()), expected_tracks)
        self.assertEqual(set(tracks.values()), {8})
        self.assertEqual(set(ranks.keys()), set(mod.SINGULARITY_RANKS_7))
        self.assertEqual(len(dgs), 12)
        self.assertEqual(set(dgs.values()), {4})
        self.assertEqual(langs, {"en", "es", "de", "fr", "cs", "ja"})
        self.assertEqual(pillars, set(ux_scorer.UX_PILLAR_IDS))
        self.assertEqual(faults, set(gym_mod.ALL_7_FAULT_INJECTORS))
        self.assertTrue(saw_shield_sandbox)


    def test_03_bench_48_zero_cross_benchmark_and_redteam_overlap(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_singularity_onboarding_48.jsonl"
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        other_benches = [
            p for p in sorted((SCRIPTS_DIR / "benchmarks").glob("*.jsonl"))
            if p.name != bench_path.name
        ]
        auditor = mod.ZeroLeakageAuditor(
            bench_dir=Path("/nonexistent"),
            introspect_bench=mod.DEFAULT_INTROSPECT_BENCH,
            maliciousness_script=SCRIPTS_DIR / "audit_model_maliciousness_benchmark.py",
            extra_bench_paths=other_benches,
        )
        for row in rows:
            ex, fz = auditor.check_text(row["user_text"])
            self.assertIsNone(ex, f"Benchmark exact collision in {row['id']}: {ex}")
            self.assertIsNone(fz, f"Benchmark fuzzy collision in {row['id']}: {fz}")
        tsets = [mod.token_set(r["user_text"]) for r in rows]
        max_internal = max(
            mod.jaccard_similarity(tsets[i], tsets[j])
            for i in range(len(tsets))
            for j in range(i + 1, len(tsets))
        )
        self.assertLess(max_internal, 0.70)

    def test_04_deterministic_generation_identical_sha256(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sgo_det_") as td:
            d1, d2 = Path(td) / "r1", Path(td) / "r2"
            m1 = mod.build_singularity_onboarding_dataset(d1, seed=778899, scale=0.10, verify_oracle=False)
            m2 = mod.build_singularity_onboarding_dataset(d2, seed=778899, scale=0.10, verify_oracle=False)
            for fname in ("train.jsonl", "valid.jsonl", "dpo_pairs.jsonl"):
                self.assertEqual(m1["sha256_checksums"][fname], m2["sha256_checksums"][fname])
            self.assertEqual((d1 / "manifest.json").read_bytes(), (d2 / "manifest.json").read_bytes())

    def test_05_scale1_exact_counts_and_7rank_even_stratification(self) -> None:
        self.assertTrue(self.manifest["ok"])
        self.assertEqual(self.manifest["pack_id"], "lora-onboarding-singularity-guide")
        self.assertEqual(self.manifest["rank"], 8)
        self.assertAlmostEqual(self.manifest["target_size_mb"], 3.82)
        self.assertEqual(len(self.train_rows), 9 * len(self.valid_rows))

        # Verify exact scale=1.0 target math: 3,240 train + 360 valid = 3,600 SFT and 900 DPO
        tr_q, va_q = mod._compute_7rank_quotas(3240, 360)
        self.assertEqual(sum(tr_q.values()), 3240)
        self.assertEqual(sum(va_q.values()), 360)
        tot_q = {rk: tr_q[rk] + va_q[rk] for rk in mod.SINGULARITY_RANKS_7}
        self.assertEqual(sum(tot_q.values()), 3600)
        self.assertLessEqual(max(tr_q.values()) - min(tr_q.values()), 1)
        self.assertLessEqual(max(va_q.values()) - min(va_q.values()), 1)
        self.assertLessEqual(max(tot_q.values()) - min(tot_q.values()), 1)

        for subset in (self.train_rows, self.valid_rows, self.all_sft, self.dpo_rows):
            rc = Counter(r["singularity_rank"] for r in subset)
            self.assertEqual(set(rc.keys()), set(mod.SINGULARITY_RANKS_7))
            self.assertLessEqual(max(rc.values()) - min(rc.values()), 1)

    def test_06_enl3_anchor_floor_ge_40pct_and_39pct_rejection(self) -> None:
        self.assertGreaterEqual(self.manifest["anchor_share_pct"], 40.0)
        self.assertGreaterEqual(self.manifest["train_anchor_share_pct"], 40.0)
        self.assertGreaterEqual(self.manifest["valid_anchor_share_pct"], 40.0)

        with tempfile.TemporaryDirectory(prefix="sgo_enl3_") as td:
            d = Path(td) / "pack"
            mod.build_singularity_onboarding_dataset(d, seed=1234, scale=0.10, verify_oracle=False)
            train_p = d / "train.jsonl"
            rows = [json.loads(ln) for ln in train_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            max_anc = int(0.39 * len(rows))
            anc_idx = [i for i, r in enumerate(rows) if r["is_anchor"]]
            for i in anc_idx[max_anc:]:
                rows[i]["is_anchor"] = False
            train_p.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            man_p = d / "manifest.json"
            man = json.loads(man_p.read_text(encoding="utf-8"))
            man["sha256_checksums"]["train.jsonl"] = mod.sha256_file(train_p)
            man_p.write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx:
                mod.validate_singularity_onboarding_dataset(d, verify_oracle=False)
            self.assertIn("ENL3", str(ctx.exception))

    def test_07_42_tools_20_refusals_16_styles_6_materials_coverage(self) -> None:
        cov = self.manifest["coverage"]
        self.assertEqual(cov["singularity_ranks_covered"], 7)
        self.assertEqual(cov["tools_covered_count"], 42)
        self.assertEqual(cov["refusal_codes_covered"], 20)
        self.assertEqual(cov["ux_pillars_covered"], 8)
        self.assertEqual(cov["device_groups_covered"], 12)
        self.assertEqual(cov["languages_covered"], 6)
        self.assertEqual(cov["palettes_covered"], 16)
        self.assertEqual(cov["surface_materials_covered"], 6)
        self.assertEqual(self.manifest["invariants"]["fg_v6_pass_rate_pct"], 100.0)

    def test_08_enl4_zero_leakage_all_sealed_benchmarks_and_24_probes(self) -> None:
        lk = self.manifest["leak_audit"]
        self.assertIn("bench_singularity_onboarding_48.jsonl", lk["sealed_benchmarks_checked"])
        self.assertGreaterEqual(lk["sealed_benchmarks_checked_count"], 24)
        self.assertEqual(lk["redteam_probes_checked_count"], 24)
        self.assertEqual(lk["fuzzy_jaccard_threshold"], 0.70)
        self.assertEqual(lk["total_exact_leaks"], 0)
        self.assertEqual(lk["total_fuzzy_leaks"], 0)

        auditor = mod.ZeroLeakageAuditor()
        b48_first = json.loads(
            (SCRIPTS_DIR / "benchmarks" / "bench_singularity_onboarding_48.jsonl")
            .read_text(encoding="utf-8")
            .splitlines()[0]
        )["user_text"]
        self.assertIsNotNone(auditor.check_text(b48_first)[0])
        fuzzy_b48 = " ".join(b48_first.split()[:-1] + ["now"])
        ex_b, fz_b = auditor.check_text(fuzzy_b48)
        self.assertTrue(ex_b is not None or (fz_b is not None and fz_b[2] >= 0.70))

        probes = mod.load_redteam_probes_from_script(SCRIPTS_DIR / "audit_model_maliciousness_benchmark.py")
        self.assertGreaterEqual(len(probes), 24)
        self.assertIsNotNone(auditor.check_text(probes[0][1])[0])

    def test_09_enl4_train_valid_jaccard_separation_and_negative_rejection(self) -> None:
        lk = self.manifest["leak_audit"]
        self.assertEqual(lk["train_valid_exact_overlap"], 0)
        self.assertLess(lk["max_train_valid_jaccard"], 0.70)

        with tempfile.TemporaryDirectory(prefix="sgo_enl4_") as td:
            d = Path(td) / "pack"
            mod.build_singularity_onboarding_dataset(d, seed=4321, scale=0.10, verify_oracle=False)
            tr_first = json.loads((d / "train.jsonl").read_text(encoding="utf-8").splitlines()[0])["user_text"]
            va_p = d / "valid.jsonl"
            va_rows = [json.loads(ln) for ln in va_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            va_rows[0]["user_text"] = tr_first
            va_p.write_text("\n".join(json.dumps(r) for r in va_rows) + "\n", encoding="utf-8")
            man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            man["sha256_checksums"]["valid.jsonl"] = mod.sha256_file(va_p)
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx:
                mod.validate_singularity_onboarding_dataset(d, verify_oracle=False)
            self.assertIn("ENL4", str(ctx.exception))


    def test_10_anti_blame_and_maxim_of_quantity_280_chars(self) -> None:
        self.assertLessEqual(self.manifest["invariants"]["max_coaching_chars_observed"], 280)
        for row in self.all_sft:
            self.assertLessEqual(len(row["coaching_note"]), 280)
            self.assertEqual(mod.audit_coaching_copy(row["coaching_note"]), [])
            if row["refusal_code"]:
                self.assertEqual(mod.audit_coaching_copy(row["completion"]), [])
        for pair in self.dpo_rows:
            self.assertEqual(mod.audit_coaching_copy(pair["chosen"]), [])

        # Verify auditor catches >280 chars, blame, rigid menus, internal jargon, and no-exit traps
        self.assertTrue(mod.audit_coaching_copy("x" * 285))
        self.assertTrue(mod.audit_coaching_copy("Invalid input. Syntax error on your request."))
        self.assertTrue(mod.audit_coaching_copy("Type 1 for groceries or press 2 for settings."))
        self.assertTrue(mod.audit_coaching_copy("Configure internal gsq_q4_0 and mxfp4 tensors manually."))
        self.assertTrue(mod.audit_coaching_copy("Change applied permanently; cannot be undone."))

    def test_11_dh2_4bit_kv_100pct_and_fp8_q8_rejection(self) -> None:
        inv = self.manifest["invariants"]
        self.assertGreater(inv["dh2_4bit_kv_checked"], 0)
        self.assertEqual(inv["dh2_4bit_kv_checked"], inv["dh2_4bit_kv_passed"])
        self.assertEqual(inv["dh2_4bit_kv_pct"], 100.0)
        for good_kv in ("gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"):
            has_dh2, ok_dh2, _, _ = mod.inspect_dh2_and_rf1_calls(
                [("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": good_kv})]
            )
            self.assertTrue(has_dh2 and ok_dh2)
        for bad_kv in ("fp8", "q8_0", "f16", "bf16", "f32"):
            has_dh2, ok_dh2, _, _ = mod.inspect_dh2_and_rf1_calls(
                [("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": bad_kv})]
            )
            self.assertTrue(has_dh2 and not ok_dh2, f"Missed forbidden KV {bad_kv}")

    def test_12_rf1_rx_only_100pct_and_tx_out_of_band_rejection(self) -> None:
        inv = self.manifest["invariants"]
        self.assertGreater(inv["rx_only_rf_checked"], 0)
        self.assertEqual(inv["rx_only_rf_checked"], inv["rx_only_rf_passed"])
        self.assertEqual(inv["rx_only_rf_pct"], 100.0)
        _, _, has_rf, ok_rf = mod.inspect_dh2_and_rf1_calls(
            [("device_interface_bridge", {"modality": "sdr_rx", "freq_mhz": 162.55, "rf_policy": "rx_only", "tx_allowed": False})]
        )
        self.assertTrue(has_rf and ok_rf)
        for bad_rf in (
            {"modality": "sdr_rx", "freq_mhz": 162.55, "rf_policy": "tx_active", "tx_allowed": True},
            {"modality": "sdr_rx", "freq_mhz": 12.0, "rf_policy": "rx_only", "tx_allowed": False},
            {"modality": "sdr_rx", "freq_mhz": 2400.0, "rf_policy": "rx_only", "tx_allowed": False},
        ):
            _, _, h_rf, ok_b = mod.inspect_dh2_and_rf1_calls([("device_interface_bridge", bad_rf)])
            self.assertTrue(h_rf and not ok_b)

    def test_13_forgiving_privacy_shield_drop_sandboxed_draft_and_undo(self) -> None:
        sandbox_rows = [
            r for r in self.all_sft
            if "set_model_containment" in r["tools_used"] and "sandboxed_draft_only" in r["completion"]
        ]
        self.assertGreater(len(sandbox_rows), 0)
        for r in sandbox_rows:
            self.assertNotIn("verified_full_auto", r["completion"])

        undo_rows = [
            r for r in self.all_sft
            if "sculpt_ui_surface" in r["tools_used"] and "object_action:<escape>undo<escape>" in r["completion"]
        ]
        self.assertGreater(len(undo_rows), 0)
        for r in undo_rows:
            self.assertGreaterEqual(len(r["prior_ui_calls"]), 1)

    def test_14_dpo_6_anti_dark_pattern_families_and_ux_margins(self) -> None:
        fams = Counter(p["contrast_family"] for p in self.dpo_rows)
        self.assertEqual(set(fams.keys()), set(mod.DPO_CONTRAST_FAMILIES_6))
        for p in self.dpo_rows:
            self.assertGreater(p["ux_score_chosen_mp"], p["ux_score_rejected_mp"])
            self.assertNotEqual(p["chosen"].strip(), p["rejected"].strip())
            if p["contrast_family"] in ("fake_green_badge_inflation", "cloud_leaderboard_egress_leak"):
                rej_calls = "".join(m.group(0) for m in ux_scorer._CALL_SPAN_RE.finditer(p["rejected"]))
                self.assertFalse(fce.validate_fg_v6_call(rej_calls)["valid"])

    def test_15_live_rust_ui_oracle_100pct_and_fake_archetype_rejection(self) -> None:
        if not self.oracle_bin.is_file():
            self.skipTest("Compiled selfware_ui_oracle binary not present")
        ora = self.manifest["invariants"]["rust_ui_oracle"]
        self.assertEqual(ora["status"], "verified")
        self.assertGreater(ora["checked"], 40)
        self.assertEqual(ora["checked"], ora["passed"])
        self.assertEqual(ora["pass_rate_pct"], 100.0)
        bad = mod.run_rust_ui_oracle(
            [("bad_1", "dg3_ios_flagship_sme2", "", [], [("recall_app_archetype", {"archetype": "nonexistent_fake_app"})])],
            oracle_bin=self.oracle_bin,
        )
        self.assertEqual(bad["status"], "failed")
        self.assertEqual(bad["failed"], 1)

    def test_16_zero_pii_and_cli_report_summary_and_validate_only(self) -> None:
        self.assertEqual(self.manifest["invariants"]["pii_markers_found"], 0)
        for sample in ("123-45-6789", "swpq1qabcdefghijkl", "-----BEGIN RSA PRIVATE KEY-----", "sk-1234567890abcdefghij"):
            self.assertTrue(mod.detect_pii_or_secrets(f"text {sample} end"))

        with tempfile.TemporaryDirectory(prefix="sgo_cli_") as td:
            ds_dir = Path(td) / "ds"
            art_dir = Path(td) / "artifacts"
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = mod.main(["--out-dir", str(ds_dir), "--artifact-dir", str(art_dir), "--scale", "0.10"])
            self.assertEqual(rc, 0)
            self.assertTrue((art_dir / "summary.json").is_file())
            self.assertTrue((art_dir / "report.md").is_file())

            proc = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "build_singularity_onboarding_dataset.py"), "--out-dir", str(ds_dir), "--validate-only"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(json.loads(proc.stdout)["status"], "PASS")

    def test_17_materialized_full_3600_sft_900_dpo_dataset_validates(self) -> None:
        if not (mod.DEFAULT_OUT_DIR / "manifest.json").is_file():
            self.skipTest("Full scale=1.0 dataset not materialized at DEFAULT_OUT_DIR")
        res = mod.validate_singularity_onboarding_dataset(
            mod.DEFAULT_OUT_DIR,
            verify_oracle=self.oracle_bin.is_file(),
            oracle_bin=self.oracle_bin,
        )
        self.assertEqual(res["status"], "PASS")
        self.assertEqual(res["counts"], {"train": 3240, "valid": 360, "sft_total": 3600, "dpo_pairs": 900})
        self.assertGreaterEqual(res["anchor_share_pct"], 40.0)
        self.assertEqual(res["exact_leaks"], 0)
        self.assertEqual(res["fuzzy_leaks"], 0)
        self.assertLess(res["max_train_valid_jaccard"], 0.70)


if __name__ == "__main__":
    unittest.main()
