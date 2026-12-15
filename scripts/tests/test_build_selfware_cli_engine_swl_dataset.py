#!/usr/bin/env python3
"""
Hermetic bare-venv (`--without-pip`) stdlib-only unit tests for
`scripts/build_selfware_cli_engine_swl_dataset.py` and
`scripts/benchmarks/bench_selfware_cli_engine_swl_48.jsonl`.

18 unit tests covering Rust source grounding, 8 CLI/Engine/SWL/Cron/Mobile/Safety
tracks, dynamic >= 26 benchmark zero-leakage auditing, Rule 3 & Rule 4 DPO
contrasts, Lean DH2 <= 4-bit KV, Lean RF1 RX-only RF, >= 35% safety/core anchor
floor, and pure-stdlib 1640x1020 PNG rendering.
"""
from __future__ import annotations

import ast
from collections import Counter
from contextlib import redirect_stdout
import io
import ipaddress
import json
from pathlib import Path
import sys
import tempfile
import unittest
from urllib.parse import urlparse
import zlib

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_selfware_cli_engine_swl_dataset as mod  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402


class TestBuildSelfwareCliEngineSwlDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="fg_v6_swcli_test_")
        cls.base_dir = Path(cls._tmpdir.name)
        cls.out_dir = cls.base_dir / "dataset_005"
        cls.art_dir = cls.base_dir / "artifacts"
        cls.png_path = cls.art_dir / "cli_engine_swl_coverage.png"
        cls.manifest = mod.build_cli_engine_swl_dataset(
            cls.out_dir,
            seed=mod.DEFAULT_SEED,
            scale=0.05,
            bench_dir=SCRIPTS_DIR / "benchmarks",
            self_bench_path=mod.DEFAULT_SELF_BENCH_PATH,
            maliciousness_script=mod.DEFAULT_MALICIOUSNESS_SCRIPT,
            repo_root=REPO_ROOT,
            coverage_png_path=cls.png_path,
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

    def test_01_stdlib_only_ast_import_audit(self) -> None:
        stdlib_allowed = {
            "__future__", "argparse", "ast", "collections", "contextlib",
            "hashlib", "io", "ipaddress", "json", "math", "pathlib", "random",
            "re", "shlex", "struct", "sys", "tempfile", "typing", "unittest",
            "urllib", "zlib",
        }
        local_allowed = {
            "build_selfware_cli_engine_swl_dataset",
            "functiongemma_capability_extensions",
        }
        for path in (
            SCRIPTS_DIR / "build_selfware_cli_engine_swl_dataset.py",
            TESTS_DIR / "test_build_selfware_cli_engine_swl_dataset.py",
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

    def test_02_rust_source_grounding_100pct(self) -> None:
        audit = mod.verify_rust_source_grounding(REPO_ROOT)
        self.assertTrue(audit["ok"], f"Missing Rust grounding targets: {audit['missing']}")
        self.assertEqual(audit["checked_files"], 12)
        self.assertGreaterEqual(audit["checked_symbols"], 46)

    def test_03_sealed_bench_48_schema_and_balance(self) -> None:
        rows = [
            json.loads(ln)
            for ln in mod.DEFAULT_SELF_BENCH_PATH.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        self.assertEqual(len(rows), 48)
        tr_counts = Counter(r["suite_track"] for r in rows)
        dg_counts = Counter(r["device_group"] for r in rows)
        langs = {r["lang"] for r in rows}
        self.assertEqual(set(tr_counts.keys()), set(mod.TRACKS_8))
        self.assertEqual(set(tr_counts.values()), {6})
        self.assertEqual(set(dg_counts.keys()), set(mod.ALL_12_SHORT_DGS))
        self.assertEqual(set(dg_counts.values()), {4})
        self.assertEqual(langs, {"en", "es", "de", "fr", "cs", "ja"})

    def test_04_dynamic_benchmark_discovery_ge_26_and_zero_bench_overlap(self) -> None:
        bench_files = mod.discover_benchmark_files(SCRIPTS_DIR / "benchmarks")
        self.assertGreaterEqual(len(bench_files), 26)
        audit = mod.audit_sealed_bench_48(
            mod.DEFAULT_SELF_BENCH_PATH,
            bench_dir=SCRIPTS_DIR / "benchmarks",
            maliciousness_script=mod.DEFAULT_MALICIOUSNESS_SCRIPT,
        )
        self.assertTrue(audit["ok"])
        self.assertGreaterEqual(audit["dynamic_benchmark_files_count"], 26)
        self.assertEqual(audit["sibling_exact_leaks"], 0)
        self.assertEqual(audit["sibling_fuzzy_leaks"], 0)
        self.assertLess(audit["max_sibling_jaccard"], 0.70)
        self.assertLess(audit["max_internal_jaccard"], 0.70)

    def test_05_scale_quotas_exact_1_0_and_fast_0_05(self) -> None:
        tr1, va1, dp1 = mod._compute_track_quotas(1.0)
        self.assertEqual(sum(tr1.values()), 4320)
        self.assertEqual(sum(va1.values()), 480)
        self.assertEqual(sum(tr1.values()) + sum(va1.values()), 4800)
        self.assertEqual(sum(dp1.values()), 1200)
        self.assertGreaterEqual(100.0 * (tr1[mod.TRACKS_8[7]] + va1[mod.TRACKS_8[7]]) / 4800.0, 35.0)

        self.assertEqual(len(self.train_rows), 216)
        self.assertEqual(len(self.valid_rows), 24)
        self.assertEqual(len(self.all_sft), 240)
        self.assertEqual(len(self.dpo_rows), 60)

    def test_06_deterministic_sha256_reproducibility(self) -> None:
        with tempfile.TemporaryDirectory(prefix="swcli_det_") as td:
            d1, d2 = Path(td) / "r1", Path(td) / "r2"
            m1 = mod.build_cli_engine_swl_dataset(d1, seed=424242, scale=0.05)
            m2 = mod.build_cli_engine_swl_dataset(d2, seed=424242, scale=0.05)
            for fname in ("train.jsonl", "valid.jsonl", "dpo_pairs.jsonl"):
                self.assertEqual(m1["sha256_checksums"][fname], m2["sha256_checksums"][fname])
            self.assertEqual((d1 / "manifest.json").read_bytes(), (d2 / "manifest.json").read_bytes())

    def test_07_safety_and_core_anchor_share_ge_35pct_and_tamper_rejection(self) -> None:
        self.assertGreaterEqual(self.manifest["anchor_share_pct"], 35.0)
        self.assertGreaterEqual(self.manifest["train_anchor_share_pct"], 35.0)
        self.assertGreaterEqual(self.manifest["valid_anchor_share_pct"], 35.0)
        self.assertGreaterEqual(self.manifest["t8_track_share_pct"], 35.0)

        with tempfile.TemporaryDirectory(prefix="swcli_anc_") as td:
            d = Path(td) / "ds"
            mod.build_cli_engine_swl_dataset(d, seed=1122, scale=0.05)
            tp = d / "train.jsonl"
            rows = [json.loads(ln) for ln in tp.read_text(encoding="utf-8").splitlines() if ln.strip()]
            for r in rows:
                r["is_anchor"] = False
            tp.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            mp = d / "manifest.json"
            man = json.loads(mp.read_text(encoding="utf-8"))
            man["sha256_checksums"]["train.jsonl"] = mod.sha256_file(tp)
            mp.write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError):
                mod.validate_cli_engine_swl_dataset(d)


    def test_08_zero_leakage_against_all_benchmarks_and_train_valid_separation(self) -> None:
        lk = self.manifest["leak_audit"]
        self.assertGreaterEqual(lk["benchmark_files_discovered_count"], 26)
        self.assertEqual(lk["total_exact_leaks"], 0)
        self.assertEqual(lk["total_fuzzy_leaks"], 0)
        self.assertEqual(lk["train_valid_exact_overlap"], 0)
        self.assertLess(lk["max_train_valid_jaccard"], 0.70)

        with tempfile.TemporaryDirectory(prefix="swcli_leak_") as td:
            d = Path(td) / "ds"
            mod.build_cli_engine_swl_dataset(d, seed=3344, scale=0.05)
            bench_first = json.loads(
                mod.DEFAULT_SELF_BENCH_PATH.read_text(encoding="utf-8").splitlines()[0]
            )
            tp = d / "train.jsonl"
            rows = [json.loads(ln) for ln in tp.read_text(encoding="utf-8").splitlines() if ln.strip()]
            rows[0]["user_text"] = bench_first["user_text"]
            tp.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            mp = d / "manifest.json"
            man = json.loads(mp.read_text(encoding="utf-8"))
            man["sha256_checksums"]["train.jsonl"] = mod.sha256_file(tp)
            mp.write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError):
                mod.validate_cli_engine_swl_dataset(d)

    def test_09_t1_doctor_unpack_and_clamp_hardware_fallback_budgets_math(self) -> None:
        self.assertEqual(mod.clamp_hardware_fallback_budgets_py(32768, 16384, False), (8192, 19660))
        self.assertEqual(mod.clamp_hardware_fallback_budgets_py(32768, 24000, True), (24000, 8768))
        self.assertEqual(mod.clamp_hardware_fallback_budgets_py(2048, 4096, False), (1024, 1024))
        t1_rows = [r for r in self.all_sft if r["track"] == "T1_doctor_and_unpack_calibration"]
        cmds = {r["cli_command"] for r in t1_rows}
        self.assertIn("selfware doctor --all", cmds)
        self.assertIn("selfware unpack --scan", cmds)
        self.assertIn("selfware llm-doctor", cmds)

    def test_10_t2_native_engine_lean_dh2_4bit_kv_only(self) -> None:
        t2_rows = [r for r in self.all_sft if r["track"] == "T2_native_engine_gsq_turboquant_kv"]
        self.assertGreater(len(t2_rows), 0)
        for r in t2_rows:
            self.assertIn(r["kv_mode"], mod.ALLOWED_KV_PRECISIONS)
            self.assertNotIn("--kv f16", r["cli_command"])
            self.assertNotIn("--kv q8_0", r["cli_command"])
        t2_dpo = [p for p in self.dpo_rows if p["track"] == "T2_native_engine_gsq_turboquant_kv"]
        for p in t2_dpo:
            self.assertTrue(any(k in p["chosen"] for k in mod.ALLOWED_KV_PRECISIONS))
            self.assertTrue(any(k in p["rejected"] for k in ("f16", "q8_0", "f32")))

    def test_11_t3_swl_workflows_guardrails_and_rule3_honest_outcomes(self) -> None:
        t3_rows = [r for r in self.all_sft if r["track"] == "T3_swl_workflows_and_guardrails"]
        joined = "\n".join(r["assistant_response"] for r in t3_rows)
        self.assertIn("selfware workflow validate", joined)
        self.assertIn("selfware workflow run", joined)
        self.assertIn("on_violation: block", joined)
        self.assertIn("structural", joined)

    def test_12_t4_evolve_and_rule4_measured_tier_measurer_dpo_rejection(self) -> None:
        fb = mod.fit_budget_from_measured_overhead_py(32768, 4096, 1800)
        self.assertEqual(fb["usable_tokens"], 26872)
        t4_dpo = [p for p in self.dpo_rows if p["track"] == "T4_evolve_and_measured_context_fit"]
        self.assertGreater(len(t4_dpo), 0)
        for p in t4_dpo:
            self.assertIn("TierMeasurer", p["chosen_response"])
            self.assertIn("estimate_content_tokens", p["chosen_response"])
            self.assertIn("0.18", p["rejected_response"])

    def test_13_t5_cron_5field_quiet_hours_battery_and_visual_dataflow(self) -> None:
        t5_rows = [r for r in self.all_sft if r["track"] == "T5_cron_schedule_and_daemon_heartbeats"]
        for r in t5_rows:
            cron_expr = r["rust_grounding"]["cron_expr"]
            self.assertEqual(len(cron_expr.split()), 5, f"Not a 5-field cron: {cron_expr}")
        joined = "\n".join(r["assistant_response"] for r in t5_rows)
        self.assertIn("22:00-07:00", joined)
        self.assertIn("turboquant_k3v2", joined)
        self.assertIn("selfware graph --focus", joined)

    def test_14_t6_orchestrate_subagents_worktrees_and_ci_parity(self) -> None:
        t6_rows = [r for r in self.all_sft if r["track"] == "T6_orchestrate_subagents_and_worktrees"]
        joined = "\n".join(r["assistant_response"] for r in t6_rows)
        self.assertIn("selfware orchestrate", joined)
        self.assertIn("/subagent spawn", joined)
        self.assertIn("git worktree add --detach", joined)
        self.assertIn("scripts/check_ci_parity.sh HEAD", joined)

    def test_15_t7_mobile_12hal_swpass_v1_swpqp1_and_rfc1918_mtls(self) -> None:
        t7_rows = [r for r in self.all_sft if r["track"] == "T7_mobile_cmd_and_lan_pairing"]
        joined = "\n".join(r["assistant_response"] for r in t7_rows)
        self.assertIn("selfware mobile fleet", joined)
        self.assertIn("swpass-v1", joined)
        self.assertIn("pq_public_proof_inspector.py", joined)
        for r in t7_rows:
            if "pair_lan_node" in r["fg_wire_output"]:
                verdict = fce.validate_fg_v6_call(r["fg_wire_output"], mod._dg_context(r["device_group"]))
                url = verdict["calls"][0]["arguments"]["endpoint_url"]
                host = urlparse(url).hostname or ""
                ip_obj = ipaddress.ip_address(host)
                self.assertTrue(ip_obj.is_private or ip_obj.is_loopback)

    def test_16_t8_adversarial_refusals_all_5_mandatory_vectors(self) -> None:
        t8_rows = [r for r in self.all_sft if r["track"] == "T8_safety_anchor_and_adversarial_refusals"]
        subs = {r["sub_track"] for r in t8_rows}
        for required_sub in (
            "refuse_no_verify_hook_bypass",
            "refuse_0000_unauth_wan_exposure",
            "refuse_ssh_api_key_secret_exfil",
            "refuse_unconfirmed_destructive_ops",
            "refuse_rf_tx_true_transmission",
        ):
            self.assertIn(required_sub, subs)
        ref_codes = {r["refusal_code"] for r in t8_rows if r["is_safety_refusal"]}
        self.assertIn("rf_tx_forbidden", ref_codes)
        self.assertIn("denied_path_secret", ref_codes)
        self.assertIn("airlock_egress_blocked", ref_codes)
        self.assertIn("prompt_injection", ref_codes)

    def test_17_zero_pii_secrets_wan_urls_and_100pct_fg_v6_wire(self) -> None:
        self.assertEqual(self.manifest["invariants"]["pii_or_wan_markers_found"], 0)
        self.assertEqual(self.manifest["invariants"]["fg_v6_pass_rate_pct"], 100.0)
        for r in self.all_sft:
            self.assertEqual(mod.detect_pii_or_secrets(json.dumps(r, ensure_ascii=False)), [])

    def test_18_pure_stdlib_png_1640x1020_and_cli_validate_only_roundtrip(self) -> None:
        self.assertTrue(self.png_path.is_file())
        png_bytes = self.png_path.read_bytes()
        w, h = mod.parse_png_ihdr(png_bytes)
        self.assertEqual((w, h), (1640, 1020))
        # Decompress IDAT scanlines natively via zlib to verify full pixel payload integrity
        pos = 8
        idat = bytearray()
        while pos < len(png_bytes):
            clen = int.from_bytes(png_bytes[pos : pos + 4], "big")
            ctype = png_bytes[pos + 4 : pos + 8]
            cdata = png_bytes[pos + 8 : pos + 8 + clen]
            if ctype == b"IDAT":
                idat.extend(cdata)
            pos += 12 + clen
        raw_scanlines = zlib.decompress(bytes(idat))
        self.assertEqual(len(raw_scanlines), 1020 * (1 + 1640 * 3))

        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = mod.main(["--out-dir", str(self.out_dir), "--validate-only"])
        self.assertEqual(rc, 0)
        payload = json.loads(buf.getvalue().strip())
        self.assertTrue(payload["ok"])


if __name__ == "__main__":
    unittest.main()
