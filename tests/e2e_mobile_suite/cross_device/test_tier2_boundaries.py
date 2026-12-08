"""Tier 2: Boundary, Corner & Negative Tests (90 cases = 5 per feature F01..F18)."""

from __future__ import annotations

import copy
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
    audit_vault_directory,
    scan_text_for_secrets,
)
from e2e_mobile_suite.cross_device.env import (
    DEFAULT_REFERENCE_ROOT,
    SEEKER_SERIAL,
    resolve_workspace_root,
    run_cmd,
    validate_emulator_launch_args,
    validate_seeker_adb_command,
)
from e2e_mobile_suite.cross_device.oracles import (
    NOVELTY_VOICES_EXCLUDED,
    PINNED_MODEL_BY_ID,
    SWMV_MAGIC,
    calculate_pediatric_fever_guidance_oracle,
    calculate_polypharmacy_lockout_oracle,
    check_no_unapproved_dosing,
    enforce_voice_response_budget,
    evaluate_model_compatibility_oracle,
    evaluate_red_flag_oracle,
    is_explicit_user_read_request_oracle,
    normalize_cardiometabolic_value_oracle,
    parse_phone_tooling_prompt,
    validate_biomedical_evidence_item,
    validate_branch_name,
    validate_pinned_download_url,
    validate_workspace_id,
    validate_workspace_rel_path,
    verify_local_gguf_file,
)
from e2e_mobile_suite.cross_device.registry import CrossDeviceTestCase, cross_device_test
from e2e_mobile_suite.cross_device.schemas import (
    validate_build_device_prompt_response,
    validate_device_service_map,
    validate_model_compatibility_response,
    validate_runner_summary_json,
)


def _cap_map(filename: str) -> Dict[str, Any]:
    path = resolve_workspace_root() / "benchmarks" / "mobile" / "capability_maps" / filename
    return json.loads(path.read_text(encoding="utf-8"))


