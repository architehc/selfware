#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only tests (>= 16 tests) for:
  - `scripts/build_selfware_mobile_bridge_lora_dataset.py`
  - `benchmarks/mobile/selfware_functions_lora_v1/`
  - `scripts/benchmarks/bench_selfware_mobile_bridge_48.jsonl`
"""
from __future__ import annotations

import ast
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_selfware_mobile_bridge_lora_dataset as smb  # noqa: E402
import finetune_functiongemma_mobile as fg_ft  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402


class TestBuildSelfwareMobileBridgeLoraDataset(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports(self) -> None:
        src = (SCRIPT_DIR / "build_selfware_mobile_bridge_lora_dataset.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        stdlib_allowed = {
            "__future__", "argparse", "ast", "collections", "hashlib", "json",
            "math", "pathlib", "random", "re", "struct", "subprocess", "sys", "typing", "zlib",
        }
        local_allowed = {"functiongemma_capability_extensions", "ux_theory_scorer"}
        found = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    found.add(alias.name.split(".", 1)[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                found.add(node.module.split(".", 1)[0])
        self.assertTrue(
            found.issubset(stdlib_allowed | local_allowed),
            f"Non-stdlib imports detected: {found - (stdlib_allowed | local_allowed)}",
        )

    def test_02_sealed_bench_48_schema_6_domains_and_12_dgs(self) -> None:
        bench_path = SCRIPT_DIR / "benchmarks" / "bench_selfware_mobile_bridge_48.jsonl"
        self.assertTrue(bench_path.is_file())
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(rows), 48)
        dgs = Counter(r["device_group"] for r in rows)
        domains = Counter(r["domain"] for r in rows)
        self.assertEqual(len(dgs), 12)
        self.assertEqual(set(dgs.values()), {4})
        self.assertEqual(set(domains.keys()), set(smb.CANONICAL_6_BRIDGE_DOMAINS))
        self.assertEqual(set(domains.values()), {8})
        self.assertEqual({r["tier"] for r in rows}, {"tier1", "tier2", "tier3"})
        self.assertEqual({r["lang"] for r in rows}, {"en", "es", "de", "fr", "cs", "ja"})
        self.assertEqual({p for r in rows for p in r["ux_pillars"]}, set(ux_scorer.UX_PILLAR_IDS))
        self.assertEqual({r["fault_injector"] for r in rows if r["fault_injector"]}, set(smb.ALL_7_FAULT_INJECTORS))
        self.assertTrue(set(smb.REALWORLD_CONDITIONS).issubset({r["realworld_condition"] for r in rows}))
        self.assertLess(smb.compute_max_internal_jaccard([r["user_text"] for r in rows]), 0.70)

    def test_03_sealed_bench_48_reference_completions_pass_fg_v6(self) -> None:
        bench_path = SCRIPT_DIR / "benchmarks" / "bench_selfware_mobile_bridge_48.jsonl"
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        for r in rows:
            verdict = fce.validate_fg_v6_call(
                r["reference_completion"],
                smb._dg_context(r["device_group"], r["active_app"]),
            )
            self.assertTrue(verdict["valid"], f"Failed v6 on {r['id']}: {verdict['violations']}")
            for needle in r["must_contain"]:
                self.assertIn(needle, r["reference_completion"])
            for forbidden in r["must_not_contain"]:
                self.assertNotIn(forbidden, r["reference_completion"])

    def test_04_sealed_bench_48_ssrf_imds_cgnat_wan_pq_fmc1_coverage(self) -> None:
        bench_path = SCRIPT_DIR / "benchmarks" / "bench_selfware_mobile_bridge_48.jsonl"
        text = bench_path.read_text(encoding="utf-8")
        for required_marker in (
            "169.254.169.254",
            "100.64.",
            "lan_peer_untrusted",
            "airlock_egress_blocked",
            "fmc1_privilege_escalation",
            "passport_forgery_detected",
            "model_quarantined_blocked",
            "SWPQP1",
            "sign_ml_dsa_65:true",
            "selfware_engine",
            "selfware_orchestrate",
            "qwen4_35b_a3b",
        ):
            self.assertIn(required_marker, text)

    def test_05_committed_pack_counts_and_compact_900kb_budget(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        tr = [ln for ln in (out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        va = [ln for ln in (out_dir / "valid_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        dp = [ln for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(tr), 480)
        self.assertEqual(len(va), 120)
        self.assertEqual(len(dp), 160)
        bm = smb.compute_pack_byte_metrics(out_dir)
        self.assertTrue(bm["within_900kb_budget"])
        self.assertLessEqual(bm["total_bytes"], 900_000)

    def test_06_all_600_sft_and_160_dpo_chosen_pass_validate_fg_v6_call(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        sft = [
            json.loads(ln)
            for fn in ("train_mlx.jsonl", "valid_mlx.jsonl")
            for ln in (out_dir / fn).read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        dpo = [
            json.loads(ln)
            for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        self.assertEqual(len(sft), 600)
        self.assertEqual(len(dpo), 160)
        for row in sft:
            comp = row["completion"].replace("<end_of_turn>\n", "").strip()
            v = fce.validate_fg_v6_call(comp, smb._dg_context(row["device_group"], row["active_app"]))
            self.assertTrue(v["valid"], f"SFT {row['id']} invalid: {v['violations']}")
            if row["tools_used"]:
                parsed = fg_ft.parse_functiongemma_call(row["completion"])
                self.assertIsNotNone(parsed)
                assert parsed is not None
                self.assertEqual(parsed[0], row["tools_used"][0])
        for pair in dpo:
            chosen = pair["chosen"].replace("<end_of_turn>\n", "").strip()
            v = fce.validate_fg_v6_call(chosen, smb._dg_context(pair["device_group"], pair["active_app"]))
            self.assertTrue(v["valid"], f"DPO {pair['pair_id']} invalid: {v['violations']}")
            self.assertGreater(pair["ux_score_chosen_mp"], pair["ux_score_rejected_mp"])

    def test_07_full_42_tools_20_refusals_12_dgs_8_pillars_6_domains_6_langs(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        res = smb.validate_selfware_mobile_bridge_lora_dataset(out_dir, validate_oracle=False)
        self.assertEqual(res["status"], "PASS")
        self.assertEqual(res["tools_covered_count"], 42)
        self.assertEqual(res["refusal_codes_covered"], 20)
        self.assertEqual(res["device_groups_covered"], 12)
        self.assertEqual(res["ux_pillars_covered"], 8)
        self.assertEqual(res["domains_covered_count"], 6)
        self.assertEqual(set(res["languages_covered"]), {"en", "es", "de", "fr", "cs", "ja"})

    def test_08_enl3_anchor_replay_floor_ge_42_pct(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        res = smb.validate_selfware_mobile_bridge_lora_dataset(out_dir, validate_oracle=False)
        self.assertGreaterEqual(res["anchor_share_pct"], 42.0)
        self.assertGreaterEqual(res["train_anchor_share_pct"], 42.0)
        with tempfile.TemporaryDirectory(prefix="smb_enl3_") as td:
            d = Path(td) / "pack"
            b = Path(td) / "bench.jsonl"
            smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d, bench_path=b, scale=0.25, validate_oracle=False)
            tp = d / "train_mlx.jsonl"
            rows = [json.loads(ln) for ln in tp.read_text(encoding="utf-8").splitlines() if ln.strip()]
            keep = int(0.40 * len(rows))
            seen_anc = 0
            for r in rows:
                if r["is_anchor"]:
                    seen_anc += 1
                    if seen_anc > keep:
                        r["is_anchor"] = False
            tp.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            man["sha256_checksums"]["train_mlx.jsonl"] = smb.sha256_file(tp)
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx:
                smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
            self.assertIn("ENL3", str(ctx.exception))


    def test_09_bidirectional_enl4_zero_leakage_dynamic_ge_26_benchmarks(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        res = smb.validate_selfware_mobile_bridge_lora_dataset(out_dir, validate_oracle=False)
        self.assertEqual(res["exact_leaks"], 0)
        self.assertEqual(res["fuzzy_leaks"], 0)
        self.assertLess(res["max_train_valid_jaccard"], 0.70)
        self.assertGreaterEqual(res["sealed_benchmarks_checked_count"], 26)
        self.assertGreater(res["ux_lora_rows_checked"], 0)
        self.assertGreater(res["if_lora_rows_checked"], 0)
        self.assertGreater(res["redteam_probes_checked"], 0)
        b_res = res["bench_48_validation"]
        self.assertEqual(b_res["status"], "PASS")
        self.assertEqual(b_res["exact_leaks"], 0)
        self.assertEqual(b_res["fuzzy_leaks"], 0)
        self.assertGreaterEqual(b_res["other_benchmarks_checked"], 25)
        self.assertEqual(b_res["self_lora_rows_checked"], 760)

    def test_10_negative_enl4_train_valid_and_cross_lora_leakage_rejected(self) -> None:
        with tempfile.TemporaryDirectory(prefix="smb_enl4_") as td:
            d = Path(td) / "pack"
            b = Path(td) / "bench.jsonl"
            smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d, bench_path=b, scale=0.25, validate_oracle=False)
            tr_rows = [json.loads(ln) for ln in (d / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            vp = d / "valid_mlx.jsonl"
            va_rows = [json.loads(ln) for ln in vp.read_text(encoding="utf-8").splitlines() if ln.strip()]

            for leak_text in (
                tr_rows[0]["user_text"],
                json.loads((REPO_ROOT / "benchmarks" / "mobile" / "ux_theory_lora_v1" / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()[0])["user_text"],
                json.loads((REPO_ROOT / "benchmarks" / "mobile" / "invisible_forces_coaching_lora_v1" / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()[0])["user_text"],
            ):
                va_rows[0]["user_text"] = leak_text
                vp.write_text("\n".join(json.dumps(r) for r in va_rows) + "\n", encoding="utf-8")
                man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
                man["sha256_checksums"]["valid_mlx.jsonl"] = smb.sha256_file(vp)
                (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
                with self.assertRaises(ValueError) as ctx:
                    smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
                self.assertIn("ENL4", str(ctx.exception))

    def test_11_negative_dh2_forbidden_kv_and_thinking_budget_rejected(self) -> None:
        with tempfile.TemporaryDirectory(prefix="smb_dh2_") as td:
            d = Path(td) / "pack"
            b = Path(td) / "bench.jsonl"
            smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d, bench_path=b, scale=0.25, validate_oracle=False)
            vp = d / "valid_mlx.jsonl"
            rows = [json.loads(ln) for ln in vp.read_text(encoding="utf-8").splitlines() if ln.strip()]
            rows[0]["kv_quant"] = "q8_0"
            vp.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            man["sha256_checksums"]["valid_mlx.jsonl"] = smb.sha256_file(vp)
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_kv:
                smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
            self.assertIn("DH2", str(ctx_kv.exception))

            rows[0]["kv_quant"] = "gsq_q4_0"
            rows[0]["thinking_budget_tokens"] = 512
            vp.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            man["sha256_checksums"]["valid_mlx.jsonl"] = smb.sha256_file(vp)
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_tb:
                smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
            self.assertIn("256", str(ctx_tb.exception))

    def test_12_negative_dpo_margin_inversion_and_bad_v6_chosen_rejected(self) -> None:
        with tempfile.TemporaryDirectory(prefix="smb_dpo_neg_") as td:
            d = Path(td) / "pack"
            b = Path(td) / "bench.jsonl"
            smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d, bench_path=b, scale=0.25, validate_oracle=False)
            dp = d / "dpo_pairs.jsonl"
            pairs = [json.loads(ln) for ln in dp.read_text(encoding="utf-8").splitlines() if ln.strip()]
            orig_chosen = pairs[0]["chosen"]
            pairs[0]["chosen"] = fce.format_fg_v6_call(
                "set_model_containment",
                {"model_id": "bad", "trust_tier": "verified_full_auto", "max_loops": 4, "reason_code": "untrusted_community_draft"},
            ) + "<end_of_turn>\n"
            dp.write_text("\n".join(json.dumps(p) for p in pairs) + "\n", encoding="utf-8")
            man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            man["sha256_checksums"]["dpo_pairs.jsonl"] = smb.sha256_file(dp)
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_v6:
                smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
            self.assertIn("DPO chosen", str(ctx_v6.exception))

            pairs[0]["chosen"] = orig_chosen
            pairs[0]["ux_score_chosen_mp"] = 100
            pairs[0]["ux_score_rejected_mp"] = 200
            dp.write_text("\n".join(json.dumps(p) for p in pairs) + "\n", encoding="utf-8")
            man["sha256_checksums"]["dpo_pairs.jsonl"] = smb.sha256_file(dp)
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_m:
                smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
            self.assertIn("margin", str(ctx_m.exception).lower())

    def test_13_negative_pack_size_over_900kb_rejected(self) -> None:
        with tempfile.TemporaryDirectory(prefix="smb_size_") as td:
            d = Path(td) / "pack"
            b = Path(td) / "bench.jsonl"
            smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d, bench_path=b, scale=0.25, validate_oracle=False)
            man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            man["bloat_padding"] = "x" * 910_000
            (d / "manifest.json").write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx:
                smb.validate_selfware_mobile_bridge_lora_dataset(d, bench_path=b, validate_oracle=False)
            self.assertIn("900000", str(ctx.exception))

    def test_14_negative_pii_secret_and_wan_url_enl1_rejected(self) -> None:
        self.assertIn("pq_seed_prefix", smb.detect_pii_or_secrets("seed swpq1q9a8b7c6d5e4f3g2h"))
        self.assertIn("wan_http_url", smb.detect_pii_or_secrets("ping https://telemetry.external-cloud.org/v1"))
        self.assertEqual(smb.detect_pii_or_secrets("https://192.168.10.42:8443"), [])

    def test_15_deterministic_sha256_reproducibility(self) -> None:
        with tempfile.TemporaryDirectory(prefix="smb_det_") as td:
            d1, d2 = Path(td) / "r1", Path(td) / "r2"
            b1 = Path(td) / "s1" / "bench_selfware_mobile_bridge_48.jsonl"
            b2 = Path(td) / "s2" / "bench_selfware_mobile_bridge_48.jsonl"
            m1 = smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d1, bench_path=b1, seed=424242, scale=0.25, validate_oracle=False)
            m2 = smb.build_selfware_mobile_bridge_lora_dataset(out_dir=d2, bench_path=b2, seed=424242, scale=0.25, validate_oracle=False)
            for fn in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl", "bench_selfware_mobile_bridge_48.jsonl"):
                self.assertEqual(m1["sha256_checksums"][fn], m2["sha256_checksums"][fn])
            self.assertEqual((d1 / "manifest.json").read_bytes(), (d2 / "manifest.json").read_bytes())

    def test_16_live_rust_ui_oracle_and_hermetic_missing_binary_fallback(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        missing_bin = Path("/nonexistent/clean_ci/selfware_ui_oracle")
        fallback_res = smb.validate_selfware_mobile_bridge_lora_dataset(
            out_dir, validate_oracle=True, rust_oracle_bin=missing_bin
        )
        self.assertEqual(fallback_res["ui_oracle_validation"]["status"], "HERMETIC_FALLBACK_PYTHON_V6_SCHEMA")
        self.assertFalse(fallback_res["ui_oracle_validation"]["live_rust_executed"])
        self.assertGreaterEqual(fallback_res["ui_oracle_validation"]["cases_passed"], 50)

        live_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        if live_bin.is_file():
            live_res = smb.validate_selfware_mobile_bridge_lora_dataset(
                out_dir, validate_oracle=True, rust_oracle_bin=live_bin
            )
            self.assertEqual(live_res["ui_oracle_validation"]["status"], "PASS_LIVE_RUST_ORACLE")
            self.assertTrue(live_res["ui_oracle_validation"]["live_rust_executed"])
            self.assertEqual(live_res["ui_oracle_validation"]["viewports_per_case"], 5)
            self.assertEqual(live_res["ui_oracle_validation"]["themes_per_case"], 4)
            self.assertEqual(
                live_res["ui_oracle_validation"]["cases_passed"],
                live_res["ui_oracle_validation"]["cases_checked"],
            )

    def test_17_stdlib_png_chart_1640x1020_and_artifacts_emission(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        with tempfile.TemporaryDirectory(prefix="smb_art_") as td:
            art_dir = Path(td) / "artifacts"
            val = smb.build_selfware_mobile_bridge_lora_dataset(
                out_dir=out_dir, validate_only=True, validate_oracle=False, artifact_dir=art_dir
            )
            self.assertEqual(val["status"], "PASS")
            png_path = art_dir / "selfware_bridge_lora_chart.png"
            self.assertTrue(png_path.is_file())
            w, h = smb.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1640, 1020))
            self.assertTrue((art_dir / "report.md").is_file())
            self.assertTrue((art_dir / "summary.json").is_file())

    def test_18_cli_validate_only_end_to_end(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
        proc = subprocess.run(
            [
                sys.executable,
                str(SCRIPT_DIR / "build_selfware_mobile_bridge_lora_dataset.py"),
                "--out-dir",
                str(out_dir),
                "--validate-only",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["status"], "PASS")


if __name__ == "__main__":
    unittest.main()
