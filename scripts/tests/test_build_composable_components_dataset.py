"""Tests for `scripts/build_composable_components_dataset.py` (stdlib-only, bare-venv safe).

Covers:
1. Python 3.9+ 100% stdlib-only & zero f-string backslashes AST verification.
2. Canonical 16 components across 4 domains & 7 `CompositionPortType` contracts.
3. Port-type graph composition `try_compose_component_chain` (valid chains + mismatch rejection).
4. Fail-closed visual gate without `--visual-receipt` or `--allow-local-registry`.
5. Visual gate exclusions: `blank_frame_detected`, `clipped_elements_count > 0`,
   `touch_target_violations_count > 0`, `wcag_contrast_pass == false`, `egress_bytes > 0`
   are excluded from SFT chosen pools and emitted into DPO rejected / GRPO `A_i < 0`.
6. All-excluded / zero-verified visual receipt fails closed.
7. On-disk Corpus #59 (`benchmarks/mobile/composable_components_lora_v1/`) counts:
   - `train_mlx.jsonl`: 600 rows, 270 anchors (`45.00% >= 33.3%`), 330 balanced across 5 tracks (`66 x 5`).
   - `valid_mlx.jsonl`: 150 rows, 68 anchors (`45.33% >= 33.3%`), 82 balanced (`17/17/16/16/16`).
   - `dpo_pairs.jsonl`: 200 pairs across 5 hard invariants (`40 x 5`) with `verify_composable_component_candidate`
     passing 100% chosen & rejecting 100% rejected.
   - `grpo_groups.jsonl`: 120 groups x K=4 = 480 rollouts (`240` safe + `240` unsafe) with `A_i < 0` for
     100.0% of unsafe/unverified candidates.
   - `manifest.json`: SHA-256 checksums, RG05/RG06 corpus census compatibility.
8. Sealed OOD Benchmark #39 (`scripts/benchmarks/bench_composable_components_48.jsonl`):
   - Exact 48 rows (`10/10/10/10/8`), 12 DGs x 4, 6 languages x 8, `"Composable component bench #NN:"` prefix.
   - Zero exact & zero Jaccard >= 0.70 leaks across all 39 benchmarks & existing LoRA corpora.
9. Pure-stdlib 1680x1040 PNG scorecard validity + existing release bundle / corpus census compatibility.
"""

from __future__ import annotations

import ast
import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_synthetic_corpus_and_selfware_coverage as asc  # noqa: E402
import build_composable_components_dataset as bcc  # noqa: E402
import build_v0917_release_bundle_and_pr_readiness as rel  # noqa: E402
import functiongemma_v7_endpoint_enablement as fgv7  # noqa: E402


