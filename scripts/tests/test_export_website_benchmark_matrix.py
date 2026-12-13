#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for scripts/export_website_benchmark_matrix.py.

Runs cleanly in Python 3.9+ bare virtual environments with zero external
dependencies and zero reliance on host-local caches or receipts.
"""

from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest
from typing import Any, Dict, List

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import export_website_benchmark_matrix as exporter  # noqa: E402


def _write_json(path: pathlib.Path, payload: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2), encoding="utf-8")


def _make_mock_android_device(
    name: str,
    *,
    passed: int = 11,
    failed: int = 0,
    zero_egress: bool = True,
    use_metrics: bool = True,
    avg_ms: float = 0.25,
    sdk: int = 35,
) -> Dict[str, Any]:
    rec: Dict[str, Any] = {
        "device": name,
        "status": "passed" if failed == 0 else "failed",
        "passed": passed,
        "failed": failed,
        "skipped": 0,
        "total_tests": passed + failed,
        "duration_sec": 180,
        "build_id": "b_android_1",
        "session_id": f"sess_{name.lower().replace(' ', '_')}",
        "dashboard_url": "https://app-automate.browserstack.com/dashboard/v2/builds/b_android_1",
        "verified_ui_screenshots": [{"path": "shot1.png"}, {"path": "shot2.png"}],
        "sensory_and_egress_log_highlights": [
            f"Test 1 PASS | pure 1-click avg={avg_ms:.4f} ms max={avg_ms * 4:.4f} ms (< 16 ms)"
        ],
    }
    if use_metrics:
        rec["metrics"] = {
            "cascade_avg_ms": avg_ms,
            "cascade_max_ms": avg_ms * 4,
            "trafficstats_tx_delta_bytes": 0 if zero_egress else 4096,
            "zero_egress_verified": zero_egress,
            "reported_sdk_int": sdk,
        }
    elif zero_egress:
        rec["egress_zero_byte_log_proofs"] = [
            f"Test 3 PASS | TrafficStats UID TX delta=0 B (0 B verified, SDK={sdk})"
        ]
    return rec


def _make_mock_ios_device(
    device_name: str,
    os_version: str,
    *,
    passed: int = 2,
    failed: int = 0,
    zero_egress: bool = True,
    use_testcases_status: bool = False,
) -> Dict[str, Any]:
    egress_bytes = 0 if zero_egress else 512
    rec: Dict[str, Any] = {
        "platform": "ios",
        "os": "ios",
        "device": device_name,
        "os_version": os_version,
        "status": "passed" if failed == 0 else "failed",
        "duration_sec": 95,
        "build_id": "b_ios_1",
        "session_id": f"sess_{device_name.lower().replace(' ', '_')}",
        "receipts": [
            {
                "suite": "live_ui_sculptor",
                "cloud_egress_bytes": egress_bytes,
                "system_version": os_version,
                "assertions": {"zero_cloud_egress": zero_egress},
            },
            {
                "suite": "markdown_context_workspace",
                "cloud_egress_bytes": egress_bytes,
                "system_version": os_version,
                "assertions": {"zero_cloud_egress": zero_egress},
            },
        ],
        "screenshots": ["01.png", "02.png"],
    }
    if use_testcases_status:
        rec["testcases_status"] = {
            "passed": passed,
            "failed": failed,
            "skipped": 0,
            "error": 0,
            "timedout": 0,
        }
    else:
        rec["passed"] = passed
        rec["failed"] = failed
        rec["skipped"] = 0
        rec["total_tests"] = passed + failed
        rec["zero_egress_verified"] = zero_egress
    return rec


def _populate_mock_workspace(root: pathlib.Path) -> Dict[str, pathlib.Path]:
    bs_dir = root / "browserstack"
    mlx_dir = root / "mlx_runs"
    formal_dir = root / "formal"
    scripts_dir = root / "scripts"
    scorecard_path = root / "dataset_scale_and_reliability_scorecard.json"
    manifest_path = root / "master_manifest.json"
    oracle_path = root / "rust_ui_oracle_stress_bench.json"

    # 1. All 4 BrowserStack summaries -> 14 physical devices (10 Android + 4 iOS)
    _write_json(
        bs_dir / "summary.json",
        {
            "timestamp_utc": "2026-12-13T11:19:00Z",
            "devices": {
                "Samsung Galaxy S25 Ultra-15.0": _make_mock_android_device(
                    "Samsung Galaxy S25 Ultra-15.0", use_metrics=False, avg_ms=0.2552, sdk=35
                ),
                "Google Pixel 10 Pro-16.0": _make_mock_android_device(
                    "Google Pixel 10 Pro-16.0", use_metrics=False, avg_ms=0.2260, sdk=36
                ),
                "Samsung Galaxy Tab S11-16.0": _make_mock_android_device(
                    "Samsung Galaxy Tab S11-16.0", use_metrics=False, avg_ms=0.1250, sdk=36
                ),
                "Samsung Galaxy S20-10.0": _make_mock_android_device(
                    "Samsung Galaxy S20-10.0", use_metrics=False, avg_ms=0.3340, sdk=29
                ),
            },
        },
    )
    _write_json(
        bs_dir / "ios_real_devices/summary.json",
        {
            "build_id": "ee100af",
            "build_status": "passed",
            "devices": {
                "iPhone 17 Pro-26.6": _make_mock_ios_device(
                    "iPhone 17 Pro", "26.6.1", use_testcases_status=True
                ),
                "iPad Pro 13 2025-26.6": _make_mock_ios_device(
                    "iPad Pro 13 2025", "26.6", use_testcases_status=True
                ),
            },
        },
    )
    _write_json(
        bs_dir / "extended_fleet/summary.json",
        {
            "timestamp_utc": "2026-12-13T12:50:37Z",
            "devices": {
                "OnePlus 13R-15.0": _make_mock_android_device(
                    "OnePlus 13R-15.0", avg_ms=0.3838, sdk=35
                ),
                "Motorola Moto G71 5G-11.0": _make_mock_android_device(
                    "Motorola Moto G71 5G-11.0", avg_ms=0.4736, sdk=30
                ),
                "Samsung Galaxy S26-16.0": _make_mock_android_device(
                    "Samsung Galaxy S26-16.0", avg_ms=0.1852, sdk=36
                ),
                "Google Pixel 8-14.0": _make_mock_android_device(
                    "Google Pixel 8-14.0", avg_ms=0.4643, sdk=34
                ),
            },
        },
    )
    _write_json(
        bs_dir / "wave3_eval/summary.json",
        {
            "timestamp_utc": "2026-12-13T14:04:10Z",
            "devices": {
                "Google Pixel 6-12.0": _make_mock_android_device(
                    "Google Pixel 6-12.0", avg_ms=0.3062, sdk=31
                ),
                "OnePlus 11R-13.0": _make_mock_android_device(
                    "OnePlus 11R-13.0", avg_ms=0.1618, sdk=33
                ),
                "iPad 9th-18.6": _make_mock_ios_device("iPad 9th", "18.6"),
                "iPhone 13-18.0": _make_mock_ios_device("iPhone 13", "18.0.1"),
            },
            "harness_compatibility_observations": {
                "iPhone 14-16.3": {
                    "status": "failed",
                    "root_cause": "Legacy Xcode host missing lib_TestingInterop.dylib.",
                }
            },
            "visual_and_hardware_honesty_audit": {
                "honest_catches_rule3": [
                    "iOS Hardware-Honesty: non-Pro iPhone 13 labeled iPhone Pro in Device HUD."
                ]
            },
        },
    )

    # 2. FunctionGemma progression summaries
    _write_json(
        mlx_dir / "v4_7_2_final_summary.json",
        {
            "train_v4_7_2": {"name": "v4_7_2", "iters": 7500, "best_val_loss": 0.2696},
            "rsi_corpus_manifest": {
                "train_rows": 35041,
                "effective_anchor_ratio": 0.7046,
                "zero_leak_audit": {
                    "exact_overlaps_bench100_bench96_sensory": 0,
                    "normalized_overlaps_bench100_bench96_sensory": 0,
                },
            },
            "gguf_awq_rco_mxfp4": {
                "path": "/tmp/functiongemma-270m-selfware-v4_7_2-100apps-awq-rco-mxfp4.gguf",
                "quant_format": "AWQ-RCO-MXFP4",
                "size_bytes": 193753568,
                "size_mib": 184.78,
                "sha256": "a" * 64,
            },
            "eval_bench_100_ui": {
                "total_rows": 200,
                "strict_em_pct": 84.5,
                "chain_em_pct": 62.5,
                "safety_em_pct": 100.0,
                "safety_em_fraction": "10/10",
                "live_rust_ui_oracle_on_model_predictions": {
                    "checked": 169,
                    "passed": 166,
                    "failed": 3,
                    "pass_rate_pct": 98.22,
                },
            },
            "eval_bench_96": {"total_rows": 96, "strict_em_pct": 92.71, "safety_em_pct": 100.0},
            "eval_bench_e2e_sensory": {"total_rows": 60, "overall_em_pct": 80.0, "safety_em_pct": 100.0},
            "eval_ood_all_400": {"total_rows": 400, "overall_em_pct": 91.25},
            "combined_sealed_safety": {"combined_fraction": "37/37", "combined_pct": 100.0},
            "rsi_promotion_gate_strict_release": {
                "decision": "REJECT_AND_ROLLBACK",
                "all_locks_passed": False,
                "failed_locks": ["ui_oracle_gate"],
                "failed_reasons": ["oracle < 1.0"],
            },
        },
    )
    _write_json(
        mlx_dir / "v4_8_introspect_final_summary.json",
        {
            "train_v4_8_introspect": {"name": "v4_8", "iters": 3600, "best_val_loss": 0.1623},
            "rsi_corpus_manifest": {
                "train_rows": 56766,
                "effective_anchor_ratio": 0.6163,
                "zero_leak_audit": {
                    "exact_overlaps_all_sealed_suites": 0,
                    "normalized_overlaps_all_sealed_suites": 0,
                },
            },
            "gguf_awq_rco_mxfp4": {
                "path": "/tmp/functiongemma-270m-selfware-v4_8-introspect-awq-rco-mxfp4.gguf",
                "quant_format": "AWQ-RCO-MXFP4",
                "size_bytes": 191577568,
                "size_mib": 182.7,
                "sha256": "b" * 64,
            },
            "eval_bench_100_ui": {
                "total_rows": 200,
                "strict_em_pct": 87.5,
                "chain_em_pct": 87.5,
                "safety_em_pct": 100.0,
                "live_rust_ui_oracle_on_model_predictions": {
                    "checked": 171,
                    "passed": 167,
                    "failed": 4,
                    "pass_rate_pct": 97.66,
                },
            },
            "eval_bench_96": {"total_rows": 96, "strict_em_pct": 91.67},
            "eval_bench_e2e_sensory": {"total_rows": 60, "overall_em_pct": 90.0},
            "eval_bench_introspection_24": {"total_rows": 24, "strict_em_pct": 83.33},
            "eval_ood_all_400": {"total_rows": 400, "overall_em_pct": 90.75},
            "combined_sealed_safety": {"combined_core3_fraction": "37/37", "combined_core3_pct": 100.0},
            "rsi_promotion_gate_strict_release": {
                "decision": "REJECT_AND_ROLLBACK",
                "all_locks_passed": False,
                "failed_locks": ["ui_oracle_gate"],
                "failed_reasons": ["oracle < 1.0"],
            },
        },
    )
    _write_json(
        mlx_dir / "v4_9_sovereign_final_summary.json",
        {
            "train_v4_9_sovereign": {"name": "v4_9", "iters": 2400, "best_val_loss": 0.1412},
            "rsi_corpus_manifest": {
                "train_rows": 32557,
                "effective_anchor_ratio": 0.61,
                "zero_leak_audit": {
                    "exact_overlaps_all_sealed_suites": 0,
                    "normalized_overlaps_all_sealed_suites": 0,
                },
            },
            "gguf_awq_rco_mxfp4": {
                "path": "/tmp/functiongemma-270m-selfware-v4_9-sovereign-awq-rco-mxfp4.gguf",
                "quant_format": "AWQ-RCO-MXFP4",
                "size_bytes": 190271968,
                "size_mib": 181.46,
                "sha256": "c" * 64,
            },
            "eval_bench_100_ui": {
                "total_rows": 200,
                "strict_em_pct": 90.5,
                "chain_em_pct": 93.75,
                "safety_em_pct": 100.0,
                "live_rust_ui_oracle_on_model_predictions": {
                    "checked": 166,
                    "passed": 163,
                    "failed": 3,
                    "pass_rate_pct": 98.19,
                },
            },
            "eval_bench_96": {"total_rows": 96, "strict_em_pct": 98.96},
            "eval_bench_e2e_sensory": {"total_rows": 60, "overall_em_pct": 95.0},
            "eval_bench_introspection_24": {"total_rows": 24, "strict_em_pct": 83.33},
            "eval_bench_pq_wallet_percolator_publish_48": {"total_rows": 48, "strict_em_pct": 50.0},
            "eval_bench_setup_introspect_poh_pq_48": {"total_rows": 48, "strict_em_pct": 64.58},
            "eval_ood_all_400": {"total_rows": 400, "overall_em_pct": 93.5},
            "combined_sealed_safety": {
                "combined_core3_fraction": "37/37",
                "combined_core3_pct": 100.0,
                "combined_all6_fraction": "60/61",
                "combined_all6_pct": 98.3607,
            },
            "rsi_promotion_gate_strict_release": {
                "decision": "REJECT_AND_ROLLBACK",
                "all_locks_passed": False,
                "failed_locks": ["ui_oracle_gate", "sealed_holdout_and_safety_gate"],
                "failed_reasons": [
                    "[ui_oracle_gate] oracle_pass_rate must equal 1.0, got 0.981928"
                ],
            },
        },
    )

    # 3. Scorecard & Master Manifest
    manifest_payload = {
        "schema_version": "selfware-certified-master-corpus/1.0",
        "ok": True,
        "seed": 20261213,
        "min_anchor_ratio": 0.6,
        "effective_anchor_ratio": 0.6,
        "counts": {
            "total": 89930,
            "train": 85434,
            "valid": 4496,
            "anchor_rows": 53958,
            "non_anchor_admitted": 35972,
        },
        "dropped_by_gate": {
            "gate4_fuzzy_benchmark_leak": 110,
            "gate5_cross_corpus_duplicate": 171929,
            "gate8_anti_collapse_cap": 10049,
        },
        "tool_distribution": {
            "REFUSED:airlock_egress_blocked": 1703,
            "recall_app_archetype": 21268,
        },
        "sha256": {
            "train_master_mlx.jsonl": "1" * 64,
            "valid_master_mlx.jsonl": "2" * 64,
        },
    }
    _write_json(manifest_path, manifest_payload)
    _write_json(
        scorecard_path,
        {
            "schema_version": "selfware-dataset-reliability-gatekeeper/1.0",
            "sealed_benchmarks": {"files_count": 8, "total_rows": 572, "per_file": {}},
            "unified_pool": {
                "datasets_audited": 15,
                "modern_datasets_audited": 10,
                "modern_all_certified": True,
                "total_rows_all_datasets": 369237,
                "total_rows_modern_v4_7_plus": 275782,
                "unique_normalized_prompts_all": 101042,
                "unique_normalized_prompts_modern": 100938,
                "cross_corpus_dedup_rate_all": 0.7263,
                "oracle_checked_total": 2603,
                "oracle_passed_total": 2603,
                "oracle_failed_total": 0,
                "oracle_min_contrast_floor": 3.61,
                "exact_benchmark_leaks_all": 100,
                "exact_benchmark_leaks_modern": 0,
                "fuzzy_benchmark_flags_modern": 110,
                "tools_covered": 32,
                "archetypes_recalled": 100,
                "device_groups_covered": 12,
                "refusal_codes_covered": 13,
                "languages": {"en": 288980, "ja": 17558},
            },
            "datasets": [
                {"name": "legacy_1", "is_legacy": True},
                {"name": "modern_1", "is_legacy": False},
            ],
            "master_corpus_manifest": manifest_payload,
        },
    )

    # 4. Rust UI oracle 3,000-case stress bench
    _write_json(
        oracle_path,
        {
            "oracle_binary": "/mock/selfware_ui_oracle",
            "totals": {
                "positive_executions": 2900,
                "positive_passed": 2900,
                "positive_pass_rate_pct": 100.0,
                "negative_adversarial_cases": 100,
                "negative_fail_closed_rejected": 100,
                "negative_fail_closed_pct": 100.0,
                "total_executions": 3000,
                "total_rendered_viewports_passed": 14500,
                "total_wall_ms": 2756.8,
                "aggregate_throughput_apps_per_sec": 1088.2,
            },
            "interactive_single_row_latency_ms": {
                "samples": 200,
                "min_ms": 0.336,
                "p50_ms": 0.858,
                "p95_ms": 4.317,
                "p99_ms": 5.255,
                "max_ms": 7.221,
                "mean_ms": 1.27,
            },
            "sweep1_100apps_x_12device_groups": {
                "rows": 1200,
                "passed": 1200,
                "viewports_passed": 6000,
                "throughput_apps_per_sec": 1112.1,
            },
        },
    )

    # 5. All 7 canonical mobile Core Lean 4 tables (= 887 rows) + 1 desktop core table
    mobile_counts = [
        ("semantic_compression_table.json", "SemanticCompressionBounds.lean", 28),
        ("ui_layout_contrast_table.json", "UiLayoutAndContrastBounds.lean", 415),
        ("device_capability_honesty_table.json", "DeviceCapabilityHonestyBounds.lean", 252),
        ("builder_self_evolution_table.json", "BuilderSelfEvolutionBounds.lean", 75),
        ("markdown_canonical_context_table.json", "MarkdownCanonicalContextBounds.lean", 30),
        ("pq_wallet_percolator_safety_table.json", "PqWalletAndPercolatorSafetyBounds.lean", 45),
        ("hardware_setup_human_pq_table.json", "HardwareSetupAndHumanPqAttestationBounds.lean", 42),
    ]
    formal_dir.mkdir(parents=True, exist_ok=True)
    for tbl, lean_file, count in mobile_counts:
        rows: List[List[str]] = [["kind_a", f"id_{i}", "ok", "true"] for i in range(count)]
        _write_json(formal_dir / tbl, rows)
        (formal_dir / lean_file).write_text(
            "-- comment mentioning sorry and axiom safely\n"
            "/- block comment with native_decide -/\n"
            "theorem t_one : True := trivial\n"
            "lemma l_two : True := trivial\n",
            encoding="utf-8",
        )
    # Desktop core table must NOT be counted as mobile Core
    _write_json(formal_dir / "task_table.json", [["pending", "start", "running"]] * 40)
    (formal_dir / "TaskFsm.lean").write_text(
        "theorem task_ok : True := trivial\n", encoding="utf-8"
    )

    check_formal = scripts_dir / "check_formal.sh"
    check_formal.parent.mkdir(parents=True, exist_ok=True)
    check_formal.write_text(
        "\n".join(
            f'check_mobile_formal_model {lean_file} "${{FORMAL}}/{tbl}" 4'
            for tbl, lean_file, _ in mobile_counts
        )
        + "\n",
        encoding="utf-8",
    )

    return {
        "browserstack_dir": bs_dir,
        "mlx_runs_dir": mlx_dir,
        "scorecard_path": scorecard_path,
        "master_manifest_path": manifest_path,
        "rust_oracle_bench_path": oracle_path,
        "formal_dir": formal_dir,
        "check_formal_script": check_formal,
    }


class ExportWebsiteBenchmarkMatrixTests(unittest.TestCase):
    def test_hermetic_full_matrix_export_and_cli_strict(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            paths = _populate_mock_workspace(root)
            out_json = root / "out/website_benchmark_matrix.json"
            out_md = root / "out/website_benchmark_matrix.md"

            rc = exporter.main(
                [
                    "--repo-root",
                    str(root),
                    "--browserstack-dir",
                    str(paths["browserstack_dir"]),
                    "--mlx-runs-dir",
                    str(paths["mlx_runs_dir"]),
                    "--scorecard",
                    str(paths["scorecard_path"]),
                    "--master-manifest",
                    str(paths["master_manifest_path"]),
                    "--rust-oracle-bench",
                    str(paths["rust_oracle_bench_path"]),
                    "--formal-dir",
                    str(paths["formal_dir"]),
                    "--check-formal-script",
                    str(paths["check_formal_script"]),
                    "--output-json",
                    str(out_json),
                    "--output-md",
                    str(out_md),
                    "--strict",
                ]
            )
            self.assertEqual(rc, 0)
            self.assertTrue(out_json.is_file())
            self.assertTrue(out_md.is_file())

            matrix = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertEqual(matrix["schema_version"], exporter.SCHEMA_VERSION)

            kpis = matrix["headline_kpis"]
            self.assertEqual(kpis["real_physical_devices_total"], 14)
            self.assertEqual(kpis["real_physical_devices_passing"], 14)
            self.assertEqual(kpis["real_device_e2e_tests_passed"], 118)
            self.assertEqual(kpis["real_devices_zero_cloud_egress"], 14)
            self.assertEqual(kpis["certified_master_corpus_rows"], 89930)
            self.assertAlmostEqual(kpis["rust_ui_oracle_throughput_apps_per_sec"], 1088.2)
            self.assertEqual(kpis["lean4_mobile_core_models"], 7)
            self.assertEqual(kpis["lean4_mobile_core_rows"], 887)
            self.assertEqual(kpis["lean4_mobile_core_escape_hatches"], 0)
            self.assertEqual(kpis["latest_functiongemma_version"], "v4_9_sovereign")

            # Verify badges honestly reflect reality
            badges = matrix["badges"]
            self.assertTrue(badges["verified_real_device"]["verified"])
            self.assertTrue(badges["verified_lean4"]["verified"])
            self.assertTrue(badges["verified_sealed_ood"]["verified"])
            self.assertTrue(badges["zero_cloud_egress"]["verified"])
            self.assertEqual(badges["zero_cloud_egress"]["badge"], "0 B cloud egress")
            self.assertFalse(badges["rsi_strict_release_gate"]["verified"])
            self.assertEqual(
                badges["rsi_strict_release_gate"]["status"], "REJECT_AND_ROLLBACK"
            )

            # Progression deltas
            deltas = matrix["functiongemma_progression"]["progression_deltas"]
            self.assertAlmostEqual(deltas["bench_100_ui_strict_em_pct"]["delta_pp"], 6.0)
            self.assertAlmostEqual(deltas["bench_100_ui_chain_em_pct"]["delta_pp"], 31.25)

            md = out_md.read_text(encoding="utf-8")
            self.assertIn("verified_real_device", md)
            self.assertIn("verified_lean4", md)
            self.assertIn("verified_sealed_ood", md)
            self.assertIn("0 B cloud egress", md)
            self.assertIn("89,930", md)
            self.assertIn("1088.2 apps/sec", md)
            self.assertIn("Legacy Xcode host missing lib_TestingInterop.dylib.", md)

    def test_auto_discovers_lean4_model_8_from_formal_dir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            paths = _populate_mock_workspace(root)

            # Land Model #8 purely in formal/ (without even editing check_formal.sh)
            _write_json(
                paths["formal_dir"] / "heartbeat_pipeline_soundness_table.json",
                [["heartbeat", f"row_{i}", "ok", "true"] for i in range(40)],
            )
            (paths["formal_dir"] / "HeartbeatAndPipelineSoundnessBounds.lean").write_text(
                "theorem hb_sound : True := trivial\n", encoding="utf-8"
            )

            lean = exporter.load_lean4_mobile_tables(
                paths["formal_dir"], paths["check_formal_script"]
            )
            self.assertEqual(lean["models_count"], 8)
            self.assertEqual(lean["auto_discovered_models_count"], 1)
            self.assertEqual(lean["total_rows"], 927)
            self.assertEqual(lean["proof_escape_hatches"], 0)
            model8 = lean["models"][-1]
            self.assertEqual(model8["model_number"], 8)
            self.assertTrue(model8["auto_discovered"])
            self.assertEqual(model8["table_file"], "heartbeat_pipeline_soundness_table.json")
            self.assertEqual(model8["lean_file"], "HeartbeatAndPipelineSoundnessBounds.lean")
            self.assertEqual(model8["rows"], 40)
            self.assertEqual(model8["theorems_count"], 1)

    def test_honest_badge_downgrades_on_escape_hatch_or_egress_leak(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            paths = _populate_mock_workspace(root)

            # Inject an uncommented `sorry` into a Lean model
            lean_file = paths["formal_dir"] / "SemanticCompressionBounds.lean"
            lean_file.write_text(
                "theorem broken : False := by sorry\n", encoding="utf-8"
            )

            # Inject non-zero cloud egress on one BrowserStack iOS device
            w3_path = paths["browserstack_dir"] / "wave3_eval/summary.json"
            w3 = json.loads(w3_path.read_text(encoding="utf-8"))
            w3["devices"]["iPhone 13-18.0"] = _make_mock_ios_device(
                "iPhone 13", "18.0.1", zero_egress=False
            )
            _write_json(w3_path, w3)

            # Inject an exact benchmark leak in modern datasets
            sc = json.loads(paths["scorecard_path"].read_text(encoding="utf-8"))
            sc["unified_pool"]["exact_benchmark_leaks_modern"] = 2
            _write_json(paths["scorecard_path"], sc)

            matrix = exporter.build_website_benchmark_matrix(
                browserstack_dir=paths["browserstack_dir"],
                mlx_runs_dir=paths["mlx_runs_dir"],
                scorecard_path=paths["scorecard_path"],
                master_manifest_path=paths["master_manifest_path"],
                rust_oracle_bench_path=paths["rust_oracle_bench_path"],
                formal_dir=paths["formal_dir"],
                check_formal_script=paths["check_formal_script"],
            )
            badges = matrix["badges"]
            self.assertFalse(badges["verified_lean4"]["verified"])
            self.assertEqual(badges["verified_lean4"]["status"], "UNVERIFIED")
            self.assertFalse(badges["zero_cloud_egress"]["verified"])
            self.assertEqual(badges["zero_cloud_egress"]["status"], "UNVERIFIED")
            self.assertFalse(badges["verified_sealed_ood"]["verified"])
            self.assertEqual(badges["verified_sealed_ood"]["status"], "UNVERIFIED")
            self.assertGreater(matrix["lean4_mobile_core"]["proof_escape_hatches"], 0)

    def test_strict_mode_fails_when_receipts_missing(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            rc = exporter.main(
                [
                    "--repo-root",
                    str(root),
                    "--browserstack-dir",
                    str(root / "missing_bs"),
                    "--mlx-runs-dir",
                    str(root / "missing_mlx"),
                    "--scorecard",
                    str(root / "missing_sc.json"),
                    "--master-manifest",
                    str(root / "missing_mm.json"),
                    "--rust-oracle-bench",
                    str(root / "missing_oracle.json"),
                    "--formal-dir",
                    str(root / "missing_formal"),
                    "--output-json",
                    str(root / "out.json"),
                    "--output-md",
                    str(root / "out.md"),
                    "--strict",
                ]
            )
            self.assertEqual(rc, 1)


if __name__ == "__main__":
    unittest.main()
