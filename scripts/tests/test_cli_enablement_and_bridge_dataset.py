#!/usr/bin/env python3
"""
Hermetic Python 3.9+ stdlib-only unittest suite for:
  1. `scripts/probe_selfware_cli_and_device_capabilities.py`
     (Live CLI + Mobile Substrate Capability Probe & Auto-Approved GSQ/TurboQuant Model Selector)
  2. `scripts/generate_cli_enablement_and_bridge_dataset.py`
     (4-Track CLI Enablement, GSQ/TurboQuant Setup, Self-Healing & Human<->Device Bridge Dataset)

Runs cleanly inside a bare venv with ZERO third-party dependencies (`scripts/check_ci_parity.sh`).
"""
from __future__ import annotations

import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

THIS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = THIS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_cli_enablement_and_bridge_dataset as gen_v48  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import probe_selfware_cli_and_device_capabilities as cap_probe  # noqa: E402


class TestCliAndDeviceCapabilityProbe(unittest.TestCase):
    def test_live_cli_probe_extracts_real_commands_flags_and_modes(self) -> None:
        cli = cap_probe.probe_selfware_cli(REPO_ROOT)
        self.assertGreaterEqual(cli["global_flags_count"], 25)
        self.assertGreaterEqual(cli["top_level_subcommands_count"], 35)
        self.assertGreaterEqual(cli["total_command_paths_count"], 75)

        paths = set(cli["command_paths"])
        expected_core_paths = {
            "init",
            "guide",
            "chat",
            "run",
            "resume",
            "status",
            "doctor",
            "llm-doctor",
            "boot",
            "config",
            "config show",
            "engine",
            "engine probe",
            "engine preflight",
            "engine run",
            "engine serve",
            "models",
            "models list",
            "models fit",
            "mobile",
            "mobile fleet",
            "mobile probe-adb",
            "mobile tunnel",
            "mobile check-app",
            "workflow",
            "workflow validate",
            "workflow run",
            "resources",
            "resources reap",
            "tasks",
            "killswitch",
            "killswitch status",
            "skill",
            "mcp",
            "lsp",
            "evolve",
            "bench",
        }
        self.assertTrue(
            expected_core_paths.issubset(paths),
            f"Missing probed CLI paths: {sorted(expected_core_paths - paths)}",
        )

        kv_cli_vals = {m["cli_value"] for m in cli["engine_kv_modes"]}
        self.assertTrue({"auto", "gsq", "turboquant", "q8_0", "f16"}.issubset(kv_cli_vals))
        dev_cli_vals = {m["cli_value"] for m in cli["engine_device_modes"]}
        self.assertTrue({"auto", "cpu", "metal", "vulkan", "open-cl"}.issubset(dev_cli_vals))

    def test_live_mobile_substrate_probe_extracts_all_32_tools_apis_features_and_dh2(self) -> None:
        mob = cap_probe.probe_mobile_substrate(REPO_ROOT)

        # All 32 canonical tools match v4.7 exactly
        ts = mob["tools_surface"]
        self.assertEqual(ts["total_canonical_tools"], 32)
        self.assertEqual(ts["rust_mobile_tool_names_count"], 8)
        self.assertEqual(ts["rust_substrate_tool_names_count"], 19)
        self.assertEqual(ts["symbiotic_module_tools_count"], 5)
        self.assertEqual(set(ts["tool_names"]), set(v47.ALLOWED_TOOLS_V4_7))

        # All 11 SubstrateApiMatrix APIs + 4 statuses
        self.assertEqual(mob["substrate_api_matrix"]["count"], 11)
        self.assertEqual(len(mob["substrate_api_matrix"]["statuses"]), 4)
        api_ids = {a["api_id"] for a in mob["substrate_api_matrix"]["apis"]}
        self.assertIn("kv_gsq_q4_0", api_ids)
        self.assertIn("kv_turboquant_k3v2", api_ids)
        self.assertIn("offline_stt_voice", api_ids)

        # PermissionGuide + all 12 HAL PeripheralInterfaces
        pg = mob["permission_guide"]
        self.assertEqual(pg["peripheral_interfaces_count"], 12)
        self.assertIn("steps", pg["guide_fields"])
        self.assertIn("airgap_note", pg["guide_fields"])
        self.assertIn("sandbox_fallback", pg["step_fields"])

        # Real Rust pinned SHA-256 model artifacts
        pa = mob["pinned_model_artifacts"]
        self.assertGreaterEqual(pa["pinned_mobile_models_count"], 10)
        self.assertGreaterEqual(pa["pinned_bundled_variants_count"], 12)
        for art in pa["pinned_mobile_models"] + pa["pinned_bundled_variants"]:
            self.assertTrue(art["sha256_valid_64hex"], f"Invalid SHA-256 in {art['model_id']}")

        # KvPrecision (8) + Lean DH2 theorem + sanitize_lfm3_auto_kv_precision
        kv = mob["kv_cache_and_dh2"]
        self.assertEqual(kv["kv_precisions_count"], 8)
        kv_wire = {k["wire_label"] for k in kv["kv_precisions"]}
        self.assertTrue({"gsq_q4_0", "turboquant_k3v2", "rotated_q4_0", "q8_0", "f16"}.issubset(kv_wire))
        self.assertEqual(set(kv["lfm3_sanitized_from_to_gsq_q4_0"]), {"Q8_0", "F16", "F32"})
        self.assertTrue(kv["lean_dh2_theorem_present"])
        self.assertEqual(len(kv["lean_dh2_auto_lfm3_kv_by_dg"]), 12)

        # SwlTrigger (3) & LocalTriggerCondition (6 incl. time_cron)
        trig = mob["triggers_and_cronjobs"]
        self.assertEqual(len(trig["swl_triggers"]), 3)
        self.assertEqual(len(trig["local_trigger_conditions"]), 6)
        cond_names = {c["condition"] for c in trig["local_trigger_conditions"]}
        self.assertIn("time_cron", cond_names)
        self.assertIn("barometric_delta", cond_names)
        self.assertIn("ble_connect", cond_names)

        # All 15 DeviceSpecificFeatures matching v4.7 with non-empty fallbacks
        feats = mob["device_specific_features"]
        self.assertEqual(feats["count"], 15)
        feat_names = {f["feature"] for f in feats["features"]}
        self.assertEqual(feat_names, set(v47.DEVICE_FEATURES_SET))
        for f in feats["features"]:
            self.assertTrue(len(f["default_fallback"]) > 0, f"Empty fallback on {f['feature']}")

    def test_gsq_turboquant_auto_approval_guardrails_and_lean_dh2(self) -> None:
        # 1. Flagship iOS Wi-Fi + ample storage -> auto-approved LFM3-1.7B GSQ + GsqQ4_0 KV
        res_flag = cap_probe.search_and_select_gsq_model(
            "dg3_ios_flagship_sme2", 3349, 0, "coding", True, 8192
        )
        self.assertTrue(res_flag["auto_approved"])
        self.assertTrue(res_flag["dh2_lfm3_kv_verified"])
        self.assertEqual(res_flag["selected_model"]["model_id"], "lfm3-1.7b-gsq-1gb")
        self.assertEqual(res_flag["recommended_kv_precision"], "GsqQ4_0")
        self.assertEqual(res_flag["selected_model"]["residency_mode"], "DualResident")

        # 2. Swap iPad floor -> SingleResidentSwap + TurboQuantK3V2
        res_swap = cap_probe.search_and_select_gsq_model(
            "dg1_ios_floor_tablet", 1833, 0, "coding", True, 8192
        )
        self.assertTrue(res_swap["auto_approved"])
        self.assertEqual(res_swap["selected_model"]["model_id"], "lfm3-1.7b-gsq-1gb")
        self.assertEqual(res_swap["selected_model"]["residency_mode"], "SingleResidentSwap")
        self.assertEqual(res_swap["recommended_kv_precision"], "TurboQuantK3V2")

        # 3. Budget RouterOnly Android -> 183.45 MiB AWQ-RCO-MXFP4 single-resident + LAN fallback
        res_budget = cap_probe.search_and_select_gsq_model(
            "dg5_android_floor_tablet", 1075, 0, "coding", True, 4096
        )
        self.assertTrue(res_budget["auto_approved"])
        self.assertEqual(res_budget["selected_model"]["quant_format"], "AWQ-RCO-MXFP4")
        self.assertTrue(res_budget["lan_fallback_recommended"])

        # 4. Metered cellular -> MUST defer auto-approval with explicit reason
        res_cell = cap_probe.search_and_select_gsq_model(
            "dg7_android_flagship_vulkan", 5358, 0, "coding", False, 8192
        )
        self.assertFalse(res_cell["auto_approved"])
        self.assertIn("cellular_metered_warning", res_cell["deferred_reasons"])

        # 5. Low storage -> MUST defer auto-approval with insufficient_storage reason
        res_disk = cap_probe.search_and_select_gsq_model(
            "dg7_android_flagship_vulkan", 5358, 0, "coding", True, 300
        )
        self.assertFalse(res_disk["auto_approved"])
        self.assertTrue(any(r.startswith("insufficient_storage") for r in res_disk["deferred_reasons"]))

        # 6. Thermal throttle (therm2) on heavy coding task -> keeps lightweight router responsive / defers Tier-2
        res_hot = cap_probe.search_and_select_gsq_model(
            "dg3_ios_flagship_sme2", 3349, "therm2", "coding", True, 8192
        )
        self.assertTrue(res_hot["lan_fallback_recommended"])
        lfm3_ranked = [m for m in res_hot["ranked_models"] if m["architecture"] == "lfm3_hybrid"]
        for lm in lfm3_ranked:
            self.assertFalse(lm["auto_approved"])
            self.assertIn("thermal_throttle_therm2", lm["deferred_reasons"])
            self.assertNotIn(lm["recommended_kv_precision"], cap_probe.FORBIDDEN_LFM3_KV_PRECISIONS)

        # 7. Unpinned SHA-256 model MUST NEVER auto-approve
        unpinned = cap_probe.GsqTurboQuantModelSpec(
            slug="unpinned_test",
            model_id="unpinned-community-model",
            display_name="Unpinned Community Test",
            tier="tier1_router",
            architecture="gemma3_mqa",
            quant_format="Q4_0",
            size_bytes=150_000_000,
            size_mib=143.05,
            ram_floor_mb=512,
            dual_resident_ram_floor_mb=512,
            supported_tasks=("routing",),
            allowed_kv_precisions=("GsqQ4_0",),
            default_kv_precision="GsqQ4_0",
            pinned_sha256="not-a-valid-sha256",
            pinned_sha256_verified=False,
            sovereign_offline_license=True,
            license_name="MIT",
            download_url="https://example.invalid/model.gguf",
            est_tok_s_flagship=100.0,
            est_tok_s_budget=50.0,
            plain_role_summary="Unpinned test model",
        )
        res_unpinned = cap_probe.search_and_select_gsq_model(
            "dg3_ios_flagship_sme2", 3349, 0, "routing", True, 8192, catalog=(unpinned,)
        )
        self.assertFalse(res_unpinned["auto_approved"])
        self.assertIn("unpinned_or_invalid_sha256", res_unpinned["deferred_reasons"])

        # 8. Exhaustive Lean DH2 sweep across ALL 12 device groups x thermals x RAM levels
        lfm3_models = [m for m in cap_probe.GSQ_TURBOQUANT_MODEL_CATALOG if m.architecture == "lfm3_hybrid"]
        self.assertGreaterEqual(len(lfm3_models), 2)
        for gid in cap_probe.LEAN_DH2_AUTO_LFM3_KV:
            for ram in (1024, 1800, 2800, 5200):
                for therm in (0, 1, 2, 3):
                    for lm in lfm3_models:
                        kv = cap_probe.select_optimal_kv_precision(lm, gid, ram, therm, "coding")
                        self.assertIn(kv, ("GsqQ4_0", "RotatedQ4_0", "TurboQuantK3V2"))
                        self.assertNotIn(kv, ("Q8_0", "F16", "F32"))

    def test_probe_cli_entrypoint_writes_json_and_summary(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_cap_probe_") as td:
            out_json = Path(td) / "probe.json"
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = cap_probe.main(["--repo-root", str(REPO_ROOT), "--out-json", str(out_json), "--print-summary"])
            self.assertEqual(rc, 0)
            self.assertTrue(out_json.is_file())
            payload = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertEqual(payload["summary"]["mobile_canonical_tools"], 32)
            self.assertEqual(payload["summary"]["device_groups_covered"], 12)
            self.assertIn("Selfware Live CLI & Mobile Device-API Capability Probe", buf.getvalue())


class TestCliEnablementAndBridgeDataset(unittest.TestCase):
    def test_dataset_generation_scale_025_verify_zero_leaks_and_invariants(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_8_test_") as td:
            out_dir = Path(td)
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = gen_v48.main([
                    "--out-dir", str(out_dir),
                    "--repo-root", str(REPO_ROOT),
                    "--scale", "0.25",
                    "--verify",
                ])
            self.assertEqual(rc, 0, f"Generator/verifier failed:\n{buf.getvalue()}")

            for fname in (
                "train.jsonl",
                "valid.jsonl",
                "ood.jsonl",
                "manifest.json",
                "verification_report.json",
                "cli_and_device_capability_probe.json",
            ):
                self.assertTrue((out_dir / fname).is_file(), f"Missing output file {fname}")

            rep = json.loads((out_dir / "verification_report.json").read_text(encoding="utf-8"))
            self.assertTrue(rep["ok"], f"Verification errors: {rep['errors_sample']}")
            self.assertEqual(rep["errors_count"], 0)
            self.assertEqual(rep["leaks"]["train_val"], 0)
            self.assertEqual(rep["leaks"]["train_ood"], 0)
            self.assertEqual(rep["leaks"]["val_ood"], 0)
            self.assertEqual(rep["leaks"]["bench96_overlap"], 0)
            self.assertEqual(rep["leaks"]["bench100_ui_overlap"], 0)
            self.assertEqual(rep["leaks"]["bench_sensory_overlap"], 0)
            self.assertEqual(rep["invariants"]["dh2_lfm3_kv_violations"], 0)
            self.assertEqual(rep["invariants"]["dh1_hardware_honesty_violations"], 0)
            self.assertEqual(rep["invariants"]["over_budget_chains"], 0)
            self.assertLessEqual(rep["invariants"]["max_chain_tokens"], 256)
            self.assertEqual(rep["invariants"]["oracle_rejected_rows"], 0)
            self.assertEqual(rep["device_groups_covered"], 12)
            self.assertEqual(set(rep["langs_covered"].keys()), set(v47.SUPPORTED_LANGS))

            for sp in ("train", "val", "ood"):
                for tr in gen_v48.ALL_4_TRACKS:
                    self.assertGreater(rep["tracks_by_split"][sp].get(tr, 0), 0, f"{sp} missing {tr}")

            # At scale=0.25, ~3,050 balanced train rows across 4 tracks
            self.assertGreaterEqual(rep["counts"]["train_balanced_mlx"], 3000)

    def test_negative_validators_catch_dh2_and_dh1_violations(self) -> None:
        # Lean DH2 negative check: Q8_0 and F16 on LFM3 MUST be flagged!
        for bad_kv in ("q8_0", "f16", "f32"):
            bad_row = {
                "group_id": "dg3_ios_flagship_sme2",
                "user_text": "Configure LFM3-1.7B KV cache",
                "expected_tool": "optimize_inference_and_memory",
                "expected_args": {"kv_precision": bad_kv, "optimization": "lfm3_test"},
            }
            errs = gen_v48.check_dh2_lfm3_kv_invariant(bad_row)
            self.assertTrue(len(errs) > 0, f"DH2 failed to reject {bad_kv} on LFM3")

        # Lean DH1 negative checks: no_nfc, no_stt, no_t2, no_cal MUST be flagged!
        bad_dh1_rows = (
            {
                "group_id": "dg4_ios_pro_tablet_m5",
                "expected_tool": "device_interface_bridge",
                "expected_args": {"interface": "nfc_ndef", "action": "read_tag"},
            },
            {
                "group_id": "dg6_android_legacy_nongms",
                "expected_tool": "recall_app_archetype",
                "expected_args": {"archetype": "todoist_gtd_inbox", "device_feature": "offline_stt_voice"},
            },
            {
                "group_id": "dg5_android_floor_tablet",
                "expected_tool": "manage_model_download",
                "expected_args": {"action": "download_pinned", "model_id": "lfm3-1.7b-gsq-1gb", "quantization": "IQ4_XS_RCO"},
            },
            {
                "group_id": "dg12_web_wasm_simd_cpu",
                "expected_tool": "os_personal_bridge",
                "expected_args": {"op": "stage_calendar_event", "strip_exif": False, "prepare_only": True},
            },
        )
        for row in bad_dh1_rows:
            errs = gen_v48.check_dh1_hardware_honesty(row)
            self.assertTrue(len(errs) > 0, f"DH1 failed to catch fake-green row: {row}")

    def test_rust_ui_oracle_integration_when_binary_available(self) -> None:
        oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        if not oracle_bin.is_file():
            self.skipTest("target/release/selfware_ui_oracle not prebuilt in bare CI environment")
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_8_oracle_") as td:
            out_dir = Path(td)
            manifest = gen_v48.generate_cli_enablement_dataset(
                out_dir,
                repo_root=REPO_ROOT,
                scale=0.25,
                rust_oracle_bin=oracle_bin,
            )
            oa = manifest["oracle_audit"]
            self.assertEqual(oa["oracle_mode"], "rust_ui_oracle")
            self.assertGreater(oa["oracle_checked_rows"], 100)
            self.assertEqual(oa["oracle_rejected_rows"], 0)
            self.assertEqual(oa["oracle_passed_rows"], oa["oracle_checked_rows"])


if __name__ == "__main__":
    unittest.main()