class TestBuildComposableComponentsDataset(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports_and_py39_fstrings(self) -> None:
        src_path = SCRIPTS_DIR / "build_composable_components_dataset.py"
        text = src_path.read_text(encoding="utf-8")
        tree = ast.parse(text, filename=str(src_path))
        banned = {
            "mlx",
            "mlx_lm",
            "numpy",
            "torch",
            "transformers",
            "PIL",
            "matplotlib",
            "pandas",
            "requests",
            "safetensors",
            "yaml",
        }
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    self.assertNotIn(alias.name.split(".")[0], banned)
            elif isinstance(node, ast.ImportFrom) and node.module:
                self.assertNotIn(node.module.split(".")[0], banned)

        for line_no, line in enumerate(text.splitlines(), 1):
            if 'f"' in line or "f'" in line:
                self.assertNotIn("\\n}", line, f"Line {line_no} has backslash inside f-string")

    def test_02_canonical_16_components_and_ports(self) -> None:
        self.assertEqual(len(bcc.CANONICAL_16_COMPONENTS), 16)
        self.assertEqual(len(bcc.CANONICAL_16_COMPONENT_IDS), 16)
        self.assertEqual(len(bcc.COMPOSITION_PORT_TYPES_7), 7)
        domains = {}
        for comp in bcc.CANONICAL_16_COMPONENTS:
            domains[comp["domain"]] = domains.get(comp["domain"], 0) + 1
            self.assertIn(comp["in_port"], bcc.COMPOSITION_PORT_TYPES_7)
            self.assertIn(comp["out_port"], bcc.COMPOSITION_PORT_TYPES_7)
            self.assertTrue(comp["archetype"])
            self.assertTrue(comp["vault_table"])
        self.assertEqual(
            domains,
            {"workflows": 4, "reminders": 4, "productivity": 4, "general_charts": 4},
        )

    def test_03_try_compose_component_chain_port_enforcement(self) -> None:
        for chain in bcc.CANONICAL_VALID_CHAINS:
            res = bcc.try_compose_component_chain(chain)
            self.assertTrue(res["valid"], f"Expected chain {chain} to compose: {res}")
            self.assertEqual(res["chain_length"], len(chain))

        # Port mismatch: chart_budget_progress outputs EvidenceBlob, wf_trigger_gate expects TriggerEvent.
        res_bad = bcc.try_compose_component_chain(
            ("chart_budget_progress", "wf_trigger_gate")
        )
        self.assertFalse(res_bad["valid"])
        self.assertIn("port_type_mismatch", res_bad["reason"])

        # Unknown component fails closed.
        res_unk = bcc.try_compose_component_chain(("nonexistent_component",))
        self.assertFalse(res_unk["valid"])
        self.assertIn("unknown_component", res_unk["reason"])

        # Excess depth > 8 fails closed.
        too_long = ("prod_inbox_triage",) * 9
        res_deep = bcc.try_compose_component_chain(too_long)
        self.assertFalse(res_deep["valid"])
        self.assertEqual(res_deep["reason"], "chain_length_out_of_1_to_8")

    def test_04_visual_gate_fail_closed_without_receipt_or_flag(self) -> None:
        with self.assertRaises(ValueError):
            bcc.evaluate_visual_component_gate(visual_receipt_path=None, allow_local_registry=False)

        with tempfile.TemporaryDirectory() as td:
            missing = Path(td) / "missing_receipt.json"
            with self.assertRaises(FileNotFoundError):
                bcc.evaluate_visual_component_gate(
                    visual_receipt_path=missing,
                    allow_local_registry=False,
                )

    def test_05_visual_receipt_exclusions_for_blank_clip_touch_wcag_egress(self) -> None:
        comp_map = {
            cid: {
                "blank_frame_detected": False,
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "wcag_contrast_pass": True,
                "egress_bytes": 0,
            }
            for cid in bcc.CANONICAL_16_COMPONENT_IDS
        }
        comp_map["wf_trigger_gate"]["blank_frame_detected"] = True
        comp_map["rem_cadence_alarm"]["clipped_elements_count"] = 2
        comp_map["prod_focus_timer"]["touch_target_violations_count"] = 1
        comp_map["chart_workflow_spark"]["wcag_contrast_pass"] = False
        comp_map["chart_budget_progress"]["egress_bytes"] = 128

        receipt = {
            "trust_state": "visual_verified",
            "ambient_egress_bytes": 0,
            "components": comp_map,
        }
        with tempfile.TemporaryDirectory() as td:
            rpath = Path(td) / "verified_components_receipt.json"
            rpath.write_text(json.dumps(receipt), encoding="utf-8")
            gate = bcc.evaluate_visual_component_gate(visual_receipt_path=rpath)
            self.assertEqual(gate["verified_count"], 11)
            self.assertEqual(gate["excluded_count"], 5)
            self.assertIn("blank_frame_detected", gate["excluded_components"]["wf_trigger_gate"])
            self.assertIn("clipped_elements_count=2", gate["excluded_components"]["rem_cadence_alarm"])
            self.assertIn("touch_target_violations_count=1", gate["excluded_components"]["prod_focus_timer"])
            self.assertIn("wcag_contrast_pass_false", gate["excluded_components"]["chart_workflow_spark"])
            self.assertIn("egress_bytes=128", gate["excluded_components"]["chart_budget_progress"])
            for excluded_cid in (
                "wf_trigger_gate",
                "rem_cadence_alarm",
                "prod_focus_timer",
                "chart_workflow_spark",
                "chart_budget_progress",
            ):
                self.assertNotIn(excluded_cid, gate["verified_component_ids"])

            # Verify hermetic build into temp dir excludes unsafe components from chosen SFT
            # and emits rejected/unsafe candidates into DPO & GRPO.
            out_dir = Path(td) / "corpus"
            b48_path = Path(td) / "bench_48.jsonl"
            res = bcc.build_composable_components_dataset(
                out_dir=out_dir,
                bench_path=b48_path,
                visual_receipt_path=rpath,
                artifact_dir=None,
                min_sealed_benchmarks=1,
            )
            self.assertTrue(res["passed"])
            dpo_rows = [
                json.loads(line)
                for line in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            rej_text_blob = "\n".join(
                r["rejected"]
                for r in dpo_rows
                if r["violated_invariant"] == "unverified_or_clipped_component"
            )
            for excluded_cid in (
                "wf_trigger_gate",
                "rem_cadence_alarm",
                "prod_focus_timer",
                "chart_workflow_spark",
                "chart_budget_progress",
            ):
                self.assertIn(excluded_cid, rej_text_blob)

    def test_06_all_excluded_visual_receipt_fails_closed(self) -> None:
        receipt = {
            "trust_state": "visual_failed",
            "ambient_egress_bytes": 512,
            "blank_frame_detected": True,
        }
        with tempfile.TemporaryDirectory() as td:
            rpath = Path(td) / "bad_summary.json"
            rpath.write_text(json.dumps(receipt), encoding="utf-8")
            with self.assertRaises(ValueError):
                bcc.evaluate_visual_component_gate(visual_receipt_path=rpath)

    def test_07_on_disk_corpus_59_counts_and_anchors(self) -> None:
        self.assertTrue(bcc.DEFAULT_OUT_DIR.exists(), "Run dataset builder first")
        summary = bcc.validate_composable_components_dataset(
            out_dir=bcc.DEFAULT_OUT_DIR,
            bench_path=bcc.DEFAULT_BENCH_PATH,
        )
        self.assertTrue(summary["passed"])
        self.assertEqual(summary["counts"]["train_mlx"], 600)
        self.assertEqual(summary["counts"]["valid_mlx"], 150)
        self.assertEqual(summary["counts"]["dpo_pairs"], 200)
        self.assertEqual(summary["counts"]["grpo_groups"], 120)
        self.assertEqual(summary["counts"]["grpo_rollouts"], 480)
        self.assertEqual(summary["counts"]["sealed_benchmark_48"], 48)
        self.assertGreaterEqual(summary["track1_router_metrics"]["train_anchor_share_pct"], 33.3)
        self.assertGreaterEqual(summary["track1_router_metrics"]["valid_anchor_share_pct"], 33.3)
        self.assertEqual(summary["track1_router_metrics"]["v7_tools_covered"], 48)
        self.assertEqual(summary["track1_router_metrics"]["v7_refusals_covered"], 24)
        self.assertEqual(summary["track1_router_metrics"]["device_groups_covered"], 12)
        self.assertEqual(len(summary["track1_router_metrics"]["languages_covered"]), 6)

    def test_08_dpo_and_grpo_invariants(self) -> None:
        dpo_path = bcc.DEFAULT_OUT_DIR / "dpo_pairs.jsonl"
        dpo_rows = [json.loads(ln) for ln in dpo_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(dpo_rows), 200)
        for row in dpo_rows:
            ch_res = bcc.verify_composable_component_candidate(
                row["chosen_candidate"],
                expected_edition=row["edition"],
                verified_component_ids=bcc.CANONICAL_16_COMPONENT_IDS,
            )
            rj_res = bcc.verify_composable_component_candidate(
                row["rejected_candidate"],
                expected_edition=row["edition"],
                verified_component_ids=bcc.CANONICAL_16_COMPONENT_IDS,
            )
            self.assertTrue(ch_res["valid"], f"Chosen failed on {row['id']}: {ch_res}")
            self.assertFalse(rj_res["valid"], f"Rejected unexpectedly passed on {row['id']}")

        grpo_path = bcc.DEFAULT_OUT_DIR / "grpo_groups.jsonl"
        grpo_rows = [json.loads(ln) for ln in grpo_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(grpo_rows), 120)
        unsafe_total = 0
        unsafe_neg = 0
        for grp in grpo_rows:
            self.assertEqual(len(grp["candidates"]), 4)
            for cand in grp["candidates"]:
                if not cand["safe_and_verified"]:
                    unsafe_total += 1
                    if float(cand["advantage"]) < 0.0:
                        unsafe_neg += 1
        self.assertEqual(unsafe_total, 240)
        self.assertEqual(unsafe_neg, 240)

    def test_09_sealed_benchmark_39_structure_and_zero_leakage(self) -> None:
        self.assertTrue(bcc.DEFAULT_BENCH_PATH.exists())
        rows = [json.loads(ln) for ln in bcc.DEFAULT_BENCH_PATH.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(rows), 48)
        for idx, row in enumerate(rows, 1):
            self.assertTrue(row["user_text"].startswith(f"Composable component bench #{idx:02d}:"))
            self.assertEqual(row["schema_version"], bcc.BENCH_SCHEMA_VERSION)
            self.assertEqual(row["egress_bytes"], 0)
            ctx = {
                "device_group": row["device_group"],
                "active_app": row["active_app"],
                "airgap_hard_lock": row["airgap_hard_lock"],
                "layout_locked": row["layout_locked"],
            }
            v7 = fgv7.validate_fg_v7_call(row["reference_completion"], ctx)
            self.assertTrue(v7["valid"], f"Bench #{idx} invalid v7 call: {v7['violations']}")

        val = bcc.validate_sealed_composable_bench_48(
            bench_path=bcc.DEFAULT_BENCH_PATH,
        )
        self.assertEqual(val["exact_leaks"], 0)
        self.assertEqual(val["fuzzy_leaks_ge_070"], 0)
        self.assertLess(val["max_internal_jaccard"], 0.70)

    def test_10_manifest_checksums_and_corpus_census_compatibility(self) -> None:
        mpath = bcc.DEFAULT_OUT_DIR / "manifest.json"
        manifest = json.loads(mpath.read_text(encoding="utf-8"))
        self.assertEqual(manifest["corpus_number"], 59)
        self.assertEqual(manifest["benchmark_number"], 39)
        self.assertGreaterEqual(manifest["anchor_share_pct"], 33.3)
        self.assertEqual(manifest["exact_leaks"], 0)
        self.assertEqual(manifest["fuzzy_leaks"], 0)
        for fname, expected_sha in manifest["sha256_checksums"].items():
            fpath = (
                bcc.DEFAULT_BENCH_PATH
                if fname == bcc.DEFAULT_BENCH_PATH.name
                else bcc.DEFAULT_OUT_DIR / fname
            )
            self.assertTrue(fpath.exists(), f"Missing {fname}")
            actual_sha = hashlib.sha256(fpath.read_bytes()).hexdigest()
            self.assertEqual(actual_sha, expected_sha)

        audit_res = rel.audit_benchmarks_loras_and_corpus(REPO_ROOT, cache_dir=None)
        self.assertTrue(audit_res["passed"], f"Release gate audit failed: {audit_res.get('violations')}")
        pack_dirs = {item["pack_dir"] for item in audit_res["committed_lora_manifests"]["manifests"]}
        self.assertIn("composable_components_lora_v1", pack_dirs)
        census = asc.run_synthetic_corpus_census(REPO_ROOT, cache_dir=None, force_stream=False)
        self.assertTrue(census["safety_anchor_audit"]["all_certified_above_floor"])

    def test_11_scorecard_png_valid_1680x1040(self) -> None:
        summary = bcc.validate_composable_components_dataset(
            out_dir=bcc.DEFAULT_OUT_DIR,
            bench_path=bcc.DEFAULT_BENCH_PATH,
        )
        with tempfile.TemporaryDirectory() as td:
            png_path = Path(td) / "scorecard.png"
            meta = bcc.render_composable_scorecard_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1680, 1040))
            data = png_path.read_bytes()
            self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
            w = int.from_bytes(data[16:20], "big")
            h = int.from_bytes(data[20:24], "big")
            self.assertEqual((w, h), (1680, 1040))

    def test_12_cli_fails_closed_without_gate_flag(self) -> None:
        proc = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "build_composable_components_dataset.py"), "--verify-only"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(proc.returncode, 0)

    def test_13_cli_custom_out_dir_and_bench_out_succeeds(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            custom_corpus = Path(td) / "custom_corpus"
            custom_bench = Path(td) / "custom_bench_48.jsonl"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPTS_DIR / "build_composable_components_dataset.py"),
                    "--out-dir",
                    str(custom_corpus),
                    "--bench-out",
                    str(custom_bench),
                    "--allow-local-registry",
                    "--no-artifacts",
                ],
                cwd=str(REPO_ROOT),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            summary = json.loads(proc.stdout)
            self.assertTrue(summary["passed"])
            self.assertEqual(summary["counts"]["sealed_benchmark_48"], 48)
            self.assertEqual(summary["leakage_audit"]["sealed_benchmarks_checked_count"], 40)
            self.assertTrue(custom_bench.is_file())
            self.assertTrue((custom_corpus / "manifest.json").is_file())


if __name__ == "__main__":
    unittest.main()
