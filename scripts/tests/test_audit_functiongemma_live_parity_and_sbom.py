#!/usr/bin/env python3
"""Unit tests for scripts/audit_functiongemma_live_parity_and_sbom.py (pure stdlib)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[2]
AUDITOR_PATH = REPO_ROOT / "scripts" / "audit_functiongemma_live_parity_and_sbom.py"
TRAINER_PATH = REPO_ROOT / "scripts" / "train_functiongemma_unified_v7.py"

sys.path.insert(0, str(REPO_ROOT / "scripts"))

_SPEC = importlib.util.spec_from_file_location("audit_functiongemma_live_parity_and_sbom", AUDITOR_PATH)
assert _SPEC is not None and _SPEC.loader is not None
auditor = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(auditor)

_TSPEC = importlib.util.spec_from_file_location("train_functiongemma_unified_v7_sbom_test", TRAINER_PATH)
assert _TSPEC is not None and _TSPEC.loader is not None
trainer = importlib.util.module_from_spec(_TSPEC)
_TSPEC.loader.exec_module(trainer)


class TestFunctionGemmaLiveParityAndSbom(unittest.TestCase):
    def test_01_live_rust_registry_extractors_read_real_surfaces(self) -> None:
        boot = auditor.extract_live_boot_tools(REPO_ROOT)
        mobile = auditor.extract_live_mobile_strict_tools(REPO_ROOT)
        desktop = auditor.extract_live_desktop_cli_tools(REPO_ROOT)

        self.assertTrue(boot["exists"])
        self.assertEqual(boot["count"], 33)
        self.assertIn("diagnose_hardware", boot["tools"])
        self.assertIn("select_endpoint", boot["tools"])
        self.assertNotIn("ping_probe", boot["tools"])
        self.assertEqual(len(boot["sha256"]), 64)

        self.assertTrue(mobile["exists"])
        self.assertEqual(mobile["count"], 32)
        self.assertIn("sculpt_ui_surface", mobile["tools"])
        self.assertEqual(len(mobile["sha256"]), 64)

        self.assertTrue(desktop["exists"])
        self.assertEqual(desktop["count"], 120)
        self.assertIn("file_read", desktop["tools"])
        self.assertIn("device_deploy", desktop["tools"])
        self.assertEqual(len(desktop["tree_sha256"]), 64)

    def test_02_live_parity_passes_reconciled_surfaces_and_fails_closed_on_dataset_drift(self) -> None:
        parity = auditor.audit_live_registry_parity(REPO_ROOT)
        self.assertEqual(
            parity["unified_v7_catalog_count"],
            171,
            "Reconciled unified v7 catalog (TIER2_ALLOWED_TOOLS_SET) must match exact 171-tool live union",
        )
        self.assertEqual(parity["live_union_count"], 171)
        self.assertTrue(parity["live_registry_snapshot_fresh"])
        self.assertTrue(parity["surfaces"]["boot"]["parity_ok"])
        self.assertEqual(parity["surfaces"]["boot"]["live_count"], 33)
        self.assertEqual(parity["surfaces"]["boot"]["training_boot_set_count"], 33)
        self.assertEqual(parity["surfaces"]["mobile_strict_grammar"]["live_count"], 32)
        self.assertEqual(parity["surfaces"]["mobile_strict_grammar"]["training_mobile_ext_count"], 32)
        self.assertTrue(parity["surfaces"]["mobile_strict_grammar"]["exact_surface_match"])
        self.assertEqual(parity["surfaces"]["desktop_cli"]["live_count"], 120)
        self.assertEqual(parity["surfaces"]["desktop_cli"]["training_root_cli_set_count"], 120)
        self.assertEqual(parity["surfaces"]["desktop_cli"]["missing_from_unified_v7_count"], 0)
        self.assertEqual(parity["unified_extra_non_live_tools_count"], 0)
        self.assertEqual(parity["unified_missing_live_tools_count"], 0)
        self.assertTrue(parity["live_registry_parity_passed"], json.dumps(parity, indent=2))

        if parity["on_disk_dataset_audit"]["dataset_on_disk_audited"]:
            self.assertEqual(parity["on_disk_dataset_audit"]["non_live_tool_calls"], 0)
            self.assertEqual(parity["on_disk_dataset_audit"]["surface_isolation_violations"], 0)
            self.assertEqual(parity["on_disk_dataset_audit"]["covered_live_tools_count"], 171)
            self.assertTrue(parity["on_disk_dataset_audit"]["dataset_parity_ok"])

        # Negative fail-closed test: injecting a non-live ghost tool or cross-surface leak MUST fail parity
        with tempfile.TemporaryDirectory() as td:
            bad_dir = Path(td)
            (bad_dir / "surfaces").mkdir(parents=True, exist_ok=True)
            (bad_dir / "train_unified_mlx.jsonl").write_text(
                json.dumps({"completion": "<start_function_call>call:totally_ghost_tool{}<end_function_call>"}) + "\n",
                encoding="utf-8",
            )
            (bad_dir / "surfaces" / "mobile_32_train_mlx.jsonl").write_text(
                json.dumps({"completion": "<start_function_call>call:shell_exec{command:<escape>id<escape>}<end_function_call>"}) + "\n",
                encoding="utf-8",
            )
            bad_parity = auditor.audit_live_registry_parity(REPO_ROOT, data_dir=bad_dir)
            self.assertFalse(bad_parity["live_registry_parity_passed"])
            self.assertGreater(bad_parity["on_disk_dataset_audit"]["non_live_tool_calls"], 0)
            self.assertGreater(bad_parity["on_disk_dataset_audit"]["surface_isolation_violations"], 0)

    def test_03_kv_policy_audit_confirms_root_gsq_and_exposes_mobile_divergence(self) -> None:
        kv = auditor.audit_kv_policy_consistency(REPO_ROOT)
        self.assertEqual(kv["engine_default_fallback_kv"], "GsqQ4_0")
        self.assertEqual(kv["root_offline_fallback_gemma3_kv"], "DEFAULT_FALLBACK_KV_PRECISION")
        self.assertEqual(kv["root_hf_hub_ollama_default_kv"], "GsqQ4_0")
        self.assertEqual(kv["root_state_machine_boot_kv"], "GsqQ4_0")
        self.assertTrue(kv["root_cli_kv_consistent"])
        # Mobile still intentionally keeps Q8_0 const / TurboQuantK3V2 unmeasured standby until mobile sign-off
        self.assertFalse(kv["all_surfaces_kv_consistent"])

    def test_04_release_manifest_audit_confirms_head_binding_canonical_hash_and_unsigned_tier(self) -> None:
        git_prov = auditor.get_git_provenance(REPO_ROOT)
        self.assertTrue(git_prov["git_head_verified"])
        man = auditor.audit_release_manifest(REPO_ROOT, git_prov["git_head_sha"])
        self.assertTrue(man["exists"])
        self.assertTrue(man["git_tracked"])
        self.assertTrue(man["canonical_hash_valid"])
        self.assertIsNotNone(man["git_head_sha"])
        if not man["head_ancestor_unverifiable_shallow_clone"]:
            self.assertTrue(man["head_bound_to_reachable_ancestor"])
        man_exact = auditor.audit_release_manifest(REPO_ROOT, man["git_head_sha"])
        self.assertTrue(man_exact["head_bound_to_current_head"])
        man_mismatch = auditor.audit_release_manifest(REPO_ROOT, "0" * 40)
        self.assertFalse(man_mismatch["head_bound_to_current_head"])
        self.assertEqual(man["attestation_tier"], "unsigned_configuration_guidance")
        self.assertFalse(man["ed25519_signed"])

    def test_05_head_bound_sbom_blocks_promotion_and_require_flags_fail_closed(self) -> None:
        sbom = auditor.build_head_bound_training_sbom(REPO_ROOT)
        self.assertEqual(sbom["schema_version"], auditor.SCHEMA_VERSION)
        self.assertEqual(len(sbom["sbom_sha256"]), 64)
        self.assertTrue(sbom["git_provenance"]["git_head_verified"])
        self.assertEqual(len(sbom["environment"]["cargo_lock_sha256"]), 64)
        self.assertEqual(
            sbom["honeypot_scorer_audit"]["scoring_contract"],
            "real_sandbox_split_effects_v4",
        )
        self.assertTrue(sbom["promotion_gates"]["independent_sealed_final_test_verified"])
        self.assertFalse(sbom["promotion_gates"]["independent_sealed_final_quality_passed"])
        self.assertFalse(sbom["promotion_gates"]["physical_device_exact_artifact_verified"])
        self.assertFalse(sbom["promotion_gates"]["release_manifest_ed25519_signed"])
        self.assertTrue(sbom["promotion_gates"]["live_registry_parity_passed"])
        self.assertTrue(sbom["release_manifest_audit"]["full_canonical_hash_valid"])
        self.assertFalse(sbom["ready_for_production_training_promotion"])
        self.assertFalse(sbom["local_artifact_presence"]["unified_v7_gguf_present"])
        self.assertFalse(sbom["local_artifact_presence"]["fresh_styles_pinned_artifacts_present"])

        with tempfile.TemporaryDirectory() as td:
            out_json = Path(td) / "sbom.json"
            rc_ok = auditor.main(["--json-out", str(out_json)])
            self.assertEqual(rc_ok, 0)
            loaded = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertEqual(loaded["sbom_sha256"], sbom["sbom_sha256"])

            rc_parity = auditor.main(["--json-out", str(out_json), "--require-live-parity"])
            self.assertEqual(rc_parity, 0)

            rc_promo = auditor.main(["--json-out", str(out_json), "--require-promotion-ready"])
            self.assertEqual(rc_promo, 1)

    def test_06_unified_v7_trainer_blocks_live_train_on_schema_drift_without_opt_in(self) -> None:
        data_dir = REPO_ROOT / "data" / "v7_unified"
        if not (data_dir / "train_unified_mlx.jsonl").is_file():
            self.skipTest("data/v7_unified not present on disk")
        with tempfile.TemporaryDirectory() as td:
            out_buf = io.StringIO()
            drifted_sbom = {
                "schema_version": auditor.SCHEMA_VERSION,
                "sbom_sha256": "d" * 64,
                "ready_for_production_training_promotion": False,
                "live_registry_parity": {"live_registry_parity_passed": False},
            }
            with mock.patch.object(trainer, "_is_mlx_runtime_available", return_value=True), mock.patch.object(
                trainer, "_build_head_bound_sbom_snapshot", return_value=drifted_sbom
            ):
                with contextlib.redirect_stdout(out_buf):
                    rc = trainer.main([
                        "--data-dir", str(data_dir),
                        "--output-dir", td,
                        "--train",
                        "--json",
                    ])
            self.assertEqual(rc, 1)
            payload = json.loads(out_buf.getvalue())
            self.assertEqual(payload["trust_state"], "blocked_live_registry_schema_drift")
            self.assertIn("sbom_sha256", payload["training_sbom"])
            self.assertFalse(payload["training_sbom"]["live_registry_parity"]["live_registry_parity_passed"])


if __name__ == "__main__":
    unittest.main()
