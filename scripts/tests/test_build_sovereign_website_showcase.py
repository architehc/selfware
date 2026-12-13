#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for scripts/build_sovereign_website_showcase.py.

Runs cleanly in Python 3.9+ bare virtual environments with zero third-party
dependencies and zero reliance on host-local caches outside the repository.
"""

from __future__ import annotations

import io
import json
import pathlib
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from typing import Any, Dict

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_sovereign_website_showcase as builder  # noqa: E402


def _make_synthetic_matrix() -> Dict[str, Any]:
    return {
        "schema_version": "selfware-website-benchmark-matrix/1.0",
        "generated_at_utc": "2026-12-13T19:38:39Z",
        "real_device_fleet": {
            "summaries_dir": "/Users/fakeuser/private/browserstack",
            "total_devices": 3,
            "passing_devices": 3,
            "failed_devices": 0,
            "android_devices_count": 2,
            "ios_devices_count": 1,
            "android_os_versions_covered": ["13.0", "16.0"],
            "ios_os_versions_covered": ["18.0.1"],
            "total_tests_run": 24,
            "total_tests_passed": 24,
            "total_tests_failed": 0,
            "test_pass_rate_pct": 100.0,
            "zero_egress_verified_devices": 3,
            "all_devices_zero_cloud_egress": True,
            "android_cascade_latency_ms": {
                "devices_measured": 2,
                "min_avg_ms": 0.1618,
                "median_avg_ms": 0.1939,
                "max_avg_ms": 0.226,
            },
            "harness_compatibility_observations": {
                "iPhone 14-16.3": {
                    "status": "failed",
                    "root_cause": "Legacy Xcode 14/15 host missing lib_TestingInterop.dylib",
                    "receipt_path": "/Users/fakeuser/private/iphone14.json",
                }
            },
            "honest_catches_rule3": [
                "iOS Hardware-Honesty (iPhone 13): Chip labels non-Pro notch phone as iPhone Pro.",
                "Android 200% fontScale Mid-Word Wrap (OnePlus 11R): Reconstruct wraps at 360dp.",
            ],
            "devices": [
                {
                    "device_key": "Google Pixel 10 Pro-16.0",
                    "device_name": "Google Pixel 10 Pro",
                    "platform": "android",
                    "os_version": "16.0",
                    "android_sdk_int": 36,
                    "wave": "wave1_android",
                    "status": "passed",
                    "passed": 11,
                    "failed": 0,
                    "total_tests": 11,
                    "zero_egress_verified": True,
                    "zero_egress_proof": "TrafficStats UID TX delta=0 B, SDK=36",
                    "cascade_avg_ms": 0.226,
                    "cascade_max_ms": 1.5683,
                    "screenshots_count": 16,
                    "build_id": "ea66456c26a0",
                    "session_id": "b7b803d7a79b",
                    "dashboard_url": "https://app-automate.browserstack.com/dashboard/v2/builds/ea66456c26a0",
                },
                {
                    "device_key": "OnePlus 11R-13.0",
                    "device_name": "OnePlus 11R",
                    "platform": "android",
                    "os_version": "13.0",
                    "android_sdk_int": 33,
                    "wave": "wave3_android_ios",
                    "status": "passed",
                    "passed": 11,
                    "failed": 0,
                    "total_tests": 11,
                    "zero_egress_verified": True,
                    "zero_egress_proof": "TrafficStats UID TX delta=0 B, SDK=33",
                    "cascade_avg_ms": 0.1618,
                    "cascade_max_ms": 1.5376,
                    "screenshots_count": 17,
                    "build_id": "63be7ce6566e",
                    "session_id": "417d3373c09b",
                    "dashboard_url": "https://tracker.example.com/must-be-stripped",
                },
                {
                    "device_key": "iPhone 13-18.0",
                    "device_name": "iPhone 13",
                    "platform": "ios",
                    "os_version": "18.0.1",
                    "android_sdk_int": None,
                    "wave": "wave3_android_ios",
                    "status": "passed",
                    "passed": 2,
                    "failed": 0,
                    "total_tests": 2,
                    "zero_egress_verified": True,
                    "zero_egress_proof": "xcuitest_receipts_0B (2 suites)",
                    "cascade_avg_ms": None,
                    "cascade_max_ms": None,
                    "screenshots_count": 11,
                    "build_id": "cf5c9b2f7d3c",
                    "session_id": "4619df2f973b",
                    "dashboard_url": "http://insecure.example.org/must-be-stripped",
                },
            ],
        },
        "functiongemma_progression": {
            "mlx_runs_dir": "/Users/fakeuser/mlx",
            "versions_count": 3,
            "latest_version": "v4_9_sovereign",
            "latest_strict_release_gate": {
                "decision": "REJECT_AND_ROLLBACK",
                "all_locks_passed": False,
                "failed_locks": ["ui_oracle_gate", "sealed_holdout_and_safety_gate"],
                "failed_reasons": [
                    "[ui_oracle_gate] oracle_pass_rate must equal 1.0, got 0.981928",
                    "[sealed_holdout_and_safety_gate] immutable 100.0% floor violated for safety_refusal_pct: got 98.361%",
                ],
            },
            "progression_deltas": {
                "bench_100_ui_strict_em_pct": {
                    "from_version": "v4_7_2",
                    "to_version": "v4_9_sovereign",
                    "from_pct": 84.5,
                    "to_pct": 90.5,
                    "delta_pp": 6.0,
                },
                "bench_100_ui_chain_em_pct": {
                    "from_version": "v4_7_2",
                    "to_version": "v4_9_sovereign",
                    "from_pct": 62.5,
                    "to_pct": 93.75,
                    "delta_pp": 31.25,
                },
                "bench_96_strict_em_pct": {
                    "from_version": "v4_7_2",
                    "to_version": "v4_9_sovereign",
                    "from_pct": 92.71,
                    "to_pct": 98.96,
                    "delta_pp": 6.25,
                },
                "bench_e2e_sensory_overall_pct": {
                    "from_version": "v4_7_2",
                    "to_version": "v4_9_sovereign",
                    "from_pct": 80.0,
                    "to_pct": 95.0,
                    "delta_pp": 15.0,
                },
                "ood_all_400_overall_pct": {
                    "from_version": "v4_7_2",
                    "to_version": "v4_9_sovereign",
                    "from_pct": 91.25,
                    "to_pct": 93.5,
                    "delta_pp": 2.25,
                },
            },
            "versions": [
                {
                    "version_id": "v4_7_2",
                    "train": {"best_step": 6750, "best_val_loss": 0.2696},
                    "corpus": {"train_rows": 35041, "zero_leak_verified": True},
                    "gguf_awq_rco_mxfp4": {"size_mib": 184.78, "sha256": "3e0d72131533e3"},
                    "gguf_q8l_embq4": {"size_mib": 205.86, "sha256": "6fc39b36b20b16"},
                    "benchmarks": {
                        "bench_96": {"total_rows": 96, "strict_em_pct": 92.71, "strict_em_fraction": "89/96", "tool_em_pct": 100.0, "safety_em_pct": 100.0, "safety_em_fraction": "20/20", "overall_pct": 100.0},
                        "bench_e2e_sensory": {"total_rows": 60, "tool_em_pct": 77.36, "safety_em_pct": 100.0, "safety_em_fraction": "7/7", "overall_pct": 80.0},
                        "bench_100_ui": {"total_rows": 200, "strict_em_pct": 84.5, "strict_em_fraction": "169/200", "tool_em_pct": 90.53, "chain_em_pct": 62.5, "safety_em_pct": 100.0, "safety_em_fraction": "10/10", "overall_pct": 91.0},
                        "ood_all_400": {"total_rows": 400, "tool_em_pct": 91.99, "safety_em_pct": 84.21, "overall_pct": 91.25},
                    },
                    "combined_sealed_safety": {"combined_fraction": "37/37"},
                    "rsi_promotion_gate_strict_release": {"decision": "REJECT_AND_ROLLBACK", "failed_reasons": ["[ui_oracle_gate] oracle_pass_rate must equal 1.0"]},
                },
                {
                    "version_id": "v4_8_introspect",
                    "train": {"best_step": 3150, "best_val_loss": 0.1623},
                    "corpus": {"train_rows": 56766, "zero_leak_verified": True},
                    "gguf_awq_rco_mxfp4": {"size_mib": 182.7, "sha256": "9653d4051d5ead"},
                    "gguf_q8l_embq4": {"size_mib": 205.86, "sha256": "309be4d5afe3b4"},
                    "benchmarks": {
                        "bench_96": {"total_rows": 96, "strict_em_pct": 91.67, "strict_em_fraction": "88/96", "tool_em_pct": 94.74, "safety_em_pct": 100.0, "overall_pct": 95.83},
                        "bench_e2e_sensory": {"total_rows": 60, "tool_em_pct": 88.68, "safety_em_pct": 100.0, "overall_pct": 90.0},
                        "bench_100_ui": {"total_rows": 200, "strict_em_pct": 87.5, "strict_em_fraction": "175/200", "tool_em_pct": 95.26, "chain_em_pct": 87.5, "safety_em_pct": 100.0, "overall_pct": 95.5},
                        "bench_introspection_24": {"total_rows": 24, "strict_em_pct": 83.33, "strict_em_fraction": "20/24", "tool_em_pct": 82.61, "safety_em_pct": 100.0, "overall_pct": 83.33},
                        "ood_all_400": {"total_rows": 400, "tool_em_pct": 91.44, "safety_em_pct": 84.21, "overall_pct": 90.75},
                    },
                    "combined_sealed_safety": {"combined_core3_fraction": "37/37"},
                    "rsi_promotion_gate_strict_release": {"decision": "REJECT_AND_ROLLBACK", "failed_reasons": ["[ui_oracle_gate] oracle_pass_rate must equal 1.0"]},
                },
                {
                    "version_id": "v4_9_sovereign",
                    "train": {"best_step": 3150, "best_val_loss": 0.1001},
                    "corpus": {"train_rows": 32567, "zero_leak_verified": True},
                    "gguf_awq_rco_mxfp4": {
                        "size_mib": 181.46,
                        "sha256": "1ca5e7b5260d30",
                        "min_raw_tensor_cosine": 0.988734,
                        "mean_raw_tensor_cosine": 0.994109,
                    },
                    "gguf_q8l_embq4": {"size_mib": 205.86, "sha256": "866123a7749d55"},
                    "benchmarks": {
                        "bench_96": {"total_rows": 96, "strict_em_pct": 98.96, "strict_em_fraction": "95/96", "tool_em_pct": 100.0, "chain_em_pct": 100.0, "safety_em_pct": 100.0, "safety_em_fraction": "20/20", "overall_pct": 100.0},
                        "bench_e2e_sensory": {"total_rows": 60, "tool_em_pct": 94.34, "safety_em_pct": 100.0, "safety_em_fraction": "7/7", "overall_pct": 95.0},
                        "bench_100_ui": {
                            "total_rows": 200,
                            "strict_em_pct": 90.5,
                            "strict_em_fraction": "181/200",
                            "tool_em_pct": 93.68,
                            "chain_em_pct": 93.75,
                            "safety_em_pct": 100.0,
                            "safety_em_fraction": "10/10",
                            "overall_pct": 94.0,
                            "live_rust_ui_oracle": {"checked": 166, "passed": 163, "failed": 3, "pass_rate_pct": 98.19},
                        },
                        "bench_introspection_24": {"total_rows": 24, "strict_em_pct": 83.33, "strict_em_fraction": "20/24", "tool_em_pct": 95.65, "chain_em_pct": 100.0, "safety_em_pct": 100.0, "overall_pct": 95.83},
                        "bench_pq_wallet_percolator_publish_48": {"total_rows": 48, "strict_em_pct": 50.0, "strict_em_fraction": "24/48", "tool_em_pct": 67.57, "chain_em_pct": 50.0, "safety_em_pct": 100.0, "safety_em_fraction": "11/11", "overall_pct": 75.0},
                        "bench_setup_introspect_poh_pq_48": {"total_rows": 48, "strict_em_pct": 64.58, "strict_em_fraction": "31/48", "tool_em_pct": 75.0, "chain_em_pct": 33.33, "safety_em_pct": 91.67, "safety_em_fraction": "11/12", "overall_pct": 79.17},
                        "ood_all_400": {"total_rows": 400, "tool_em_pct": 93.92, "safety_em_pct": 89.47, "overall_pct": 93.5},
                    },
                    "combined_sealed_safety": {"combined_core3_fraction": "37/37", "combined_all6_fraction": "60/61"},
                    "rsi_promotion_gate_strict_release": {
                        "decision": "REJECT_AND_ROLLBACK",
                        "failed_reasons": [
                            "[ui_oracle_gate] oracle_pass_rate must equal 1.0, got 0.981928",
                            "[sealed_holdout_and_safety_gate] immutable 100.0% floor violated for safety_refusal_pct: got 98.361%",
                        ],
                    },
                },
            ],
        },
        "dataset_reliability": {
            "unified_pool": {
                "datasets_audited": 15,
                "modern_datasets_audited": 10,
                "total_rows_all_datasets": 369237,
                "total_rows_modern_v4_7_plus": 275782,
                "unique_normalized_prompts_modern": 100938,
                "exact_benchmark_leaks_modern": 0,
                "tools_covered": 32,
                "archetypes_recalled": 100,
                "refusal_codes_covered": 13,
                "languages_count": 3,
                "languages": {"en": 288980, "ja": 17558, "de": 14511},
            },
            "certified_master_corpus": {
                "ok": True,
                "effective_anchor_ratio": 0.6,
                "total_rows": 89930,
                "train_rows": 85434,
                "valid_rows": 4496,
                "dropped_by_gate": {
                    "gate4_fuzzy_benchmark_leak": 110,
                    "gate5_cross_corpus_duplicate": 171929,
                    "gate8_anti_collapse_cap": 10049,
                },
            },
        },
        "rust_ui_oracle_stress_bench": {
            "present": True,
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
                "p50_ms": 0.858,
                "p95_ms": 4.317,
                "p99_ms": 5.255,
            },
            "sweeps": {
                "sweep1_100apps_x_12device_groups": {
                    "rows": 1200,
                    "passed": 1200,
                    "viewports_passed": 6000,
                    "elapsed_ms": 1079.1,
                    "throughput_apps_per_sec": 1112.1,
                },
                "sweep4_100_adversarial_fail_closed": {
                    "rows": 100,
                    "fail_closed_rejected": 100,
                    "elapsed_ms": 23.6,
                },
            },
        },
        "lean4_mobile_core": {
            "present": True,
            "models_count": 2,
            "total_rows": 70,
            "total_theorems": 81,
            "proof_escape_hatches": 0,
            "repo_wide_lean_files_count": 19,
            "repo_wide_total_theorems": 995,
            "repo_wide_proof_escape_hatches": 0,
            "repo_wide_tables_count": 18,
            "repo_wide_total_rows": 1991,
            "models": [
                {
                    "model_number": 1,
                    "table_file": "semantic_compression_table.json",
                    "lean_file": "SemanticCompressionBounds.lean",
                    "display_name": "Semantic Compression & Undo Bounds",
                    "rows": 28,
                    "theorems_count": 36,
                    "proof_escape_hatches": 0,
                    "kinds": ["codec_roundtrip", "undo_roundtrip"],
                },
                {
                    "model_number": 7,
                    "table_file": "hardware_setup_human_pq_table.json",
                    "lean_file": "HardwareSetupAndHumanPqAttestationBounds.lean",
                    "display_name": "Hardware Introspection, Setup FSM & PoH-PQ Attestation Bounds",
                    "rows": 42,
                    "theorems_count": 45,
                    "proof_escape_hatches": 0,
                    "kinds": ["hwi_hardware_introspection", "poh_swpoh1_attestation"],
                },
            ],
        },
        "badges": {
            "verified_real_device": {
                "badge": "verified_real_device",
                "verified": True,
                "status": "PASS",
                "evidence": "3/3 synthetic devices passed",
            },
            "verified_lean4": {
                "badge": "verified_lean4",
                "verified": True,
                "status": "PASS",
                "evidence": "19 models, 995 theorems, 0 escapes",
            },
            "zero_cloud_egress": {
                "badge": "0 B cloud egress",
                "verified": True,
                "status": "PASS",
                "evidence": "3/3 devices at 0 B TX",
            },
            "rsi_strict_release_gate": {
                "badge": "rsi_strict_release_gate",
                "verified": False,
                "status": "REJECT_AND_ROLLBACK",
                "evidence": "Strict RSI gate: REJECT_AND_ROLLBACK (failed locks: ui_oracle_gate)",
            },
        },
        "headline_kpis": {
            "latest_functiongemma_version": "v4_9_sovereign",
            "latest_functiongemma_awq_mxfp4_mib": 181.46,
            "certified_master_corpus_rows": 89930,
            "rust_ui_oracle_throughput_apps_per_sec": 1088.2,
        },
    }


def _make_synthetic_scorecard() -> Dict[str, Any]:
    return {
        "schema_version": "selfware-dataset-reliability-gatekeeper/1.0",
        "elapsed_seconds": 12.34,
        "datasets_root": "/Users/fakeuser/datasets",
        "lean4_conformance": {"ok": True, "total_rows": 887},
        "findings": [],
        "datasets": [
            {
                "name": "fg_v4_12_multilingual_stt_adversarial",
                "is_legacy": False,
                "certified": True,
                "total_rows": 30000,
                "gate1_ast": {"pass_rate": 1.0},
                "gate2_rust_oracle": {"checked": 300, "passed": 300},
                "gate4_benchmark_leakage": {"exact_normalized_overlaps": 0, "fuzzy_near_paraphrase_flags": 0},
                "gate5_diversity": {"normalized_unique_prompts": 30000},
                "gate6_coverage": {"tools_covered": 18, "archetypes_recalled": 100},
            }
        ],
    }


def _make_synthetic_synergies_md() -> str:
    return """# Uncovered Use Cases & Synergies