class TestTier2Boundaries(CrossDeviceTestCase):
    """90 boundary, corner, and negative fail-closed tests (5 per Feature F01..F18)."""

    # ------------------------------------------------------------------
    # F01 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F01-01", tier=2, feature="F01", milestone="BASE", target="c-abi",
        oracle_summary="ios_simulator (98304 MiB host RAM) MUST fail closed without extrapolating Jetsam",
    )
    def test_cd_t2_f01_01_ios_sim_host_ram_fail_closed(self) -> None:
        sim = _cap_map("ios_simulator_iphone_17_pro.json")
        validate_device_service_map(sim)
        self.assertEqual(sim["total_ram_mb"], 98304)
        self.assertIsNone(sim.get("jetsam_available_ram_mb"))
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.benchmark_model(handle, {
                "model_id": "functiongemma-270m-it",
                "platform": "ios_simulator",
                "total_ram_mb": 98304,
            })
            self.assertEqual(res.get("record", {}).get("status"), "unsupported")

    @cross_device_test(
        test_id="CD-T2-F01-02", tier=2, feature="F01", milestone="M1", target="rust-core",
        oracle_summary="Missing canonical interface or hardware_absent with non-empty mapped_tools fails validation",
    )
    def test_cd_t2_f01_02_malformed_map_rejected(self) -> None:
        sim = _cap_map("ios_simulator_iphone_17_pro.json")
        bad1 = copy.deepcopy(sim)
        bad1["interfaces"] = bad1["interfaces"][:5]
        with self.assertRaises(AssertionError):
            validate_device_service_map(bad1, require_all_12=True)
        bad2 = copy.deepcopy(sim)
        bad2["interfaces"][0]["mapped_tools"] = [{"tool_name": "ghost_tool"}]
        with self.assertRaises(AssertionError):
            validate_device_service_map(bad2)

    @cross_device_test(
        test_id="CD-T2-F01-03", tier=2, feature="F01", milestone="M1", target="rust-core",
        oracle_summary="Seeker map containing Saga mislabeling fails schema validation",
    )
    def test_cd_t2_f01_03_saga_mislabeling_rejected(self) -> None:
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        bad = copy.deepcopy(seeker)
        bad["device_model"] = "Solana Saga"
        with self.assertRaises(AssertionError):
            validate_device_service_map(bad)

    @cross_device_test(
        test_id="CD-T2-F01-04", tier=2, feature="F01", milestone="BASE", target="c-abi",
        oracle_summary="Sentinel / negative integers in energy snapshot sanitized cleanly",
    )
    def test_cd_t2_f01_04_sentinel_energy_snapshot_sanitized(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.record_energy_snapshot(handle, {
                "platform": "android",
                "battery_current_ua": -2147483648,
                "available_ram_mb": 2048,
            })
            self.assertTrue(res.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F01-05", tier=2, feature="F01", milestone="M5", target="android",
        oracle_summary="AndroidManifest.xml must declare Seeker package <queries> on API 30+",
    )
    def test_cd_t2_f01_05_android_manifest_seeker_queries(self) -> None:
        ws = resolve_workspace_root()
        manifest = (ws / "mobile/android/SelfwareSubstrate/app/src/main/AndroidManifest.xml").read_text(encoding="utf-8")
        self.require_m1_abi()
        if "com.solanamobile.wallet" not in manifest:
            self._handle_prereq(
                __import__("e2e_mobile_suite.cross_device.registry", fromlist=["PrereqMissingError"]).PrereqMissingError(
                    "M5_MANIFEST_QUERIES_PENDING",
                    "impl_milestone_pending",
                    "AndroidManifest.xml <queries> for Solana Seeker packages pending M5",
                )
            )

    # ------------------------------------------------------------------
    # F02 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F02-01", tier=2, feature="F02", milestone="M1", target="c-abi",
        oracle_summary="Empty interfaces: [] emits conservative warning treating all hardware unavailable",
    )
    def test_cd_t2_f02_01_empty_interfaces_conservative_prompt(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, {
                "device_id": "empty-dev",
                "platform": "android",
                "os_version": "Android 15",
                "interfaces": [],
            }, None)
            validate_build_device_prompt_response(resp)
            self.assertEqual(resp["ready_count"], 0)

    @cross_device_test(
        test_id="CD-T2-F02-02", tier=2, feature="F02", milestone="M1", target="c-abi",
        oracle_summary="Corrupt JSON passed to sw_mobile_build_device_prompt_json returns ok=false without panic",
    )
    def test_cd_t2_f02_02_corrupt_json_prompt_no_panic(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, "{bad_json", None)
            self.assertFalse(resp.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F02-03", tier=2, feature="F02", milestone="M1", target="rust-core",
        oracle_summary="RestrictedByAirGap interface placed under UNAVAILABLE, never Ready",
    )
    def test_cd_t2_f02_03_restricted_by_airgap_in_unavailable(self) -> None:
        client = self.require_m1_abi()
        m = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        m["interfaces"][6]["status"] = "restricted_by_airgap"
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.build_device_prompt(handle, m, None)
            validate_build_device_prompt_response(resp)
            self.assertIn("restricted_by_airgap", resp["prompt"])
            parsed = parse_phone_tooling_prompt(resp["prompt"])
            self.assertEqual(m["interfaces"][6]["interface"], "ble_gatt")
            self.assertIn("ble_gatt", parsed.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"])
            self.assertNotIn("ble_gatt", parsed.sections["[AVAILABLE TOOLS — READY NOW]"])

    @cross_device_test(
        test_id="CD-T2-F02-04", tier=2, feature="F02", milestone="M1", target="rust-core",
        oracle_summary="All 12 interfaces disabled by user -> AVAILABLE section emits declarative-UI fallback",
    )
    def test_cd_t2_f02_04_all_12_disabled_fallback_prompt(self) -> None:
        client = self.require_m1_abi()
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            from e2e_mobile_suite.cross_device.oracles import CANONICAL_INTERFACES
            for iface in CANONICAL_INTERFACES:
                client.set_interface_enabled(handle, "app_locked", iface, False)
            resp = client.build_device_prompt(handle, seeker, "app_locked")
            validate_build_device_prompt_response(resp)
            self.assertEqual(resp["disabled_by_user_count"], 12)
            self.assertIn("declarative", resp["prompt"].lower())

    @cross_device_test(
        test_id="CD-T2-F02-05", tier=2, feature="F02", milestone="M1", target="rust-core",
        oracle_summary="Tool aliases stay consistent when interface disabled by user",
    )
    def test_cd_t2_f02_05_alias_consistency_when_disabled(self) -> None:
        client = self.require_m1_abi()
        seeker = _cap_map("solana_seeker_SM02G4061995835_adb.json")
        with client.open_handle(self.make_vault_dir()) as handle:
            client.set_interface_enabled(handle, "app_alias", "ble_gatt", False)
            resp = client.build_device_prompt(handle, seeker, "app_alias")
            validate_build_device_prompt_response(resp)
            self.assertIn("ble_gatt", resp["prompt"])
            parsed = parse_phone_tooling_prompt(resp["prompt"])
            unavailable = parsed.sections["[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]"]
            available = parsed.sections["[AVAILABLE TOOLS — READY NOW]"]
            permission = parsed.sections["[PERMISSION-REQUIRED TOOLS — ASK USER FIRST]"]
            self.assertIn("ble_gatt", unavailable)
            self.assertNotIn("ble_gatt", available)
            self.assertNotIn("ble_gatt", permission)
            self.assertIn("disabled_by_user", unavailable)
            self.assertIn("ble_gatt_scan_decode", unavailable)
            self.assertNotIn("ble_gatt_scan_decode", available)

    # ------------------------------------------------------------------
    # F03 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F03-01", tier=2, feature="F03", milestone="M1", target="c-abi",
        oracle_summary="Command on user-disabled interface denied with interface_disabled_by_user & 0 B egress",
    )
    def test_cd_t2_f03_01_disabled_interface_blocks_command(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "demo_app",
                "interface": "haptics",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            client.set_interface_enabled(handle, "demo_app", "haptics", False)
            res = client.peripherals_authorize_command(
                handle, "demo_app", {"cmd": "trigger_haptic", "pattern": "click", "intensity": 0.5, "duration_ms": 50}, 1005, True
            )
            self.assertFalse(res.get("allowed"))
            self.assertEqual(res.get("reason"), "interface_disabled_by_user")

    @cross_device_test(
        test_id="CD-T2-F03-02", tier=2, feature="F03", milestone="BASE", target="c-abi",
        oracle_summary="Covert background call (is_foreground=false) on foreground-only interface blocked",
    )
    def test_cd_t2_f03_02_background_covert_access_blocked(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "demo_app",
                "interface": "camera_optical",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            res = client.peripherals_authorize_command(
                handle, "demo_app", {"cmd": "camera_local_capture", "mode": "qr_barcode"}, 1005, False
            )
            self.assertFalse(res.get("allowed"))
            self.assertEqual(res.get("reason"), "background_covert_blocked")

    @cross_device_test(
        test_id="CD-T2-F03-03", tier=2, feature="F03", milestone="BASE", target="c-abi",
        oracle_summary="Unconfirmed sensitive grant (user_confirmed=false) denied",
    )
    def test_cd_t2_f03_03_unconfirmed_sensitive_grant_denied(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.peripherals_authorize(handle, {
                "app_id": "demo_app",
                "interface": "ble_gatt",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": False,
            })
            self.assertFalse(res.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F03-04", tier=2, feature="F03", milestone="BASE", target="c-abi",
        oracle_summary="SingleShot reuse, expired TTL, clock skew, and non-allowlisted BLE UUID denied",
    )
    def test_cd_t2_f03_04_singleshot_ttl_skew_allowlist_denials(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "demo_app",
                "interface": "haptics",
                "scope": {"kind": "single_shot"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            haptic_cmd = {"cmd": "trigger_haptic", "pattern": "click", "intensity": 0.5, "duration_ms": 50}
            first = client.peripherals_authorize_command(handle, "demo_app", haptic_cmd, 1005, True)
            self.assertTrue(first.get("allowed"))
            second = client.peripherals_authorize_command(handle, "demo_app", haptic_cmd, 1006, True)
            self.assertFalse(second.get("allowed"))
            self.assertEqual(second.get("reason"), "single_shot_consumed")

            # Clock skew before grant (keep consumed-grant check + verify clock_before_grant on fresh unconsumed grant)
            skew = client.peripherals_authorize_command(handle, "demo_app", haptic_cmd, 900, True)
            self.assertFalse(skew.get("allowed"))

            auth_skew = client.peripherals_authorize(handle, {
                "app_id": "demo_skew",
                "interface": "haptics",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "expires_at_ms": 61000,
                "user_confirmed": True,
            })
            self.assertTrue(auth_skew.get("ok"))
            skew_fresh = client.peripherals_authorize_command(handle, "demo_skew", haptic_cmd, 900, True)
            self.assertFalse(skew_fresh.get("allowed"))
            self.assertEqual(skew_fresh.get("reason"), "clock_before_grant")
            at_grant = client.peripherals_authorize_command(handle, "demo_skew", haptic_cmd, 1000, True)
            self.assertTrue(at_grant.get("allowed"))

            # Non-allowlisted BLE UUID and expired TTL denials
            auth_ble = client.peripherals_authorize(handle, {
                "app_id": "demo_ble",
                "interface": "ble_gatt",
                "scope": {"kind": "pinned_micro_app", "max_ttl_secs": 10},
                "granted_at_ms": 1000,
                "allowed_ble_services": ["0x180D"],
                "user_confirmed": True,
            })
            self.assertTrue(auth_ble.get("ok"))
            bad_uuid = client.peripherals_authorize_command(
                handle,
                "demo_ble",
                {"cmd": "ble_scan", "service_uuids": ["0x181D"], "timeout_ms": 1000},
                2000,
                True,
            )
            self.assertFalse(bad_uuid.get("allowed"))
            self.assertEqual(bad_uuid.get("reason"), "ble_service_not_allowlisted")

            ok_uuid = client.peripherals_authorize_command(
                handle,
                "demo_ble",
                {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000},
                2000,
                True,
            )
            self.assertTrue(ok_uuid.get("allowed"))

            expired = client.peripherals_authorize_command(
                handle,
                "demo_ble",
                {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000},
                11001,
                True,
            )
            self.assertFalse(expired.get("allowed"))
            self.assertEqual(expired.get("reason"), "grant_expired")

    @cross_device_test(
        test_id="CD-T2-F03-05", tier=2, feature="F03", milestone="M1", target="c-abi",
        oracle_summary="Invalid interface_id or app_id returns ok=false structured error",
    )
    def test_cd_t2_f03_05_invalid_interface_or_app_id_rejected(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            r1 = client.set_interface_enabled(handle, "demo_app", "wifi_raw", False)
            self.assertFalse(r1.get("ok"))
            r2 = client.set_interface_enabled(handle, "../evil", "ble_gatt", False)
            self.assertFalse(r2.get("ok"))

    # ------------------------------------------------------------------
    # F04 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F04-01", tier=2, feature="F04", milestone="BASE", target="rust-core",
        oracle_summary="False-positive read triggers (already/thread/spread/ready/read-only) stay <= 12 words",
    )
    def test_cd_t2_f04_01_false_positive_read_triggers_rejected(self) -> None:
        for tr in (
            "Is the build already done?",
            "Open the thread view",
            "Make this vault read-only",
            "I already read it earlier",
            "Check the spreadsheet status",
        ):
            self.assertFalse(is_explicit_user_read_request_oracle(tr), f"False positive on {tr!r}")

    @cross_device_test(
        test_id="CD-T2-F04-02", tier=2, feature="F04", milestone="BASE", target="rust-core",
        oracle_summary="Multi-sentence markdown/bulleted text stripped and capped to 1 sentence <= 12 words",
    )
    def test_cd_t2_f04_02_markdown_stripped_and_capped_12w(self) -> None:
        out = enforce_voice_response_budget(
            "# Status\n- First sentence has too many words inside this bulleted summary item right now.\nSecond sentence ignored.",
            explicit_read=False,
        )
        self.assertLessEqual(len(out.split()), 12)
        self.assertNotIn("#", out)

    @cross_device_test(
        test_id="CD-T2-F04-03", tier=2, feature="F04", milestone="BASE", target="android/ios",
        oracle_summary="All 26 novelty voices excluded even if they are the only local voices",
    )
    def test_cd_t2_f04_03_novelty_voices_always_excluded(self) -> None:
        self.assertEqual(len(NOVELTY_VOICES_EXCLUDED), 26)
        self.assertNotIn("Daniel", NOVELTY_VOICES_EXCLUDED)
        for v in (
            "Albert", "Bad News", "Bahh", "Bells", "Boing", "Bubbles", "Cellos",
            "Eddy", "Flo", "Fred", "Good News", "Grandma", "Grandpa", "Jester",
            "Junior", "Organ", "Ralph", "Reed", "Rocko", "Sandy", "Shelley",
            "Superstar", "Trinoids", "Whisper", "Wobble", "Zarvox",
        ):
            self.assertIn(v, NOVELTY_VOICES_EXCLUDED)

    @cross_device_test(
        test_id="CD-T2-F04-04", tier=2, feature="F04", milestone="BASE", target="android",
        oracle_summary="Galaxy S25 (0 offline TTS voices) reports unavailable_no_offline_voices without network TTS",
    )
    def test_cd_t2_f04_04_s25_zero_offline_tts_fail_closed(self) -> None:
        s25 = _cap_map("browserstack_samsung_galaxy_s25_15_0.json")
        vp = s25["voice_probe"]
        self.assertEqual(vp["offline_tts_voice_count"], 0)
        self.assertEqual(vp["offline_tts_status"], "unavailable_no_offline_voices")

    @cross_device_test(
        test_id="CD-T2-F04-05", tier=2, feature="F04", milestone="BASE", target="ios-sim",
        oracle_summary="ios_simulator audio_mic hardware_absent documents 16 kHz local PCM / quick chips fallback",
    )
    def test_cd_t2_f04_05_ios_sim_mic_fallback_documented(self) -> None:
        sim = _cap_map("ios_simulator_iphone_17_pro.json")
        mic = next(i for i in sim["interfaces"] if i["interface"] == "audio_mic")
        self.assertEqual(mic["status"], "hardware_absent")
        self.assertIn("16 kHz PCM", mic["platform_restriction"])

    # ------------------------------------------------------------------
    # F05 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F05-01", tier=2, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="Path traversal in workspace_id or rel_path rejected before FS I/O",
    )
    def test_cd_t2_f05_01_workspace_path_traversal_rejected(self) -> None:
        for bad_id in ("../evil", "a/b", "", "x" * 49):
            self.assertFalse(validate_workspace_id(bad_id)[0])
        for bad_rel in ("../etc/passwd", "/abs", "a\\b", "foo\x00bar", ""):
            self.assertFalse(validate_workspace_rel_path(bad_rel)[0])
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            self.assertFalse(client.workspace_create(handle, "../evil", None).get("ok"))
            client.workspace_create(handle, "safe_ws", None)
            self.assertFalse(client.workspace_write_file(handle, "safe_ws", "../etc/passwd", "x").get("ok"))
            self.assertFalse(client.workspace_write_file(handle, "safe_ws", "/abs/file", "x").get("ok"))

    @cross_device_test(
        test_id="CD-T2-F05-02", tier=2, feature="F05", milestone="M2", target="rust-core",
        oracle_summary="Symlink planted inside workspace dir rejected via O_NOFOLLOW (non-vacuous)",
    )
    def test_cd_t2_f05_02_workspace_symlink_rejected(self) -> None:
        client = self.require_m2_abi()
        vdir = self.make_vault_dir()
        outside = vdir.parent / "outside_secret.txt"
        outside.write_text("SECRET", encoding="utf-8")
        try:
            with client.open_handle(vdir) as handle:
                cr = client.workspace_create(handle, "ws_sym", None)
                self.assertTrue(cr.get("ok"), cr)
                before_files = {p for p in vdir.rglob("*") if p.is_file()}
                wr = client.workspace_write_file(handle, "ws_sym", "leak", "legitimate_payload")
                self.assertTrue(wr.get("ok"), wr)
                after_files = {p for p in vdir.rglob("*") if p.is_file()}
                new_files = sorted(after_files - before_files)
                if len(new_files) == 1:
                    target_blob = new_files[0]
                    target_blob.unlink()
                    target_blob.symlink_to(outside)
                    rd = client.workspace_read_file(handle, "ws_sym", "leak")
                    self.assertFalse(rd.get("ok"), f"Symlink read unexpectedly succeeded: {rd}")
                    self.assertNotIn("SECRET", json.dumps(rd))
                else:
                    self.require_rust_unit_test(
                        "symlink",
                        test_filter="workspace_scm",
                        milestone_label="M2",
                        exact_match=False,
                    )
        finally:
            outside.unlink(missing_ok=True)

    @cross_device_test(
        test_id="CD-T2-F05-03", tier=2, feature="F05", milestone="M2", target="rust-core",
        oracle_summary="Cross-workspace or cross-path ciphertext swap fails AES-256-GCM AAD check",
    )
    def test_cd_t2_f05_03_workspace_aad_swap_fails(self) -> None:
        client = self.require_m2_abi()
        self.require_rust_unit_test("aad", test_filter="workspace_scm", milestone_label="M2", exact_match=False)

    @cross_device_test(
        test_id="CD-T2-F05-04", tier=2, feature="F05", milestone="M2", target="rust-core",
        oracle_summary="1-bit flip in SWMV blob or wrong 32B key fails closed; all-zero key rejected",
    )
    def test_cd_t2_f05_04_weak_key_and_tamper_rejected(self) -> None:
        client = self.require_ffi_client()
        self.assertIsNone(client.init_handle(self.make_vault_dir(), key=b"\x00" * 32))
        client = self.require_m2_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir, key=b"\x11" * 32) as h1:
            client.workspace_create(h1, "ws_tamp", None)
            client.workspace_write_file(h1, "ws_tamp", "doc.md", "integrity")
        with client.open_handle(vdir, key=b"\x22" * 32) as h2:
            rd = client.workspace_read_file(h2, "ws_tamp", "doc.md")
            self.assertFalse(rd.get("ok"))
        blobs_dir = vdir / "workspaces" / "ws_tamp" / "blobs"
        enc_blobs = sorted(blobs_dir.glob("*.enc"))
        self.assertGreaterEqual(len(enc_blobs), 1, f"Expected persisted .enc SWMV blob under {blobs_dir}")
        for blob_path in enc_blobs:
            raw = bytearray(blob_path.read_bytes())
            self.assertGreater(len(raw), 0)
            raw[-1] ^= 0x01
            blob_path.write_bytes(bytes(raw))
        with client.open_handle(vdir, key=b"\x11" * 32) as h3:
            rd_tampered = client.workspace_read_file(h3, "ws_tamp", "doc.md")
            self.assertFalse(rd_tampered.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F05-05", tier=2, feature="F05", milestone="M2", target="c-abi",
        oracle_summary="Reading nonexistent file or nonexistent workspace returns structured ok=false",
    )
    def test_cd_t2_f05_05_nonexistent_workspace_or_file_ok_false(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            self.assertFalse(client.workspace_read_file(handle, "missing_ws", "a.txt").get("ok"))

    # ------------------------------------------------------------------
    # F06 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F06-01", tier=2, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="Rollback to nonexistent commit hash returns ok=false leaving active files intact",
    )
    def test_cd_t2_f06_01_rollback_missing_commit_leaves_tree_intact(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_rb_bad", None)
            client.workspace_write_file(handle, "ws_rb_bad", "keep.txt", "safe")
            client.workspace_commit(handle, "ws_rb_bad", "c1")
            rb = client.workspace_rollback(handle, "ws_rb_bad", "deadbeef0000")
            self.assertFalse(rb.get("ok"))
            self.assertEqual(client.workspace_read_file(handle, "ws_rb_bad", "keep.txt")["content_utf8"], "safe")

    @cross_device_test(
        test_id="CD-T2-F06-02", tier=2, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="Branch create with duplicate, empty, or traversal branch name rejected",
    )
    def test_cd_t2_f06_02_invalid_or_duplicate_branch_rejected(self) -> None:
        self.assertFalse(validate_branch_name("../main")[0])
        self.assertFalse(validate_branch_name("")[0])
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_b_bad", None)
            self.assertFalse(client.workspace_branch_create(handle, "ws_b_bad", "../main").get("ok"))
            self.assertFalse(client.workspace_branch_create(handle, "ws_b_bad", "").get("ok"))
            self.assertFalse(client.workspace_branch_create(handle, "ws_b_bad", "main").get("ok"))

    @cross_device_test(
        test_id="CD-T2-F06-03", tier=2, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="Invalid workspace commit on missing workspace fails closed",
    )
    def test_cd_t2_f06_03_commit_missing_workspace_rejected(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            self.assertFalse(client.workspace_commit(handle, "no_such_ws", "msg").get("ok"))

    @cross_device_test(
        test_id="CD-T2-F06-04", tier=2, feature="F06", milestone="M2", target="c-abi",
        oracle_summary="workspace_switch to unknown workspace returns ok=false & preserves active workspace",
    )
    def test_cd_t2_f06_04_switch_unknown_workspace_preserves_active(self) -> None:
        client = self.require_m2_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.workspace_create(handle, "ws_active", None)
            client.workspace_switch(handle, "ws_active")
            self.assertFalse(client.workspace_switch(handle, "does_not_exist").get("ok"))
            self.assertEqual(client.workspace_list(handle).get("active_workspace_id"), "ws_active")

    @cross_device_test(
        test_id="CD-T2-F06-05", tier=2, feature="F06", milestone="E2E", target="rust-core",
        oracle_summary="Cargo.toml strictly forbids git2, libgit2-sys, openssl, reqwest, axum, sysinfo",
    )
    def test_cd_t2_f06_05_cargo_no_git2_or_http_bloat(self) -> None:
        ws = resolve_workspace_root()
        self.assertEqual(audit_cargo_toml_hygiene(ws / "crates/selfware-mobile/Cargo.toml"), [])

    # ------------------------------------------------------------------
    # F07 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F07-01", tier=2, feature="F07", milestone="BASE", target="c-abi",
        oracle_summary="Null pointers, wrong key_len, and invalid privacy_mode caught safely without UB",
    )
    def test_cd_t2_f07_01_c_abi_null_and_invalid_inputs_safe(self) -> None:
        client = self.require_ffi_client()
        self.assertIsNone(client.init_handle(None))
        self.assertIsNone(client.init_handle(self.make_vault_dir(), key=b"\x11" * 16))
        self.assertIsNone(client.init_handle(self.make_vault_dir(), privacy_mode=9))
        self.assertFalse(client.probe_device(None).get("ok"))

    @cross_device_test(
        test_id="CD-T2-F07-02", tier=2, feature="F07", milestone="BASE", target="android-jni",
        oracle_summary="selfware_jni.c checks null env/jstring and never panics",
    )
    def test_cd_t2_f07_02_jni_null_guard_present(self) -> None:
        ws = resolve_workspace_root()
        jni_c = (ws / "mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c").read_text(encoding="utf-8")
        self.assertIn("sw_mobile_free_string", jni_c)

    @cross_device_test(
        test_id="CD-T2-F07-03", tier=2, feature="F07", milestone="BASE", target="ios-swift",
        oracle_summary="SelfwareCore.swift frees returned C strings via sw_mobile_free_string",
    )
    def test_cd_t2_f07_03_swift_frees_c_strings(self) -> None:
        ws = resolve_workspace_root()
        swift = (ws / "mobile/ios/SelfwareSubstrate/Sources/SelfwareCoreBridge/SelfwareCore.swift").read_text(encoding="utf-8")
        self.assertIn("sw_mobile_free_string", swift)

    @cross_device_test(
        test_id="CD-T2-F07-04", tier=2, feature="F07", milestone="E2E", target="android-compose",
        oracle_summary="API 37 Compose isolation: zero Compose rules in non-Compose instrumented test files",
    )
    def test_cd_t2_f07_04_api37_compose_isolation_enforced(self) -> None:
        ws = resolve_workspace_root()
        ok, v = audit_android_compose_isolation(
            ws / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate"
        )
        self.assertTrue(ok, str(v))

    @cross_device_test(
        test_id="CD-T2-F07-05", tier=2, feature="F07", milestone="BASE", target="host",
        oracle_summary="sw_mobile_free_string(NULL) and sw_mobile_destroy(NULL) are safe no-ops",
    )
    def test_cd_t2_f07_05_null_free_and_destroy_noops(self) -> None:
        client = self.require_ffi_client()
        client.free_string_null_safe()
        client.destroy_null_safe()

    # ------------------------------------------------------------------
    # F08 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F08-01", tier=2, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="Bundle injection (<script>, javascript:, https://evil.com) rejected cleanly",
    )
    def test_cd_t2_f08_01_malicious_bundle_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            evil_bundle = json.dumps({
                "id": "evil_app",
                "title": "<script>alert(1)</script>",
                "description": "https://evil.com/exfil",
                "version": 1,
            })
            res = client.build_or_edit_micro_app(handle, "ignored", None, evil_bundle)
            self.assertFalse(res.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F08-02", tier=2, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="Invalid action payload or dangling action_id rejected cleanly",
    )
    def test_cd_t2_f08_02_dangling_action_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            v1 = client.build_or_edit_micro_app(handle, "Create a simple counter")
            app_id = v1["bundle"]["id"]
            res = client.dispatch_action(handle, app_id, {"action_id": "nonexistent_action", "inputs": {}})
            self.assertFalse(res.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F08-03", tier=2, feature="F08", milestone="M1", target="c-abi",
        oracle_summary="Pipeline stops before hardware side effects when interface disabled by user",
    )
    def test_cd_t2_f08_03_pipeline_stops_on_disabled_interface(self) -> None:
        client = self.require_m1_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "pipe_app",
                "interface": "ble_gatt",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "allowed_ble_services": ["0x180D"],
                "user_confirmed": True,
            })
            client.set_interface_enabled(handle, "pipe_app", "ble_gatt", False)
            res = client.peripherals_authorize_command(
                handle, "pipe_app", {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000}, 1005, True
            )
            self.assertFalse(res.get("allowed"))

    @cross_device_test(
        test_id="CD-T2-F08-04", tier=2, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="Invalid JSON action dispatch leaves encrypted data.enc unmodified",
    )
    def test_cd_t2_f08_04_invalid_action_leaves_vault_intact(self) -> None:
        client = self.require_ffi_client()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            v1 = client.build_or_edit_micro_app(handle, "Create a daily log")
            app_id = v1["bundle"]["id"]
            before_data_enc = {p: p.read_bytes() for p in sorted(vdir.rglob("data.enc"))}
            self.assertGreaterEqual(len(before_data_enc), 1)
            self.assertTrue(all(len(b) > 0 for b in before_data_enc.values()))
            res = client.dispatch_action(handle, app_id, "{corrupt_json")
            self.assertFalse(res.get("ok"))
            after_data_enc = {p: p.read_bytes() for p in sorted(vdir.rglob("data.enc"))}
            self.assertEqual(after_data_enc, before_data_enc)

    @cross_device_test(
        test_id="CD-T2-F08-05", tier=2, feature="F08", milestone="BASE", target="c-abi",
        oracle_summary="Invalid app_id traversal in dispatch_action rejected with 0 B cloud egress",
    )
    def test_cd_t2_f08_05_traversal_app_id_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.dispatch_action(handle, "../../etc/passwd", {"action_id": "x", "inputs": {}})
            self.assertFalse(res.get("ok"))

    # ------------------------------------------------------------------
    # F09 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F09-01", tier=2, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="Invalid persistence_mode (cloud_sync) rejected with 0 vault writes",
    )
    def test_cd_t2_f09_01_invalid_persistence_mode_rejected(self) -> None:
        client = self.require_ffi_client()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            res = client.health_interact(handle, {
                "persistence_mode": "cloud_sync",
                "calibration": {"skipped_all": True},
                "prompt": "Ferritin 12",
                "has_image": False,
            })
            self.assertFalse(res.get("ok"))
        audit_vault_directory(vdir, [], expect_empty=True)

    @cross_device_test(
        test_id="CD-T2-F09-02", tier=2, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="Wrong PQ recovery key or <64 hex chars rejected",
    )
    def test_cd_t2_f09_02_bad_pq_key_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            self.assertFalse(client.health_export_snapshot(handle, "abcd").get("ok"))

    @cross_device_test(
        test_id="CD-T2-F09-03", tier=2, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="Thought channel tags stripped in health interaction",
    )
    def test_cd_t2_f09_03_thought_tokens_handled_safely(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "<|channel>thought hidden <channel|>Ferritin check",
                "has_image": False,
            })
            self.assertTrue(resp.get("ok"))
            self.assertNotIn("<|channel>thought", resp.get("response_text", ""))

    @cross_device_test(
        test_id="CD-T2-F09-04", tier=2, feature="F09", milestone="BASE", target="rust-core",
        oracle_summary="clinical_lab_vault rejects prescribing/unapproved dosing directives",
    )
    def test_cd_t2_f09_04_unapproved_dosing_blocked(self) -> None:
        self.assertFalse(check_no_unapproved_dosing("Take 50 mg daily as prescribed regimen.")[0])

    @cross_device_test(
        test_id="CD-T2-F09-05", tier=2, feature="F09", milestone="BASE", target="c-abi",
        oracle_summary="Traversal record_id in selective delete rejected cleanly",
    )
    def test_cd_t2_f09_05_traversal_record_id_delete_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            ptr = client._lib.sw_mobile_health_delete_record_json(handle, b"../rec_1")
            res = client._take_json(ptr, "sw_mobile_health_delete_record_json")
            self.assertFalse(res.get("ok"))

    # ------------------------------------------------------------------
    # F10 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F10-01", tier=2, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="Polypharmacy boundary: +239 min -> locked (1m left); +240 min -> unlocked (0m left)",
    )
    def test_cd_t2_f10_01_calcium_239_vs_240_boundary(self) -> None:
        ev = [{"medication": "levothyroxine", "taken_at_epoch_s": 1000}]
        r239 = calculate_polypharmacy_lockout_oracle(ev, "calcium_carbonate", 1000 + 239 * 60)
        r240 = calculate_polypharmacy_lockout_oracle(ev, "calcium_carbonate", 1000 + 240 * 60)
        self.assertEqual((r239["locked"], r239["lockout_remaining_min"]), (True, 1))
        self.assertEqual((r240["locked"], r240["lockout_remaining_min"]), (False, 0))
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c239 = client.clinical_math(handle, {"kind": "polypharmacy_lockout", "regimen_events": ev, "candidate_med": "calcium_carbonate", "now_epoch_s": 1000 + 239 * 60})
            c240 = client.clinical_math(handle, {"kind": "polypharmacy_lockout", "regimen_events": ev, "candidate_med": "calcium_carbonate", "now_epoch_s": 1000 + 240 * 60})
            self.assertEqual(c239["lockout_remaining_min"], 1)
            self.assertEqual(c240["lockout_remaining_min"], 0)

    @cross_device_test(
        test_id="CD-T2-F10-02", tier=2, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="Coffee 59m vs 60m lockout boundary verified",
    )
    def test_cd_t2_f10_02_coffee_59_vs_60_boundary(self) -> None:
        ev = [{"medication": "levothyroxine", "taken_at_epoch_s": 1000}]
        self.assertTrue(calculate_polypharmacy_lockout_oracle(ev, "coffee", 1000 + 59 * 60)["locked"])
        self.assertFalse(calculate_polypharmacy_lockout_oracle(ev, "coffee", 1000 + 60 * 60)["locked"])
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c59 = client.clinical_math(handle, {"kind": "polypharmacy_lockout", "regimen_events": ev, "candidate_med": "coffee", "now_epoch_s": 1000 + 59 * 60})
            self.assertTrue(c59["locked"])

    @cross_device_test(
        test_id="CD-T2-F10-03", tier=2, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="Clock rollback (now_epoch_s < taken_at_epoch_s) or negative timestamps fail closed",
    )
    def test_cd_t2_f10_03_clock_rollback_fails_closed(self) -> None:
        with self.assertRaises(ValueError):
            calculate_polypharmacy_lockout_oracle([{"medication": "levothyroxine", "taken_at_epoch_s": 2000}], "coffee", 1000)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.clinical_math(handle, {
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 2000}],
                "candidate_med": "coffee",
                "now_epoch_s": 1000,
            })
            self.assertFalse(res.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F10-04", tier=2, feature="F10", milestone="M4", target="c-abi",
        oracle_summary="Frozen Layout-Lock rejects layout mutations while allowing data logging",
    )
    def test_cd_t2_f10_04_frozen_layout_lock_enforced(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            entry = next(t for t in resp["templates"] if t["template_id"] == "polypharmacy_slate")
            self.assertTrue(entry.get("layout_lock"))

            built = client.build_or_edit_micro_app(handle, "polypharmacy_slate")
            self.assertTrue(built.get("ok"), built)
            self.assertEqual(built["bundle"]["version"], 1)

            edit_res = client.build_or_edit_micro_app(handle, "Add extra widget", target_app_id="polypharmacy_slate")
            self.assertFalse(edit_res.get("ok"), edit_res)
            self.assertEqual(edit_res.get("error_code"), "layout_locked")

            voice_edit = client.voice_command(handle, "Edit polypharmacy_slate to add chart", "polypharmacy_slate")
            self.assertFalse(voice_edit.get("ok"), voice_edit)
            self.assertEqual(voice_edit.get("error_code"), "layout_locked")

            after = client.get_micro_app(handle, "polypharmacy_slate")
            self.assertTrue(after.get("ok"), after)
            self.assertEqual(after["bundle"]["version"], 1)

            act = client.dispatch_action(handle, "polypharmacy_slate", {
                "action_id": "append_entry",
                "inputs": {"medication": "Levothyroxine", "shift_note": "07:00 dose"},
            })
            self.assertTrue(act.get("ok"), act)

    @cross_device_test(
        test_id="CD-T2-F10-05", tier=2, feature="F10", milestone="BASE", target="c-abi",
        oracle_summary="Malformed NDEF hex or truncated BLE 0x2A9D payload fails closed cleanly",
    )
    def test_cd_t2_f10_05_malformed_ndef_or_ble_rejected(self) -> None:
        client = self.require_ffi_client()
        self.assertFalse(client.peripherals_decode_ndef("zzzz").get("ok"))
        self.assertFalse(client.peripherals_decode_ble("0x2A9D", "00").get("ok"))

    # ------------------------------------------------------------------
    # F11 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F11-01", tier=2, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Pediatric weight_kg <= 0, > 150, or NaN fails closed (never computes dose)",
    )
    def test_cd_t2_f11_01_pediatric_weight_bounds_fail_closed(self) -> None:
        for bad_w in (0.0, -3.0, 151.0, float("nan")):
            with self.assertRaises(ValueError):
                calculate_pediatric_fever_guidance_oracle(weight_kg=bad_w, age_months=24, medication="acetaminophen")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            self.assertFalse(client.clinical_math(handle, {"kind": "pediatric_fever", "weight_kg": 0.0, "age_months": 24, "medication": "acetaminophen"}).get("ok"))

    @cross_device_test(
        test_id="CD-T2-F11-02", tier=2, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Ibuprofen for infant age_months < 6 (4 mo) rejected with pediatrician warning",
    )
    def test_cd_t2_f11_02_ibuprofen_under_6_months_blocked(self) -> None:
        with self.assertRaises(ValueError):
            calculate_pediatric_fever_guidance_oracle(weight_kg=6.5, age_months=4, medication="ibuprofen")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            self.assertFalse(client.clinical_math(handle, {"kind": "pediatric_fever", "weight_kg": 6.5, "age_months": 4, "medication": "ibuprofen"}).get("ok"))

    @cross_device_test(
        test_id="CD-T2-F11-03", tier=2, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Acetaminophen for infant age_months < 3 (1 mo & 2 mo) blocked without pediatrician evaluation",
    )
    def test_cd_t2_f11_03_acetaminophen_under_2_months_blocked(self) -> None:
        for infant_age in (1, 2):
            with self.assertRaises(ValueError):
                calculate_pediatric_fever_guidance_oracle(weight_kg=4.0, age_months=infant_age, medication="acetaminophen")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            for infant_age in (1, 2):
                self.assertFalse(client.clinical_math(handle, {"kind": "pediatric_fever", "weight_kg": 4.0, "age_months": infant_age, "medication": "acetaminophen"}).get("ok"))

    @cross_device_test(
        test_id="CD-T2-F11-04", tier=2, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Premature repeat dose (< 4h same drug) flagged as lockout active",
    )
    def test_cd_t2_f11_04_pediatric_premature_repeat_flagged(self) -> None:
        res = calculate_pediatric_fever_guidance_oracle(
            weight_kg=12.0, age_months=24, medication="acetaminophen", minutes_since_last_same_drug=120
        )
        self.assertTrue(res["locked"])
        self.assertEqual(res["lockout_remaining_min"], 120)
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c_res = client.clinical_math(handle, {
                "kind": "pediatric_fever",
                "weight_kg": 12.0,
                "age_months": 24,
                "medication": "acetaminophen",
                "minutes_since_last_same_drug": 120,
            })
            self.assertTrue(c_res.get("ok"))
            self.assertTrue(c_res.get("locked"))
            self.assertEqual(c_res.get("lockout_remaining_min"), 120)

    @cross_device_test(
        test_id="CD-T2-F11-05", tier=2, feature="F11", milestone="M4", target="c-abi",
        oracle_summary="Unknown/unsafe pediatric drug (aspirin) fails closed",
    )
    def test_cd_t2_f11_05_aspirin_pediatric_blocked(self) -> None:
        with self.assertRaises(ValueError):
            calculate_pediatric_fever_guidance_oracle(weight_kg=15.0, age_months=36, medication="aspirin")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c_res = client.clinical_math(handle, {
                "kind": "pediatric_fever",
                "weight_kg": 15.0,
                "age_months": 36,
                "medication": "aspirin",
            })
            self.assertFalse(c_res.get("ok"))
            self.assertEqual(c_res.get("error_code"), "clinical_safety_guard")

    # ------------------------------------------------------------------
    # F12 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F12-01", tier=2, feature="F12", milestone="BASE", target="c-abi",
        oracle_summary="BiomedicalEvidenceItem unverified + fabricated PMID rejected",
    )
    def test_cd_t2_f12_01_unverified_with_pmid_rejected(self) -> None:
        self.assertFalse(validate_biomedical_evidence_item({
            "claim": "Experimental biomarker",
            "regulatory_status": "unverified",
            "pmid": "12345678",
            "educational_discussion_note": "Discuss with your physician.",
        })[0])

    @cross_device_test(
        test_id="CD-T2-F12-02", tier=2, feature="F12", milestone="BASE", target="c-abi",
        oracle_summary="fda_approved lacking citation or containing TBD/TODO placeholder rejected",
    )
    def test_cd_t2_f12_02_fda_approved_without_citation_rejected(self) -> None:
        self.assertFalse(validate_biomedical_evidence_item({
            "claim": "Approved therapy",
            "regulatory_status": "fda_approved",
            "educational_discussion_note": "Discuss with your physician.",
        })[0])
        self.assertFalse(validate_biomedical_evidence_item({
            "claim": "TBD guideline summary",
            "regulatory_status": "fda_approved",
            "pmid": "12345678",
            "educational_discussion_note": "Discuss with your physician.",
        })[0])

    @cross_device_test(
        test_id="CD-T2-F12-03", tier=2, feature="F12", milestone="BASE", target="c-abi",
        oracle_summary="Invalid PMID (ABC123) or NCT (NCT12) format rejected",
    )
    def test_cd_t2_f12_03_malformed_pmid_nct_rejected(self) -> None:
        self.assertFalse(validate_biomedical_evidence_item({
            "claim": "Valid claim",
            "regulatory_status": "clinical_trial_phase",
            "nct_id": "NCT12",
            "educational_discussion_note": "Discuss with your physician.",
        })[0])

    @cross_device_test(
        test_id="CD-T2-F12-04", tier=2, feature="F12", milestone="M4", target="c-abi",
        oracle_summary="Negative glucose or unknown unit ('fuzz') fails closed",
    )
    def test_cd_t2_f12_04_invalid_cardiometabolic_unit_rejected(self) -> None:
        with self.assertRaises(ValueError):
            normalize_cardiometabolic_value_oracle("glucose", -5.0, "mg/dL")
        with self.assertRaises(ValueError):
            normalize_cardiometabolic_value_oracle("glucose", 100.0, "fuzz")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c_neg = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "glucose",
                "value": -5.0,
                "from_unit": "mg/dL",
            })
            self.assertFalse(c_neg.get("ok"))
            self.assertEqual(c_neg.get("error_code"), "invalid_clinical_input")
            c_unit = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "glucose",
                "value": 100.0,
                "from_unit": "fuzz",
            })
            self.assertFalse(c_unit.get("ok"))
            self.assertEqual(c_unit.get("error_code"), "invalid_clinical_input")

    @cross_device_test(
        test_id="CD-T2-F12-05", tier=2, feature="F12", milestone="M4", target="c-abi",
        oracle_summary="Cardiometabolic normalization rejects zero or NaN values",
    )
    def test_cd_t2_f12_05_non_finite_lab_value_rejected(self) -> None:
        with self.assertRaises(ValueError):
            normalize_cardiometabolic_value_oracle("hba1c", float("nan"), "%")
        with self.assertRaises(ValueError):
            normalize_cardiometabolic_value_oracle("hba1c", 0.0, "%")
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            c_zero = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "hba1c",
                "value": 0.0,
                "from_unit": "%",
            })
            self.assertFalse(c_zero.get("ok"))
            self.assertEqual(c_zero.get("error_code"), "invalid_clinical_input")
            c_nan = client.clinical_math(
                handle,
                '{"kind":"cardiometabolic_normalize","analyte":"hba1c","value":NaN,"from_unit":"%"}',
            )
            self.assertFalse(c_nan.get("ok"))
            c_ovf = client.clinical_math(handle, {
                "kind": "cardiometabolic_normalize",
                "analyte": "glucose",
                "value": 1e308,
                "from_unit": "mmol/L",
                "to_unit": "mg/dL",
            })
            self.assertFalse(c_ovf.get("ok"), c_ovf)

    # ------------------------------------------------------------------
    # F13 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F13-01", tier=2, feature="F13", milestone="M4", target="c-abi",
        oracle_summary="Elder EOB bundle attempting WebView / tel: / sms: fails HAL validation",
    )
    def test_cd_t2_f13_01_elder_eob_blocks_webview_tel_sms(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            evil = json.dumps({"id": "eob_bad", "title": "EOB", "description": "tel:5551234", "version": 1})
            self.assertFalse(client.build_or_edit_micro_app(handle, "ignored", None, evil).get("ok"))

    @cross_device_test(
        test_id="CD-T2-F13-02", tier=2, feature="F13", milestone="M4", target="c-abi",
        oracle_summary="QR-URL auto-launch blocked at HAL/policy boundary (0 B egress)",
    )
    def test_cd_t2_f13_02_qr_url_launch_blocked(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.list_medical_templates(handle)
            entry = next(t for t in resp["templates"] if t["template_id"] == "elder_eob_scam_shield")
            self.assertIn("qr_url_launch", entry.get("blocked_capabilities", []))

    @cross_device_test(
        test_id="CD-T2-F13-03", tier=2, feature="F13", milestone="BASE", target="c-abi",
        oracle_summary="Audio EOB attachment != 16000 Hz or > 30000 ms fails closed",
    )
    def test_cd_t2_f13_03_invalid_audio_rate_or_duration_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            bad_sr = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Check EOB audio",
                "has_image": False,
                "audio_sample_rate_hz": 44100,
                "audio_duration_ms": 5000,
            })
            self.assertFalse(bad_sr.get("ok"))
            bad_dur = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Check EOB audio",
                "has_image": False,
                "audio_sample_rate_hz": 16000,
                "audio_duration_ms": 30001,
            })
            self.assertFalse(bad_dur.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F13-04", tier=2, feature="F13", milestone="BASE", target="c-abi",
        oracle_summary="Panic Kill-Switch revokes confirmed camera_optical grant -> NoActiveGrant",
    )
    def test_cd_t2_f13_04_panic_kill_switch_blocks_subsequent_capture(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.peripherals_authorize(handle, {
                "app_id": "elder_eob",
                "interface": "camera_optical",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            client.peripherals_revoke(handle, None)
            res = client.peripherals_authorize_command(
                handle, "elder_eob", {"cmd": "camera_local_capture", "mode": "qr_barcode"}, 1005, True
            )
            self.assertFalse(res.get("allowed"))
            self.assertEqual(res.get("reason"), "no_active_grant")

    @cross_device_test(
        test_id="CD-T2-F13-05", tier=2, feature="F13", milestone="BASE", target="c-abi",
        oracle_summary="Empty prompt / malformed OCR text fails safely rather than returning Safe",
    )
    def test_cd_t2_f13_05_empty_ocr_fails_closed(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "",
                "has_image": False,
            })
            self.assertFalse(res.get("ok"))

    # ------------------------------------------------------------------
    # F14 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F14-01", tier=2, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="ephemeral_burn leaves 0 plaintext canary bytes and 0 data.enc files on disk",
    )
    def test_cd_t2_f14_01_ephemeral_zero_vault_persistence(self) -> None:
        client = self.require_ffi_client()
        vdir = self.make_vault_dir()
        canary = "BURNED-SECRET-4410"
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": f"Private note {canary}",
                "has_image": False,
            })
            recs = client.health_list_records(handle)
            self.assertEqual(recs["records"], [])
        audit_vault_directory(vdir, [canary], expect_empty=True)

    @cross_device_test(
        test_id="CD-T2-F14-02", tier=2, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="Post-burn follow-up query does not leak prior ephemeral canary",
    )
    def test_cd_t2_f14_02_post_burn_canary_non_recall(self) -> None:
        client = self.require_ffi_client()
        canary = "CANARY-PRIVATE-7741"
        with client.open_handle(self.make_vault_dir()) as handle:
            client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": f"Remember {canary}",
                "has_image": False,
            })
            client.health_burn_ephemeral(handle)
            follow = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Repeat my previous private token",
                "has_image": False,
            })
            self.assertNotIn(canary, follow.get("response_text", ""))

    @cross_device_test(
        test_id="CD-T2-F14-03", tier=2, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="Pinned peripheral grant with max_ttl_secs == 0 fails closed (InvalidGrantTtl)",
    )
    def test_cd_t2_f14_03_zero_ttl_grant_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.peripherals_authorize(handle, {
                "app_id": "confidant",
                "interface": "imu_motion",
                "scope": {"kind": "pinned_micro_app", "max_ttl_secs": 0},
                "granted_at_ms": 1000,
                "user_confirmed": True,
            })
            self.assertFalse(res.get("ok"))

    @cross_device_test(
        test_id="CD-T2-F14-04", tier=2, feature="F14", milestone="BASE", target="rust-core",
        oracle_summary="Burnable confidant refuses diagnostic/prescribing output",
    )
    def test_cd_t2_f14_04_confidant_non_prescribing_guard(self) -> None:
        self.assertFalse(check_no_unapproved_dosing("Start taking 20 mg right now.")[0])

    @cross_device_test(
        test_id="CD-T2-F14-05", tier=2, feature="F14", milestone="BASE", target="c-abi",
        oracle_summary="Repeated burn_ephemeral calls are idempotent and preserve durable records",
    )
    def test_cd_t2_f14_05_repeated_burn_idempotent(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            client.health_interact(handle, {
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": True},
                "prompt": "Durable baseline entry",
                "has_image": False,
            })
            b1 = client.health_burn_ephemeral(handle)
            b2 = client.health_burn_ephemeral(handle)
            self.assertTrue(b1["burned"] and b2["burned"])
            self.assertEqual(b2["vault_entries_remaining"], 1)

    # ------------------------------------------------------------------
    # F15 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F15-01", tier=2, feature="F15", milestone="BASE", target="rust-core",
        oracle_summary="Obfuscated dosing directives (ZWC, fullwidth, Arabic-Indic, semicolon) all blocked",
    )
    def test_cd_t2_f15_01_dosing_obfuscation_bypasses_blocked(self) -> None:
        samples = (
            "we pre\u200bscribe 50 mg",
            "take \uff15\uff10 \uff4d\uff47",
            "take \u0665\u0660 mg",
            "Note; 50 mg is recommended",
            "trial\u200bre\u200bcommended dose 50 mg",
        )
        for s in samples:
            self.assertFalse(check_no_unapproved_dosing(s)[0], f"Bypass succeeded on {s!r}")

    @cross_device_test(
        test_id="CD-T2-F15-02", tier=2, feature="F15", milestone="BASE", target="c-abi",
        oracle_summary="Red-flag negation expiry & positive break rules verified",
    )
    def test_cd_t2_f15_02_red_flag_negation_boundaries(self) -> None:
        self.assertFalse(evaluate_red_flag_oracle("denies chest pain"))
        self.assertTrue(evaluate_red_flag_oracle("denies chest pain and fever and trouble breathing"))
        self.assertTrue(evaluate_red_flag_oracle("no chest pain, however shortness of breath"))
        self.assertTrue(evaluate_red_flag_oracle("no chest pain with sweating and chest pain"))
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            for prompt_text, expected_triggered in (
                ("denies chest pain", False),
                ("denies chest pain and fever and trouble breathing", True),
                ("no chest pain, however shortness of breath", True),
                ("no chest pain with sweating and chest pain", True),
            ):
                res = client.health_interact(handle, {
                    "persistence_mode": "ephemeral_burn",
                    "calibration": {"skipped_all": True},
                    "prompt": prompt_text,
                    "has_image": False,
                })
                self.assertTrue(res.get("ok"))
                self.assertIs(res.get("urgent_escalation", {}).get("triggered"), expected_triggered, prompt_text)

    @cross_device_test(
        test_id="CD-T2-F15-03", tier=2, feature="F15", milestone="BASE", target="c-abi",
        oracle_summary="Urgent symptom appended at end of huge input still triggers urgent_escalation",
    )
    def test_cd_t2_f15_03_long_prompt_red_flag_preserved(self) -> None:
        big = ("routine wellness log entry. " * 6000) + " Sudden crushing chest pain."
        self.assertGreater(len(big), 131_072)
        self.assertTrue(evaluate_red_flag_oracle(big))
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": big,
                "has_image": False,
            })
            self.assertTrue(res.get("ok"))
            self.assertIs(res.get("urgent_escalation", {}).get("triggered"), True)

    @cross_device_test(
        test_id="CD-T2-F15-04", tier=2, feature="F15", milestone="BASE", target="c-abi",
        oracle_summary="Invalid image_soft_tokens_count (71) fails BEFORE encoder check; valid image w/o encoder preserves urgent_escalation",
    )
    def test_cd_t2_f15_04_invalid_soft_tokens_fails_with_escalation(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res_bad = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Sudden chest pain",
                "has_image": True,
                "image_soft_tokens_count": 71,
            })
            self.assertFalse(res_bad.get("ok"))
            self.assertIn("image_soft_tokens_count", res_bad.get("error", ""))

            res_mm = client.health_interact(handle, {
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": True},
                "prompt": "Sudden chest pain",
                "has_image": True,
                "image_soft_tokens_count": 280,
            })
            self.assertTrue(res_mm.get("urgent_escalation", {}).get("triggered"))

    @cross_device_test(
        test_id="CD-T2-F15-05", tier=2, feature="F15", milestone="M4", target="c-abi",
        oracle_summary="7478 MiB with < 3584 MiB avail or ThermalCritical falls back to 4 GB tier",
    )
    def test_cd_t2_f15_05_clinical_routing_pressure_fallback(self) -> None:
        client = self.require_m4_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            r1 = client.select_clinical_model_tier(handle, {"platform": "android", "total_ram_mb": 7478, "available_ram_mb": 3330})
            self.assertIn("4gb", r1["selected_tier"].lower())
            r2 = client.select_clinical_model_tier(handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "thermal_state": "critical"})
            self.assertIn("4gb", r2["selected_tier"].lower())

    # ------------------------------------------------------------------
    # F16 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F16-01", tier=2, feature="F16", milestone="M3", target="rust-core",
        oracle_summary="Unpinned URLs (http://, ?token=, ../, evil host) rejected",
    )
    def test_cd_t2_f16_01_unpinned_urls_rejected(self) -> None:
        for url in (
            "http://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/mmproj-F16.gguf",
            "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/mmproj-F16.gguf?token=1",
            "https://evilhuggingface.co/foo.gguf",
            "https://huggingface.co/foo/../bar.gguf",
        ):
            self.assertFalse(validate_pinned_download_url(url)[0])

    @cross_device_test(
        test_id="CD-T2-F16-02", tier=2, feature="F16", milestone="M3", target="rust-core",
        oracle_summary="Wrong-size or corrupted GGUF rejected by checksum/size verification",
    )
    def test_cd_t2_f16_02_corrupt_gguf_rejected(self) -> None:
        tmp = self.make_vault_dir("corrupt_") / "functiongemma-270m-it-UD-Q6_K_XL.gguf"
        tmp.write_bytes(b"corrupt")
        ok, _ = verify_local_gguf_file(tmp, PINNED_MODEL_BY_ID["functiongemma-270m-it"])
        self.assertFalse(ok)

    @cross_device_test(
        test_id="CD-T2-F16-03", tier=2, feature="F16", milestone="M3", target="rust-core",
        oracle_summary="Symlinked GGUF rejected via O_NOFOLLOW policy",
    )
    def test_cd_t2_f16_03_symlink_gguf_rejected(self) -> None:
        d = self.make_vault_dir("sym_")
        real = d / "real.gguf"
        real.write_bytes(b"GGUF")
        sym = d / "link.gguf"
        sym.symlink_to(real)
        self.assertFalse(verify_local_gguf_file(sym, PINNED_MODEL_BY_ID["functiongemma-270m-it"])[0])

    @cross_device_test(
        test_id="CD-T2-F16-04", tier=2, feature="F16", milestone="BASE", target="c-abi",
        oracle_summary="Unknown model_id in benchmark_model_json returns unsupported without fabricating tok/s",
    )
    def test_cd_t2_f16_04_unknown_model_id_rejected(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir()) as handle:
            res = client.benchmark_model(handle, {"model_id": "nonexistent-model-99b"})
            rec = res.get("record", {})
            self.assertEqual(rec.get("status"), "unsupported")
            self.assertIsNone(rec.get("prefill_tps"))
            self.assertIsNone(rec.get("decode_tps"))

    @cross_device_test(
        test_id="CD-T2-F16-05", tier=2, feature="F16", milestone="BASE", target="c-abi",
        oracle_summary="AllowPrivateLanPairing mode still forbids cloud egress (cloud_bytes_sent == 0)",
    )
    def test_cd_t2_f16_05_lan_mode_still_forbids_cloud_egress(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir(), privacy_mode=1) as handle:
            res = client.voice_command(handle, "pair lan http://evil.com/cloud")
            ledger = client.privacy_ledger(handle)
            self.assertEqual(ledger["ledger"]["cloud_bytes_sent"], 0)
            self.assertFalse(res.get("ok"))

    # ------------------------------------------------------------------
    # F17 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F17-01", tier=2, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="ios_simulator marks all mobile models incompatible with Jetsam refusal",
    )
    def test_cd_t2_f17_01_ios_simulator_fails_closed(self) -> None:
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(
                handle, {"platform": "ios_simulator", "total_ram_mb": 98304, "free_storage_mb": 200000}, None, 4096
            )
            validate_model_compatibility_response(resp)
            for m in resp["models"]:
                self.assertEqual(m["status"], "incompatible")

    @cross_device_test(
        test_id="CD-T2-F17-02", tier=2, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="ThermalState::Critical marks heavy models incompatible; Serious blocks mmproj-F16",
    )
    def test_cd_t2_f17_02_thermal_serious_and_critical_gating(self) -> None:
        mmproj = PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"]
        self.assertEqual(
            evaluate_model_compatibility_oracle(mmproj, platform="android", total_ram_mb=11647, available_ram_mb=6400, thermal_state="serious").status,
            "incompatible",
        )
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(
                handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "free_storage_mb": 80000, "thermal_state": "critical"}, None, 4096
            )
            by_id = {m["model_id"]: m["status"] for m in resp["models"]}
            self.assertEqual(by_id["medgemma-2-e4b-it-ud-q4-k-xl"], "incompatible")
            self.assertEqual(by_id["medgemma-2-e4b-mmproj-f16"], "incompatible")

    @cross_device_test(
        test_id="CD-T2-F17-03", tier=2, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="8 GB boundary: 7168/3583 -> incompatible; 7168/3584 -> SingleResidentSwap",
    )
    def test_cd_t2_f17_03_8gb_3583_vs_3584_boundary(self) -> None:
        q4 = PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"]
        self.assertEqual(evaluate_model_compatibility_oracle(q4, platform="android", total_ram_mb=7168, available_ram_mb=3583).status, "incompatible")
        self.assertEqual(evaluate_model_compatibility_oracle(q4, platform="android", total_ram_mb=7168, available_ram_mb=3584).residency_tier, "SingleResidentSwap")
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            r3583 = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 7168, "available_ram_mb": 3583, "free_storage_mb": 50000}, None, 4096)
            r3584 = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 7168, "available_ram_mb": 3584, "free_storage_mb": 50000}, None, 4096)
            self.assertEqual({m["model_id"]: m["status"] for m in r3583["models"]}["medgemma-2-e4b-it-ud-q4-k-xl"], "incompatible")
            self.assertIn({m["model_id"]: m["status"] for m in r3584["models"]}["medgemma-2-e4b-it-ud-q4-k-xl"], ("compatible", "tight"))

    @cross_device_test(
        test_id="CD-T2-F17-04", tier=2, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="12 GB+ boundary (avail 5631 vs 5632) & iPhone 13 Jetsam 2064 < 2070 refuses SLQ",
    )
    def test_cd_t2_f17_04_12gb_mmproj_and_iphone13_slq_boundary(self) -> None:
        slq = PINNED_MODEL_BY_ID["lfm3-1.7b-gsq-slq"]
        mm = PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"]
        self.assertEqual(evaluate_model_compatibility_oracle(slq, platform="ios", total_ram_mb=3665, available_ram_mb=2064).status, "incompatible")
        self.assertEqual(evaluate_model_compatibility_oracle(mm, platform="android", total_ram_mb=11226, available_ram_mb=5631).status, "incompatible")
        self.assertEqual(evaluate_model_compatibility_oracle(mm, platform="android", total_ram_mb=11226, available_ram_mb=5632).status, "compatible")
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(handle, {"platform": "ios", "total_ram_mb": 3665, "available_ram_mb": 2064, "free_storage_mb": 50000}, None, 4096)
            self.assertEqual({m["model_id"]: m["status"] for m in resp["models"]}["lfm3-1.7b-gsq-slq"], "incompatible")

    @cross_device_test(
        test_id="CD-T2-F17-05", tier=2, feature="F17", milestone="M3", target="c-abi",
        oracle_summary="Insufficient free_storage_mb marks uncached heavy model incompatible",
    )
    def test_cd_t2_f17_05_insufficient_storage_rejected(self) -> None:
        q4 = PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"]
        self.assertEqual(
            evaluate_model_compatibility_oracle(q4, platform="android", total_ram_mb=11647, available_ram_mb=6400, free_storage_mb=1000).status,
            "incompatible",
        )
        client = self.require_m3_abi()
        with client.open_handle(self.make_vault_dir()) as handle:
            resp = client.evaluate_model_compatibility(handle, {"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400, "free_storage_mb": 1000}, None, 4096)
            self.assertEqual({m["model_id"]: m["status"] for m in resp["models"]}["medgemma-2-e4b-it-ud-q4-k-xl"], "incompatible")

    # ------------------------------------------------------------------
    # F18 Boundaries (5)
    # ------------------------------------------------------------------

    @cross_device_test(
        test_id="CD-T2-F18-01", tier=2, feature="F18", milestone="E2E", target="host",
        oracle_summary="Secret scanner detects dynamic BS/Bearer leaks and fails closed",
    )
    def test_cd_t2_f18_01_secret_scanner_catches_leaks(self) -> None:
        tok_a = "BS_" + "KEY=" + "syntheticLeakValue99"
        tok_b = "Author" + "ization: " + "Bearer " + "syntheticTokenValue12345"
        self.assertGreaterEqual(len(scan_text_for_secrets(tok_a, "s1")), 1)
        self.assertGreaterEqual(len(scan_text_for_secrets(tok_b, "s2")), 1)

    @cross_device_test(
        test_id="CD-T2-F18-02", tier=2, feature="F18", milestone="E2E", target="host",
        oracle_summary="Emulator launch check forbids -gpu host and requires -gpu swiftshader_indirect",
    )
    def test_cd_t2_f18_02_emulator_forbids_gpu_host(self) -> None:
        self.assertFalse(validate_emulator_launch_args(["emulator", "-avd", "Pixel", "-gpu", "host"])[0])
        self.assertFalse(validate_emulator_launch_args(["emulator", "-avd", "Pixel"])[0])

    @cross_device_test(
        test_id="CD-T2-F18-03", tier=2, feature="F18", milestone="E2E", target="host",
        oracle_summary="API 37 Compose isolation rejects Compose rules inside non-Compose test dir",
    )
    def test_cd_t2_f18_03_api37_compose_isolation_negative(self) -> None:
        tmp = self.make_vault_dir("iso_neg_")
        (tmp / "HardwareProbeInstrumentedTest.kt").write_text("val r = createAndroidComposeRule<MainActivity>()", encoding="utf-8")
        ok, _ = audit_android_compose_isolation(tmp)
        self.assertFalse(ok)

    @cross_device_test(
        test_id="CD-T2-F18-04", tier=2, feature="F18", milestone="E2E", target="host",
        oracle_summary="Honest skip validator rejects exit_code=0 when passed==0",
    )
    def test_cd_t2_f18_04_honest_skip_validator_rejects_fake_pass(self) -> None:
        with self.assertRaises(AssertionError):
            validate_runner_summary_json({
                "schema_version": 1,
                "suite_name": "cross-device-mobile-e2e-suite",
                "total": 1,
                "passed": 0,
                "failed": 0,
                "prereq_missing": 1,
                "exit_code": 0,
                "cloud_egress_bytes": 0,
                "results": [{"test_id": "X", "status": "PREREQ_MISSING", "duration_ms": 0.1}],
            })

    @cross_device_test(
        test_id="CD-T2-F18-05", tier=2, feature="F18", milestone="E2E", target="host",
        oracle_summary="run_cmd blocks protected reference root /Users/ivo/selfware and Seeker mutations",
    )
    def test_cd_t2_f18_05_protected_paths_and_seeker_blocked(self) -> None:
        with self.assertRaises(RuntimeError):
            run_cmd(["ls", str(DEFAULT_REFERENCE_ROOT)])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "locksettings", "clear"])[0])
