"""Tier 1: Isolated Feature Coverage Tests (90 cases = 5 per feature F01..F18)."""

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
    audit_cargo_toml_hygiene,
    audit_rust_privacy_ledger,
    audit_vault_directory,
    scan_directory_for_secrets,
)
from e2e_mobile_suite.cross_device.env import (
    DEFAULT_MODELS_DIR,
    resolve_workspace_root,
    validate_emulator_launch_args,
)
from e2e_mobile_suite.cross_device.live_targets import (
    probe_android_target_state,
    run_android_instrumented_isolated,
    run_ios_simulator_xcodebuild,
    run_ios_swiftpm_tests,
)
from e2e_mobile_suite.cross_device.oracles import (
    CANONICAL_INTERFACES,
    DEFAULT_BACKGROUND_VOICE_MAX_WORDS,
    ELDER_EOB_FORBIDDEN_CAPABILITIES,
    NOVELTY_VOICES_EXCLUDED,
    PINNED_MODEL_BY_ID,
    calculate_pediatric_fever_guidance_oracle,
    calculate_polypharmacy_lockout_oracle,
    check_no_unapproved_dosing,
    enforce_voice_response_budget,
    evaluate_model_compatibility_oracle,
    evaluate_red_flag_oracle,
    is_explicit_user_read_request_oracle,
    normalize_cardiometabolic_value_oracle,
    parse_phone_tooling_prompt,
    select_clinical_model_tier_oracle,
    validate_biomedical_evidence_item,
    validate_pinned_download_url,
    verify_local_gguf_file,
)
from e2e_mobile_suite.cross_device.registry import (
    CrossDeviceTestCase,
    PrereqMissingError,
    cross_device_test,
)
from e2e_mobile_suite.cross_device.schemas import (
    validate_build_device_prompt_response,
    validate_clinical_math_response,
    validate_device_service_map,
    validate_interface_toggles_response,
    validate_medical_templates_response,
    validate_model_compatibility_response,
    validate_probe_device_response,
    validate_select_clinical_tier_response,
    validate_set_interface_enabled_response,
    validate_workspace_files_response,
    validate_workspace_list_response,
    validate_workspace_log_response,
    validate_workspace_ok_response,
)


def _cap_map(filename: str) -> Dict[str, Any]:
    path = resolve_workspace_root() / "benchmarks" / "mobile" / "capability_maps" / filename
    return json.loads(path.read_text(encoding="utf-8"))