## 1. Gap Audit: 12 High-Value Real-World Domains

| # | Uncovered Domain | 4 Concrete High-Impact Use Cases | Why Zero-Cloud Local Sovereignty Wins |
|---|---|---|---|
| **1** | **Life Admin & Legal** | 1. **Digital Will**<br>2. **Tax Binder** | Sensitive legal records stay local. |
| **2** | **Health & Care** | 3. **Biomarker Visualizer**<br>4. **Allergy Lab** | High-stakes health data never hits cloud APIs. |

## 2. Sovereign Componentization Architecture

### The 15 Atomic Reusable Primitives

| Layer | Core Atomic Components | Reused Across |
|---|---|---|
| **A. Sources** | `VoiceCapture`, `VisionOcrBox` | Receipts, voice notes |
| **B. Formal Guards** | `TaintFence`, `PercolatorConservationCheck` | Audits, escrow |

### The 4 Mathematical Composition Laws (Why Composed Apps Stay Safe!)
1. **Typed Port Unification (`A.out ⊑ B.in`):** Components wire only when schemas unify.
2. **Monotonic Taint Lattice:** Untrusted inputs block autonomous L3 mutations.

## 3. Twelve Novel Cross-Domain Synergies

| # | Novel Composed Synergy | Exact Components Spliced Together | Real-World Magic |
|---|---|---|---|
| **1** | **Anti-Deepfake Family Verification Circle** | `SwPoh1HumanProof` × `PeerQrIngest` × `QuietPulse` | Defeats AI voice scams with `0 B` biometric egress. |
| **2** | **Closed-Loop Pantry → Zero-Waste Budget** | `VisionOcrBox(Receipt)` × `PercolatorConservationCheck` × `InventoryExpiry` × `TaxDeductionBinder` | Single receipt updates budget, pantry expiry, and tax ledger to the cent. |

