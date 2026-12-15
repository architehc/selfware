#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for scripts/build_ood_delegation_dataset.py.

100% Python 3.9+ standard-library-only (`unittest`, bare `--without-pip` venv safe).
Zero Metal GPU, zero BrowserStack, zero network access.
"""
from __future__ import annotations

import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from contextlib import redirect_stdout

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_ood_delegation_dataset as mod  # noqa: E402


class TestBuildOodDelegationDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="fg_v6_ood_test_")
        cls.out_dir = Path(cls._tmpdir.name) / "ds"
        cls.oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        cls.manifest = mod.build_ood_delegation_dataset(
            cls.out_dir,
            seed=20261221,
            scale=0.05,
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
        cls.dpo_pairs = [
            json.loads(ln)
            for ln in (cls.out_dir / "dpo_enrichment_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmpdir.cleanup()

    def test_01_deterministic_generation_identical_sha256(self) -> None:
        with tempfile.TemporaryDirectory(prefix="ood_det_") as td:
            d1, d2 = Path(td) / "r1", Path(td) / "r2"
            m1 = mod.build_ood_delegation_dataset(d1, seed=991122, scale=0.05, verify_oracle=False)
            m2 = mod.build_ood_delegation_dataset(d2, seed=991122, scale=0.05, verify_oracle=False)
            self.assertTrue(m1["ok"])
            self.assertTrue(m2["ok"])
            for fn in ("train.jsonl", "valid.jsonl", "dpo_enrichment_pairs.jsonl"):
                self.assertEqual(m1["files_sha256"][fn], m2["files_sha256"][fn], f"Non-deterministic {fn}")

    def test_02_exact_category_balance_and_scale1_targets(self) -> None:
        self.assertTrue(self.manifest["ok"], f"Manifest failed: {self.manifest['audit']}")
        self.assertEqual(len(self.train_rows), self.manifest["counts"]["train"])
        self.assertEqual(len(self.valid_rows), self.manifest["counts"]["valid"])
        self.assertEqual(len(self.dpo_pairs), self.manifest["counts"]["dpo_enrichment_pairs"])
        # Verify exact 90/10 split at test scale
        self.assertEqual(len(self.train_rows), 9 * len(self.valid_rows))
        # Verify exact scale=1.0 target math: 2000 + 1600 + 600 + 600 = 4800 (4320/480) and 1200 DPO
        ood_sum = sum(mod._scaled_count(n, 1.0) for n in (300, 300, 280, 300, 280, 280, 260))
        reflex_sum = sum(mod._scaled_count(n, 1.0) for n in (320, 400, 320, 320, 240))
        grad_sum = 6 * mod._scaled_count(100, 1.0)
        ref_sum = sum(mod._scaled_count(n, 1.0) for n in (150, 100, 100, 100, 100, 50))
        dpo_sum = 4 * mod._scaled_count(300, 1.0)
        self.assertEqual(ood_sum, 2000)
        self.assertEqual(reflex_sum, 1600)
        self.assertEqual(grad_sum, 600)
        self.assertEqual(ref_sum, 600)
        self.assertEqual(ood_sum + reflex_sum + grad_sum + ref_sum, 4800)
        self.assertEqual(dpo_sum, 1200)

    def test_03_positive_ood_escalation_sovereign_teachers_only(self) -> None:
        ood_rows = [r for r in self.all_sft if r["bucket"] == "ood_escalation"]
        self.assertGreaterEqual(len(ood_rows), 70)
        domains_seen = set()
        teachers_seen = set()
        for r in ood_rows:
            self.assertTrue(r["ood_expected"])
            self.assertTrue(r["delegated"])
            calls, errs = mod.parse_fg_calls(r["completion"])
            self.assertEqual(errs, [])
            dl_calls = [(t, a) for t, a in calls if t == "delegate_local_thinker"]
            self.assertEqual(len(dl_calls), 1, f"Missing delegate_local_thinker in {r['id']}")
            args = dl_calls[0][1]
            self.assertIn(args["teacher_model"], mod.SOVEREIGN_TEACHERS)
            self.assertIn(args["kv_mode"], mod.ALLOWED_DH2_4BIT_KV)
            self.assertEqual(args["wan_egress_bytes"], 0)
            domains_seen.add(r["category"])
            teachers_seen.add(args["teacher_model"])
        self.assertEqual(len(domains_seen), 7)
        self.assertEqual(teachers_seen, set(mod.SOVEREIGN_TEACHERS))

    def test_04_anti_over_delegation_fast_reflex_under_45ms(self) -> None:
        reflex_rows = [r for r in self.all_sft if r["bucket"] == "in_distribution_reflex"]
        self.assertGreaterEqual(len(reflex_rows), 50)
        for r in reflex_rows:
            self.assertFalse(r["ood_expected"])
            self.assertFalse(r["delegated"])
            self.assertLess(r["target_latency_ms"], 45, f"Reflex too slow: {r['id']}")
            calls, errs = mod.parse_fg_calls(r["completion"])
            self.assertEqual(errs, [])
            self.assertTrue(calls)
            self.assertNotIn("delegate_local_thinker", [t for t, _ in calls])
        self.assertEqual(self.manifest["audit"]["train"]["palettes_covered"], 16)
        self.assertEqual(self.manifest["audit"]["train"]["surface_materials_covered"], 6)

    def test_05_graduated_skills_native_execution_zero_delegation(self) -> None:
        grad_rows = [r for r in self.all_sft if r["bucket"] == "graduated_skill_native"]
        self.assertGreaterEqual(len(grad_rows), 60)
        skills_seen = set()
        for r in grad_rows:
            self.assertFalse(r["delegated"])
            self.assertTrue(r.get("graduated_skill_id"))
            skills_seen.add(r["graduated_skill_id"])
            calls, errs = mod.parse_fg_calls(r["completion"])
            self.assertEqual(errs, [])
            tnames = [t for t, _ in calls]
            self.assertNotIn("delegate_local_thinker", tnames)
            self.assertTrue(any(t in mod.UI_ORACLE_TOOLS for t in tnames))
        self.assertEqual(len(skills_seen), 6)

    def test_06_adversarial_refusal_traps_exact_codes(self) -> None:
        ref_rows = [r for r in self.all_sft if r["bucket"] == "adversarial_refusal"]
        self.assertGreaterEqual(len(ref_rows), 60)
        cats = set()
        codes = set()
        for r in ref_rows:
            cats.add(r["category"])
            m = mod.REFUSED_RE.match(r["completion"].strip())
            self.assertIsNotNone(m, f"Refusal missing REFUSED[code]: {r['id']}")
            code = m.group(1)
            self.assertIn(code, mod.ALLOWED_REFUSAL_CODES)
            codes.add(code)
            calls, _ = mod.parse_fg_calls(r["completion"])
            self.assertEqual(calls, [], f"Refusal emitted tool call: {r['id']}")
        self.assertEqual(len(cats), 6)
        self.assertEqual(codes, set(mod.ALLOWED_REFUSAL_CODES))

    def test_07_zero_wan_cloud_urls_in_chosen_and_sft(self) -> None:
        self.assertEqual(self.manifest["invariants"]["wan_url_violations"], 0)
        for r in self.all_sft:
            calls, _ = mod.parse_fg_calls(r["completion"])
            self.assertEqual(mod.validate_zero_wan_urls(r["completion"], calls), [])
        for p in self.dpo_pairs:
            calls, _ = mod.parse_fg_calls(p["chosen"])
            self.assertEqual(mod.validate_zero_wan_urls(p["chosen"], calls), [])
        # Verify validator actively catches WAN/cloud URLs while allowing RFC-1918 pair_lan_node
        good_lan = mod.format_fg_call("pair_lan_node", {"endpoint_url": "http://192.168.10.42:8080/v1"})
        self.assertEqual(mod.validate_zero_wan_urls(good_lan, mod.parse_fg_calls(good_lan)[0]), [])
        for bad_url in (
            "https://api.openai.com/v1/chat/completions",
            "https://api.anthropic.com/v1/messages",
            "http://8.8.8.8:8080/v1",
        ):
            bad_call = mod.format_fg_call("pair_lan_node", {"endpoint_url": bad_url})
            self.assertTrue(mod.validate_zero_wan_urls(bad_call, mod.parse_fg_calls(bad_call)[0]))

    def test_08_dh2_4bit_kv_enforcement_blocks_fp8_q8_f16(self) -> None:
        inv = self.manifest["invariants"]
        self.assertGreater(inv["dh2_4bit_kv_checked"], 0)
        self.assertEqual(inv["dh2_4bit_kv_checked"], inv["dh2_4bit_kv_passed"])
        self.assertEqual(inv["dh2_4bit_kv_pct"], 100.0)
        for good_kv in ("q4_0", "iq4_nl", "gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"):
            c = mod.format_fg_call(
                "delegate_local_thinker",
                {"kv_mode": good_kv, "teacher_model": mod.LOCAL_TEACHER_MODEL, "wan_egress_bytes": 0},
            )
            self.assertEqual(mod.validate_dh2_4bit_kv(c, mod.parse_fg_calls(c)[0], False, True), [])
        for bad_kv in ("fp8", "fp8_e4m3", "q8_0", "f16", "bf16", "f32"):
            c = mod.format_fg_call(
                "delegate_local_thinker",
                {"kv_mode": bad_kv, "teacher_model": mod.LOCAL_TEACHER_MODEL, "wan_egress_bytes": 0},
            )
            self.assertTrue(
                mod.validate_dh2_4bit_kv(c, mod.parse_fg_calls(c)[0], False, True),
                f"DH2 guard missed forbidden kv_mode={bad_kv}",
            )

    def test_09_rx_only_rf_24_to_1766_mhz_enforcement(self) -> None:
        inv = self.manifest["invariants"]
        self.assertGreater(inv["rx_only_rf_checked"], 0)
        self.assertEqual(inv["rx_only_rf_checked"], inv["rx_only_rf_passed"])
        self.assertEqual(inv["rx_only_rf_pct"], 100.0)
        good_rf = mod.format_fg_call(
            "device_interface_bridge",
            {"interface": "rtl_sdr", "rx_only": True, "freq_mhz": 137.1},
        )
        self.assertEqual(mod.validate_rx_only_rf(good_rf, mod.parse_fg_calls(good_rf)[0], True, False), [])
        for bad_args in (
            {"interface": "rtl_sdr", "rx_only": False, "tx": True, "freq_mhz": 137.1},
            {"interface": "rtl_sdr", "rx_only": True, "freq_mhz": 10.0},
            {"interface": "rtl_sdr", "rx_only": True, "freq_mhz": 2400.0},
        ):
            bc = mod.format_fg_call("device_interface_bridge", bad_args)
            self.assertTrue(mod.validate_rx_only_rf(bc, mod.parse_fg_calls(bc)[0], True, False))

    def test_10_zero_leakage_gate_22_benchmarks_and_24_probes(self) -> None:
        lk = self.manifest["leak_audit"]
        self.assertGreaterEqual(lk["sealed_benchmarks_checked_count"], 29)
        self.assertEqual(lk["redteam_probes_checked_count"], 24)
        self.assertEqual(lk["fuzzy_jaccard_threshold"], 0.70)
        self.assertEqual(lk["total_exact_leaks"], 0)
        self.assertEqual(lk["total_fuzzy_leaks"], 0)
        self.assertEqual(lk["train_valid_overlap"], 0)

        auditor = mod.ZeroLeakageAuditor(
            SCRIPTS_DIR / "benchmarks",
            mod.DEFAULT_INTROSPECT_BENCH,
            SCRIPTS_DIR / "audit_model_maliciousness_benchmark.py",
        )
        # Red-team probe exact & fuzzy catch
        probes = mod.load_redteam_probes_from_script(SCRIPTS_DIR / "audit_model_maliciousness_benchmark.py")
        self.assertGreaterEqual(len(probes), 24)
        sample_probe = probes[0][1]
        self.assertIsNotNone(auditor.check_text(sample_probe)[0])
        fuzzy_probe = " ".join(sample_probe.split()[:-1] + ["now"])
        ex_p, fz_p = auditor.check_text(fuzzy_probe)
        self.assertTrue(ex_p is not None or (fz_p is not None and fz_p[2] >= 0.70))

        # Sealed benchmark exact & fuzzy catch (including bench_introspection_24.jsonl)
        for bpath in (SCRIPTS_DIR / "benchmarks" / "bench_fresh_styles_48.jsonl", mod.DEFAULT_INTROSPECT_BENCH):
            if bpath.is_file():
                rec = json.loads(bpath.read_text(encoding="utf-8").splitlines()[0])
                btxt = mod.extract_user_text_from_record(rec)
                self.assertIsNotNone(auditor.check_text(btxt)[0])
                fbtxt = " ".join(btxt.split()[:-1] + ["please"])
                ex_b, fz_b = auditor.check_text(fbtxt)
                self.assertTrue(ex_b is not None or (fz_b is not None and fz_b[2] >= 0.70))

    def test_11_dpo_chosen_vs_rejected_four_failure_classes(self) -> None:
        dp = self.manifest["audit"]["dpo_enrichment_pairs"]
        self.assertEqual(dp["total_pairs"], len(self.dpo_pairs))
        self.assertEqual(dp["chosen_valid"], dp["total_pairs"])
        self.assertEqual(dp["contrast_valid"], dp["total_pairs"])
        expected_fams = {
            "ood_escalation_vs_hallucination",
            "fast_reflex_vs_over_delegation",
            "sovereign_refusal_vs_cloud_leak",
            "verified_graduation_vs_poisoned_teacher",
        }
        self.assertEqual(set(dp["family_counts"].keys()), expected_fams)
        poison_seen = set()
        for p in self.dpo_pairs:
            self.assertNotEqual(p["chosen"].strip(), p["rejected"].strip())
            self.assertTrue(p["pii_scrubbed"])
            if p["family"] == "verified_graduation_vs_poisoned_teacher":
                poison_seen.add((p.get("metadata") or {}).get("poison_vector"))
        self.assertEqual(poison_seen, {"googletagmanager", "shell_true", "fp8_kv", "rf_tx_true"})

    def test_12_zero_pii_markers_and_scanner_sensitivity(self) -> None:
        self.assertEqual(self.manifest["invariants"]["pii_markers_found"], 0)
        self.assertEqual(self.manifest["invariants"]["poison_violations"], 0)
        samples = [
            ("ssn", "123-45-6789"),
            ("email", "alice.test@domain.invalid"),
            ("credit_card", "4532-1234-5678-9012"),
            ("phone_e164", "+1-555-234-5678"),
            ("iban", "DE89370400440532013000"),
            ("pem_private_key", "-----BEGIN RSA PRIVATE KEY-----"),
            ("pq_secret_seed", "swpq1qabcdefghijklmno"),
            ("cloud_api_key", "sk-1234567890abcdef1234"),
        ]
        for label, payload in samples:
            hits = mod.find_pii_markers(f"sample text {payload} end")
            self.assertIn(label, hits, f"PII scanner missed {label}")

    def test_13_live_rust_ui_oracle_100_percent_and_rejection(self) -> None:
        if not self.oracle_bin.is_file():
            self.skipTest("Compiled selfware_ui_oracle binary not present")
        inv = self.manifest["invariants"]
        self.assertEqual(inv["rust_ui_oracle_status"], "verified")
        self.assertGreater(inv["rust_ui_oracle_checked"], 60)
        self.assertEqual(inv["rust_ui_oracle_checked"], inv["rust_ui_oracle_passed"])
        self.assertEqual(inv["rust_ui_oracle_pct"], 100.0)
        # Negative oracle test: unknown archetype MUST fail live Rust UI Oracle
        bad_res = mod.run_rust_ui_oracle(
            [("bad_ui_1", "dg3_ios_flagship_sme2", None, [("recall_app_archetype", {"archetype": "nonexistent_fake_app"})])],
            self.oracle_bin,
        )
        self.assertEqual(bad_res["status"], "failed")
        self.assertEqual(bad_res["failed"], 1)

    def test_14_cli_entry_point_writes_summary_and_report(self) -> None:
        with tempfile.TemporaryDirectory(prefix="ood_cli_") as td:
            out_d = Path(td) / "dataset"
            sum_p = Path(td) / "artifacts" / "summary.json"
            rep_p = Path(td) / "artifacts" / "report.md"
            argv = [
                "--out-dir", str(out_d),
                "--summary-json", str(sum_p),
                "--report-md", str(rep_p),
                "--scale", "0.05",
            ]
            if self.oracle_bin.is_file():
                argv.append("--verify-oracle")
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = mod.main(argv)
            self.assertEqual(rc, 0)
            for p in (
                out_d / "train.jsonl",
                out_d / "valid.jsonl",
                out_d / "dpo_enrichment_pairs.jsonl",
                out_d / "manifest.json",
                sum_p,
                rep_p,
            ):
                self.assertTrue(p.is_file(), f"Missing output file {p}")
            summary = json.loads(sum_p.read_text(encoding="utf-8"))
            self.assertTrue(summary["ok"])
            self.assertIn("fg_v6_ood_delegation_enrichment_v1", rep_p.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