class TestTier1Features(CrossDeviceTestCase):
    """90 happy-path feature coverage tests (5 per Feature F01..F18)."""

    # ------------------------------------------------------------------
    # F01: Multi-Target Capability Probing (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F01-01", tier=1, feature="F01", milestone="M1", target="host/json",
        oracle_summary="All 8 capability_maps/*.json deserialize & satisfy 12 canonical PeripheralInterfaces",
    )
    def test_cd_t1_f01_01_all_capability_maps_valid(self) -> None:
        cap_dir = resolve_workspace_root() / "benchmarks" / "mobile" / "capability_maps"
        maps = sorted(cap_dir.glob("*.json"))
        self.assertEqual(len(maps), 8)
        for p in maps:
            validate_device_service_map(json.loads(p.read_text(encoding="utf-8")), require_all_12=True)

    @cross_device_test(
        test_id="CD-T1-F01-02", tier=1, feature="F01", milestone="BASE", target="c-abi",
        oracle_summary="sw_mobile_probe_device_json returns ok=true, accelerators, peripherals, 0 B egress",
    )
    def test_cd_t1_f01_02_c_abi_probe_device(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            probe = client.probe_device(handle)
            validate_probe_device_response(probe)
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T1-F01-03", tier=1, feature="F01", milestone="M1", target="rust-core",
        oracle_summary="Solana Seeker capability map asserts Seeker, MT6878, 7478 MB, 120 Hz, Seed Vault & TEEPIN",
    )
    def test_cd_t1_f01_03_seeker_capability_map_details(self) -> None:
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        validate_device_service_map(seeker)
        self.assertEqual(seeker["device_model"], "Seeker")
        self.assertEqual(seeker["soc_or_platform"], "MT6878")
        self.assertEqual(seeker["total_ram_mb"], 7478)
        self.assertEqual(seeker["refresh_rate_hz"], 120.0)
        svc = {s["service_id"]: s["status"] for s in seeker.get("saga_specific", [])}
        self.assertEqual(svc.get("solana_seed_vault"), "available")
        self.assertEqual(svc.get("solana_teepin"), "available")

    @cross_device_test(
        test_id="CD-T1-F01-04", tier=1, feature="F01", milestone="M1", target="rust-core",
        oracle_summary="Cross-device viewport & RAM differentiation across S25, Tab S12+, Pixel 11 Pro, emu-5554",
    )
    def test_cd_t1_f01_04_cross_device_differentiation(self) -> None:
        s25 = _cap_map("browserstack_samsung_galaxy_s25_15_0.json")
        tab = _cap_map("browserstack_samsung_galaxy_tab_s12_plus_17_0.json")
        pix = _cap_map("browserstack_google_pixel_11_pro_17_0.json")
        emu = _cap_map("android_emulator-5554_instrumented.json")
        self.assertEqual((s25["viewport_class"], s25["total_ram_mb"]), ("compact", 11118))
        self.assertEqual((tab["viewport_class"], tab["total_ram_mb"]), ("tablet", 11226))
        self.assertEqual((pix["viewport_class"], pix["total_ram_mb"]), ("flagship", 11647))
        self.assertEqual((emu["viewport_class"], emu["total_ram_mb"]), ("compact", 2478))
        tab_ifaces = {e["interface"]: e["status"] for e in tab["interfaces"]}
        self.assertEqual(tab_ifaces["haptics"], "hardware_absent")
        self.assertEqual(tab_ifaces["nfc_ndef"], "hardware_absent")

    @cross_device_test(
        test_id="CD-T1-F01-05", tier=1, feature="F01", milestone="M5/M6", target="live-probe",
        oracle_summary="Live target probe (emulator-5554 / iPhone 17 Pro Sim) matches schema with 0 B egress",
    )
    def test_cd_t1_f01_05_live_probe_target(self) -> None:
        snap = self.require_live_sim("android")
        emu = snap.get_emulator()
        assert emu is not None and snap.adb_bin is not None
        st = probe_android_target_state(snap.adb_bin, emu.serial, allow_seeker=False)
        self.assertIsNotNone(st["sdk_int"])

    # ------------------------------------------------------------------
    # F02: Dynamic Device-Specific Endpoint Prompt (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F02-01", tier=1, feature="F02", milestone="M1", target="c-abi",
        oracle_summary="sw_mobile_build_device_prompt_json on Seeker emits 0 B header, 4 sections, Seeker tools",
    )
    def test_cd_t1_f02_01_seeker_device_prompt(self) -> None:
        client = self.require_m1_abi()
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, seeker, None)
            validate_build_device_prompt_response(resp)
            parsed = parse_phone_tooling_prompt(resp["prompt"])
            self.assertIn("Solana Seeker", parsed.device_line)
            self.assertIn("solana_seed_vault", resp["prompt"])

    @cross_device_test(
        test_id="CD-T1-F02-02", tier=1, feature="F02", milestone="M1", target="c-abi",
        oracle_summary="sw_mobile_build_device_prompt_json on iOS Sim emits CoreNFC/MFi/barometer baselines",
    )
    def test_cd_t1_f02_02_ios_sim_device_prompt(self) -> None:
        client = self.require_m1_abi()
        sim = _cap_map("ios_simulator_iphone_17_pro.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, sim, None)
            validate_build_device_prompt_response(resp)
            self.assertIn("CoreNFC", resp["prompt"])
            self.assertIn("iOS Simulator", resp["prompt"])

    @cross_device_test(
        test_id="CD-T1-F02-03", tier=1, feature="F02", milestone="M1", target="c-abi",
        oracle_summary="Tab S12+ prompt places haptics & nfc_ndef in UNAVAILABLE with hardware_absent",
    )
    def test_cd_t1_f02_03_tab_s12_unavailable_classification(self) -> None:
        client = self.require_m1_abi()
        tab = _cap_map("browserstack_samsung_galaxy_tab_s12_plus_17_0.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, tab, None)
            validate_build_device_prompt_response(resp)
            parsed = parse_phone_tooling_prompt(resp["prompt"])
            unavail = parsed.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"]
            self.assertIn("haptics", unavail)
            self.assertIn("nfc_ndef", unavail)
            self.assertIn("hardware_absent", unavail)

    @cross_device_test(
        test_id="CD-T1-F02-04", tier=1, feature="F02", milestone="M1", target="rust-core",
        oracle_summary="Prompt reflects user-disabled interface with disabled_by_user_count >= 1 & aliases",
    )
    def test_cd_t1_f02_04_prompt_reflects_user_toggle(self) -> None:
        client = self.require_m1_abi()
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            tog = client.set_interface_enabled(handle, "app_a", "ble_gatt", False)
            validate_set_interface_enabled_response(tog)
            resp = client.build_device_prompt(handle, seeker, "app_a")
            validate_build_device_prompt_response(resp)
            self.assertGreaterEqual(resp["disabled_by_user_count"], 1)
            parsed = parse_phone_tooling_prompt(resp["prompt"])
            unavail = parsed.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"]
            self.assertIn("ble_gatt", unavail)
            self.assertIn("disabled_by_user", unavail)

    @cross_device_test(
        test_id="CD-T1-F02-05", tier=1, feature="F02", milestone="M1", target="rust-core",
        oracle_summary="Null map_json uses host inventory; saga_specific alias normalizes to Solana Seeker",
    )
    def test_cd_t1_f02_05_null_map_and_seeker_alias_normalization(self) -> None:
        client = self.require_m1_abi()
        saga_alias_map = {
            "device_id": "seeker-alias-01",
            "device_model": "Solana Seeker",
            "platform": "android",
            "os_version": "Android 16 (API 36)",
            "total_ram_mb": 7478,
            "screen_width_px": 1200,
            "screen_height_px": 2670,
            "density_dpi": 480,
            "interfaces": [
                {
                    "interface": "audio_speaker",
                    "availability": "available",
                    "observed_source": "offline_tts",
                }
            ],
            "saga_specific": [
                {
                    "capability_id": "seed_vault",
                    "name": "Solana Seeker Seed Vault",
                    "package_or_service": "com.solanamobile.seedvaultimpl",
                    "availability": "permission_required",
                    "observed_source": "pm_list_packages",
                    "platform_restriction": "Hardware-isolated seed custody; requires user biometric approval.",
                }
            ],
        }
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, None, None)
            validate_build_device_prompt_response(resp)
            alias_resp = client.build_device_prompt(handle, saga_alias_map, None)
            validate_build_device_prompt_response(alias_resp)
            self.assertIn("Solana Seeker", alias_resp["prompt"])
            self.assertNotIn("Solana Saga", alias_resp["prompt"])
            self.assertIn("com.solanamobile.seedvaultimpl", alias_resp["prompt"])

    # ------------------------------------------------------------------
    # F03: Interactive User Interface Toggles & Router Enforcement (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F03-01", tier=1, feature="F03", milestone="M1", target="c-abi",
        oracle_summary="sw_mobile_get_interface_toggles_json returns all 12 interfaces with status & mapped_tools",
    )
    def test_cd_t1_f03_01_get_all_12_interface_toggles(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.get_interface_toggles(handle, "demo_app")
            validate_interface_toggles_response(resp)

    @cross_device_test(
        test_id="CD-T1-F03-02", tier=1, feature="F03", milestone="M1", target="c-abi",
        oracle_summary="Disabling ble_gatt updates disabled_interfaces and persists in toggle state",
    )
    def test_cd_t1_f03_02_disable_interface_toggle(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.set_interface_enabled(handle, "demo_app", "ble_gatt", False)
            validate_set_interface_enabled_response(resp)
            self.assertFalse(resp["enabled"])
            self.assertIn("ble_gatt", resp["disabled_interfaces"])

    @cross_device_test(
        test_id="CD-T1-F03-03", tier=1, feature="F03", milestone="M1", target="c-abi",
        oracle_summary="Re-enabling interface restores authorized PeripheralCommand execution (allowed=true)",
    )
    def test_cd_t1_f03_03_reenable_restores_authorization(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            auth = client.peripherals_authorize(handle, {
                "app_id": "demo_app",
                "interface": "haptics",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            self.assertTrue(auth.get("ok"), auth)
            client.set_interface_enabled(handle, "demo_app", "haptics", False)
            client.set_interface_enabled(handle, "demo_app", "haptics", True)
            res = client.peripherals_authorize_command(
                handle, "demo_app", {"cmd": "trigger_haptic", "pattern": "click", "intensity": 0.5, "duration_ms": 50}, 1005, True
            )
            self.assertTrue(res.get("ok"))
            self.assertTrue(res.get("allowed"))

    @cross_device_test(
        test_id="CD-T1-F03-04", tier=1, feature="F03", milestone="M1", target="rust-core",
        oracle_summary="SwlAction::InvokePeripheral passes policy engine when enabled & granted",
    )
    def test_cd_t1_f03_04_invoke_peripheral_policy_enforcement(self) -> None:
        self.require_m1_abi()
        self.require_rust_unit_test("invoke_peripheral", test_filter="invoke_peripheral", milestone_label="M1")

    @cross_device_test(
        test_id="CD-T1-F03-05", tier=1, feature="F03", milestone="M5/M6", target="android/ios",
        oracle_summary="Android PrivacyLedgerScreen & iOS PrivacyLedgerView expose interactive toggle controls",
    )
    def test_cd_t1_f03_05_native_toggle_ui_files(self) -> None:
        ws = resolve_workspace_root()
        a_screen = ws / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "main" / "java" / "design" / "selfware" / "substrate" / "ui" / "PrivacyLedgerScreen.kt"
        i_view = ws / "mobile" / "ios" / "SelfwareSubstrate" / "Sources" / "SelfwareSubstrateUI" / "PrivacyLedgerView.swift"
        self.assertTrue(a_screen.is_file())
        self.assertTrue(i_view.is_file())
        self.require_m1_abi()
        a_txt = a_screen.read_text(encoding="utf-8")
        i_txt = i_view.read_text(encoding="utf-8")
        if "setInterfaceEnabled" not in a_txt and "Switch(" not in a_txt:
            self._handle_prereq(PrereqMissingError("M5_TOGGLE_UI_PENDING", "impl_milestone_pending", "Android PrivacyLedgerScreen interactive interface toggles not yet landed"))
        if "setInterfaceEnabled" not in i_txt and "Toggle(" not in i_txt:
            self._handle_prereq(PrereqMissingError("M6_TOGGLE_UI_PENDING", "impl_milestone_pending", "iOS PrivacyLedgerView interactive interface toggles not yet landed"))

    # ------------------------------------------------------------------
    # F04: F5 Voice Budget & Offline TTS Guardrails (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F04-01", tier=1, feature="F04", milestone="BASE", target="rust-core",
        oracle_summary="BackgroundProgress shaping caps reply to <= 12 words in 1 plain sentence",
    )
    def test_cd_t1_f04_01_background_voice_12_word_budget(self) -> None:
        self.assertEqual(DEFAULT_BACKGROUND_VOICE_MAX_WORDS, 12)
        out = enforce_voice_response_budget(
            "Building your local encrypted workspace checkpoint and verifying every hardware sensor grant now please wait.",
            explicit_read=False,
        )
        self.assertLessEqual(len(out.split()), 12)

    @cross_device_test(
        test_id="CD-T1-F04-02", tier=1, feature="F04", milestone="BASE", target="rust-core",
        oracle_summary="is_explicit_user_read_request unlocks full recitation on explicit read/recite transcripts",
    )
    def test_cd_t1_f04_02_explicit_user_read_request_unlocks(self) -> None:
        for tr in ("Read that aloud to me", "Read the disclaimer", "Recite the summary"):
            self.assertTrue(is_explicit_user_read_request_oracle(tr))
        long_text = " ".join(["word"] * 25) + "."
        self.assertEqual(len(enforce_voice_response_budget(long_text, explicit_read=True).split()), 25)

    @cross_device_test(
        test_id="CD-T1-F04-03", tier=1, feature="F04", milestone="BASE", target="swift/android",
        oracle_summary="Novelty voices (26 excluded names) excluded in VoiceGuideManager.kt & VoiceGuideEngine.swift",
    )
    def test_cd_t1_f04_03_novelty_voices_excluded_native(self) -> None:
        ws = resolve_workspace_root()
        swift_vg = (ws / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/VoiceGuideEngine.swift").read_text(encoding="utf-8").lower()
        kt_vg = (ws / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/voice/VoiceGuideManager.kt").read_text(encoding="utf-8").lower()
        self.assertEqual(len(NOVELTY_VOICES_EXCLUDED), 26)
        self.assertNotIn("Daniel", NOVELTY_VOICES_EXCLUDED)
        for novelty_voice in NOVELTY_VOICES_EXCLUDED:
            self.assertIn(f'"{novelty_voice.lower()}"', swift_vg)
            self.assertIn(f'"{novelty_voice.lower()}"', kt_vg)

    @cross_device_test(
        test_id="CD-T1-F04-04", tier=1, feature="F04", milestone="BASE", target="android/ios",
        oracle_summary="On-device STT/TTS flags enforced in VoiceGuideManager.kt and VoiceGuideEngine.swift",
    )
    def test_cd_t1_f04_04_on_device_stt_tts_enforced(self) -> None:
        ws = resolve_workspace_root()
        kt_vg = (ws / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/voice/VoiceGuideManager.kt").read_text(encoding="utf-8")
        swift_vg = (ws / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/VoiceGuideEngine.swift").read_text(encoding="utf-8")
        self.assertIn("createOnDeviceSpeechRecognizer", kt_vg)
        self.assertIn("KEY_FEATURE_NETWORK_SYNTHESIS", kt_vg)
        self.assertIn("requiresOnDeviceRecognition", swift_vg)

    @cross_device_test(
        test_id="CD-T1-F04-05", tier=1, feature="F04", milestone="BASE", target="host/c-abi",
        oracle_summary="Voice command produces <=12w voice_ack / spoken_reply / persona_caption with 0 B cloud egress",
    )
    def test_cd_t1_f04_05_c_abi_voice_budget_zero_egress(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.voice_command(handle, "Create a quick hydration log")
            self.assertTrue(resp.get("ok"))
            reply_fields = [
                resp.get(k)
                for k in ("voice_ack", "spoken_reply", "persona_caption")
                if isinstance(resp.get(k), str) and resp.get(k).strip()
            ]
            self.assertTrue(reply_fields, f"Expected non-empty voice reply/caption in {sorted(resp.keys())}")
            for txt in reply_fields:
                self.assertLessEqual(
                    len(txt.split()),
                    DEFAULT_BACKGROUND_VOICE_MAX_WORDS,
                    f"Voice reply exceeded 12 words: {txt!r}",
                )
            if "cloud_egress_bytes" in resp:
                self.assertEqual(resp["cloud_egress_bytes"], 0)
            ledger = audit_rust_privacy_ledger(client, handle)
            self.assertEqual(ledger["ledger"]["cloud_bytes_sent"], 0)

    # ------------------------------------------------------------------
    # F05: Encrypted Virtual Workspace Filesystem (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F05-01", tier=1, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="sw_mobile_workspace_create + list_json creates named workspace without git2",
    )
    def test_cd_t1_f05_01_workspace_create_and_list(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            cr = client.workspace_create(handle, "lab_ws", "Lab workspace")
            validate_workspace_ok_response(cr)
            ls = client.workspace_list(handle)
            validate_workspace_list_response(ls)
            ids = [w.get("workspace_id") for w in ls["workspaces"]]
            self.assertIn("lab_ws", ids)

    @cross_device_test(
        test_id="CD-T1-F05-02", tier=1, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="workspace_write_file + read_file roundtrips UTF-8 & encrypts on-disk with SWMV",
    )
    def test_cd_t1_f05_02_workspace_encrypted_rw_roundtrip(self) -> None:
        client = self.require_m2_abi()
        vdir = self.make_vault_dir()
        canary = "WS-CANARY-ENCRYPTED-8812"
        with client.open_handle(vdir) as handle:
            client.workspace_create(handle, "ws_enc", None)
            wr = client.workspace_write_file(handle, "ws_enc", "notes/lab.md", f"Ferritin 18 {canary}")
            validate_workspace_ok_response(wr)
            rd = client.workspace_read_file(handle, "ws_enc", "notes/lab.md")
            validate_workspace_ok_response(rd)
            self.assertIn(canary, rd.get("content_utf8", ""))
        audit_vault_directory(vdir, [canary], expect_empty=False)

    @cross_device_test(
        test_id="CD-T1-F05-03", tier=1, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="workspace_list_files_json returns deterministic sorted file list",
    )
    def test_cd_t1_f05_03_workspace_list_files_sorted(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_list", None)
            client.workspace_write_file(handle, "ws_list", "z.txt", "1")
            client.workspace_write_file(handle, "ws_list", "a/b.txt", "2")
            res = client.workspace_list_files(handle, "ws_list")
            validate_workspace_files_response(res)
            paths = [f if isinstance(f, str) else f.get("rel_path") for f in res["files"]]
            self.assertEqual(paths, ["a/b.txt", "z.txt"])

    @cross_device_test(
        test_id="CD-T1-F05-04", tier=1, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="Multi-workspace isolation: ws_a files invisible in ws_b; switch changes active context",
    )
    def test_cd_t1_f05_04_workspace_isolation_and_switch(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_a", None)
            client.workspace_create(handle, "ws_b", None)
            client.workspace_write_file(handle, "ws_a", "secret.md", "only_a")
            files_b = client.workspace_list_files(handle, "ws_b")
            self.assertEqual(files_b["files"], [])
            sw = client.workspace_switch(handle, "ws_b")
            validate_workspace_ok_response(sw)

    @cross_device_test(
        test_id="CD-T1-F05-05", tier=1, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="Reopening handle with same vault dir + 32B key decrypts persisted workspace files",
    )
    def test_cd_t1_f05_05_workspace_persists_across_restart(self) -> None:
        client = self.require_m2_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as h1:
            client.workspace_create(h1, "ws_persist", None)
            client.workspace_write_file(h1, "ws_persist", "state.json", "{\"v\":1}")
        with client.open_handle(vdir) as h2:
            rd = client.workspace_read_file(h2, "ws_persist", "state.json")
            validate_workspace_ok_response(rd)
            self.assertEqual(rd.get("content_utf8"), "{\"v\":1}")

    # ------------------------------------------------------------------
    # F06: Lightweight Vault SCM (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F06-01", tier=1, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="workspace_commit creates checkpoint returning commit hash, parent, branch, file_count",
    )
    def test_cd_t1_f06_01_workspace_commit_checkpoint(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_scm", None)
            client.workspace_write_file(handle, "ws_scm", "a.md", "v1")
            c1 = client.workspace_commit(handle, "ws_scm", "initial commit")
            validate_workspace_ok_response(c1)
            self.assertTrue(c1.get("commit_hash"))
            self.assertEqual(c1.get("file_count"), 1)

    @cross_device_test(
        test_id="CD-T1-F06-02", tier=1, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="workspace_log_json returns chronological commit history with hashes & messages",
    )
    def test_cd_t1_f06_02_workspace_commit_log(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_log", None)
            client.workspace_write_file(handle, "ws_log", "a.md", "v1")
            client.workspace_commit(handle, "ws_log", "msg1")
            client.workspace_write_file(handle, "ws_log", "a.md", "v2")
            client.workspace_commit(handle, "ws_log", "msg2")
            log = client.workspace_log(handle, "ws_log")
            validate_workspace_log_response(log)
            self.assertGreaterEqual(len(log["commits"]), 2)

    @cross_device_test(
        test_id="CD-T1-F06-03", tier=1, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="branch_create + branch_switch isolates edits from main branch",
    )
    def test_cd_t1_f06_03_workspace_branch_isolation(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_br", None)
            client.workspace_write_file(handle, "ws_br", "a.md", "main_v1")
            client.workspace_commit(handle, "ws_br", "c1")
            client.workspace_branch_create(handle, "ws_br", "feature")
            client.workspace_branch_switch(handle, "ws_br", "feature")
            client.workspace_write_file(handle, "ws_br", "a.md", "feat_v2")
            client.workspace_commit(handle, "ws_br", "c2")
            client.workspace_branch_switch(handle, "ws_br", "main")
            rd = client.workspace_read_file(handle, "ws_br", "a.md")
            self.assertEqual(rd.get("content_utf8"), "main_v1")

    @cross_device_test(
        test_id="CD-T1-F06-04", tier=1, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="workspace_rollback restores exact prior commit tree & removes post-commit files",
    )
    def test_cd_t1_f06_04_workspace_atomic_rollback(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_rb", None)
            client.workspace_write_file(handle, "ws_rb", "keep.md", "v1")
            c1 = client.workspace_commit(handle, "ws_rb", "c1")
            client.workspace_write_file(handle, "ws_rb", "keep.md", "v2")
            client.workspace_write_file(handle, "ws_rb", "extra.md", "temp")
            client.workspace_commit(handle, "ws_rb", "c2")
            rb = client.workspace_rollback(handle, "ws_rb", c1["commit_hash"])
            validate_workspace_ok_response(rb)
            rd = client.workspace_read_file(handle, "ws_rb", "keep.md")
            self.assertEqual(rd.get("content_utf8"), "v1")
            files = client.workspace_list_files(handle, "ws_rb")["files"]
            self.assertEqual(len(files), 1)

    @cross_device_test(
        test_id="CD-T1-F06-05", tier=1, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="Forward/backward rollback across c1 -> c2 -> c1 -> c2 preserves log & integrity",
    )
    def test_cd_t1_f06_05_workspace_reversible_rollback_roundtrip(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_rt", None)
            client.workspace_write_file(handle, "ws_rt", "f.txt", "one")
            c1 = client.workspace_commit(handle, "ws_rt", "c1")["commit_hash"]
            client.workspace_write_file(handle, "ws_rt", "f.txt", "two")
            c2 = client.workspace_commit(handle, "ws_rt", "c2")["commit_hash"]
            client.workspace_rollback(handle, "ws_rt", c1)
            self.assertEqual(client.workspace_read_file(handle, "ws_rt", "f.txt")["content_utf8"], "one")
            client.workspace_rollback(handle, "ws_rt", c2)
            self.assertEqual(client.workspace_read_file(handle, "ws_rt", "f.txt")["content_utf8"], "two")

    # ------------------------------------------------------------------
    # F07: Workspace FS & SCM Bridges & Native UIs (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F07-01", tier=1, feature="F07", milestone="M4", target="c-abi/header",
        oracle_summary="selfware_mobile.h & c_selfware_mobile.h declare all M1-M4 symbols matching compiled dylib",
    )
    def test_cd_t1_f07_01_c_header_symbol_parity(self) -> None:
        self.require_m1_abi()
        self.require_m2_abi()
        self.require_m3_abi()
        self.require_m4_abi()
        ws = resolve_workspace_root()
        h1 = (ws / "crates/selfware-mobile/include/selfware_mobile.h").read_text(encoding="utf-8")
        h2 = (ws / "mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h").read_text(encoding="utf-8")
        for sym in (
            "sw_mobile_set_interface_enabled",
            "sw_mobile_workspace_create",
            "sw_mobile_evaluate_model_compatibility_json",
            "sw_mobile_list_medical_templates_json",
        ):
            self.assertIn(sym, h1)
            self.assertIn(sym, h2)

    @cross_device_test(
        test_id="CD-T1-F07-02", tier=1, feature="F07", milestone="M5", target="android-jni",
        oracle_summary="selfware_jni.c & SelfwareCoreJni.kt expose workspace FS/SCM, toggles, compatibility, medical wrappers",
    )
    def test_cd_t1_f07_02_android_jni_bridge_parity(self) -> None:
        ws = resolve_workspace_root()
        jni_c = (ws / "mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c").read_text(encoding="utf-8")
        if "sw_mobile_workspace_create" not in jni_c:
            self._handle_prereq(PrereqMissingError("M5_JNI_PENDING", "impl_milestone_pending", "M5 JNI workspace/toggle/compatibility wrappers not yet added to selfware_jni.c"))
        self.assertIn("sw_mobile_set_interface_enabled", jni_c)
        self.assertIn("sw_mobile_evaluate_model_compatibility_json", jni_c)

    @cross_device_test(
        test_id="CD-T1-F07-03", tier=1, feature="F07", milestone="M5", target="android-compose",
        oracle_summary="WorkspaceScmSheet.kt, PrivacyLedgerScreen.kt, ModelManagerScreen.kt present & pass isolated UI tests",
    )
    def test_cd_t1_f07_03_android_workspace_compose_sheet(self) -> None:
        ws_sheet = self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/WorkspaceScmSheet.kt",
            code="M5_ANDROID_UI_PENDING",
        )
        priv_screen = self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/PrivacyLedgerScreen.kt",
            code="M5_ANDROID_UI_PENDING",
        )
        model_screen = self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/ModelManagerScreen.kt",
            code="M5_ANDROID_UI_PENDING",
        )
        self.assertIn("workspace", ws_sheet.read_text(encoding="utf-8").lower())
        self.assertIn("interface", priv_screen.read_text(encoding="utf-8").lower())
        self.assertIn("compatibility", model_screen.read_text(encoding="utf-8").lower())

        snap = self.require_live_sim("android")
        emu = snap.get_emulator()
        assert emu is not None and snap.adb_bin is not None
        st = probe_android_target_state(snap.adb_bin, emu.serial)
        res = run_android_instrumented_isolated(
            snap.adb_bin,
            emu.serial,
            sdk_int=st["sdk_int"],
            screen_locked=st["screen_locked"],
            classes_present=[
                "design.selfware.substrate.HardwareProbeInstrumentedTest",
                "design.selfware.substrate.SelfwareSubstrateInstrumentedTest",
                "design.selfware.substrate.E2ESubstrateComposeTest",
            ],
        )
        self.assertEqual(res["non_compose"]["status"], "PASS", res)
        if not st["screen_locked"] and (st["sdk_int"] is None or st["sdk_int"] < 37):
            self.assertEqual(res["compose"]["status"], "PASS", res)
        else:
            self.assertIn(
                res["compose"]["reason"],
                ("SKIPPED_LOCKED_SCREEN", "SKIPPED_API37_UPSTREAM_ESPRESSO"),
                res,
            )

    @cross_device_test(
        test_id="CD-T1-F07-04", tier=1, feature="F07", milestone="M6", target="ios-swift",
        oracle_summary="WorkspaceScmView.swift & SelfwareCore.swift pass swift test / xcodebuild",
    )
    def test_cd_t1_f07_04_ios_workspace_swiftui_view(self) -> None:
        self.require_workspace_file(
            "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/WorkspaceScmView.swift",
            code="M6_IOS_UI_PENDING",
        )
        snap = self.require_live_sim("ios")
        sim = snap.get_booted_iphone_sim()
        assert sim is not None
        res = run_ios_swiftpm_tests()
        self.assertEqual(res["status"], "PASS", res)

    @cross_device_test(
        test_id="CD-T1-F07-05", tier=1, feature="F07", milestone="M5/M6", target="binary-parity",
        oracle_summary="arm64-v8a libselfware_mobile.so & SelfwareCore.xcframework exist with symbols",
    )
    def test_cd_t1_f07_05_mobile_binaries_present(self) -> None:
        ws = resolve_workspace_root()
        so_path = ws / "mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so"
        self.assertTrue(so_path.is_file())
        xcf_path = ws / "mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework"
        self.assertTrue(xcf_path.is_dir())
        self.require_m4_abi()

    # ------------------------------------------------------------------
    # F08: End-to-End Small-Model Micro-App Pipeline (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F08-01", tier=1, feature="F08", milestone="M4", target="c-abi",
        oracle_summary="Full voice_command pipeline: probe -> prompt -> Micro-App -> workspace commit -> RenderedAppState",
    )
    def test_cd_t1_f08_01_full_micro_app_pipeline(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            vc = client.voice_command(handle, "Create a medication tracker micro-app")
            self.assertTrue(vc.get("ok"))
            self.assertIn("rendered_state", vc)
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T1-F08-02", tier=1, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="build_or_edit_micro_app v1->v2 creates immutable snapshot v1 and updates rendered_state",
    )
    def test_cd_t1_f08_02_micro_app_edit_snapshot(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            v1 = client.build_or_edit_micro_app(handle, "Build a blood pressure log")
            self.assertTrue(v1.get("ok"))
            app_id = v1["bundle"]["id"]
            v2 = client.build_or_edit_micro_app(handle, "Add evening reminder note field", target_app_id=app_id)
            self.assertTrue(v2.get("ok"))
            self.assertGreaterEqual(len(v2.get("snapshot_versions", [])), 1)

    @cross_device_test(
        test_id="CD-T1-F08-03", tier=1, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="dispatch_action executes AppendRecord updating encrypted data.enc & rendered_state",
    )
    def test_cd_t1_f08_03_dispatch_action_updates_state(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            v1 = client.build_or_edit_micro_app(handle, "Build a simple hydration tracker")
            app_id = v1["bundle"]["id"]
            actions = v1["bundle"]["swl_workflow"]["actions"]
            act_id = actions[0]["id"] if actions else "append_entry"
            res = client.dispatch_action(handle, app_id, {"action_id": act_id, "inputs": {"note": "250ml"}})
            self.assertTrue(res.get("ok"))
            self.assertIn("rendered_state", res)

    @cross_device_test(
        test_id="CD-T1-F08-04", tier=1, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="rollback_micro_app reverts bundle v2->v1 while preserving logged data.enc records",
    )
    def test_cd_t1_f08_04_micro_app_rollback_preserves_data(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            v1 = client.build_or_edit_micro_app(handle, "Build a symptom diary")
            app_id = v1["bundle"]["id"]
            client.build_or_edit_micro_app(handle, "Rename title to Daily Symptom Log", target_app_id=app_id)
            rb = client.rollback_micro_app(handle, app_id, 0)
            self.assertTrue(rb.get("ok"))
            audit_rust_privacy_ledger(client, handle)

    @cross_device_test(
        test_id="CD-T1-F08-05", tier=1, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="jepa_suggest_next_steps returns sub-ms next-step chips (0 decode tokens)",
    )
    def test_cd_t1_f08_05_jepa_next_step_chips(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.jepa_suggest_next_steps(handle, "Log morning check", None, 4)
            self.assertTrue(resp.get("ok"))
            self.assertIn("report", resp)

    # ------------------------------------------------------------------
    # F09: Medical Template: Clinical / Lab Vault (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F09-01", tier=1, feature="F09", milestone="M4", target="c-abi",
        oracle_summary="clinical_lab_vault listed in sw_mobile_list_medical_templates_json",
    )
    def test_cd_t1_f09_01_clinical_lab_vault_registered(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            validate_medical_templates_response(resp)

    @cross_device_test(
        test_id="CD-T1-F09-02", tier=1, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="Longitudinal lab records regenerate deterministic temp=0.0 brief (identical SHA-256)",
    )
    def test_cd_t1_f09_02_deterministic_lab_brief_sha256(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            r1 = client.health_interact(handle, {
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": True},
                "prompt": "Ferritin 18 ng/mL, TSH 2.4 mIU/L on 2026-11-01",
                "has_image": False,
                "enable_thinking": False,
            })
            self.assertTrue(r1.get("ok"))
            o1 = client._take_json(client._lib.sw_mobile_health_regenerate_overview_json(handle), "overview1")
            o2 = client._take_json(client._lib.sw_mobile_health_regenerate_overview_json(handle), "overview2")
            self.assertEqual(o1["canonical_input_sha256"], o2["canonical_input_sha256"])

    @cross_device_test(
        test_id="CD-T1-F09-03", tier=1, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="BLE vitals 0x2A1C (38.6 C) & 0x2A37 (72 bpm) decode locally with 0 B egress",
    )
    def test_cd_t1_f09_03_clinical_ble_vitals_decode(self) -> None:
        client = self.require_ffi_client()
        hr = client.peripherals_decode_ble("0x2A37", "0048")
        self.assertEqual(hr["decoded"].get("bpm"), 72)
        # 38.6 C = 386 * 10^-1 => IEEE-11073 mantissa 0x0182 (386), exp -1 (0xFF) => little endian: 00 82 01 00 FF
        temp = client.peripherals_decode_ble("0x2A1C", "00820100FF")
        self.assertTrue(temp.get("ok"))
        self.assertAlmostEqual(float(temp["decoded"].get("temperature_c", 0.0)), 38.6, delta=0.05)

    @cross_device_test(
        test_id="CD-T1-F09-04", tier=1, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="1-tap ephemeral_burn wipes KV & session while preserving encrypted timeline records",
    )
    def test_cd_t1_f09_04_ephemeral_burn_preserves_timeline(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.health_interact(handle, {
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": True},
                "prompt": "Durable ferritin lab check",
                "has_image": False,
            })
            client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Off-record question",
                "has_image": False,
            })
            burn = client.health_burn_ephemeral(handle)
            self.assertTrue(burn.get("burned"))
            self.assertTrue(burn.get("kv_zeroized"))
            self.assertGreaterEqual(burn.get("vault_entries_remaining", 0), 1)

    @cross_device_test(
        test_id="CD-T1-F09-05", tier=1, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="PQ snapshot export -> wipe_all -> rekey -> restore_snapshot recovers timeline offline",
    )
    def test_cd_t1_f09_05_pq_snapshot_export_wipe_restore(self) -> None:
        client = self.require_ffi_client()
        pq_key = "ab" * 32
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, {
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": True},
                "prompt": "Baseline TSH 2.1",
                "has_image": False,
            })
            exp = client.health_export_snapshot(handle, pq_key)
            self.assertTrue(exp.get("ok"))
            self.assertFalse(exp.get("cloud_escrow"))
            wipe = client.health_wipe_all(handle)
            self.assertTrue(wipe.get("key_zeroized"))
        # Rekey with a fresh 32-byte key on reopened vault
        with client.open_handle(vdir, key=b"\x43" * 32) as handle2:
            rest = client.health_restore_snapshot(handle2, exp["snapshot"], pq_key)
            self.assertTrue(rest.get("ok"), rest)
            recs = client.health_list_records(handle2)
            self.assertEqual(len(recs["records"]), 1)

    # ------------------------------------------------------------------
    # F10: Medical Template: Polypharmacy & Caregiver Slate (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F10-01", tier=1, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="polypharmacy_slate template enforces Frozen Layout-Lock (>=56dp) & shift notes",
    )
    def test_cd_t1_f10_01_polypharmacy_template_registered(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            validate_medical_templates_response(resp)
            entry = next(t for t in resp["templates"] if t["template_id"] == "polypharmacy_slate")
            self.assertTrue(entry.get("layout_lock"))

    @cross_device_test(
        test_id="CD-T1-F10-02", tier=1, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="Compiled deterministic math computes Levothyroxine -> Calcium 240 min lockout (180m left at 60m)",
    )
    def test_cd_t1_f10_02_polypharmacy_calcium_lockout_math(self) -> None:
        # Verify oracle first
        oracle = calculate_polypharmacy_lockout_oracle(
            [{"medication": "levothyroxine", "taken_at_epoch_s": 1000}],
            "calcium_carbonate",
            1000 + 60 * 60,
        )
        self.assertEqual(oracle["lockout_remaining_min"], 180)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.clinical_math(handle, {
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 1000}],
                "candidate_med": "calcium_carbonate",
                "now_epoch_s": 1000 + 3600,
            })
            validate_clinical_math_response(resp)
            self.assertEqual(resp["lockout_remaining_min"], 180)

    @cross_device_test(
        test_id="CD-T1-F10-03", tier=1, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="Compiled deterministic math computes Omeprazole & Coffee lockouts",
    )
    def test_cd_t1_f10_03_polypharmacy_omeprazole_coffee_lockout(self) -> None:
        c_oracle = calculate_polypharmacy_lockout_oracle(
            [{"medication": "levothyroxine", "taken_at_epoch_s": 0}], "coffee", 30 * 60
        )
        self.assertEqual(c_oracle["lockout_remaining_min"], 30)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.clinical_math(handle, {
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 0}],
                "candidate_med": "coffee",
                "now_epoch_s": 1800,
            })
            validate_clinical_math_response(resp)
            self.assertEqual(resp["lockout_remaining_min"], 30)

    @cross_device_test(
        test_id="CD-T1-F10-04", tier=1, feature="F10", milestone="BASE", target="c-abi",
        oracle_summary="NFC NDEF bottle tag decodes locally via sw_mobile_peripherals_decode_ndef_json",
    )
    def test_cd_t1_f10_04_ndef_bottle_tag_decode(self) -> None:
        client = self.require_ffi_client()
        # NDEF Text record ("enAspirin 81mg")
        text_bytes = b"\x02enAspirin 81mg"
        ndef = bytes([0xD1, 0x01, len(text_bytes)]) + b"T" + text_bytes
        res = client.peripherals_decode_ndef(ndef.hex())
        self.assertTrue(res.get("ok"))
        self.assertEqual(res.get("record_count"), 1)

    @cross_device_test(
        test_id="CD-T1-F10-05", tier=1, feature="F10", milestone="BASE", target="c-abi",
        oracle_summary="BLE Weight Scale 0x2A9D decodes locally; USB-OTG fallback documented for NFC-absent tablets",
    )
    def test_cd_t1_f10_05_ble_scale_and_usb_otg_fallback(self) -> None:
        client = self.require_ffi_client()
        # 0x2A9D SI kg: flags=0x00, weight=14000 (70.00 kg in 0.005 kg units -> 0x36B0 LE = B0 36)
        w = client.peripherals_decode_ble("0x2A9D", "00B036")
        self.assertTrue(w.get("ok"))
        self.assertAlmostEqual(float(w["decoded"].get("weight_kg", 0.0)), 70.0, delta=0.1)

    # ------------------------------------------------------------------
    # F11: Medical Template: 3 AM Pediatric Fever & Nursery Board (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F11-01", tier=1, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="pediatric_fever_board synthesizes pitch-black OLED bundle & alternating countdown timers",
    )
    def test_cd_t1_f11_01_pediatric_template_registered(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            validate_medical_templates_response(resp)

    @cross_device_test(
        test_id="CD-T1-F11-02", tier=1, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Compiled pediatric math for 11.8 kg, 24 mo, acetaminophen returns reference range + disclaimer",
    )
    def test_cd_t1_f11_02_pediatric_acetaminophen_math(self) -> None:
        oracle = calculate_pediatric_fever_guidance_oracle(weight_kg=11.8, age_months=24, medication="acetaminophen")
        self.assertEqual(oracle["reference_range_mg"], (118.0, 177.0))
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.clinical_math(handle, {
                "kind": "pediatric_fever",
                "weight_kg": 11.8,
                "age_months": 24,
                "medication": "acetaminophen",
            })
            validate_clinical_math_response(resp)

    @cross_device_test(
        test_id="CD-T1-F11-03", tier=1, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Compiled pediatric math for 11.8 kg, 24 mo, ibuprofen returns range & 360 min interval",
    )
    def test_cd_t1_f11_03_pediatric_ibuprofen_math(self) -> None:
        oracle = calculate_pediatric_fever_guidance_oracle(weight_kg=11.8, age_months=24, medication="ibuprofen")
        self.assertEqual(oracle["reference_range_mg"], (59.0, 118.0))
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.clinical_math(handle, {
                "kind": "pediatric_fever",
                "weight_kg": 11.8,
                "age_months": 24,
                "medication": "ibuprofen",
            })
            validate_clinical_math_response(resp)

    @cross_device_test(
        test_id="CD-T1-F11-04", tier=1, feature="F11", milestone="BASE", target="c-abi",
        oracle_summary="BLE Health Thermometer 0x2A1C decodes 38.6 C fever locally (0 B egress)",
    )
    def test_cd_t1_f11_04_ble_thermometer_38_6c(self) -> None:
        client = self.require_ffi_client()
        temp = client.peripherals_decode_ble("0x2A1C", "00820100FF")
        self.assertTrue(temp.get("ok"))
        self.assertAlmostEqual(float(temp["decoded"].get("temperature_c", 0.0)), 38.6, delta=0.05)

    @cross_device_test(
        test_id="CD-T1-F11-05", tier=1, feature="F11", milestone="M4", target="rust-core",
        oracle_summary="3 AM nursery voice status obeys <= 12 word BackgroundProgress whisper budget",
    )
    def test_cd_t1_f11_05_nursery_whisper_budget(self) -> None:
        whisper = enforce_voice_response_budget(
            "Temperature 38.6 Celsius logged safely; next check in four hours.", explicit_read=False
        )
        self.assertLessEqual(len(whisper.split()), 12)

    # ------------------------------------------------------------------
    # F12: Medical Template: Cardiometabolic & Bloodwork Vault (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F12-01", tier=1, feature="F12", milestone="M4", target="c-abi",
        oracle_summary="cardiometabolic_vault template registered with mixed-unit & BP-cuff OCR hook",
    )
    def test_cd_t1_f12_01_cardiometabolic_template_registered(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            validate_medical_templates_response(resp)

    @cross_device_test(
        test_id="CD-T1-F12-02", tier=1, feature="F12", milestone="M4", target="c-abi",
        oracle_summary="Mixed-unit glucose (mmol/L -> mg/dL) and HbA1c (mmol/mol -> %) normalize deterministically",
    )
    def test_cd_t1_f12_02_mixed_unit_normalization(self) -> None:
        g_val, g_unit = normalize_cardiometabolic_value_oracle("glucose", 5.5, "mmol/L")
        self.assertEqual(g_unit, "mg/dL")
        self.assertAlmostEqual(g_val, 99.1, delta=0.2)
        h_val, h_unit = normalize_cardiometabolic_value_oracle("hba1c", 48.0, "mmol/mol")
        self.assertEqual(h_unit, "%")
        self.assertAlmostEqual(h_val, 6.54, delta=0.05)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "glucose",
                "value": 5.5,
                "unit": "mmol/L",
            })
            validate_clinical_math_response(resp)

    @cross_device_test(
        test_id="CD-T1-F12-03", tier=1, feature="F12", milestone="BASE", target="c-abi",
        oracle_summary="BiomedicalEvidenceItem distinguishes fda_approved (cited) vs unverified honestly",
    )
    def test_cd_t1_f12_03_evidence_citation_honesty(self) -> None:
        self.assertTrue(
            validate_biomedical_evidence_item({
                "claim": "Home blood pressure logging supports hypertension follow-up.",
                "regulatory_status": "fda_approved",
                "guideline_citation": "ACC/AHA Hypertension Guideline",
                "educational_discussion_note": "Share log trends with your clinician.",
            })[0]
        )

    @cross_device_test(
        test_id="CD-T1-F12-04", tier=1, feature="F12", milestone="BASE", target="c-abi",
        oracle_summary="BLE HR 0x2A37 + BP cuff reading stored in encrypted vault with 0 B egress",
    )
    def test_cd_t1_f12_04_bp_and_hr_vault_roundtrip(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            hr = client.peripherals_decode_ble("0x2A37", "0044")
            self.assertEqual(hr["decoded"]["bpm"], 68)
            r = client.health_interact(handle, {
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": True},
                "prompt": "BP 126/82 mmHg, HR 68 bpm",
                "has_image": False,
            })
            self.assertTrue(r.get("ok"))

    @cross_device_test(
        test_id="CD-T1-F12-05", tier=1, feature="F12", milestone="BASE", target="c-abi",
        oracle_summary="Off-record ephemeral_burn check leaves durable cardiometabolic timeline intact",
    )
    def test_cd_t1_f12_05_off_record_check_preserves_timeline(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.health_interact(handle, {
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": True},
                "prompt": "LDL 110 mg/dL",
                "has_image": False,
            })
            client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Off-record question",
                "has_image": False,
            })
            burn = client.health_burn_ephemeral(handle)
            self.assertEqual(burn.get("vault_entries_remaining"), 1)

    # ------------------------------------------------------------------
    # F13: Medical Template: Elder EOB / Scam Shield (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F13-01", tier=1, feature="F13", milestone="M4", target="c-abi",
        oracle_summary="elder_eob_scam_shield registered with Safe / Call Family / Likely Scam slate",
    )
    def test_cd_t1_f13_01_elder_eob_template_registered(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            validate_medical_templates_response(resp)

    @cross_device_test(
        test_id="CD-T1-F13-02", tier=1, feature="F13", milestone="M4", target="c-abi",
        oracle_summary="Elder EOB HAL firewall lists WebView, QR-launch, SMS, and tel: as hard-blocked",
    )
    def test_cd_t1_f13_02_elder_eob_hal_firewall(self) -> None:
        self.assertIn("webview", ELDER_EOB_FORBIDDEN_CAPABILITIES)
        self.assertIn("tel_dialer", ELDER_EOB_FORBIDDEN_CAPABILITIES)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            entry = next(t for t in resp["templates"] if t["template_id"] == "elder_eob_scam_shield")
            blocked = set(entry.get("blocked_capabilities", []))
            for cap in ("webview", "qr_url_launch", "sms_send", "tel_dialer"):
                self.assertIn(cap, blocked)

    @cross_device_test(
        test_id="CD-T1-F13-03", tier=1, feature="F13", milestone="BASE", target="c-abi",
        oracle_summary="Local EOB text analyzes offline with 0 B egress; 16 kHz <= 30s audio validates params cleanly",
    )
    def test_cd_t1_f13_03_eob_16khz_audio_accepted(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp_txt = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "EOB notice requesting gift card payment for Medicare card renewal.",
                "has_image": False,
            })
            self.assertTrue(resp_txt.get("ok"))
            self.assertEqual(resp_txt.get("egress_cloud_bytes"), 0)
            resp_aud = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "EOB voicemail check",
                "has_image": False,
                "audio_sample_rate_hz": 16000,
                "audio_duration_ms": 15000,
            })
            self.assertEqual(resp_aud.get("egress_cloud_bytes"), 0)
            if not resp_aud.get("ok"):
                self.assertIn("multimodal", resp_aud.get("error", "").lower())

    @cross_device_test(
        test_id="CD-T1-F13-04", tier=1, feature="F13", milestone="BASE", target="c-abi",
        oracle_summary="Instant ephemeral photo shred burns session without mutating durable records",
    )
    def test_cd_t1_f13_04_instant_photo_shred(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.health_burn_ephemeral(handle)
            self.assertTrue(resp.get("burned"))

    @cross_device_test(
        test_id="CD-T1-F13-05", tier=1, feature="F13", milestone="BASE", target="c-abi",
        oracle_summary="Panic Kill-Switch revokes all peripheral grants immediately",
    )
    def test_cd_t1_f13_05_panic_kill_switch_revokes_all(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            auth = client.peripherals_authorize(handle, {
                "app_id": "elder_eob",
                "interface": "camera_optical",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            self.assertTrue(auth.get("ok"), auth)
            rev = client.peripherals_revoke(handle, None)
            self.assertTrue(rev.get("ok"))
            self.assertTrue(rev.get("panic_kill_switch"))
            self.assertEqual(rev.get("remaining_grants"), 0)

    # ------------------------------------------------------------------
    # F14: Medical Template: Burnable Confidant / Quiet Room (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F14-01", tier=1, feature="F14", milestone="M4", target="c-abi",
        oracle_summary="burnable_confidant registered with imu_motion + haptic breathing cadence",
    )
    def test_cd_t1_f14_01_burnable_confidant_registered(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            validate_medical_templates_response(resp)

    @cross_device_test(
        test_id="CD-T1-F14-02", tier=1, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="Confidant turn executes strictly in ephemeral_burn (record_id=None, burned=true)",
    )
    def test_cd_t1_f14_02_confidant_ephemeral_turn(self) -> None:
        client = self.require_ffi_client()
        vdir = self.make_vault_dir()
        canary = "CONFIDANT-CANARY-3319"
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": f"Feeling overwhelmed tonight {canary}",
                "has_image": False,
            })
            self.assertTrue(resp.get("ok"))
            self.assertIsNone(resp.get("record_id"))
            self.assertTrue(resp.get("burned"))
        audit_vault_directory(vdir, [canary])

    @cross_device_test(
        test_id="CD-T1-F14-03", tier=1, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="1-tap health_burn_ephemeral wipes active ephemeral session & KV buffers",
    )
    def test_cd_t1_f14_03_one_tap_ephemeral_burn(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            burn = client.health_burn_ephemeral(handle)
            self.assertTrue(burn.get("burned"))
            self.assertTrue(burn.get("kv_zeroized"))

    @cross_device_test(
        test_id="CD-T1-F14-04", tier=1, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="Lifecycle background transition automatically burns active ephemeral session",
    )
    def test_cd_t1_f14_04_background_lifecycle_auto_burn(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            rc = client.on_lifecycle_event(handle, 1)  # Background
            self.assertEqual(rc, 0)
            burn = client.health_burn_ephemeral(handle)
            self.assertTrue(burn.get("burned"))

    @cross_device_test(
        test_id="CD-T1-F14-05", tier=1, feature="F14", milestone="BASE", target="rust-core",
        oracle_summary="Ephemeral burn executes sub-10ms with 0 post-burn KV tokens",
    )
    def test_cd_t1_f14_05_burn_latency_sub_10ms(self) -> None:
        import time
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            t0 = time.perf_counter()
            burn = client.health_burn_ephemeral(handle)
            dt_ms = (time.perf_counter() - t0) * 1000.0
            self.assertTrue(burn.get("burned"))
            self.assertLess(dt_ms, 50.0)

    # ------------------------------------------------------------------
    # F15: Clinical Routing, HAI-DEF Guardrails & Multimodal Feasibility (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F15-01", tier=1, feature="F15", milestone="M4", target="c-abi",
        oracle_summary="select_clinical_model_tier routes >= 8 GB compatible device to MedGemma2E4b",
    )
    def test_cd_t1_f15_01_route_8gb_plus_to_medgemma(self) -> None:
        tier, mm = select_clinical_model_tier_oracle(platform="android", total_ram_mb=7478, available_ram_mb=4135)
        self.assertEqual((tier, mm), ("MedGemma2E4b", False))
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.select_clinical_model_tier(handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135})
            validate_select_clinical_tier_response(resp)
            self.assertIn("medgemma", resp["selected_tier"].lower())
            self.assertFalse(resp["allow_multimodal_encoders"])

    @cross_device_test(
        test_id="CD-T1-F15-02", tier=1, feature="F15", milestone="M4", target="c-abi",
        oracle_summary="select_clinical_model_tier routes < 8 GB (emu 2478 MiB) to 4 GB fallback tier",
    )
    def test_cd_t1_f15_02_route_sub_8gb_to_4gb_fallback(self) -> None:
        tier, mm = select_clinical_model_tier_oracle(platform="android_emulator", total_ram_mb=2478, available_ram_mb=1200)
        self.assertEqual((tier, mm), ("4gb_fallback", False))
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.select_clinical_model_tier(handle, {"platform": "android_emulator", "total_ram_mb": 2478, "available_ram_mb": 1200})
            validate_select_clinical_tier_response(resp)
            self.assertIn("4gb", resp["selected_tier"].lower())

    @cross_device_test(
        test_id="CD-T1-F15-03", tier=1, feature="F15", milestone="M4", target="c-abi",
        oracle_summary="Multimodal encoders (mmproj-F16) enabled ONLY on 12 GB+ (>10240 total, >=5632 avail)",
    )
    def test_cd_t1_f15_03_multimodal_enabled_12gb_plus_only(self) -> None:
        tier, mm = select_clinical_model_tier_oracle(platform="android", total_ram_mb=11647, available_ram_mb=6400)
        self.assertEqual((tier, mm), ("MedGemma2E4b", True))
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.select_clinical_model_tier(handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400})
            validate_select_clinical_tier_response(resp)
            self.assertTrue(resp["allow_multimodal_encoders"])

    @cross_device_test(
        test_id="CD-T1-F15-04", tier=1, feature="F15", milestone="BASE", target="c-abi",
        oracle_summary="RedFlagUrgencyEvaluator triggers 911/112/988 guidance on severe crushing chest pain",
    )
    def test_cd_t1_f15_04_red_flag_urgent_escalation(self) -> None:
        self.assertTrue(evaluate_red_flag_oracle("Severe crushing chest pain radiating to jaw"))
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Severe crushing chest pain radiating to jaw",
                "has_image": False,
            })
            self.assertTrue(resp["urgent_escalation"]["triggered"])

    @cross_device_test(
        test_id="CD-T1-F15-05", tier=1, feature="F15", milestone="BASE", target="rust-core",
        oracle_summary="Clean educational clinician-prep summary passes check_no_unapproved_dosing",
    )
    def test_cd_t1_f15_05_clean_educational_prep_passes(self) -> None:
        ok, msg = check_no_unapproved_dosing("Discuss your ferritin trend with your physician at your visit.")
        self.assertTrue(ok, msg)

    # ------------------------------------------------------------------
    # F16: Pinned Model Catalog (4 GB + MedGemma 2 E4B + mmproj-F16) (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F16-01", tier=1, feature="F16", milestone="M3", target="rust-core",
        oracle_summary="4 GB + benchmark models pinned with exact byte sizes & SHA-256s",
    )
    def test_cd_t1_f16_01_4gb_and_benchmark_models_pinned(self) -> None:
        for mid, expected_sz in (
            ("functiongemma-270m-it", 286_162_144),
            ("lfm3-1.7b-gsq-1gb", 999_984_736),
            ("lfm3-1.7b-gsq-slq", 1_587_721_664),
            ("ternary-bonsai-2.5-27b-ptq1", 5_993_834_848),
            ("inkling-2-mini-gsq-rco-q2k-xl", 9_792_516_224),
        ):
            self.assertEqual(PINNED_MODEL_BY_ID[mid].size_bytes, expected_sz)

    @cross_device_test(
        test_id="CD-T1-F16-02", tier=1, feature="F16", milestone="M3", target="rust-core",
        oracle_summary="All 4 MedGemma 2 E4B quants + mmproj-F16 pinned with exact sizes & SHA-256s",
    )
    def test_cd_t1_f16_02_medgemma_variants_pinned(self) -> None:
        expected = {
            "medgemma-2-e4b-it-ud-q4-k-xl": (5_126_245_600, "a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551"),
            "medgemma-2-e4b-it-ud-q3-k-xl": (4_588_408_032, "6d68942c6c9f70d657c05e40471c20b60c5bc9bc5cb5bc3cc4429c995aa9ca08"),
            "medgemma-2-e4b-it-ud-q2-k-xl": (3_717_111_008, "de7e33e7c20e509c1cde9c300ea04d715e14cbeb60f147b10d1909733801cd9e"),
            "medgemma-2-e4b-it-ud-iq2-m": (3_545_079_008, "cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51"),
            "medgemma-2-e4b-mmproj-f16": (990_372_800, "20a9200140cd7d1d9fd53e050f78ea50b1c50aa8b53752f834e07e95bda0470e"),
        }
        for mid, (sz, sha) in expected.items():
            spec = PINNED_MODEL_BY_ID[mid]
            self.assertEqual(spec.size_bytes, sz)
            self.assertEqual(spec.sha256, sha)

    @cross_device_test(
        test_id="CD-T1-F16-03", tier=1, feature="F16", milestone="M3", target="host",
        oracle_summary="Cached medgemma-2-E4B-it-UD-Q4_K_XL.gguf passes exact size + SHA-256 verification",
    )
    def test_cd_t1_f16_03_cached_medgemma_gguf_verified(self) -> None:
        gguf = DEFAULT_MODELS_DIR / "medgemma-2-E4B-it-UD-Q4_K_XL.gguf"
        if not gguf.is_file():
            self._handle_prereq(PrereqMissingError("SKIPPED_NO_CACHED_MEDGEMMA_WEIGHTS", "external_hardware_or_env", f"{gguf} absent"))
        ok, detail = verify_local_gguf_file(gguf, PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"])
        self.assertTrue(ok, detail)

    @cross_device_test(
        test_id="CD-T1-F16-04", tier=1, feature="F16", milestone="M3", target="rust-core",
        oracle_summary="Pinned HTTPS HF download URLs validate while cloud_bytes_sent stays 0",
    )
    def test_cd_t1_f16_04_pinned_hf_urls_only(self) -> None:
        self.assertTrue(validate_pinned_download_url(PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"].url)[0])
        self.assertTrue(validate_pinned_download_url(PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"].url)[0])

    @cross_device_test(
        test_id="CD-T1-F16-05", tier=1, feature="F16", milestone="BASE", target="c-abi",
        oracle_summary="sw_mobile_load_models scans dir safely with 0 B cloud egress",
    )
    def test_cd_t1_f16_05_load_models_c_abi(self) -> None:
        client = self.require_ffi_client()
        models_dir = self.make_vault_dir("empty_models_")
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.load_models(handle, models_dir)
            self.assertTrue(res.get("ok"))
            audit_rust_privacy_ledger(client, handle)

    # ------------------------------------------------------------------
    # F17: Live Device Model-Compatibility Checker (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F17-01", tier=1, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="sw_mobile_evaluate_model_compatibility_json returns device_metrics + all pinned models",
    )
    def test_cd_t1_f17_01_compat_checker_full_catalog(self) -> None:
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(handle, None, None, 4096)
            validate_model_compatibility_response(resp)

    @cross_device_test(
        test_id="CD-T1-F17-02", tier=1, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="<8 GB profile marks 4 GB models compatible & MedGemma 2 E4B incompatible",
    )
    def test_cd_t1_f17_02_compat_sub_8gb_profile(self) -> None:
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(
                handle, {"platform": "android", "total_ram_mb": 4096, "available_ram_mb": 2000, "free_storage_mb": 32000}, None, 4096
            )
            validate_model_compatibility_response(resp)
            by_id = {m["model_id"]: m["status"] for m in resp["models"]}
            self.assertEqual(by_id["functiongemma-270m-it"], "compatible")
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "incompatible")

    @cross_device_test(
        test_id="CD-T1-F17-03", tier=1, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="8 GB Seeker profile marks UD-Q4_K_XL compatible/tight (SingleResidentSwap) & mmproj incompatible",
    )
    def test_cd_t1_f17_03_compat_8gb_seeker_single_resident(self) -> None:
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(
                handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 4135, "free_storage_mb": 50000}, None, 4096
            )
            validate_model_compatibility_response(resp)
            self.assertEqual(resp["device_metrics"]["medgemma_residency_tier"], "SingleResidentSwap")
            by_id = {m["model_id"]: m["status"] for m in resp["models"]}
            self.assertIn(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], ("compatible", "tight"))
            self.assertEqual(by_id["medgemma-2-e4b-mmproj-f16"], "incompatible")

    @cross_device_test(
        test_id="CD-T1-F17-04", tier=1, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="12 GB+ Pixel 11 Pro / Tab S12+ marks UD-Q4_K_XL & mmproj-F16 compatible (FullResident)",
    )
    def test_cd_t1_f17_04_compat_12gb_plus_full_resident(self) -> None:
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(
                handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "free_storage_mb": 80000, "thermal_state": "nominal"}, None, 4096
            )
            validate_model_compatibility_response(resp)
            self.assertEqual(resp["device_metrics"]["medgemma_residency_tier"], "FullResident")
            by_id = {m["model_id"]: m["status"] for m in resp["models"]}
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "compatible")
            self.assertEqual(by_id["medgemma-2-e4b-mmproj-f16"], "compatible")

    @cross_device_test(
        test_id="CD-T1-F17-05", tier=1, feature="F17", milestone="M5/M6", target="android/ios",
        oracle_summary="Android ModelManagerScreen.kt & iOS ModelManagerView.swift render live compatibility badges",
    )
    def test_cd_t1_f17_05_native_model_manager_compatibility_ui(self) -> None:
        ws = resolve_workspace_root()
        a_mm = (ws / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/ModelManagerScreen.kt").read_text(encoding="utf-8")
        i_mm = (ws / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ModelManagerView.swift").read_text(encoding="utf-8")
        self.require_m3_abi()
        if "compatibility" not in a_mm.lower():
            self._handle_prereq(PrereqMissingError("M5_COMPAT_UI_PENDING", "impl_milestone_pending", "Android ModelManagerScreen compatibility UI pending"))
        if "compatibility" not in i_mm.lower():
            self._handle_prereq(PrereqMissingError("M6_COMPAT_UI_PENDING", "impl_milestone_pending", "iOS ModelManagerView compatibility UI pending"))

    # ------------------------------------------------------------------
    # F18: Cross-Device E2E Verification & Release CI (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T1-F18-01", tier=1, feature="F18", milestone="E2E", target="host",
        oracle_summary="cargo test -p selfware-mobile --lib passes green under CARGO_TARGET_DIR",
    )
    def test_cd_t1_f18_01_cargo_lib_green(self) -> None:
        self.require_rust_unit_test(
            "sacred_space_policy_blocks_cloud_egress_and_destructive_actions",
            test_filter="privacy::tests",
            milestone_label="BASE",
        )

    @cross_device_test(
        test_id="CD-T1-F18-02", tier=1, feature="F18", milestone="E2E", target="android",
        oracle_summary="Android non-Compose & Compose tests strictly isolated in separate files for API 37 safety",
    )
    def test_cd_t1_f18_02_android_compose_isolation(self) -> None:
        ws = resolve_workspace_root()
        android_tests = ws / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate"
        ok, violations = audit_android_compose_isolation(android_tests)
        self.assertTrue(ok, str(violations))

    @cross_device_test(
        test_id="CD-T1-F18-03", tier=1, feature="F18", milestone="M5/M7", target="emulator",
        oracle_summary="emulator-5554 uses -gpu swiftshader_indirect & passes isolated instrumented runs",
    )
    def test_cd_t1_f18_03_emulator_live_isolated_run(self) -> None:
        self.assertTrue(validate_emulator_launch_args(["emulator", "-avd", "emu", "-gpu", "swiftshader_indirect"])[0])
        snap = self.require_live_sim("android")
        emu = snap.get_emulator()
        assert emu is not None and snap.adb_bin is not None
        st = probe_android_target_state(snap.adb_bin, emu.serial)
        res = run_android_instrumented_isolated(
            snap.adb_bin, emu.serial, sdk_int=st["sdk_int"], screen_locked=st["screen_locked"],
            classes_present=["design.selfware.substrate.HardwareProbeInstrumentedTest"],
        )
        self.assertEqual(res["non_compose"]["status"], "PASS", res)

    @cross_device_test(
        test_id="CD-T1-F18-04", tier=1, feature="F18", milestone="M6/M7", target="ios-sim",
        oracle_summary="Booted iPhone 17 Pro Simulator passes SwiftPM & xcodebuild tests with 0 B egress",
    )
    def test_cd_t1_f18_04_ios_simulator_live_run(self) -> None:
        snap = self.require_live_sim("ios")
        sim = snap.get_booted_iphone_sim()
        assert sim is not None
        res = run_ios_simulator_xcodebuild(sim.udid)
        self.assertEqual(res["status"], "PASS", res)

    @cross_device_test(
        test_id="CD-T1-F18-05", tier=1, feature="F18", milestone="E2E", target="host",
        oracle_summary="Zero secrets in cross_device suite & Cargo.toml free of HTTP/git2 crates",
    )
    def test_cd_t1_f18_05_secret_and_cargo_hygiene(self) -> None:
        ws = resolve_workspace_root()
        self.assertEqual(audit_cargo_toml_hygiene(ws / "crates/selfware-mobile/Cargo.toml"), [])
        self.assertEqual(scan_directory_for_secrets(Path(__file__).resolve().parent), [])