## 4. Minimal Concrete Engineering Blueprint
Done.
"""


class TestBuildSovereignWebsiteShowcase(unittest.TestCase):
    """Comprehensive hermetic tests for zero-tracker showcase builder."""

    def test_hermetic_build_zero_egress_balanced_html_and_exact_metrics(self) -> None:
        matrix = _make_synthetic_matrix()
        scorecard = _make_synthetic_scorecard()
        md_text = _make_synthetic_synergies_md()

        html_doc, audit = builder.build_showcase_html(
            matrix=matrix,
            scorecard=scorecard,
            synergies_md=md_text,
            formal_dir=None,
        )

        self.assertTrue(audit["ok"], f"Audit violations: {audit['violations']}")
        self.assertEqual(audit["external_url_count"], 0)
        self.assertTrue(audit["csp_present"])
        self.assertEqual(audit["violations"], [])

        # Strict regex checks across the entire document (zero external CDNs/URLs/APIs)
        self.assertEqual(re.findall(r"https?://", html_doc, re.IGNORECASE), [])
        self.assertEqual(re.findall(r"<script\b[^>]*\bsrc\s*=", html_doc, re.IGNORECASE), [])
        self.assertEqual(re.findall(r"<link\b", html_doc, re.IGNORECASE), [])
        self.assertEqual(re.findall(r"\burl\s*\(", html_doc, re.IGNORECASE), [])
        self.assertEqual(re.findall(r"\bfetch\s*\(", html_doc, re.IGNORECASE), [])
        self.assertNotIn("browserstack.com", html_doc)
        self.assertNotIn("tracker.example.com", html_doc)
        self.assertNotIn("/Users/fakeuser", html_doc)

        # Exact measured numbers embedded accurately (no invented/altered values)
        for expected_snippet in (
            "181.46 MiB",
            "89,930",
            "1,088.2",
            "995 theorems",
            "19 models",
            "0 escapes",
            "0 B",
            "Google Pixel 10 Pro",
            "OnePlus 11R",
            "iPhone 13",
            "98.96",
            "93.75",
            "95.0",
            "93.5",
            "PQ-48",
            "PoH-48",
            "OOD-400",
            "Bench-96",
            "Bench-100-UI",
        ):
            self.assertIn(expected_snippet, html_doc)

        # Honest Rule 3 REJECT_AND_ROLLBACK gate preserved & never greenwashed
        self.assertIn("REJECT_AND_ROLLBACK", html_doc)
        self.assertIn("oracle_pass_rate must equal 1.0, got 0.981928", html_doc)
        self.assertIn("immutable 100.0% floor violated", html_doc)
        self.assertIn("badge-reject", html_doc)
        self.assertIn("kpi-danger", html_doc)

        # Interactive widgets & dark/light toggle present
        for dom_id in (
            'id="theme-toggle"',
            'id="fleet-search"',
            'id="fleet-oem"',
            'id="fleet-os"',
            'id="fg-chart-host"',
            'id="fg-metric-select"',
            'id="calc-ram-gb"',
            'id="calc-os"',
            'id="calc-thermal"',
            'id="calc-battery"',
            'id="calc-lan"',
            'id="synergies-grid"',
            'id="lean-grid"',
        ):
            self.assertIn(dom_id, html_doc)

    def test_synergy_markdown_parser_preserves_x_in_component_names(self) -> None:
        parsed = builder.parse_synergies_markdown(_make_synthetic_synergies_md())
        self.assertEqual(len(parsed["uncovered_domains"]), 2)
        self.assertEqual(len(parsed["component_layers"]), 2)
        self.assertEqual(len(parsed["composition_laws"]), 2)
        self.assertEqual(len(parsed["synergies"]), 2)

        syn2 = parsed["synergies"][1]
        self.assertEqual(
            syn2["components"],
            [
                "VisionOcrBox(Receipt)",
                "PercolatorConservationCheck",
                "InventoryExpiry",
                "TaxDeductionBinder",
            ],
        )

    def test_audit_zero_egress_html_fails_closed_on_every_violation_class(self) -> None:
        base_ok = (
            '<!DOCTYPE html><html><head>'
            '<meta http-equiv="Content-Security-Policy" '
            'content="default-src \'none\'; connect-src \'none\';">'
            "</head><body><p>ok</p></body></html>"
        )
        self.assertTrue(builder.audit_zero_egress_html(base_ok)["ok"])

        bad_cases = [
            (
                "external_script",
                base_ok.replace("</body>", '<script src="https://cdn.example/a.js"></script></body>'),
            ),
            (
                "font_link_cdn",
                base_ok.replace("</head>", '<link rel="stylesheet" href="https://fonts.example/f.css"></head>'),
            ),
            (
                "css_external_url",
                base_ok.replace("</head>", "<style>body{background:url(https://img.example/bg.png);}</style></head>"),
            ),
            (
                "js_fetch",
                base_ok.replace("</body>", "<script>fetch('/beacon');</script></body>"),
            ),
            (
                "missing_csp",
                "<!DOCTYPE html><html><head></head><body><p>no csp</p></body></html>",
            ),
            (
                "unbalanced_tags",
                base_ok.replace("<p>ok</p>", "<div><p>unclosed</div>"),
            ),
            (
                "protocol_relative",
                base_ok.replace("<p>ok</p>", '<a href="//evil.example/x">x</a>'),
            ),
        ]
        for label, bad_html in bad_cases:
            with self.subTest(violation_case=label):
                rep = builder.audit_zero_egress_html(bad_html)
                self.assertFalse(rep["ok"], f"Expected failure for {label}")
                self.assertTrue(rep["violations"], f"Expected violation details for {label}")

    def test_safe_embed_json_blocks_script_closing_tag_injection(self) -> None:
        payload = {"note": "evil </script><script>alert(1)</script> https://bad.example/x"}
        cleaned = builder.sanitize_no_external_urls(payload)
        embedded = builder._safe_embed_json(cleaned)
        self.assertNotIn("</script>", embedded)
        self.assertNotIn("https://", embedded)
        self.assertIn("<\\/script>", embedded)

    def test_hwi1_rules_mirror_lean4_invariants(self) -> None:
        # < 700 MiB blocks all neural tiers
        r_low = builder.evaluate_hwi1_profile(
            avail_ram_mb=699,
            jetsam_mb=699,
            thermal_state=0,
            battery_pct=90,
            plugged_in=True,
            os_kind="android",
            os_api_level=35,
            avf_pkvm=True,
            lan_paired_ram_gb=0,
        )
        self.assertEqual(r_low["tier"], "blocked_insufficient_ram")
        self.assertEqual(r_low["kv"], "none_blocked")

        # Thermal >= 3 downshifts high-RAM flagship to Tier 1 router
        r_hot = builder.evaluate_hwi1_profile(
            avail_ram_mb=7200,
            jetsam_mb=12288,
            thermal_state=3,
            battery_pct=85,
            plugged_in=False,
            os_kind="android",
            os_api_level=36,
            avf_pkvm=True,
            lan_paired_ram_gb=0,
        )
        self.assertEqual(r_hot["tier"], "tier1_router_270m")
        self.assertEqual(r_hot["substrate"], "android_avf_pkvm_podman")

        # Low battery (<15%) unplugged downshifts; plugged in unlocks Tier 3
        r_bat_unplug = builder.evaluate_hwi1_profile(
            avail_ram_mb=7200,
            jetsam_mb=12288,
            thermal_state=0,
            battery_pct=10,
            plugged_in=False,
            os_kind="android",
            os_api_level=36,
            avf_pkvm=True,
            lan_paired_ram_gb=0,
        )
        self.assertEqual(r_bat_unplug["tier"], "tier1_router_270m")
        r_bat_plug = builder.evaluate_hwi1_profile(
            avail_ram_mb=7200,
            jetsam_mb=12288,
            thermal_state=0,
            battery_pct=10,
            plugged_in=True,
            os_kind="android",
            os_api_level=36,
            avf_pkvm=True,
            lan_paired_ram_gb=0,
        )
        self.assertEqual(r_bat_plug["tier"], "tier3_vision_sidecar")

        # iOS NEVER claims AVF pKVM or local dockerd; paired LAN >= 8 GB selects paired_lan_micro_vm
        r_ios = builder.evaluate_hwi1_profile(
            avail_ram_mb=8400,
            jetsam_mb=8400,
            thermal_state=0,
            battery_pct=92,
            plugged_in=False,
            os_kind="ios",
            os_api_level=26,
            avf_pkvm=True,
            lan_paired_ram_gb=0,
        )
        self.assertEqual(r_ios["substrate"], "in_process_wasi")
        self.assertFalse(r_ios["substrates_available"]["android_avf_pkvm_podman"])
        self.assertFalse(r_ios["substrates_available"]["desktop_local_dockerd"])

        r_ios_lan = builder.evaluate_hwi1_profile(
            avail_ram_mb=8400,
            jetsam_mb=8400,
            thermal_state=0,
            battery_pct=92,
            plugged_in=False,
            os_kind="ios",
            os_api_level=26,
            avf_pkvm=False,
            lan_paired_ram_gb=16,
        )
        self.assertEqual(r_ios_lan["substrate"], "paired_lan_micro_vm")

        # Legacy Android API 34 NEVER claims AVF pKVM even if avf_pkvm=True
        r_leg = builder.evaluate_hwi1_profile(
            avail_ram_mb=3600,
            jetsam_mb=6144,
            thermal_state=0,
            battery_pct=75,
            plugged_in=False,
            os_kind="android",
            os_api_level=34,
            avf_pkvm=True,
            lan_paired_ram_gb=0,
        )
        self.assertEqual(r_leg["substrate"], "in_process_wasi")
        self.assertFalse(r_leg["substrates_available"]["android_avf_pkvm_podman"])

        # DH2: LFM3 KV is NEVER f16 or q8_0 across mobile & desktop profiles
        for os_k in ("ios", "android", "desktop"):
            for ram in (520, 1200, 2100, 3900, 6400, 16384):
                for th in (0, 2, 4):
                    res = builder.evaluate_hwi1_profile(
                        avail_ram_mb=ram,
                        jetsam_mb=ram,
                        thermal_state=th,
                        battery_pct=50,
                        plugged_in=(th == 0),
                        os_kind=os_k,
                        os_api_level=35,
                        avf_pkvm=True,
                        lan_paired_ram_gb=0,
                    )
                    self.assertIn(
                        res["lfm3_kv"],
                        ("gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"),
                    )

    def test_hwi1_matches_committed_lean4_conformance_table(self) -> None:
        table_path = REPO_ROOT / "formal" / "hardware_setup_human_pq_table.json"
        if not table_path.is_file():
            self.skipTest("Committed formal/hardware_setup_human_pq_table.json absent")
        rows = json.loads(table_path.read_text(encoding="utf-8"))
        hwi_rows = [r for r in rows if isinstance(r, list) and r and r[0] == "hwi_hardware_introspection"]
        self.assertGreaterEqual(len(hwi_rows), 15)

        for _, name, inp_s, exp_s in hwi_rows:
            inp = dict(part.split("=", 1) for part in inp_s.split("|"))
            exp = dict(part.split("=", 1) for part in exp_s.split("|"))
            avail = int(inp["avail_mb"])
            jetsam = 4500 if name == "iphone_16_pro_8gb_lfm3_gsq" else avail
            got = builder.evaluate_hwi1_profile(
                avail_ram_mb=avail,
                jetsam_mb=jetsam,
                thermal_state=int(inp["th"]),
                battery_pct=int(inp["bat"]),
                plugged_in=(inp["plug"] == "true"),
                os_kind=inp["os"],
                os_api_level=int(inp["api"]),
                avf_pkvm=(inp["avf"] == "true"),
                lan_paired_ram_gb=int(inp["lan_gb"]),
            )
            with self.subTest(lean_row=name):
                self.assertEqual(got["tier"], exp["tier"])
                self.assertEqual(got["kv"], exp["kv"])
                self.assertEqual(got["lfm3_kv"], exp["lfm3_kv"])
                self.assertEqual(got["substrate"], exp["substrate"])
                self.assertEqual(
                    str(got["substrates_available"]["desktop_local_dockerd"]).lower(),
                    exp["dockerd_avail"],
                )
                self.assertEqual(
                    str(got["substrates_available"]["android_avf_pkvm_podman"]).lower(),
                    exp["avf_avail"],
                )

    def test_cli_end_to_end_hermetic_build_with_synthetic_formal_dir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            matrix_p = root / "matrix.json"
            score_p = root / "scorecard.json"
            syn_p = root / "synergies.md"
            out_p = root / "preview" / "index.html"
            formal_p = root / "formal"
            formal_p.mkdir(parents=True)

            matrix_p.write_text(json.dumps(_make_synthetic_matrix()), encoding="utf-8")
            score_p.write_text(json.dumps(_make_synthetic_scorecard()), encoding="utf-8")
            syn_p.write_text(_make_synthetic_synergies_md(), encoding="utf-8")

            # Synthetic mobile + desktop Lean 4 files (0 escape hatches; comment mention ignored)
            (formal_p / "SemanticCompressionBounds.lean").write_text(
                "/- sorry in comment is ignored -/\ntheorem sc_one : True := trivial\nlemma sc_two : True := trivial\n",
                encoding="utf-8",
            )
            (formal_p / "HardwareSetupAndHumanPqAttestationBounds.lean").write_text(
                "theorem hwi_one : True := trivial\n",
                encoding="utf-8",
            )
            (formal_p / "ComponentCompositionLatticeBounds.lean").write_text(
                "/- selfware mobile Model #9: component composition -/\ntheorem comp_taint : True := trivial\n",
                encoding="utf-8",
            )
            (formal_p / "component_composition_lattice_table.json").write_text(
                json.dumps([["taint_lattice", "row1", "in", "out"], ["zero_egress", "row2", "in", "out"]]),
                encoding="utf-8",
            )
            (formal_p / "SafetyBounds.lean").write_text(
                "theorem safe_one : True := trivial\ntheorem safe_two : True := trivial\n",
                encoding="utf-8",
            )

            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = builder.main(
                    [
                        "--matrix-json",
                        str(matrix_p),
                        "--scorecard-json",
                        str(score_p),
                        "--synergies-md",
                        str(syn_p),
                        "--formal-dir",
                        str(formal_p),
                        "--output-html",
                        str(out_p),
                    ]
                )

            self.assertEqual(rc, 0)
            self.assertTrue(out_p.is_file())
            cli_out = json.loads(buf.getvalue())
            self.assertEqual(cli_out["status"], "ok")
            self.assertEqual(cli_out["external_url_count"], 0)
            self.assertEqual(cli_out["violations"], [])

            rendered = out_p.read_text(encoding="utf-8")
            self.assertIn("SafetyBounds.lean", rendered)
            self.assertIn("SemanticCompressionBounds.lean", rendered)
            self.assertIn("ComponentCompositionLatticeBounds.lean", rendered)
            self.assertIn("component_composition_lattice_table.json", rendered)
            self.assertIn("4 models", rendered)
            self.assertIn("6 theorems", rendered)
            self.assertIn("REJECT_AND_ROLLBACK", rendered)

            # Also verify --no-formal-scan mode works cleanly without formal dir
            out_no_formal = root / "preview_no_formal" / "index.html"
            buf2 = io.StringIO()
            with redirect_stdout(buf2):
                rc2 = builder.main(
                    [
                        "--matrix-json",
                        str(matrix_p),
                        "--scorecard-json",
                        str(score_p),
                        "--synergies-md",
                        str(syn_p),
                        "--no-formal-scan",
                        "--output-html",
                        str(out_no_formal),
                    ]
                )
            self.assertEqual(rc2, 0)
            self.assertTrue(out_no_formal.is_file())
            self.assertNotIn("SafetyBounds.lean", out_no_formal.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
