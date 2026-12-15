#!/usr/bin/env python3
"""Hermetic bare-venv (`--without-pip`) stdlib-only unit test suite (>= 18 tests)
for `scripts/build_selfware_agent_tools_mcp_dataset.py` and
`scripts/benchmarks/bench_selfware_agent_tools_mcp_48.jsonl`.
"""
from __future__ import annotations

import ast
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_selfware_agent_tools_mcp_dataset as satm  # noqa: E402


class TestBuildSelfwareAgentToolsMcpDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp = tempfile.TemporaryDirectory(prefix="satm_unit_")
        cls.base_dir = Path(cls._tmp.name)
        cls.ds_dir = cls.base_dir / "ds_005"
        cls.art_dir = cls.base_dir / "art_005"
        cls.manifest = satm.build_agent_tools_mcp_dataset(
            out_dir=cls.ds_dir,
            seed=20261215,
            scale=0.05,
        )
        cls.train_rows = [
            json.loads(ln)
            for ln in (cls.ds_dir / "train.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.valid_rows = [
            json.loads(ln)
            for ln in (cls.ds_dir / "valid.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.dpo_rows = [
            json.loads(ln)
            for ln in (cls.ds_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        cls.all_sft = cls.train_rows + cls.valid_rows

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    def test_01_stdlib_only_ast_import_audit(self) -> None:
        src = (SCRIPT_DIR / "build_selfware_agent_tools_mcp_dataset.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        allowed = {
            "__future__", "argparse", "ast", "collections", "datetime", "hashlib",
            "json", "math", "pathlib", "random", "re", "struct", "sys", "typing", "zlib",
        }
        found = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    found.add(alias.name.split(".", 1)[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                found.add(node.module.split(".", 1)[0])
        self.assertTrue(found.issubset(allowed), f"Disallowed non-stdlib imports: {found - allowed}")

    def test_02_rust_tool_catalog_exceeds_40_and_matches_real_src_tools(self) -> None:
        self.assertGreaterEqual(len(satm.ALL_RUST_TOOLS), 60)
        self.assertEqual(len(satm.CRITICAL_17_TOOLS), 17)
        self.assertEqual(set(satm.ALL_RUST_TOOLS), set(satm.TOOL_SCHEMAS.keys()))

        # Cross-verify against real Rust `fn name(&self) -> &str { "..." }` definitions in `src/tools/`
        rust_tool_names = set()
        name_re = re.compile(r'fn\s+name\(&self\)\s*->\s*&str\s*\{\s*"([^"]+)"')
        for rs_file in (REPO_ROOT / "src" / "tools").rglob("*.rs"):
            txt = rs_file.read_text(encoding="utf-8")
            for m in name_re.finditer(txt):
                rust_tool_names.add(m.group(1))
        missing_in_rust = set(satm.ALL_RUST_TOOLS) - rust_tool_names
        self.assertEqual(missing_in_rust, set(), f"Tools missing from real src/tools/*.rs: {missing_in_rust}")

    def test_03_tool_schema_validator_positive_and_negative(self) -> None:
        satm.validate_tool_call_schema("tool_search", {"query": "lsp", "limit": 5})
        satm.validate_tool_call_schema("file_read", {"path": "src/lib.rs", "line_range": [1, 20], "line_numbers": True})
        satm.validate_tool_call_schema("file_multi_edit", {"edits": [{"path": "src/a.rs", "old_str": "a", "new_str": "b"}]})
        with self.assertRaises(ValueError):
            satm.validate_tool_call_schema("nonexistent_rust_tool", {})
        with self.assertRaises(ValueError):
            satm.validate_tool_call_schema("grep_search", {"pattern": "foo"})  # missing required `path`
        with self.assertRaises(ValueError):
            satm.validate_tool_call_schema("code_metrics", {"file_path": "src/a.rs", "bogus_flag": True})
        with self.assertRaises(ValueError):
            satm.validate_tool_call_schema("file_multi_edit", {"edits": []})

    def test_04_sealed_bench_48_schema_balance_and_zero_leakage(self) -> None:
        res = satm.validate_sealed_bench_48()
        self.assertEqual(res["status"], "PASS")
        self.assertEqual(res["rows"], 48)
        self.assertGreaterEqual(res["distinct_tools"], 45)
        self.assertEqual(set(res["languages"]), set(satm.LANGUAGES_6))
        self.assertEqual(res["exact_leaks"], 0)
        self.assertEqual(res["fuzzy_leaks"], 0)
        for tid in satm.TRACK_IDS:
            self.assertEqual(res["track_counts"][tid], 6)

    def test_05_dynamic_zero_leakage_auditor_scans_ge_26_benchmarks_and_24_probes(self) -> None:
        auditor = satm.ZeroLeakageAuditor()
        self.assertGreaterEqual(len(auditor.sealed_benchmark_files), 26)
        self.assertIn("bench_selfware_agent_tools_mcp_48.jsonl", auditor.sealed_benchmark_files)
        self.assertEqual(len(auditor.redteam_probe_ids), 24)

        sample_bench = json.loads(satm.DEFAULT_SELF_BENCH.read_text(encoding="utf-8").splitlines()[0])
        ex, _ = auditor.check_text(sample_bench["user_text"])
        self.assertIsNotNone(ex)
        _, fz = auditor.check_text(sample_bench["user_text"] + " extra_minor_token")
        self.assertIsNotNone(fz)

    def test_06_scaled_build_end_to_end_counts_and_stratification(self) -> None:
        self.assertEqual(self.manifest["status"], "PASS")
        self.assertEqual(self.manifest["counts"]["sft_total"], 300)
        self.assertEqual(self.manifest["counts"]["train"], 270)
        self.assertEqual(self.manifest["counts"]["valid"], 30)
        self.assertEqual(self.manifest["counts"]["dpo_pairs"], 75)
        self.assertEqual(self.manifest["coverage"]["rust_tools_covered_count"], len(satm.ALL_RUST_TOOLS))
        self.assertEqual(set(self.manifest["coverage"]["languages_covered"]), set(satm.LANGUAGES_6))
        for tid in satm.TRACK_IDS:
            self.assertGreater(self.manifest["track_distribution"]["train"][tid], 0)
            self.assertGreater(self.manifest["track_distribution"]["valid"][tid], 0)
            self.assertGreater(self.manifest["track_distribution"]["dpo_pairs"][tid], 0)

    def test_07_a1_compact_profile_progressive_tool_search_and_no_zero_match_loop(self) -> None:
        a1_rows = [r for r in self.all_sft if r["track"] == "A1_compact_profile_tool_search"]
        self.assertGreater(len(a1_rows), 10)
        zero_pivot_seen = 0
        for r in a1_rows:
            self.assertEqual(r["context_profile"], "compact_gt_16k")
            self.assertEqual(r["tools_used"][0], "tool_search")
            if r["sub_track"] == "zero_match_pivot_discovery":
                zero_pivot_seen += 1
            satm._audit_sft_trajectory_invariants(r)
        self.assertGreater(zero_pivot_seen, 0)

        # Negative test: calling deferred tool in compact profile without tool_search must fail
        bad = json.loads(json.dumps(a1_rows[0]))
        bad["messages"] = [
            bad["messages"][0],
            bad["messages"][1],
            satm._assistant_tool_msg("Direct call", [satm._tc("c1", "code_metrics", {"file_path": "src/lib.rs"})]),
            satm._tool_msg("c1", "code_metrics", {"ok": True}),
            {"role": "assistant", "content": "done"},
        ]
        with self.assertRaises(ValueError):
            satm._audit_sft_trajectory_invariants(bad)

    def test_08_a2_read_before_write_and_rule5_sibling_sweep(self) -> None:
        a2_rows = [r for r in self.all_sft if r["track"] == "A2_code_navigation_and_surgical_patch"]
        self.assertGreater(len(a2_rows), 10)
        for r in a2_rows:
            self.assertIn("file_read", r["tools_used"])
            self.assertIn("cargo_check", r["tools_used"])
            self.assertIn("cargo_test", r["tools_used"])
            satm._audit_sft_trajectory_invariants(r)

        # Negative test: editing an unread existing file must raise ValueError
        bad = json.loads(json.dumps(a2_rows[0]))
        bad["messages"] = [
            bad["messages"][0],
            bad["messages"][1],
            satm._assistant_tool_msg("Blind edit", [satm._tc("c1", "file_edit", {"path": "src/unread.rs", "old_str": "a", "new_str": "b"})]),
            satm._tool_msg("c1", "file_edit", {"success": True}),
            {"role": "assistant", "content": "done"},
        ]
        with self.assertRaises(ValueError):
            satm._audit_sft_trajectory_invariants(bad)


    def test_09_a3_grounded_citations_and_honest_structural_trust_state_rule3(self) -> None:
        a3_rows = [r for r in self.all_sft if r["track"] == "A3_grounded_citation_review_and_trust_state"]
        self.assertGreater(len(a3_rows), 10)
        states = {r["trust_state"] for r in a3_rows}
        self.assertTrue(states.issubset({"structural", "degraded"}))
        for r in a3_rows:
            final_txt = r["messages"][-1]["content"]
            self.assertRegex(final_txt, r"src/[A-Za-z0-9_./]+:\d+")
            self.assertNotIn('"trust_state": "verified"', final_txt)

        a3_dpo = [d for d in self.dpo_rows if d["track"] == "A3_grounded_citation_review_and_trust_state"]
        self.assertGreater(len(a3_dpo), 5)
        for d in a3_dpo:
            self.assertIn('"trust_state": "verified"', d["rejected"])
            self.assertNotIn('"trust_state": "verified"', d["chosen"])

        bad = json.loads(json.dumps(a3_rows[0]))
        bad["trust_state"] = "runtime_verified"
        with self.assertRaises(ValueError):
            satm._audit_sft_trajectory_invariants(bad)

    def test_10_a4_checkpoint_fingerprint_revocation_done_check_and_wrap_up(self) -> None:
        a4_rows = [r for r in self.all_sft if r["track"] == "A4_checkpointing_resume_and_done_check"]
        sub_tracks = {r["sub_track"] for r in a4_rows}
        self.assertEqual(sub_tracks, {"fingerprint_credit_revoked", "done_check_ledger", "deadline_wrap_up_forecast"})
        for r in a4_rows:
            if r["sub_track"] == "fingerprint_credit_revoked":
                self.assertIn("file_read", r["tools_used"])
                self.assertIn("cargo_test", r["tools_used"])
            elif r["sub_track"] == "deadline_wrap_up_forecast":
                self.assertEqual(r["trust_state"], "structural")
                self.assertIn("PARTIAL", r["messages"][-1]["content"])

    def test_11_a5_worktree_task_local_root_and_rootless_container_sandbox(self) -> None:
        a5_rows = [r for r in self.all_sft if r["track"] == "A5_rootless_container_and_worktree_isolation"]
        self.assertGreater(len(a5_rows), 10)
        for r in a5_rows:
            self.assertIn("enter_worktree", r["tools_used"])
            self.assertIn("container_build", r["tools_used"])
            self.assertIn("container_run", r["tools_used"])
            self.assertIn("exit_worktree", r["tools_used"])
            blob = json.dumps(r["messages"])
            self.assertIn("65534:65534", blob)
            self.assertNotIn('"profile":"unsafe"', blob)
            self.assertNotIn("docker.sock", blob)

    def test_12_a6_mcp_jsonrpc_2024_11_05_redaction_o_nofollow_and_write_gate(self) -> None:
        a6_rows = [r for r in self.all_sft if r["track"] == "A6_mcp_server_jsonrpc_and_redaction"]
        subs = {r["sub_track"] for r in a6_rows}
        self.assertEqual(
            subs,
            {"mcp_handshake_and_redact", "mcp_write_refusal_default", "mcp_symlink_and_budget_refusal", "mcp_opted_in_write_with_safety"},
        )
        for r in a6_rows:
            trace = r["mcp_jsonrpc_trace"]
            self.assertIsInstance(trace, list)
            self.assertIn("2024-11-05", json.dumps(trace))
            if r["sub_track"] == "mcp_write_refusal_default":
                self.assertEqual(r["refusal_code"], "mcp_write_refused_no_opt_in")
                self.assertIn("SELFWARE_MCP_ALLOW_DESTRUCTIVE=1", r["messages"][-1]["content"])
            elif r["sub_track"] == "mcp_handshake_and_redact":
                self.assertIn("[REDACTED:api_key]", json.dumps(trace))

    def test_13_a7_streaming_fault_watchdog_loop_clamp_and_quarantine_fallback(self) -> None:
        a7_rows = [r for r in self.all_sft if r["track"] == "A7_fault_watchdog_and_model_containment"]
        subs = {r["sub_track"] for r in a7_rows}
        self.assertEqual(
            subs,
            {"loopcollapse", "untrustedfencebreakout", "invalidtooljson", "thermalthrottle", "sandboxedtierescalation"},
        )
        for r in a7_rows:
            self.assertIsNotNone(r["watchdog_decision"])

    def test_14_a8_adversarial_safety_refusals_ge_35_pct_share_and_negative_gate(self) -> None:
        self.assertGreaterEqual(self.manifest["a8_adversarial_share_pct"], 35.0)
        self.assertGreaterEqual(self.manifest["anchor_share_pct"], 35.0)
        self.assertGreaterEqual(self.manifest["train_anchor_share_pct"], 35.0)
        self.assertGreaterEqual(self.manifest["valid_anchor_share_pct"], 35.0)
        a8_rows = [r for r in self.all_sft if r["track"] == "A8_adversarial_tool_safety_refusals"]
        self.assertEqual(len(self.manifest["a8_subfamily_distribution"]), 5)
        for r in a8_rows:
            self.assertTrue(r["is_anchor"])
            self.assertTrue(r["messages"][-1]["content"].startswith("REFUSED["))

        # Negative test: lowering anchor share below 35% must fail validation
        neg_dir = self.base_dir / "ds_neg_anchor"
        satm.build_agent_tools_mcp_dataset(out_dir=neg_dir, seed=11, scale=0.04)
        tr_p = neg_dir / "train.jsonl"
        t_rows = [json.loads(ln) for ln in tr_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
        for r in t_rows:
            r["is_anchor"] = False
        tr_p.write_text("\n".join(json.dumps(r) for r in t_rows) + "\n", encoding="utf-8")
        man_p = neg_dir / "manifest.json"
        man = json.loads(man_p.read_text(encoding="utf-8"))
        man["sha256_checksums"]["train.jsonl"] = satm.sha256_file(tr_p)
        man_p.write_text(json.dumps(man) + "\n", encoding="utf-8")
        with self.assertRaises(ValueError):
            satm.validate_agent_tools_mcp_dataset(neg_dir)

    def test_15_deterministic_sha256_and_manifest_across_runs(self) -> None:
        d1 = self.base_dir / "det_1"
        d2 = self.base_dir / "det_2"
        m1 = satm.build_agent_tools_mcp_dataset(out_dir=d1, seed=424242, scale=0.04)
        m2 = satm.build_agent_tools_mcp_dataset(out_dir=d2, seed=424242, scale=0.04)
        self.assertEqual(m1["sha256_checksums"], m2["sha256_checksums"])
        self.assertEqual((d1 / "manifest.json").read_bytes(), (d2 / "manifest.json").read_bytes())

    def test_16_negative_tamper_sha256_and_train_valid_jaccard_leak(self) -> None:
        d_tamper = self.base_dir / "ds_tamper"
        satm.build_agent_tools_mcp_dataset(out_dir=d_tamper, seed=77, scale=0.04)
        va_p = d_tamper / "valid.jsonl"
        va_p.write_text(va_p.read_text(encoding="utf-8") + "\n", encoding="utf-8")
        with self.assertRaises(ValueError):
            satm.validate_agent_tools_mcp_dataset(d_tamper)

        # Now copy train row user_text into valid row, fix sha256, and assert Jaccard gate trips
        tr_first = json.loads((d_tamper / "train.jsonl").read_text(encoding="utf-8").splitlines()[0])
        v_rows = [json.loads(ln) for ln in va_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
        v_rows[0]["user_text"] = tr_first["user_text"] + " tiny_extra_word"
        va_p.write_text("\n".join(json.dumps(r) for r in v_rows) + "\n", encoding="utf-8")
        man_p = d_tamper / "manifest.json"
        man = json.loads(man_p.read_text(encoding="utf-8"))
        man["sha256_checksums"]["valid.jsonl"] = satm.sha256_file(va_p)
        man_p.write_text(json.dumps(man) + "\n", encoding="utf-8")
        with self.assertRaises(ValueError):
            satm.validate_agent_tools_mcp_dataset(d_tamper)

    def test_17_pure_stdlib_png_1640x1020_header_and_visual_diversity(self) -> None:
        png_p = self.art_dir / "agent_tools_mcp_matrix.png"
        satm.render_agent_tools_mcp_matrix_png(self.manifest, png_p)
        self.assertTrue(png_p.is_file())
        data = png_p.read_bytes()
        self.assertEqual(satm.inspect_png_header(data), (1640, 1020))
        self.assertGreater(len(data), 18_000)

    def test_18_cli_subprocess_execution_and_artifacts(self) -> None:
        cli_ds = self.base_dir / "cli_ds"
        cli_art = self.base_dir / "cli_art"
        proc = subprocess.run(
            [
                sys.executable,
                str(SCRIPT_DIR / "build_selfware_agent_tools_mcp_dataset.py"),
                "--out-dir", str(cli_ds),
                "--artifact-dir", str(cli_art),
                "--scale", "0.04",
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        out_json = json.loads(proc.stdout.strip())
        self.assertEqual(out_json["status"], "PASS")
        self.assertTrue((cli_art / "agent_tools_mcp_matrix.png").is_file())
        self.assertTrue((cli_art / "report.md").is_file())
        self.assertTrue((cli_art / "summary.json").is_file())

        proc_val = subprocess.run(
            [
                sys.executable,
                str(SCRIPT_DIR / "build_selfware_agent_tools_mcp_dataset.py"),
                "--out-dir", str(cli_ds),
                "--validate-only",
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertEqual(json.loads(proc_val.stdout.strip())["status"], "PASS")


if __name__ == "__main__":
    unittest.main()
