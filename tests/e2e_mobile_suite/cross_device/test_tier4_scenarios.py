"""Tier 4: Real-World Multi-Device & 6-Medical-Mini-App Scenarios (10 cases: CD-T4-01 .. CD-T4-10)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Any, Dict
from unittest import mock

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.cross_device.egress_audit import (
    audit_android_compose_isolation,
    audit_cargo_toml_hygiene,
    audit_rust_privacy_ledger,
    audit_vault_directory,
    scan_directory_for_secrets,
)
from e2e_mobile_suite.cross_device.env import (
    DEFAULT_MODELS_DIR,
    cached_cargo_integration_test,
    resolve_workspace_root,
    validate_emulator_launch_args,
)
from e2e_mobile_suite.cross_device.live_targets import (
    invoke_browserstack_rest_v2,
    probe_android_target_state,
    run_android_instrumented_isolated,
    run_ios_simulator_xcodebuild,
    run_ios_swiftpm_tests,
)
from e2e_mobile_suite.cross_device.oracles import (
    CANONICAL_INTERFACES,
    PINNED_MODEL_BY_ID,
    calculate_pediatric_fever_guidance_oracle,
    calculate_polypharmacy_lockout_oracle,
    enforce_voice_response_budget,
    evaluate_model_compatibility_oracle,
    normalize_cardiometabolic_value_oracle,
    validate_biomedical_evidence_item,
    verify_local_gguf_file,
)
from e2e_mobile_suite.cross_device.registry import (
    CrossDeviceTestCase,
    PrereqMissingError,
    cross_device_test,
)
from e2e_mobile_suite.cross_device.schemas import (
    validate_addendum_device_prompt_response,
    validate_build_device_prompt_response,
    validate_clinical_math_response,
    validate_device_service_map,
    validate_interface_toggles_response,
    validate_medical_templates_response,
    validate_model_compatibility_response,
    validate_select_clinical_tier_response,
    validate_set_interface_enabled_response,
)


def _cap_map(filename: str) -> Dict[str, Any]:
    path = resolve_workspace_root() / "benchmarks" / "mobile" / "capability_maps" / filename
    return json.loads(path.read_text(encoding="utf-8"))


class TestTier4Scenarios(CrossDeviceTestCase):
    """10 real-world device & medical mini-app end-to-end scenarios."""

    @cross_device_test(
        test_id="CD-T4-01", tier=4, feature="F01,F02,F03,F09,F15,F16,F17,F18", milestone="M5/M7", target="seeker",
        oracle_summary="Solana Seeker SM02G4061995835: SingleResidentSwap, Solana Seeker prompt, safe ADB/locked-screen isolation",
    )
    def test_cd_t4_01_solana_seeker_clinical_vault_scenario(self) -> None:
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        validate_device_service_map(seeker)
        q4 = PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"]
        mm = PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"]
        self.assertEqual(evaluate_model_compatibility_oracle(q4, platform="android", total_ram_mb=7478, available_ram_mb=4135).residency_tier, "SingleResidentSwap")
        self.assertEqual(evaluate_model_compatibility_oracle(mm, platform="android", total_ram_mb=7478, available_ram_mb=4135).status, "incompatible")

        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            p = client.build_device_prompt(handle, seeker, None)
            validate_build_device_prompt_response(p)
            self.assertIn("Solana Seeker", p["prompt"])

            comp = client.evaluate_model_compatibility(
                handle,
                {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135, "free_storage_mb": 50000},
                None,
                4096,
            )
            validate_model_compatibility_response(comp)
            self.assertEqual(comp["device_metrics"]["medgemma_residency_tier"], "SingleResidentSwap")
            by_id = {m["model_id"]: m["status"] for m in comp["models"]}
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "tight")
            self.assertEqual(by_id["medgemma-2-e4b-mmproj-f16"], "incompatible")

            tier = client.select_clinical_model_tier(
                handle,
                {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135, "requires_multimodal": True},
            )
            validate_select_clinical_tier_response(tier)
            self.assertFalse(tier["allow_multimodal_encoders"])

            t_off = client.set_interface_enabled(handle, "clinical_lab_vault", "ble_gatt", False)
            validate_set_interface_enabled_response(t_off)
            self.assertIn("ble_gatt", t_off["disabled_interfaces"])
            toggles = client.get_interface_toggles(handle, "clinical_lab_vault")
            validate_interface_toggles_response(toggles)
            toggle_list = toggles.get("toggles") or toggles.get("interfaces")
            ble_entry = next(t for t in toggle_list if t["interface"] == "ble_gatt")
            self.assertFalse(ble_entry["user_enabled"])
            t_on = client.set_interface_enabled(handle, "clinical_lab_vault", "ble_gatt", True)
            validate_set_interface_enabled_response(t_on)

            tpls = client.list_medical_templates(handle)
            validate_medical_templates_response(tpls)
            hi = client.health_interact(
                handle,
                {
                    "persistence_mode": "encrypted_local_timeline",
                    "calibration": {"skipped_all": True},
                    "prompt": "Ferritin 28 ng/mL",
                    "has_image": False,
                },
            )
            self.assertTrue(hi.get("ok"), hi)
            self.assertEqual(hi.get("egress_cloud_bytes"), 0)
            audit_rust_privacy_ledger(client, handle)

        snap = self.require_live_seeker()
        sk = snap.get_seeker()
        assert sk is not None and snap.adb_bin is not None
        st = probe_android_target_state(snap.adb_bin, sk.serial, allow_seeker=True)
        res = run_android_instrumented_isolated(
            snap.adb_bin, sk.serial, sdk_int=st["sdk_int"], screen_locked=st["screen_locked"], allow_seeker=True,
            classes_present=[
                "design.selfware.substrate.HardwareProbeInstrumentedTest",
                "design.selfware.substrate.WorkspaceAndCompatibilityInstrumentedTest",
                "design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest",
            ],
        )
        self.assertEqual(res["non_compose"]["status"], "PASS", res)
        if st["screen_locked"]:
            self.assertEqual(res["compose"]["reason"], "SKIPPED_LOCKED_SCREEN")

    @cross_device_test(
        test_id="CD-T4-02", tier=4, feature="F01,F02,F04,F10,F17,F18", milestone="M5/M7", target="browserstack-s25",
        oracle_summary="Samsung Galaxy S25: compact 360dp, 0 offline TTS, NFC disabled, Polypharmacy Slate, BrowserStack env check",
    )
    def test_cd_t4_02_galaxy_s25_polypharmacy_scenario(self) -> None:
        s25 = _cap_map("browserstack_samsung_galaxy_s25_15_0.json")
        validate_device_service_map(s25)
        self.assertEqual(s25["logical_width"], 360)
        self.assertEqual(s25["voice_probe"]["offline_tts_status"], "unavailable_no_offline_voices")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            p = client.build_device_prompt(handle, s25, None)
            validate_build_device_prompt_response(p)
            self.assertIn("disabled_by_user", p["prompt"])
            tpls = client.list_medical_templates(handle)
            validate_medical_templates_response(tpls)
            self.assertTrue(any(t["template_id"] == "polypharmacy_slate" for t in tpls["templates"]))
            vc = client.voice_command(handle, "Build a polypharmacy slate for calcium spacing")
            self.assertTrue(vc.get("ok"), vc)
            caption = str(vc.get("persona_caption") or "")
            self.assertLessEqual(len(enforce_voice_response_budget(caption, explicit_read=False).split()), 12)
            m = client.clinical_math(handle, {
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 0}],
                "candidate_med": "calcium_carbonate",
                "now_epoch_s": 3600,
            })
            validate_clinical_math_response(m)
            self.assertEqual(m["lockout_remaining_min"], 180)
            comp = client.evaluate_model_compatibility(
                handle,
                {"platform": "android", "total_ram_mb": 11118, "available_ram_mb": 5632, "free_storage_mb": 80000},
                None,
                4096,
            )
            validate_model_compatibility_response(comp)
            self.assertEqual(comp["device_metrics"]["medgemma_residency_tier"], "FullResident")
            audit_rust_privacy_ledger(client, handle)
        self.require_live_browserstack()
        bs_res = invoke_browserstack_rest_v2("https://api-cloud.browserstack.com/app-automate/espresso/v2/builds")
        self.assertEqual(bs_res["status"], "PASS", bs_res)

    @cross_device_test(
        test_id="CD-T4-03", tier=4, feature="F01,F02,F10,F12,F15,F17,F18", milestone="M5/M7", target="browserstack-tab-s12",
        oracle_summary="Samsung Galaxy Tab S12+: tablet 876dp, haptics/NFC absent -> USB-OTG, FullResident + mmproj, API 37 isolation",
    )
    def test_cd_t4_03_galaxy_tab_s12_plus_scenario(self) -> None:
        tab = _cap_map("browserstack_samsung_galaxy_tab_s12_plus_17_0.json")
        validate_device_service_map(tab)
        ws = resolve_workspace_root()
        ok_iso, iso_viol = audit_android_compose_isolation(
            ws / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate"
        )
        self.assertTrue(ok_iso, str(iso_viol))
        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.return_value = mock.Mock(returncode=0, stdout="OK (1 test)\n", stderr="")
            iso_res = run_android_instrumented_isolated(
                "adb",
                "tab-s12-api37",
                sdk_int=37,
                screen_locked=False,
                classes_present=[
                    "design.selfware.substrate.HardwareProbeInstrumentedTest",
                    "design.selfware.substrate.SelfwareSubstrateInstrumentedTest",
                ],
            )
            self.assertEqual(iso_res["non_compose"]["status"], "PASS")
            self.assertEqual(iso_res["compose"]["status"], "SKIPPED")
            self.assertEqual(iso_res["compose"]["reason"], "SKIPPED_API37_UPSTREAM_ESPRESSO")

        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            p = client.build_device_prompt(handle, tab, None)
            validate_addendum_device_prompt_response(p, expected_os_type="Android", expected_api_level=37)
            self.assertGreaterEqual(p["unavailable_count"], 2)
            self.assertIn("usb_host_enumerate_transfer", p["prompt"])
            comp = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 11226, "available_ram_mb": 6780, "free_storage_mb": 80000}, None, 4096)
            validate_model_compatibility_response(comp)
            self.assertEqual(comp["device_metrics"]["medgemma_residency_tier"], "FullResident")
            by_id = {m["model_id"]: m["status"] for m in comp["models"]}
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "compatible")
            self.assertEqual(by_id["medgemma-2-e4b-mmproj-f16"], "compatible")
            tier = client.select_clinical_model_tier(
                handle,
                {"platform": "android", "total_ram_mb": 11226, "available_ram_mb": 6780, "requires_multimodal": True},
            )
            validate_select_clinical_tier_response(tier)
            self.assertTrue(tier["allow_multimodal_encoders"])
            poly = client.clinical_math(handle, {
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 0}],
                "candidate_med": "calcium_carbonate",
                "now_epoch_s": 3600,
            })
            validate_clinical_math_response(poly)
            self.assertTrue(poly["locked"])
            cm = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "glucose",
                "value": 6.1,
                "from_unit": "mmol/L",
            })
            validate_clinical_math_response(cm)
            self.assertEqual(cm["unit"], "mg/dL")
            audit_rust_privacy_ledger(client, handle)
        self.require_live_browserstack()
        bs_res = invoke_browserstack_rest_v2("https://api-cloud.browserstack.com/app-automate/espresso/v2/builds")
        self.assertEqual(bs_res["status"], "PASS", bs_res)

    @cross_device_test(
        test_id="CD-T4-04", tier=4, feature="F01,F02,F08,F12,F15,F17,F18", milestone="M5/M7", target="browserstack-pixel11",
        oracle_summary="Google Pixel 11 Pro (API 37): Cardiometabolic mixed units + FullResident + API 37 Compose isolation",
    )
    def test_cd_t4_04_pixel_11_pro_cardiometabolic_scenario(self) -> None:
        pix = _cap_map("browserstack_google_pixel_11_pro_17_0.json")
        validate_device_service_map(pix)
        self.assertEqual(pix.get("soc_or_platform"), "Tensor G6")
        val, unit = normalize_cardiometabolic_value_oracle("glucose", 6.1, "mmol/L")
        self.assertEqual(unit, "mg/dL")
        self.assertAlmostEqual(val, 109.9, delta=0.3)
        self.assertTrue(validate_biomedical_evidence_item({
            "claim": "Fasting glucose tracked in mg/dL.",
            "regulatory_status": "fda_approved",
            "guideline_citation": "ADA Standards of Care",
            "educational_discussion_note": "Review fasting trends with your clinician.",
        })[0])
        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.return_value = mock.Mock(returncode=0, stdout="OK (1 test)\n", stderr="")
            iso_res = run_android_instrumented_isolated(
                "adb",
                "pixel-11-pro-api37",
                sdk_int=37,
                screen_locked=False,
                classes_present=[
                    "design.selfware.substrate.HardwareProbeInstrumentedTest",
                    "design.selfware.substrate.SelfwareSubstrateInstrumentedTest",
                ],
            )
            self.assertEqual(iso_res["compose"]["reason"], "SKIPPED_API37_UPSTREAM_ESPRESSO")

        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            p = client.build_device_prompt(handle, pix, None)
            validate_addendum_device_prompt_response(
                p,
                expected_os_type="Android",
                expected_device_model="Pixel 11 Pro",
                expected_api_level=37,
            )
            self.assertIn("nfc_ndef", p["prompt"])
            self.assertIn("disabled_by_user", p["prompt"])

            cm = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "glucose",
                "value": 6.1,
                "from_unit": "mmol/L",
            })
            validate_clinical_math_response(cm)
            self.assertEqual(cm["unit"], "mg/dL")
            self.assertAlmostEqual(float(cm["normalized_value"]), 109.9, delta=0.3)

            app = client.build_or_edit_micro_app(handle, "Build a cardiometabolic bloodwork vault", None)
            self.assertTrue(app.get("ok"), app)
            self.assertEqual(app["bundle"]["id"], "cardiometabolic_vault")

            tier = client.select_clinical_model_tier(
                handle,
                {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "requires_multimodal": True},
            )
            validate_select_clinical_tier_response(tier)
            self.assertTrue(tier["allow_multimodal_encoders"])

            comp = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "free_storage_mb": 80000}, None, 4096)
            validate_model_compatibility_response(comp)
            self.assertEqual(comp["device_metrics"]["medgemma_residency_tier"], "FullResident")
            by_id = {m["model_id"]: m["status"] for m in comp["models"]}
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "compatible")
            self.assertEqual(by_id["medgemma-2-e4b-mmproj-f16"], "compatible")
            audit_rust_privacy_ledger(client, handle)
        self.require_live_browserstack()
        bs_res = invoke_browserstack_rest_v2("https://api-cloud.browserstack.com/app-automate/espresso/v2/builds")
        self.assertEqual(bs_res["status"], "PASS", bs_res)

    @cross_device_test(
        test_id="CD-T4-05", tier=4, feature="F01,F02,F03,F04,F07,F11,F17,F18", milestone="M6/M7", target="ios",
        oracle_summary="Apple fleet (iPhone + iPad Pro MFi/DriverKit/no-NFC) Jetsam gating + Simulator fail-closed + XCTests",
    )
    def test_cd_t4_05_apple_fleet_and_ios_simulator_scenario(self) -> None:
        sim_map = _cap_map("ios_simulator_iphone_17_pro.json")
        validate_device_service_map(sim_map)
        ipad_ifaces = []
        for iface in CANONICAL_INTERFACES:
            if iface == "nfc_ndef":
                ipad_ifaces.append({"interface": iface, "status": "hardware_absent", "mapped_tools": []})
            elif iface == "usb_host":
                ipad_ifaces.append({
                    "interface": iface,
                    "status": "permission_required",
                    "platform_restriction": "MFi / ExternalAccessory or iPadOS DriverKit only",
                    "mapped_tools": ["usb_accessory_probe"],
                })
            else:
                ipad_ifaces.append({"interface": iface, "status": "available", "mapped_tools": [iface]})
        ipad_map = {
            "device_id": "ipad-pro-m4-13",
            "device_model": "iPad Pro (M4)",
            "platform": "ios",
            "os_version": "iPadOS 26.5",
            "total_ram_mb": 16384,
            "airgap_verified": True,
            "interfaces": ipad_ifaces,
        }
        validate_device_service_map(ipad_map, require_all_12=True)
        ipad_iface_map = {e["interface"]: e for e in ipad_map["interfaces"]}
        self.assertEqual(ipad_iface_map["nfc_ndef"]["status"], "hardware_absent")
        self.assertIn("DriverKit", ipad_iface_map["usb_host"]["platform_restriction"])

        slq = PINNED_MODEL_BY_ID["lfm3-1.7b-gsq-slq"]
        mmproj = PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"]
        self.assertEqual(evaluate_model_compatibility_oracle(slq, platform="ios", total_ram_mb=3665, available_ram_mb=2063).status, "incompatible")
        self.assertEqual(evaluate_model_compatibility_oracle(mmproj, platform="ios", total_ram_mb=16384, available_ram_mb=10240).status, "compatible")
        self.assertEqual(evaluate_model_compatibility_oracle(slq, platform="ios_simulator", total_ram_mb=98304, available_ram_mb=None).status, "incompatible")

        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            ipad_prompt_map = dict(
                ipad_map,
                interfaces=[
                    dict(
                        e,
                        mapped_tools=[
                            {"tool_name": t, "category": "device", "requires_foreground": False}
                            if isinstance(t, str)
                            else t
                            for t in e["mapped_tools"]
                        ],
                    )
                    for e in ipad_map["interfaces"]
                ],
            )
            p_ipad = client.build_device_prompt(handle, ipad_prompt_map, None)
            validate_addendum_device_prompt_response(
                p_ipad,
                expected_os_type="iPadOS",
                expected_os_version="26.5",
                expected_device_model="iPad Pro",
            )
            p_sim = client.build_device_prompt(handle, sim_map, None)
            validate_build_device_prompt_response(p_sim)

            c_ip13 = client.evaluate_model_compatibility(
                handle,
                {"platform": "ios", "total_ram_mb": 3665, "jetsam_ceiling_mb": 2063, "free_storage_mb": 50000},
                None,
                4096,
            )
            validate_model_compatibility_response(c_ip13)
            self.assertEqual({m["model_id"]: m["status"] for m in c_ip13["models"]}["lfm3-1.7b-gsq-slq"], "incompatible")

            c_ipad = client.evaluate_model_compatibility(
                handle,
                {"platform": "ios", "total_ram_mb": 16384, "jetsam_ceiling_mb": 10240, "free_storage_mb": 120000},
                None,
                4096,
            )
            validate_model_compatibility_response(c_ipad)
            self.assertEqual(c_ipad["device_metrics"]["medgemma_residency_tier"], "FullResident")
            self.assertEqual({m["model_id"]: m["status"] for m in c_ipad["models"]}["medgemma-2-e4b-mmproj-f16"], "compatible")

            c_sim = client.evaluate_model_compatibility(
                handle,
                {"platform": "ios_simulator", "total_ram_mb": 98304, "jetsam_ceiling_mb": 60000, "free_storage_mb": 200000},
                None,
                4096,
            )
            validate_model_compatibility_response(c_sim)
            self.assertIsNone(c_sim["device_metrics"]["available_ram_mb"])
            for mod in c_sim["models"]:
                self.assertEqual(mod["status"], "incompatible", mod)

            ped = client.clinical_math(
                handle,
                {"kind": "pediatric_fever", "weight_kg": 12.0, "age_months": 24, "medication": "acetaminophen"},
            )
            validate_clinical_math_response(ped)
            self.assertEqual(ped["interval_min"], 240)
            audit_rust_privacy_ledger(client, handle)

        snap = self.require_live_sim("ios")
        sim = snap.get_booted_iphone_sim()
        assert sim is not None
        spm = run_ios_swiftpm_tests()
        self.assertEqual(spm["status"], "PASS", spm)
        xcr = run_ios_simulator_xcodebuild(sim.udid)
        self.assertEqual(xcr["status"], "PASS", xcr)

    @cross_device_test(
        test_id="CD-T4-06", tier=4, feature="F01,F05,F06,F07,F08,F11,F15,F17,F18", milestone="M5/M7", target="emulator",
        oracle_summary="emulator-5554 (-gpu swiftshader_indirect, <8 GB): 4 GB fallback, 3 AM Pediatric Board, workspace SCM, live instrumented",
    )
    def test_cd_t4_06_android_emulator_pediatric_and_scm_scenario(self) -> None:
        self.assertTrue(validate_emulator_launch_args(["emulator", "-avd", "emu", "-gpu", "swiftshader_indirect"])[0])
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            tier = client.select_clinical_model_tier(handle, {"platform": "android_emulator", "total_ram_mb": 2478, "available_ram_mb": 1200})
            self.assertIn("4gb", tier["selected_tier"].lower())
            comp = client.evaluate_model_compatibility(
                handle,
                {"platform": "android_emulator", "total_ram_mb": 2478, "available_ram_mb": 1200, "free_storage_mb": 16000},
                None,
                4096,
            )
            validate_model_compatibility_response(comp)
            by_id = {m["model_id"]: m["status"] for m in comp["models"]}
            self.assertEqual(by_id["functiongemma-270m-it"], "compatible")
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "incompatible")

            ped = client.clinical_math(
                handle,
                {"kind": "pediatric_fever", "weight_kg": 12.0, "age_months": 24, "medication": "acetaminophen"},
            )
            validate_clinical_math_response(ped)
            self.assertEqual(ped["interval_min"], 240)

            client.workspace_create(handle, "nursery_ws", "3 AM Nursery")
            client.workspace_write_file(handle, "nursery_ws", "temp_log.md", "38.6 C")
            c1 = client.workspace_commit(handle, "nursery_ws", "dose 1")["commit_hash"]
            client.workspace_write_file(handle, "nursery_ws", "temp_log.md", "39.1 C")
            c2 = client.workspace_commit(handle, "nursery_ws", "dose 2")["commit_hash"]
            self.assertNotEqual(c1, c2)
            rb = client.workspace_rollback(handle, "nursery_ws", c1)
            self.assertTrue(rb.get("ok"), rb)
            rd = client.workspace_read_file(handle, "nursery_ws", "temp_log.md")
            self.assertTrue(rd.get("ok"), rd)
            self.assertEqual(rd.get("content"), "38.6 C")
            audit_rust_privacy_ledger(client, handle)

        snap = self.require_live_sim("android")
        emu = snap.get_emulator()
        assert emu is not None and snap.adb_bin is not None
        ps_proc = subprocess.run(
            ["ps", "-axo", "args="],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=10.0,
            check=False,
        )
        emu_cmds = [
            line.strip().split()
            for line in ps_proc.stdout.splitlines()
            if ("qemu-system" in line or "/emulator" in line) and "-avd" in line
        ]
        if emu_cmds:
            for ecmd in emu_cmds:
                self.assertNotIn("host", [ecmd[i + 1] for i, tok in enumerate(ecmd[:-1]) if tok == "-gpu"])
                self.assertIn("-gpu", ecmd)
                self.assertIn("swiftshader_indirect", ecmd)
        st = probe_android_target_state(snap.adb_bin, emu.serial)
        res = run_android_instrumented_isolated(
            snap.adb_bin, emu.serial, sdk_int=st["sdk_int"], screen_locked=st["screen_locked"],
            classes_present=[
                "design.selfware.substrate.HardwareProbeInstrumentedTest",
                "design.selfware.substrate.WorkspaceAndCompatibilityInstrumentedTest",
                "design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest",
            ],
        )
        self.assertEqual(res["non_compose"]["status"], "PASS", res)

    @cross_device_test(
        test_id="CD-T4-07", tier=4, feature="F09,F14,F15", milestone="M4", target="c-abi",
        oracle_summary="Clinical Lab Vault + PQ SWPQ1 backup/wipe/restore + Burnable Confidant burn (canary_leaked=false)",
    )
    def test_cd_t4_07_clinical_vault_pq_and_confidant_burn_scenario(self) -> None:
        client = self.require_ffi_client()
        vdir = self.make_vault_dir()
        pq_key = "cd" * 32
        canary = "T4-CONFIDANT-CANARY-9910"
        with client.open_handle(vdir) as handle:
            if client.is_group_ready("m4_medical_pipeline"):
                tpls = client.list_medical_templates(handle)
                validate_medical_templates_response(tpls)
                self.assertTrue(any(t["template_id"] == "burnable_confidant" for t in tpls["templates"]))
                b_res = client.clinical_math(
                    handle,
                    {"kind": "burn_confidant_session", "burn_now": True, "ttl_seconds": 60},
                )
                validate_clinical_math_response(b_res)
            client.health_interact(handle, {"persistence_mode": "encrypted_local_timeline", "calibration": {"skipped_all": True}, "prompt": "Ferritin 19 ng/mL", "has_image": False})
            exp = client.health_export_snapshot(handle, pq_key)
            self.assertTrue(str(exp.get("snapshot", "")).startswith("SWPQ1"), exp)
            client.health_interact(handle, {"persistence_mode": "ephemeral_burn", "calibration": {"skipped_all": True}, "prompt": f"Quiet room {canary}", "has_image": False})
            burn = client.health_burn_ephemeral(handle)
            self.assertTrue(burn["burned"])
            self.assertTrue(burn.get("kv_zeroized"))
            self.assertGreaterEqual(int(burn.get("vault_entries_remaining", 0)), 1)
            client.health_wipe_all(handle)
        with client.open_handle(vdir, key=b"\x43" * 32) as handle2:
            rest = client.health_restore_snapshot(handle2, exp["snapshot"], pq_key)
            self.assertTrue(rest["ok"], rest)
            recs = client.health_list_records(handle2)["records"]
            self.assertEqual(len(recs), 1)
            rec_blob = json.dumps(recs[0])
            self.assertIn("Ferritin 19 ng/mL", rec_blob)
            self.assertNotIn(canary, rec_blob)
            audit_rust_privacy_ledger(client, handle2)
        audit_vault_directory(vdir, [canary])

    @cross_device_test(
        test_id="CD-T4-08", tier=4, feature="F03,F13,F15", milestone="M4", target="c-abi",
        oracle_summary="Elder EOB Scam Shield OCR + 16 kHz audio + HAL blocks WebView/SMS/tel:/QR + Panic Kill-Switch",
    )
    def test_cd_t4_08_elder_eob_scam_shield_scenario(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            tpls = client.list_medical_templates(handle)
            eob = next(t for t in tpls["templates"] if t["template_id"] == "elder_eob_scam_shield")
            for cap in ("webview", "qr_url_launch", "sms_send", "tel_dialer"):
                self.assertIn(cap, eob.get("blocked_capabilities", []))
            client.peripherals_authorize(handle, {
                "app_id": "elder_eob",
                "interface": "camera_optical",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            cam_cmd = json.dumps({"cmd": "camera_local_capture", "mode": "document_ocr"})
            pre_rev = client.peripherals_authorize_command(handle, "elder_eob", cam_cmd, 1500, True)
            self.assertIs(pre_rev.get("ok"), True, pre_rev)
            self.assertIs(pre_rev.get("allowed"), True, pre_rev)
            resp = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Fake Medicare EOB asks for wire transfer",
                "has_image": False,
                "audio_sample_rate_hz": 16000,
                "audio_duration_ms": 10000,
            })
            self.assertEqual(resp.get("egress_cloud_bytes"), 0)
            if not resp.get("ok"):
                self.assertIn("multimodal", resp.get("error", "").lower())
            txt = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Fake Medicare EOB asks for wire transfer",
                "has_image": False,
            })
            self.assertTrue(txt.get("ok"), txt)
            self.assertEqual(txt.get("egress_cloud_bytes"), 0)
            assess = client.clinical_math(handle, {
                "kind": "elder_shield_assess",
                "ocr_text": "Fake Medicare EOB asks for wire transfer",
                "audio_sample_rate_hz": 16000,
                "audio_duration_ms": 10000,
            })
            validate_clinical_math_response(assess)
            self.assertEqual(assess.get("hal_firewall_status"), "enforced")
            for blocked_uri in (
                "tel:+18005550199",
                "sms:+18005550199",
                "javascript:alert(1)",
                "https://evil.example/claim",
            ):
                blocked = client.clinical_math(handle, {
                    "kind": "elder_shield_assess",
                    "ocr_text": "Call now",
                    "action_or_uri": blocked_uri,
                })
                self.assertFalse(blocked.get("ok"), blocked_uri)
                self.assertEqual(blocked.get("error_code"), "hal_firewall_blocked", blocked_uri)
            rev = client.peripherals_revoke(handle, None)
            self.assertTrue(rev.get("panic_kill_switch"))
            self.assertEqual(rev["remaining_grants"], 0)
            post_rev = client.peripherals_authorize_command(
                handle,
                "elder_eob",
                json.dumps({"cmd": "camera_local_capture", "mode": "document_ocr"}),
                2000,
                True,
            )
            self.assertIs(post_rev.get("ok"), True, post_rev)
            self.assertIs(post_rev.get("allowed"), False, post_rev)
            self.assertEqual(post_rev.get("reason"), "no_active_grant", post_rev)
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T4-09", tier=4, feature="F04,F10,F11", milestone="M4", target="c-abi",
        oracle_summary="Caregiver Dual-App: polypharmacy 4h calcium lockout + pediatric countdown + workspace shift log",
    )
    def test_cd_t4_09_caregiver_dual_app_handoff_scenario(self) -> None:
        p = calculate_polypharmacy_lockout_oracle(
            [{"medication": "levothyroxine", "taken_at_epoch_s": 0}], "calcium_carbonate", 180 * 60
        )
        self.assertEqual(p["lockout_remaining_min"], 60)
        ped = calculate_pediatric_fever_guidance_oracle(weight_kg=12.0, age_months=24, medication="ibuprofen")
        self.assertEqual(ped["interval_min"], 360)
        whisper = enforce_voice_response_budget("Shift handoff saved; calcium ready in sixty minutes.", explicit_read=False)
        self.assertLessEqual(len(whisper.split()), 12)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            p_math = client.clinical_math(
                handle,
                {
                    "kind": "polypharmacy_lockout",
                    "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 0}],
                    "candidate_med": "calcium_carbonate",
                    "now_epoch_s": 180 * 60,
                },
            )
            validate_clinical_math_response(p_math)
            self.assertTrue(p_math["locked"])
            self.assertEqual(p_math["lockout_remaining_min"], 60)

            ped_math = client.clinical_math(
                handle,
                {"kind": "pediatric_fever", "weight_kg": 12.0, "age_months": 24, "medication": "ibuprofen"},
            )
            validate_clinical_math_response(ped_math)
            self.assertEqual(ped_math["interval_min"], 360)

            vc = client.voice_command(handle, "Build a caregiver polypharmacy and pediatric board")
            self.assertTrue(vc.get("ok"), vc)
            vc_caption = str(vc.get("persona_caption") or "")
            self.assertLessEqual(len(enforce_voice_response_budget(vc_caption, explicit_read=False).split()), 12)

            client.workspace_create(handle, "caregiver_shift", "Dual app handoff")
            client.workspace_write_file(handle, "caregiver_shift", "handoff.md", "Evening shift complete")
            c = client.workspace_commit(handle, "caregiver_shift", "shift 1")
            self.assertTrue(c.get("ok"))
            rd = client.workspace_read_file(handle, "caregiver_shift", "handoff.md")
            self.assertTrue(rd.get("ok"), rd)
            self.assertEqual(rd.get("content"), "Evening shift complete")
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T4-10", tier=4, feature="F15,F16,F17,F18", milestone="M7", target="host+weights",
        oracle_summary="Cached UD-Q4_K_XL SHA-256 + Cargo hygiene + Android Compose isolation + zero secret leaks",
    )
    def test_cd_t4_10_release_ci_and_medgemma_weight_integrity(self) -> None:
        ws = resolve_workspace_root()
        self.assertEqual(audit_cargo_toml_hygiene(ws / "crates/selfware-mobile/Cargo.toml"), [])
        self.assertEqual(scan_directory_for_secrets(Path(__file__).resolve().parent), [])
        self.assertEqual(scan_directory_for_secrets(ws / "scripts"), [])
        self.assertFalse((ws / "target").exists(), f"Unexpected target/ in {ws}")
        self.assertFalse((ws / ".agents" / "teamwork").exists(), f"Unexpected .agents/teamwork/ in {ws}")
        ci_parity = ws / "scripts" / "check_ci_parity.sh"
        self.assertTrue(ci_parity.is_file(), f"Missing {ci_parity}")
        bash_chk = subprocess.run(
            ["bash", "-n", str(ci_parity)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=10.0,
            check=False,
        )
        self.assertEqual(bash_chk.returncode, 0, bash_chk.stderr)
        ok, v = audit_android_compose_isolation(
            ws / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate"
        )
        self.assertTrue(ok, str(v))
        gguf = DEFAULT_MODELS_DIR / "medgemma-2-E4B-it-UD-Q4_K_XL.gguf"
        if not gguf.is_file():
            self._handle_prereq(PrereqMissingError("SKIPPED_NO_CACHED_MEDGEMMA_WEIGHTS", "external_hardware_or_env", f"{gguf} absent"))
        ok_g, msg_g = verify_local_gguf_file(gguf, PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"])
        self.assertTrue(ok_g, msg_g)

        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            for total_mb, avail_mb, expected_tier, expected_q4_status in (
                (7478, 4135, "SingleResidentSwap", "tight"),
                (11647, 6400, "FullResident", "compatible"),
                (4096, 2000, "UnsupportedInsufficientRam", "incompatible"),
            ):
                comp = client.evaluate_model_compatibility(
                    handle,
                    {"platform": "android", "total_ram_mb": total_mb, "available_ram_mb": avail_mb, "free_storage_mb": 80000},
                    DEFAULT_MODELS_DIR,
                    4096,
                )
                validate_model_compatibility_response(comp)
                self.assertEqual(comp["device_metrics"]["medgemma_residency_tier"], expected_tier)
                entries = {m["model_id"]: m for m in comp["models"]}
                q4_entry = entries["medgemma-2-e4b-it-ud-q4-k-xl"]
                self.assertTrue(q4_entry["cached_on_disk"])
                self.assertTrue(q4_entry["sha256_verified"])
                self.assertGreater(q4_entry["estimated_ram_mb"], 4000)
                self.assertEqual(q4_entry["status"], expected_q4_status)
                if expected_tier == "SingleResidentSwap":
                    self.assertEqual(entries["medgemma-2-e4b-mmproj-f16"]["status"], "incompatible")

        self.require_rust_unit_test(
            "pinned_medgemma_e4b_artifact_metadata_and_verification",
            test_filter="privacy::tests",
            milestone_label="M7",
        )
        res_bench, outcomes_bench = cached_cargo_integration_test(
            "model_energy_benchmark",
            test_filter="medgemma_ud_q4_k_xl_real_measured_telemetry",
            nocapture=True,
            release=True,
            timeout=300.0,
        )
        self.assertEqual(
            res_bench.returncode,
            0,
            f"model_energy_benchmark failed (rc={res_bench.returncode}):\n{(res_bench.stderr or res_bench.stdout)[-1200:]}",
        )
        self.assertEqual(outcomes_bench.get("medgemma_ud_q4_k_xl_real_measured_telemetry"), "ok", outcomes_bench)
        telemetry_lines = [
            line.split("MEDGEMMA_UD_Q4_K_XL_TELEMETRY ", 1)[1].strip()
            for line in res_bench.stdout.splitlines()
            if "MEDGEMMA_UD_Q4_K_XL_TELEMETRY " in line
        ]
        self.assertEqual(len(telemetry_lines), 1, f"Expected MEDGEMMA_UD_Q4_K_XL_TELEMETRY JSON line in:\n{res_bench.stdout}")
        tel = json.loads(telemetry_lines[0])
        self.assertGreater(tel["peak_rss_mb"], 0)
        self.assertGreater(tel["prefill_tps"], 0.0)
        self.assertGreater(tel["decode_tps"], 0.0)
        self.assertGreater(tel["prefill_ms"], 0.0)
        self.assertGreater(tel["decode_ms"], 0.0)
        self.assertTrue(tel["deterministic_match"])
        self.assertTrue(tel["burn_ephemeral"])
        self.assertTrue(tel["mmproj_fail_closed"])
        self.assertEqual(tel["cloud_egress_bytes"], 0)
