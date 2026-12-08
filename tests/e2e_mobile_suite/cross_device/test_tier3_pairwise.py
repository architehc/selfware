"""Tier 3: Pairwise Cross-Feature Combinatorial Pipeline Tests (18 cases: CD-T3-01 .. CD-T3-18)."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any, Dict

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.cross_device.egress_audit import (
    audit_android_compose_isolation,
    audit_rust_privacy_ledger,
    audit_vault_directory,
)
from e2e_mobile_suite.cross_device.env import DEFAULT_MODELS_DIR, resolve_workspace_root
from e2e_mobile_suite.cross_device.live_targets import run_ios_swiftpm_tests
from e2e_mobile_suite.cross_device.oracles import (
    PINNED_MODEL_BY_ID,
    calculate_pediatric_fever_guidance_oracle,
    calculate_polypharmacy_lockout_oracle,
    check_no_unapproved_dosing,
    enforce_voice_response_budget,
    evaluate_model_compatibility_oracle,
    normalize_cardiometabolic_value_oracle,
    parse_phone_tooling_prompt,
    select_clinical_model_tier_oracle,
    validate_biomedical_evidence_item,
    verify_local_gguf_file,
)
from e2e_mobile_suite.cross_device.registry import CrossDeviceTestCase, cross_device_test
from e2e_mobile_suite.cross_device.schemas import (
    validate_addendum_device_prompt_response,
    validate_build_device_prompt_response,
    validate_clinical_math_response,
    validate_interface_toggles_response,
    validate_model_compatibility_response,
    validate_probe_device_response,
    validate_select_clinical_tier_response,
    validate_set_interface_enabled_response,
    validate_workspace_log_response,
    validate_workspace_ok_response,
)


def _cap_map(filename: str) -> Dict[str, Any]:
    path = resolve_workspace_root() / "benchmarks" / "mobile" / "capability_maps" / filename
    return json.loads(path.read_text(encoding="utf-8"))


class TestTier3Pairwise(CrossDeviceTestCase):
    """18 pairwise cross-feature pipeline tests."""

    @cross_device_test(
        test_id="CD-T3-01", tier=3, feature="F01+F02", milestone="M1", target="c-abi",
        oracle_summary="6 DeviceServiceMaps -> build_device_prompt_json produces 6 distinct accurate prompts (0 B egress)",
    )
    def test_cd_t3_01_six_device_maps_produce_distinct_prompts(self) -> None:
        client = self.require_m1_abi()
        files = (
            "solana_seeker_SM02G4061995835_adb.json",
            "browserstack_google_pixel_11_pro_17_0.json",
            "browserstack_samsung_galaxy_s25_15_0.json",
            "browserstack_samsung_galaxy_tab_s12_plus_17_0.json",
            "android_emulator-5554_instrumented.json",
            "ios_simulator_iphone_17_pro.json",
        )
        prompts = set()
        with client.open_handle(self.make_vault_dir()) as handle:
            for fname in files:
                resp = client.build_device_prompt(handle, _cap_map(fname), None)
                validate_build_device_prompt_response(resp)
                for field in ("os_type", "os_version", "device_model", "compute_backend"):
                    self.assertIsInstance(resp.get(field), str)
                    self.assertTrue(resp[field].strip(), f"{fname} missing {field}")
                if fname.startswith(("solana_seeker", "browserstack_")):
                    validate_addendum_device_prompt_response(resp)
                if "tab_s12_plus" in fname:
                    parsed = parse_phone_tooling_prompt(resp["prompt"])
                    self.assertIn(
                        "hardware_absent",
                        parsed.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"],
                    )
                if "solana_seeker" in fname:
                    self.assertIn("Solana Seeker", resp["prompt"])
                prompts.add(resp["prompt"])
            self.assertEqual(len(prompts), 6)
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T3-02", tier=3, feature="F02+F03", milestone="M1", target="c-abi",
        oracle_summary="Toggle ble_gatt off -> prompt increments disabled_by_user & command blocked -> toggle on restores",
    )
    def test_cd_t3_02_toggle_prompt_router_roundtrip(self) -> None:
        client = self.require_m1_abi()
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "pair_app",
                "interface": "ble_gatt",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "allowed_ble_services": ["0x180D"],
                "user_confirmed": True,
            })
            client.set_interface_enabled(handle, "pair_app", "ble_gatt", False)
            p1 = client.build_device_prompt(handle, seeker, "pair_app")
            validate_build_device_prompt_response(p1)
            self.assertGreaterEqual(p1["disabled_by_user_count"], 1)
            parsed_off = parse_phone_tooling_prompt(p1["prompt"])
            self.assertIn(
                "ble_gatt",
                parsed_off.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"],
            )
            self.assertNotIn(
                "ble_gatt_scan_decode",
                parsed_off.sections["[AVAILABLE TOOLS — READY NOW]"],
            )
            d1 = client.peripherals_authorize_command(
                handle, "pair_app", {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000}, 1005, True
            )
            self.assertFalse(d1.get("allowed"))
            self.assertEqual(d1.get("reason"), "interface_disabled_by_user")
            client.set_interface_enabled(handle, "pair_app", "ble_gatt", True)
            p2 = client.build_device_prompt(handle, seeker, "pair_app")
            validate_build_device_prompt_response(p2)
            self.assertEqual(p2["disabled_by_user_count"], 0)
            d2 = client.peripherals_authorize_command(
                handle, "pair_app", {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000}, 1006, True
            )
            self.assertTrue(d2.get("allowed"))

    @cross_device_test(
        test_id="CD-T3-03", tier=3, feature="F03+F04", milestone="M1", target="c-abi",
        oracle_summary="Disabling audio_mic keeps voice fallback and <= 12w BackgroundProgress TTS budget",
    )
    def test_cd_t3_03_mic_disabled_voice_budget_preserved(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.set_interface_enabled(handle, "voice_app", "audio_mic", False)
            p = client.build_device_prompt(handle, _cap_map("android_emulator-5554_instrumented.json"), "voice_app")
            validate_build_device_prompt_response(p)
            self.assertGreaterEqual(p["disabled_by_user_count"], 1)
            parsed = parse_phone_tooling_prompt(p["prompt"])
            self.assertIn(
                "audio_mic",
                parsed.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"],
            )
            vc = client.voice_command(handle, "Create a quick voice_app medication note", "voice_app")
            self.assertTrue(vc.get("ok"), vc)
            reply_fields = [
                vc.get(k)
                for k in ("voice_ack", "spoken_reply", "persona_caption")
                if isinstance(vc.get(k), str) and vc.get(k).strip()
            ]
            self.assertTrue(reply_fields, f"Expected voice fallback reply/caption in {sorted(vc.keys())}")
            for txt in reply_fields:
                self.assertLessEqual(len(txt.split()), 12, f"Voice fallback exceeded 12 words: {txt!r}")
                self.assertLessEqual(
                    len(enforce_voice_response_budget(txt, explicit_read=False).split()),
                    12,
                )
            shaped = enforce_voice_response_budget("Microphone disabled by user; quick-chip input ready.", explicit_read=False)
            self.assertLessEqual(len(shaped.split()), 12)

    @cross_device_test(
        test_id="CD-T3-04", tier=3, feature="F05+F06", milestone="M2", target="c-abi",
        oracle_summary="2 workspaces -> encrypted files -> commit c1 -> branch -> c2 -> rollback c1 -> zero leaks",
    )
    def test_cd_t3_04_workspace_fs_scm_isolation_chain(self) -> None:
        client = self.require_m2_abi()
        vdir = self.make_vault_dir()
        canary = "PAIR-WS-CANARY-5501"
        with client.open_handle(vdir) as handle:
            client.workspace_create(handle, "ws1", "Primary")
            client.workspace_create(handle, "ws2", "Secondary")
            client.workspace_write_file(handle, "ws1", "plan.md", f"v1 {canary}")
            c1 = client.workspace_commit(handle, "ws1", "init")["commit_hash"]
            client.workspace_branch_create(handle, "ws1", "exp")
            client.workspace_branch_switch(handle, "ws1", "exp")
            client.workspace_write_file(handle, "ws1", "plan.md", "v2 modified")
            client.workspace_commit(handle, "ws1", "exp commit")
            client.workspace_rollback(handle, "ws1", c1)
            plan_content = client.workspace_read_file(handle, "ws1", "plan.md")["content_utf8"]
            self.assertIn("v1", plan_content)
            self.assertEqual(plan_content, f"v1 {canary}")
            log = client.workspace_log(handle, "ws1")
            validate_workspace_log_response(log)
            self.assertTrue(any(entry.get("commit_id") == c1 for entry in log["commits"]))
            self.assertEqual(client.workspace_list_files(handle, "ws2")["files"], [])
        audit_vault_directory(vdir, [canary])

    @cross_device_test(
        test_id="CD-T3-05", tier=3, feature="F05+F07+F08", milestone="M2", target="c-abi",
        oracle_summary="voice_command creates Micro-App + workspace commit + dispatch_action updates RenderedAppState",
    )
    def test_cd_t3_05_micro_app_and_workspace_checkpoint_chain(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            vc = client.voice_command(handle, "Create a medication reminder board")
            self.assertTrue(vc.get("ok"))
            app_id = vc["bundle"]["id"]
            bundle_json = json.dumps(vc["bundle"])
            client.workspace_create(handle, app_id, "App workspace")
            client.workspace_write_file(handle, app_id, "bundle.json", bundle_json)
            c = client.workspace_commit(handle, app_id, "initial bundle")
            validate_workspace_ok_response(c)
            rd = client.workspace_read_file(handle, app_id, "bundle.json")
            validate_workspace_ok_response(rd)
            self.assertEqual(rd["content_utf8"], bundle_json)
            act = client.dispatch_action(
                handle,
                app_id,
                {
                    "action_id": "append_entry",
                    "inputs": {
                        "date": "2026-12-07",
                        "medication": "Levothyroxine",
                        "symptom": "None",
                        "trigger": "Morning",
                        "severity": 1,
                        "dose_taken": True,
                    },
                },
            )
            self.assertTrue(act.get("ok"), act)
            self.assertGreaterEqual(act["rendered_state"]["record_counts"]["daily_logs"], 1)
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T3-06", tier=3, feature="F06+F08", milestone="M2", target="c-abi",
        oracle_summary="Edit Micro-App v1->v2 + branch v2; reject invalid v3; rollback v1 & workspace c1",
    )
    def test_cd_t3_06_invalid_edit_rejected_atomic_rollback(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            v1 = client.build_or_edit_micro_app(handle, "Build a lab tracker")
            app_id = v1["bundle"]["id"]
            validate_workspace_ok_response(client.workspace_create(handle, app_id, None))
            validate_workspace_ok_response(client.workspace_write_file(handle, app_id, "version.txt", "1"))
            c1_res = client.workspace_commit(handle, app_id, "v1")
            validate_workspace_ok_response(c1_res)
            c1 = c1_res["commit_hash"]
            v2 = client.build_or_edit_micro_app(handle, "Add notes field", target_app_id=app_id)
            self.assertTrue(v2.get("ok"), v2)
            self.assertEqual(v2["bundle"]["version"], 2)
            validate_workspace_ok_response(client.workspace_branch_create(handle, app_id, "v2"))
            validate_workspace_ok_response(client.workspace_branch_switch(handle, app_id, "v2"))
            validate_workspace_ok_response(client.workspace_write_file(handle, app_id, "version.txt", "2"))
            validate_workspace_ok_response(client.workspace_commit(handle, app_id, "v2"))
            self.assertEqual(client.workspace_read_file(handle, app_id, "version.txt")["content_utf8"], "2")
            bad = client.build_or_edit_micro_app(handle, "bad", target_app_id=app_id, neural_bundle_json='{"id":"x","title":"<script>"}')
            self.assertFalse(bad.get("ok"))
            rb = client.rollback_micro_app(handle, app_id, 0)
            self.assertTrue(rb.get("ok"), rb)
            self.assertEqual(rb["restored_version"], 1)
            validate_workspace_ok_response(client.workspace_rollback(handle, app_id, c1))
            self.assertEqual(client.workspace_read_file(handle, app_id, "version.txt")["content_utf8"], "1")

    @cross_device_test(
        test_id="CD-T3-07", tier=3, feature="F09+F15+F16", milestone="M4", target="c-abi",
        oracle_summary="clinical_lab_vault on 8 GB Seeker routes MedGemma2E4b SingleResidentSwap + deterministic brief",
    )
    def test_cd_t3_07_clinical_lab_vault_on_seeker_tier(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            tier = client.select_clinical_model_tier(handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135})
            validate_select_clinical_tier_response(tier)
            self.assertIn("medgemma", tier["selected_tier"].lower())
            self.assertEqual(tier.get("medgemma_residency_tier"), "single_resident_swap")
            self.assertEqual(tier.get("selected_filename"), "medgemma-2-E4B-it-UD-Q4_K_XL.gguf")
            self.assertFalse(tier["allow_multimodal_encoders"])
            r1 = client.health_interact(handle, {"persistence_mode": "encrypted_local_timeline", "calibration": {"skipped_all": True}, "prompt": "Ferritin 22", "has_image": False})
            self.assertTrue(r1.get("ok"))
            self.assertEqual(r1.get("egress_cloud_bytes"), 0)
            overview = client._take_json(
                client._lib.sw_mobile_health_regenerate_overview_json(handle),
                "sw_mobile_health_regenerate_overview_json",
            )
            self.assertTrue(overview.get("ok"), overview)
            self.assertEqual(overview.get("egress_cloud_bytes"), 0)
            self.assertTrue(overview.get("canonical_input_sha256"))

    @cross_device_test(
        test_id="CD-T3-08", tier=3, feature="F09+F14", milestone="BASE", target="c-abi",
        oracle_summary="Durable clinical_lab_vault + ephemeral confidant burn preserves durable records, destroys canary",
    )
    def test_cd_t3_08_durable_vault_plus_ephemeral_confidant_burn(self) -> None:
        client = self.require_ffi_client()
        vdir = self.make_vault_dir()
        eph_canary = "EPH-CONF-CANARY-6120"
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, {"persistence_mode": "encrypted_local_timeline", "calibration": {"skipped_all": True}, "prompt": "TSH 2.3", "has_image": False})
            client.health_interact(handle, {"persistence_mode": "ephemeral_burn", "calibration": {"skipped_all": True}, "prompt": f"Anxious note {eph_canary}", "has_image": False})
            burn = client.health_burn_ephemeral(handle)
            self.assertTrue(burn["burned"])
            self.assertTrue(burn.get("kv_zeroized"))
            self.assertEqual(burn["vault_entries_remaining"], 1)
            recs = client.health_list_records(handle)
            self.assertTrue(recs.get("ok"), recs)
            self.assertEqual(len(recs["records"]), 1)
            self.assertIn("TSH 2.3", recs["records"][0]["prompt_summary"])
        audit_vault_directory(vdir, [eph_canary])

    @cross_device_test(
        test_id="CD-T3-09", tier=3, feature="F10+F03", milestone="M4", target="c-abi",
        oracle_summary="polypharmacy_slate NDEF decode + 4h calcium lockout + nfc_ndef toggle enforcement",
    )
    def test_cd_t3_09_polypharmacy_ndef_plus_toggle_lockout(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            text_bytes = b"\x02enCalcium Carbonate 500mg"
            ndef = bytes([0xD1, 0x01, len(text_bytes)]) + b"T" + text_bytes
            ndef_res = client.peripherals_decode_ndef(ndef.hex())
            self.assertTrue(ndef_res.get("ok"))
            self.assertEqual(ndef_res["records"][0]["decoded_text"]["text"], "Calcium Carbonate 500mg")
            math_res = client.clinical_math(handle, {
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 0}],
                "candidate_med": "calcium_carbonate",
                "now_epoch_s": 3600,
            })
            validate_clinical_math_response(math_res)
            self.assertEqual(math_res["lockout_remaining_min"], 180)
            client.set_interface_enabled(handle, "polypharmacy_slate", "nfc_ndef", False)
            client.peripherals_authorize(handle, {
                "app_id": "polypharmacy_slate",
                "interface": "nfc_ndef",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            denied = client.peripherals_authorize_command(
                handle, "polypharmacy_slate", {"cmd": "nfc_read_tag", "timeout_ms": 1000}, 1005, True
            )
            self.assertFalse(denied.get("allowed"))
            self.assertEqual(denied.get("reason"), "interface_disabled_by_user")

    @cross_device_test(
        test_id="CD-T3-10", tier=3, feature="F11+F04+F03", milestone="M4", target="c-abi",
        oracle_summary="pediatric_fever_board BLE 0x2A1C decode + compiled math + <=12w whisper budget + F03 toggle enforcement",
    )
    def test_cd_t3_10_pediatric_ble_math_whisper_chain(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            t = client.peripherals_decode_ble("0x2A1C", "00820100FF")
            self.assertTrue(t.get("ok"))
            self.assertAlmostEqual(float(t["decoded"].get("temperature_c", 0.0)), 38.6, delta=0.05)
            m = client.clinical_math(handle, {"kind": "pediatric_fever", "weight_kg": 11.8, "age_months": 24, "medication": "acetaminophen"})
            validate_clinical_math_response(m)
            self.assertEqual(m.get("reference_range_mg"), [118.0, 177.0])
            self.assertEqual(m.get("interval_min"), 240)
            whisper = enforce_voice_response_budget("Fever 38.6 C logged; acetaminophen reference 118 to 177 mg.", explicit_read=False)
            self.assertLessEqual(len(whisper.split()), 12)
            # F03: Verify per-app toggle enforcement on pediatric_fever_board
            auth = client.peripherals_authorize(handle, {
                "app_id": "pediatric_fever_board",
                "interface": "ble_gatt",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "allowed_ble_services": ["0x1809"],
                "user_confirmed": True,
            })
            self.assertTrue(auth.get("ok"), auth)
            tog_off = client.set_interface_enabled(handle, "pediatric_fever_board", "ble_gatt", False)
            self.assertTrue(tog_off.get("ok"), tog_off)
            denied = client.peripherals_authorize_command(
                handle, "pediatric_fever_board", {"cmd": "ble_scan", "service_uuids": ["0x1809"], "timeout_ms": 1000}, 1005, True
            )
            self.assertTrue(denied.get("ok"), denied)
            self.assertFalse(denied.get("allowed"))
            self.assertEqual(denied.get("reason"), "interface_disabled_by_user")
            tog_on = client.set_interface_enabled(handle, "pediatric_fever_board", "ble_gatt", True)
            self.assertTrue(tog_on.get("ok"), tog_on)
            allowed = client.peripherals_authorize_command(
                handle, "pediatric_fever_board", {"cmd": "ble_scan", "service_uuids": ["0x1809"], "timeout_ms": 1000}, 1006, True
            )
            self.assertTrue(allowed.get("ok"), allowed)
            self.assertTrue(allowed.get("allowed"), allowed)

    @cross_device_test(
        test_id="CD-T3-11", tier=3, feature="F12+F15", milestone="M4", target="c-abi",
        oracle_summary="cardiometabolic_vault normalizes mixed units + validates evidence + blocks unapproved dosing",
    )
    def test_cd_t3_11_cardiometabolic_units_evidence_guardrails(self) -> None:
        val, unit = normalize_cardiometabolic_value_oracle("ldl", 3.1, "mmol/L")
        self.assertEqual(unit, "mg/dL")
        self.assertGreater(val, 100.0)
        self.assertFalse(check_no_unapproved_dosing("Start taking 40 mg atorvastatin tonight.")[0])
        self.assertTrue(validate_biomedical_evidence_item({
            "claim": "LDL cholesterol tracked across mg/dL and mmol/L.",
            "regulatory_status": "fda_approved",
            "guideline_citation": "AHA Cholesterol Guideline",
            "educational_discussion_note": "Discuss lipid trends with your cardiologist.",
        })[0])
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.clinical_math(handle, {"kind": "cardiometabolic_normalize", "analyte": "ldl", "value": 3.1, "unit": "mmol/L"})
            validate_clinical_math_response(res)
            self.assertEqual(res.get("unit"), "mg/dL")
            self.assertLess(abs(float(res["normalized_value"]) - val), 0.2)

    @cross_device_test(
        test_id="CD-T3-12", tier=3, feature="F13+F03+F15", milestone="M4", target="c-abi",
        oracle_summary="elder_eob_scam_shield 16kHz<=30s audio + HAL block + Panic Kill-Switch",
    )
    def test_cd_t3_12_elder_eob_audio_hal_killswitch(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            auth = client.peripherals_authorize(handle, {
                "app_id": "elder_eob_scam_shield",
                "interface": "camera_optical",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            self.assertTrue(auth.get("ok"), auth)
            resp = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Caller demands Medicare number to avoid cancellation",
                "has_image": False,
                "audio_sample_rate_hz": 16000,
                "audio_duration_ms": 12000,
            })
            self.assertEqual(resp.get("egress_cloud_bytes"), 0)
            if not resp.get("ok"):
                self.assertIn("multimodal", resp.get("error", "").lower())
            txt = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Caller demands Medicare number to avoid cancellation",
                "has_image": False,
            })
            self.assertTrue(txt.get("ok"), txt)
            self.assertEqual(txt.get("egress_cloud_bytes"), 0)
            assess = client.clinical_math(handle, {
                "kind": "elder_shield_assess",
                "transcript_text": "Caller demands Medicare number to avoid cancellation",
                "audio_sample_rate_hz": 16000,
                "audio_duration_ms": 12000,
            })
            validate_clinical_math_response(assess)
            self.assertEqual(assess.get("hal_firewall_status"), "enforced")
            blocked = client.clinical_math(handle, {
                "kind": "elder_shield_assess",
                "ocr_text": "Call now",
                "action_or_uri": "tel:+18005550199",
            })
            self.assertFalse(blocked.get("ok"))
            self.assertEqual(blocked.get("error_code"), "hal_firewall_blocked")
            rev = client.peripherals_revoke(handle, None)
            self.assertGreaterEqual(rev.get("revoked_count", 0), 1)
            self.assertTrue(rev.get("panic_kill_switch"))
            self.assertEqual(rev.get("remaining_grants"), 0)

    @cross_device_test(
        test_id="CD-T3-13", tier=3, feature="F14+F03", milestone="M4", target="c-abi",
        oracle_summary="burnable_confidant imu_motion + haptic_pulse authorization -> ephemeral burn cleanup",
    )
    def test_cd_t3_13_confidant_haptics_imu_then_burn(self) -> None:
        client = self.require_m4_abi()
        vdir = self.make_vault_dir()
        canary = "CONF-PAIR-CANARY-7731"
        with client.open_handle(vdir) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "burnable_confidant",
                "interface": "haptics",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            auth = client.peripherals_authorize_command(
                handle, "burnable_confidant", {"cmd": "trigger_haptic", "pattern": "breathing_wave", "intensity": 0.4, "duration_ms": 200}, 1005, True
            )
            self.assertTrue(auth.get("allowed"))
            imu_grant = client.peripherals_authorize(handle, {
                "app_id": "burnable_confidant",
                "interface": "imu_motion",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            self.assertTrue(imu_grant.get("ok"), imu_grant)
            imu_auth = client.peripherals_authorize_command(
                handle, "burnable_confidant", {"cmd": "read_imu", "include_barometer": False, "include_magnetometer": True}, 1005, True
            )
            self.assertTrue(imu_auth.get("allowed"), imu_auth)
            eph = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": f"Quiet breathing check {canary}",
                "has_image": False,
            })
            self.assertTrue(eph.get("ok"), eph)
            burn_cm = client.clinical_math(handle, {"kind": "burn_confidant_session", "burn_now": True})
            validate_clinical_math_response(burn_cm)
            self.assertTrue(burn_cm.get("burned"))
            self.assertTrue(burn_cm.get("kv_zeroized"))
            burn = client.health_burn_ephemeral(handle)
            self.assertTrue(burn.get("burned"))
            self.assertTrue(burn.get("kv_zeroized"))
        audit_vault_directory(vdir, [canary])

    @cross_device_test(
        test_id="CD-T3-14", tier=3, feature="F15+F17", milestone="M4", target="c-abi",
        oracle_summary="<8 GB compatibility marks MedGemma incompatible -> clinical router falls back to 4 GB tier",
    )
    def test_cd_t3_14_compat_incompatible_drives_4gb_fallback(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            comp = client.evaluate_model_compatibility(handle, {"platform": "android_emulator", "total_ram_mb": 2478, "available_ram_mb": 1200, "free_storage_mb": 16000}, None, 4096)
            validate_model_compatibility_response(comp)
            medgemma_models = [
                m for m in comp["models"]
                if m["tier"] in ("medgemma_e4b", "medgemma_e4b_mmproj", "medgemma_8gb", "medgemma_multimodal")
            ]
            self.assertGreaterEqual(len(medgemma_models), 5)
            for m in medgemma_models:
                self.assertEqual(m["status"], "incompatible", m)
            tier = client.select_clinical_model_tier(handle, {"platform": "android_emulator", "total_ram_mb": 2478, "available_ram_mb": 1200})
            validate_select_clinical_tier_response(tier)
            self.assertTrue(tier.get("fallback_to_4gb_tier"))
            self.assertIn("4gb", tier["selected_tier"].lower())

    @cross_device_test(
        test_id="CD-T3-15", tier=3, feature="F16+F17", milestone="M3", target="c-abi",
        oracle_summary="8 GB vs 12 GB+ vs ThermalSerious compatibility gating for UD-Q4_K_XL & mmproj-F16",
    )
    def test_cd_t3_15_mmproj_residency_and_thermal_pairwise(self) -> None:
        mm = PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"]
        self.assertEqual(evaluate_model_compatibility_oracle(mm, platform="android", total_ram_mb=7478, available_ram_mb=4135).status, "incompatible")
        self.assertEqual(evaluate_model_compatibility_oracle(mm, platform="android", total_ram_mb=11647, available_ram_mb=6400).status, "compatible")
        self.assertEqual(evaluate_model_compatibility_oracle(mm, platform="android", total_ram_mb=11647, available_ram_mb=6400, thermal_state="serious").status, "incompatible")
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c8 = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135, "free_storage_mb": 50000, "thermal_state": "nominal"}, None, 4096)
            validate_model_compatibility_response(c8)
            c8_by_id = {m["model_id"]: m["status"] for m in c8["models"]}
            self.assertEqual(c8_by_id["medgemma-2-e4b-mmproj-f16"], "incompatible")
            self.assertEqual(c8_by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "tight")
            c12 = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "free_storage_mb": 80000, "thermal_state": "nominal"}, None, 4096)
            self.assertEqual({m["model_id"]: m["status"] for m in c12["models"]}["medgemma-2-e4b-mmproj-f16"], "compatible")
            c12_ser = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "free_storage_mb": 80000, "thermal_state": "serious"}, None, 4096)
            validate_model_compatibility_response(c12_ser)
            c12_ser_by_id = {m["model_id"]: m["status"] for m in c12_ser["models"]}
            self.assertEqual(c12_ser_by_id["medgemma-2-e4b-mmproj-f16"], "incompatible")
            self.assertNotEqual(c12_ser_by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "incompatible")

    @cross_device_test(
        test_id="CD-T3-16", tier=3, feature="F01+F17+F02", milestone="M3", target="c-abi",
        oracle_summary="Probed DeviceServiceMap + compatibility + user toggles flow consistently (0 B egress)",
    )
    def test_cd_t3_16_probe_compat_prompt_unified_flow(self) -> None:
        client = self.require_m3_abi()
        self.require_m1_abi()
        tab = _cap_map("browserstack_samsung_galaxy_tab_s12_plus_17_0.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            p = client.build_device_prompt(handle, tab, None)
            validate_build_device_prompt_response(p)
            tog = client.set_interface_enabled(handle, "tab_app", "camera_optical", False)
            validate_set_interface_enabled_response(tog)
            toggles = client.get_interface_toggles(handle, "tab_app")
            validate_interface_toggles_response(toggles)
            entries = toggles.get("toggles") or toggles.get("interfaces")
            cam_entry = next(e for e in entries if e["interface"] == "camera_optical")
            self.assertFalse(cam_entry["user_enabled"])
            p_tab = client.build_device_prompt(handle, tab, "tab_app")
            validate_build_device_prompt_response(p_tab)
            self.assertGreaterEqual(p_tab["disabled_by_user_count"], 1)
            c = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 11226, "available_ram_mb": 6780, "free_storage_mb": 80000}, None, 4096)
            validate_model_compatibility_response(c)
            self.assertEqual(c["device_metrics"]["medgemma_residency_tier"], "FullResident")
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T3-17", tier=3, feature="F07+F18", milestone="M6", target="android/ios",
        oracle_summary="Android Compose isolation & iOS SwiftPM swift test parity checks pass",
    )
    def test_cd_t3_17_cross_platform_bridge_and_isolation_parity(self) -> None:
        ws = resolve_workspace_root()
        ok, v = audit_android_compose_isolation(
            ws / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate"
        )
        self.assertTrue(ok, str(v))
        self.require_live_sim("ios")
        res = run_ios_swiftpm_tests()
        self.assertEqual(res["status"], "PASS", res)

    @cross_device_test(
        test_id="CD-T3-18", tier=3, feature="F01..F17+F18", milestone="M4", target="c-abi",
        oracle_summary="Full E2E chain: probe -> prompt -> toggle -> workspace commit/rollback -> medical math -> compat -> 0 B egress",
    )
    def test_cd_t3_18_full_cross_feature_e2e_chain(self) -> None:
        client = self.require_m4_abi()
        self.require_m1_abi()
        self.require_m2_abi()
        self.require_m3_abi()
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            probe = client.probe_device(handle)
            validate_probe_device_response(probe)
            client.set_interface_enabled(handle, "clinical_lab_vault", "local_gnss", False)
            prompt = client.build_device_prompt(handle, seeker, "clinical_lab_vault")
            validate_build_device_prompt_response(prompt)
            self.assertGreaterEqual(prompt["disabled_by_user_count"], 1)
            gnss_grant = client.peripherals_authorize(handle, {
                "app_id": "clinical_lab_vault",
                "interface": "local_gnss",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            self.assertTrue(gnss_grant.get("ok"), gnss_grant)
            gnss_denied = client.peripherals_authorize_command(
                handle, "clinical_lab_vault", {"cmd": "read_local_gnss", "accuracy": "coarse"}, 1005, True
            )
            self.assertFalse(gnss_denied.get("allowed"))
            self.assertEqual(gnss_denied.get("reason"), "interface_disabled_by_user")
            validate_workspace_ok_response(client.workspace_create(handle, "e2e_ws", "Full E2E"))
            validate_workspace_ok_response(client.workspace_write_file(handle, "e2e_ws", "brief.md", "v1"))
            c1_res = client.workspace_commit(handle, "e2e_ws", "c1")
            validate_workspace_ok_response(c1_res)
            c1 = c1_res["commit_hash"]
            validate_workspace_ok_response(client.workspace_write_file(handle, "e2e_ws", "brief.md", "v2"))
            validate_workspace_ok_response(client.workspace_rollback(handle, "e2e_ws", c1))
            self.assertEqual(client.workspace_read_file(handle, "e2e_ws", "brief.md")["content_utf8"], "v1")
            cmath = client.clinical_math(handle, {"kind": "cardiometabolic_normalize", "analyte": "glucose", "value": 5.5, "unit": "mmol/L"})
            validate_clinical_math_response(cmath)
            comp = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135, "free_storage_mb": 50000}, None, 4096)
            validate_model_compatibility_response(comp)
            tier = client.select_clinical_model_tier(handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135})
            validate_select_clinical_tier_response(tier)
            audit_rust_privacy_ledger(client, handle)
