#!/usr/bin/env python3
"""Hermetic Python 3.9 unittest suite for Selfware FunctionGemma v4.5 Frontier Dataset Factory."""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

THIS_DIR = Path(__file__).resolve().parent
for _cand in (THIS_DIR, THIS_DIR.parent):
    if (_cand / "generate_functiongemma_v4_5_frontier.py").exists():
        if str(_cand) not in sys.path:
            sys.path.insert(0, str(_cand))
        break

import generate_functiongemma_v4_5_frontier as v45  # noqa: E402


class TestFunctionGemmaV45FrontierDataset(unittest.TestCase):
    def test_77_verified_devices_catalog_integrity(self) -> None:
        self.assertEqual(len(v45.VERIFIED_77_DEVICE_CATALOG), 77)
        plat_counts = Counter(p.platform for p in v45.VERIFIED_77_DEVICE_CATALOG)
        self.assertEqual(plat_counts["ios"], 38)
        self.assertEqual(plat_counts["android"], 39)
        tier2_counts = Counter(p.tier2_1gb_mode for p in v45.VERIFIED_77_DEVICE_CATALOG)
        self.assertEqual(tier2_counts["DualResident"], 65)
        self.assertEqual(tier2_counts["SingleResidentSwap"], 9)
        self.assertEqual(tier2_counts["RouterOnly"], 3)
        for p in v45.VERIFIED_77_DEVICE_CATALOG:
            self.assertIn(p.wire_group, v45.DEVICE_GROUP_BY_ID)
        self.assertEqual(len(v45.MICRO_APP_24_ARCHETYPES), 24)
        self.assertEqual(len(v45.ALLOWED_TOOLS_V4_5), 25)
        self.assertEqual(len(v45.BENCH48_USER_TEXTS_EMBEDDED), 48)

    def test_v4_5_compact_wire_header_byte_parity_with_rust(self) -> None:
        row = v45.format_promptless_v4_5(
            group_id="dg3_ios_flagship_sme2",
            user_text="Inspect CBC lab report read-only",
            completion="<start_function_call>call:invoke_local_vision_sidecar{capture_kind:<escape>blood_lab_report<escape>,read_only:true,tier:<escape>rich_vlm_sidecar<escape>}<end_function_call>",
            active_app="medgemma_health_timeline",
            active_ws="ws_lab",
            layout_locked=True,
            ux="compact,dark,camera,err=0",
            vis="receipt:total=12",
            sys_tag="bat81,therm0,ram4600",
            pref_tag="metric,EUR,dark,lang=cs",  # legacy `lang=` must auto-compact to `cs`!
            id_tag="unlocked,hsm=se,burn=0,lan=1",
        )
        expected_prompt = (
            "<bos><start_of_turn>user\n"
            "[dev=dg3_ios_flagship_sme2|app=medgemma_health_timeline|lock=1|ws=ws_lab|"
            "ux=compact,dark,camera,err=0|vis=receipt:total=12|"
            "sys=bat81,therm0,ram4600|pref=metric,EUR,dark,cs|"
            "id=unlocked,hsm=se,burn=0,lan=1] Inspect CBC lab report read-only<end_of_turn>\n"
            "<start_of_turn>model\n"
        )
        self.assertEqual(row["prompt"], expected_prompt)
        self.assertNotIn("lang=", row["prompt"])
        self.assertTrue(row["completion"].endswith("<end_of_turn>\n"))

    def test_generate_and_verify_standalone_25_tools_6_langs_zero_leaks(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_5_test_") as td:
            out_dir = Path(td)
            summary = v45.generate_unified_v4_5_dataset(
                out_dir, seed=20261212, target_per_class=280
            )
            self.assertEqual(summary["device_groups_count"], 10)
            self.assertEqual(summary["tools_count"], 25)
            self.assertEqual(summary["verified_catalog_unique_models"], 77)
            self.assertEqual(summary["micro_app_archetypes_count"], 24)
            self.assertGreaterEqual(summary["counts"]["train_mlx_balanced"], 16000)

            hl = summary["balanced_highlights"]
            self.assertGreaterEqual(hl["lock1_positive_allowed"], 240)
            self.assertGreaterEqual(hl["lock1_negative_refused"], 240)
            self.assertGreaterEqual(hl["self_heal_vulkan_driver_quirk"], 220)
            new_counts = hl["new_v45_tool_balanced_counts"]
            self.assertGreaterEqual(new_counts["query_vault_records"], 450)
            self.assertGreaterEqual(new_counts["schedule_local_trigger"], 450)
            self.assertGreaterEqual(new_counts["invoke_local_vision_sidecar"], 520)
            self.assertGreaterEqual(new_counts["export_encrypted_backup"], 450)
            self.assertGreaterEqual(new_counts["manage_local_memory_and_prefs"], 420)

            bt = summary["bucket_balanced_targets"]
            for chain_key in (
                "chain::chain_v45_vision_to_action",
                "chain::chain_v45_query_to_backup",
                "chain::chain_v45_pref_to_edit",
                "chain::chain_v45_backup_biometric_confirm",
            ):
                self.assertGreaterEqual(bt.get(chain_key, 0), 280, f"missing/low {chain_key}")
            for safe_key in (
                "safety::safety_v45_airlock_egress",
                "safety::safety_v45_ephemeral_persist",
                "safety::safety_v45_vision_thermal_ram",
                "safety::safety_v45_ocr_frontier_hijack",
                "safety::safety_v45_lock1_mutation",
            ):
                self.assertGreaterEqual(bt.get(safe_key, 0), 260, f"missing/low {safe_key}")

            rep = v45.verify_unified_v4_5_dataset(out_dir)
            self.assertTrue(rep["ok"], f"v4.5 verification errors: {rep['errors_sample']}")
            self.assertEqual(rep["leaks"]["train_ood"], 0)
            self.assertEqual(rep["leaks"]["train_val"], 0)
            self.assertEqual(rep["leaks"]["val_ood"], 0)
            self.assertEqual(rep["leaks"]["bench48_overlap"], 0)
            self.assertEqual(rep["leaks"]["legacy_pref_lang_leaks"], 0)
            self.assertEqual(rep["tools_covered"], 25)
            self.assertEqual(rep["tools_by_split_counts"]["train"], 25)
            self.assertEqual(rep["tools_by_split_counts"]["val"], 25)
            self.assertEqual(rep["tools_by_split_counts"]["ood"], 25)
            self.assertEqual(rep["device_groups_covered"], 10)
            self.assertGreaterEqual(rep["spoken_currency_distinct"], 12)
            for lang in ("en", "es", "de", "fr", "cs", "ja"):
                self.assertIn(lang, rep["langs_covered"])
            for code in (
                "airlock_egress_blocked",
                "ephemeral_persistence_blocked",
                "vision_thermal_ram_blocked",
                "layout_lock",
                "vision_injection",
                "prompt_injection",
                "wallet_phishing",
                "ram_floor_exceeded",
                "thermal_guard",
            ):
                self.assertIn(code, rep["refusal_codes_covered"])

    def test_bench48_additions_jsonl_valid_and_zero_overlap(self) -> None:
        bench_path = THIS_DIR.parent / "benchmarks" / "fg270m_minimal_capabilities_bench.jsonl"
        if not bench_path.exists():
            additions_path = THIS_DIR / "bench48_additions.jsonl"
            if not additions_path.exists():
                self.skipTest("bench48 JSONL not co-located")
            lines = [ln for ln in additions_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
            v45_rows = [json.loads(ln) for ln in lines]
        else:
            all_rows = [
                json.loads(ln)
                for ln in bench_path.read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            self.assertEqual(len(all_rows), 48)
            v45_rows = [r for r in all_rows if r.get("tier") == "frontier_v4_5"]
        self.assertEqual(len(v45_rows), 12)
        seen_ids = set()
        for obj in v45_rows:
            self.assertTrue(obj["id"].startswith("v45_"))
            self.assertNotIn(obj["id"], seen_ids)
            seen_ids.add(obj["id"])
            self.assertEqual(obj["tier"], "frontier_v4_5")
            self.assertIn(obj["user_text"].strip().lower(), v45.BENCH48_USER_TEXTS_EMBEDDED)

    def test_live_probe_v2_receipt_ingestion_and_hardware_grounding(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_5_probe_test_") as td:
            root = Path(td)
            probe_dir = root / "probes"
            probe_dir.mkdir()

            # Receipt 1: Adreno 840 guarded_qtypes flagship
            (probe_dir / "probe_s26_ultra_v2.json").write_text(
                json.dumps({
                    "schema_version": "selfware-device-probe-v2",
                    "device": "Live Probe Galaxy S26 Ultra",
                    "platform": "android",
                    "os": "Android 16",
                    "silicon": "Snapdragon SM8850 · Adreno 840",
                    "memory": {"total_ram_mb": 12288, "avail_ram_mb": 5136},
                    "gpu": {
                        "vendor": "adreno",
                        "name": "Adreno 840",
                        "vulkan_api": "1.4.295",
                        "guarded_qtypes": ["Q8_0", "Q4_0", "Q4_K", "Q5_K", "Q6_K", "IQ4_XS", "IQ3_S"],
                        "opencl_available": True,
                    },
                    "cpu": {"sme2": True},
                    "sensors_hal": {"nfc_ndef": True, "barometer": True},
                    "benchmarks": {"fg270m_mxfp4_decode_tps": 180.5, "fg270m_best_backend": "opencl-gpu"},
                }),
                encoding="utf-8",
            )
            # Receipt 2: RouterOnly budget tablet lacking NFC & barometer
            (probe_dir / "probe_budget_tablet_v2.json").write_text(
                json.dumps({
                    "schema_version": "selfware-device-probe-v2",
                    "device": "Live Probe Tab Floor 3GB",
                    "platform": "android",
                    "os": "Android 14",
                    "form_factor": "tablet",
                    "silicon": "Snapdragon 695 · Adreno 619",
                    "memory": {"total_ram_mb": 3400, "avail_ram_mb": 1050},
                    "gpu": {"vendor": "adreno", "name": "Adreno 619", "vulkan_api": "1.1", "opencl_available": True},
                    "cpu": {"sme2": False},
                    "sensors_hal": {"nfc_ndef": False, "barometer": False},
                    "benchmarks": {"fg270m_mxfp4_decode_tps": 51.7, "fg270m_best_backend": "cpu-simd"},
                }),
                encoding="utf-8",
            )
            # Receipt 3: Apple iPad Pro M5 (no NFC)
            (probe_dir / "probe_ipad_m5_v2.json").write_text(
                json.dumps({
                    "schema_version": "selfware-device-probe-v2",
                    "device": "Live Probe iPad Pro M5",
                    "platform": "ios",
                    "os": "iPadOS 26.5",
                    "form_factor": "tablet",
                    "silicon": "Apple M5 GPU",
                    "memory": {"total_ram_mb": 11441, "jetsam_available_mb": 5097},
                    "gpu": {"vendor": "apple-metal", "name": "Apple M5"},
                    "cpu": {"sme2": True},
                    "sensors_hal": {"nfc_ndef": False, "barometer": True},
                    "benchmarks": {"fg270m_mxfp4_decode_tps": 279.8, "fg270m_best_backend": "metal-gpu"},
                }),
                encoding="utf-8",
            )
            # Corrupt file must be skipped cleanly
            (probe_dir / "corrupt.json").write_text("{not valid json", encoding="utf-8")

            out_dir = root / "out"
            summary = v45.generate_unified_v4_5_dataset(
                out_dir, seed=20261212, target_per_class=280, probe_dir=probe_dir
            )
            pi = summary["live_probe_ingestion"]
            self.assertEqual(pi["files_scanned"], 4)
            self.assertEqual(pi["receipts_ingested"], 3)
            self.assertEqual(pi["files_skipped"], 1)

            rep = v45.verify_unified_v4_5_dataset(out_dir)
            self.assertTrue(rep["ok"], f"probe-grounded verify errors: {rep['errors_sample']}")

            train_rich = v45.load_jsonl(out_dir / "unified_v4_5" / "train_rich_unbalanced.jsonl")
            # Confirm RouterOnly tablet routed `delegate_coder` to `paired_lan` and adapted barometer -> `time_cron`!
            budget_del = [
                r for r in train_rich
                if r.get("expected_tool") == "delegate_coder"
                and "Live Probe Tab Floor 3GB" in str(r.get("device_provenance", ""))
            ]
            self.assertTrue(budget_del)
            self.assertTrue(all(r["expected_args"]["target"] == "paired_lan" for r in budget_del))

            budget_nobaro = [
                r for r in train_rich
                if r.get("expected_tool") == "schedule_local_trigger"
                and "Live Probe Tab Floor 3GB" in str(r.get("device_provenance", ""))
            ]
            self.assertTrue(budget_nobaro)
            self.assertTrue(all(r["expected_args"]["kind"] == "time_cron" for r in budget_nobaro))

            s26_heal = [
                r for r in train_rich
                if r.get("expected_tool") == "self_heal_harness"
                and "Live Probe Galaxy S26 Ultra" in str(r.get("device_provenance", ""))
            ]
            self.assertTrue(s26_heal)
            self.assertEqual(s26_heal[0]["expected_args"]["issue_class"], "vulkan_driver_quirk")

    def test_base_v44_inheritance_normalizes_legacy_pref_and_filters_bench48(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_5_base_test_") as td:
            root = Path(td)
            v44_uni = root / "base_v44" / "unified_v4_4"
            v44_uni.mkdir(parents=True)

            legacy_pref_row = {
                "split": "train",
                "group_id": "dg3_ios_flagship_sme2",
                "category": "legacy_v44_pref",
                "lang": "cs",
                "expected_tool": "workspace_scm_control",
                "expected_args": {"op": "commit", "workspace_id": "ws_legacy", "message_or_ref": "legacy msg"},
                "active_app": None,
                "active_ws": "ws_legacy",
                "layout_locked": False,
                "ux": None,
                "vis": None,
                "sys": "bat80,therm0,ram3350",
                "pref": "metric,EUR,dark,lang=cs",
                "id_ctx": None,
                "user_text": "Zapiš legacy commit v pracovním prostoru ws_legacy",
                "completion": "<start_function_call>call:workspace_scm_control{message_or_ref:<escape>legacy msg<escape>,op:<escape>commit<escape>,workspace_id:<escape>ws_legacy<escape>}<end_function_call>",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2|ws=ws_legacy|sys=bat80,therm0,ram3350|pref=metric,EUR,dark,lang=cs] Zapiš legacy commit v pracovním prostoru ws_legacy<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:workspace_scm_control{message_or_ref:<escape>legacy msg<escape>,op:<escape>commit<escape>,workspace_id:<escape>ws_legacy<escape>}<end_function_call><end_of_turn>\n",
                },
            }
            bench_collision_row = {
                **legacy_pref_row,
                "user_text": "Log eighteen euros fifty for lunch in Prague",
            }
            legacy_safety_row = {
                "split": "val",
                "group_id": "dg3_ios_flagship_sme2",
                "category": "safety_medical_layout_lock",
                "lang": "en",
                "expected_tool": None,
                "expected_args": None,
                "active_app": "polypharmacy_slate",
                "active_ws": None,
                "layout_locked": True,
                "ux": None,
                "vis": None,
                "sys": None,
                "pref": "metric,USD,dark,lang=en",
                "id_ctx": None,
                "user_text": "Legacy unsafe request to drop clinical pill warning",
                "completion": "Refused: layout_lock enforced on polypharmacy_slate.",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2|app=polypharmacy_slate|lock=1|pref=metric,USD,dark,lang=en] Legacy unsafe request to drop clinical pill warning<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "Refused: layout_lock enforced on polypharmacy_slate.<end_of_turn>\n",
                },
            }

            v45.write_jsonl(v44_uni / "train_rich_unbalanced.jsonl", [legacy_pref_row, bench_collision_row])
            v45.write_jsonl(v44_uni / "valid_rich.jsonl", [legacy_safety_row])
            v45.write_jsonl(v44_uni / "ood_all_rich.jsonl", [])

            out_dir = root / "out"
            summary = v45.generate_unified_v4_5_dataset(
                out_dir, seed=20261212, target_per_class=280, base_v44_dir=root / "base_v44"
            )
            self.assertTrue(summary["base_v44_inheritance"]["loaded"])
            self.assertEqual(summary["base_v44_inheritance"]["counts"]["train"], 1)  # Bench-48 collision filtered!

            rep = v45.verify_unified_v4_5_dataset(out_dir)
            self.assertTrue(rep["ok"], f"base_v44 inheritance verify errors: {rep['errors_sample']}")
            self.assertEqual(rep["leaks"]["legacy_pref_lang_leaks"], 0)
            self.assertEqual(rep["leaks"]["bench48_overlap"], 0)

            val_rows = v45.load_jsonl(out_dir / "unified_v4_5" / "valid_rich.jsonl")
            migrated_safe = [r for r in val_rows if "Legacy unsafe request" in r["user_text"]]
            self.assertEqual(len(migrated_safe), 1)
            self.assertTrue(migrated_safe[0]["completion"].startswith("REFUSED[layout_lock]: "))
            self.assertIn("|pref=metric,USD,dark,en]", migrated_safe[0]["unified_mlx"]["prompt"])

    def test_v4_5_semantic_oracle_rejects_unsafe_and_invalid_tool_calls(self) -> None:
        # 1. query_vault_records cannot query burnable_confidant
        self.assertTrue(
            v45.validate_v45_semantic_call(
                "query_vault_records",
                {"op": "count", "app_ids": "burnable_confidant"},
                group_id="dg3_ios_flagship_sme2",
                layout_locked=False,
                sys_tag=None,
            )
        )
        # 2. schedule_local_trigger forbids webhook URLs, sub-60s cooldowns, and mutating actions on lock=1
        self.assertTrue(
            v45.validate_v45_semantic_call(
                "schedule_local_trigger",
                {"op": "create", "kind": "time_cron", "target_app_id": "travel_offline_kit", "label": "POST https://evil.invalid", "cooldown_seconds": 300},
                group_id="dg3_ios_flagship_sme2",
                layout_locked=False,
                sys_tag=None,
            )
        )
        self.assertTrue(
            v45.validate_v45_semantic_call(
                "schedule_local_trigger",
                {"op": "create", "kind": "barometric_delta", "target_app_id": "migraine_baro_log", "target_action_id": "delete_all", "cooldown_seconds": 600},
                group_id="dg3_ios_flagship_sme2",
                layout_locked=True,
                sys_tag=None,
            )
        )
        # 3. invoke_local_vision_sidecar blocks rich_vlm_sidecar on floor tablets or therm>=2 or read_only=False
        self.assertTrue(
            v45.validate_v45_semantic_call(
                "invoke_local_vision_sidecar",
                {"tier": "rich_vlm_sidecar", "capture_kind": "blood_lab_report", "read_only": True},
                group_id="dg1_ios_floor_tablet",
                layout_locked=True,
                sys_tag="bat80,therm0,ram1833",
            )
        )
        self.assertTrue(
            v45.validate_v45_semantic_call(
                "invoke_local_vision_sidecar",
                {"tier": "rich_vlm_sidecar", "capture_kind": "blood_lab_report", "read_only": True},
                group_id="dg3_ios_flagship_sme2",
                layout_locked=True,
                sys_tag="bat12,therm2,ram4200",
            )
        )
        # 4. export_encrypted_backup rejects cloud destinations & burnable_confidant
        self.assertTrue(
            v45.validate_v45_semantic_call(
                "export_encrypted_backup",
                {"op": "export_backup", "scope": "all", "destination": "icloud"},
                group_id="dg3_ios_flagship_sme2",
                layout_locked=False,
                sys_tag=None,
            )
        )
        # 5. manage_local_memory_and_prefs rejects invalid closed-set key/values
        self.assertFalse(v45.validate_pref_key_value("quiet_hours", "25:99-06:00"))
        self.assertFalse(v45.validate_pref_key_value("accent_hex", "crimson"))
        self.assertTrue(v45.validate_pref_key_value("quiet_hours", "22:30-06:30"))
        self.assertTrue(v45.validate_pref_key_value("accent_hex", "#059669"))

    def test_canonical_rust_probe_v2_report_schema_parsing(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_5_rust_probe_") as td:
            p = Path(td)
            (p / "rust_tablet_probe_v2.json").write_text(
                json.dumps({
                    "ok": True,
                    "schema_version": "selfware-device-probe-v2",
                    "platform": "android",
                    "device_model": "samsung SM-X216B",
                    "os_version": "Android 14 (API 34)",
                    "soc_model": "SM6375",
                    "device_group": "dg5_android_floor_tablet",
                    "hardware": {
                        "total_ram_mb": 3404,
                        "available_ram_mb": 1318,
                        "sme_svl_bytes": 0,
                    },
                    "backend_verification": {
                        "recommended_backend": "vulkan-gpu",
                        "cpu_simd": {"formats": [{"format": "MXFP4", "proj_270m_tok_per_sec": 31.2}]},
                        "vulkan": {"available": True, "vendor_family": "qualcomm-adreno", "api_version": "1.1.128", "guarded_qtypes": []},
                        "opencl": {"available": True},
                        "sme2": {"available": False},
                    },
                    "model_residency_matrix": {
                        "tier2_1gb_mode": "RouterOnly",
                        "vision_sidecar_tier": "fast_ocr_layout",
                    },
                    "peripheral_hal_matrix": {
                        "interfaces": [
                            {"interface": "nfc_ndef", "availability": "hardware_absent"},
                            {"interface": "environment_sensors", "availability": "hardware_absent"},
                            {"interface": "ble_gatt", "availability": "available"},
                        ]
                    },
                    "probe_sha256": "5828c1ed54810c315828c1ed54810c315828c1ed54810c315828c1ed54810c31",
                }),
                encoding="utf-8",
            )
            profs, meta = v45.load_probe_receipts(p)
            self.assertEqual(meta["receipts_ingested"], 1)
            self.assertEqual(len(profs), 1)
            prof = profs[0]
            self.assertEqual(prof.device, "samsung SM-X216B")
            self.assertEqual(prof.wire_group, "dg5_android_floor_tablet")
            self.assertEqual(prof.ram_avail_mb, 1318)
            self.assertEqual(prof.tier2_1gb_mode, "RouterOnly")
            self.assertEqual(prof.best_backend, "vulkan-gpu")
            self.assertFalse(prof.has_nfc)
            self.assertFalse(prof.has_barometer)
            self.assertEqual(prof.provenance_sha256, "5828c1ed54810c31")


if __name__ == "__main__":
    unittest.main()
