"""User Addendum (2026-12-06T20:29:11Z) E2E Contracts:
1. Per-Micro-App Grant & Take (Revoke) Permissions + Global Revoke All / Kill-Switch (`0 B` egress)
   plus Android Compose & iOS SwiftUI bridge/UI contract checks.
2. OS Type (`iOS`, `iPadOS`, `Android`) + Exact OS Version/API Number + Specific Device Model
   custom prompts with RAM/Jetsam budget, SoC compute backend, OS-version permission rules,
   and core sovereignty ethos (`0 B` cloud telemetry).
3. Safe Solana Seeker (`SM02G4061995835`) sandboxed `design.selfware.substrate` deployment policy.
"""

from __future__ import annotations

import copy
import sys
from pathlib import Path
from unittest import mock

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.cross_device.egress_audit import audit_rust_privacy_ledger
from e2e_mobile_suite.cross_device.env import (
    ANDROID_APP_PACKAGE,
    ANDROID_TEST_RUNNER,
    DEFAULT_REFERENCE_ROOT,
    SEEKER_SERIAL,
    build_scrubbed_env,
    resolve_workspace_root,
    run_cmd,
    validate_seeker_adb_command,
)
from e2e_mobile_suite.cross_device.live_targets import (
    probe_android_target_state,
    run_android_instrumented_isolated,
)
from e2e_mobile_suite.cross_device.oracles import (
    ADDENDUM_DEVICE_PROFILES,
    ADDENDUM_PROFILE_BY_ID,
    AddendumDeviceProfile,
    validate_addendum_device_prompt,
)
from e2e_mobile_suite.cross_device.registry import (
    CrossDeviceTestCase,
    PrereqMissingError,
    addendum_test,
)
from e2e_mobile_suite.cross_device.schemas import (
    validate_addendum_device_prompt_response,
    validate_device_service_map,
    validate_interface_toggles_response,
    validate_set_interface_enabled_response,
)


def _render_synthetic_oracle_prompt(profile: AddendumDeviceProfile) -> str:
    """Build a spec-compliant sample prompt strictly for hermetic oracle self-verification."""
    cap = profile.to_capability_map()
    ready = [e["interface"] for e in cap["interfaces"] if e["status"] == "available"]
    perm = [e["interface"] for e in cap["interfaces"] if e["status"] == "permission_required"]
    unavail = [
        f"{e['interface']} [{e['status']}]"
        for e in cap["interfaces"]
        if e["status"] in ("hardware_absent", "disabled_by_user", "restricted_by_airgap")
    ]
    mem_desc = (
        f"Jetsam budget {profile.available_ram_mb} MiB / {profile.total_ram_mb} MiB RAM"
        if profile.os_type in ("iOS", "iPadOS")
        else f"LMK budget {profile.available_ram_mb} MiB / {profile.total_ram_mb} MiB RAM"
    )
    api_part = f" (API {profile.api_level})" if profile.api_level is not None else ""
    rules = ", ".join(profile.os_version_rule_tokens)
    return (
        "Selfware Mobile Phone Tooling Context\n"
        "Core Ethos: Private apps created by private people — full user sovereignty, zero cloud telemetry.\n"
        f"Device: {profile.device_model} (id: {profile.device_id}, platform: {profile.platform}, "
        f"os_type: {profile.os_type}, os_version: {profile.os_version}{api_part}, "
        f"compute_backend: {profile.compute_backend}, {mem_desc})\n"
        f"OS Rules: {rules}\n"
        "Privacy Invariant: 0 B post-download cloud egress (SovereignDeviceOnly default).\n\n"
        "[AVAILABLE TOOLS — READY NOW]\n"
        + "\n".join(f"- `{i}`" for i in ready)
        + "\n\n[PERMISSION-REQUIRED TOOLS — ASK USER FIRST]\n"
        + "\n".join(f"- `{i}`" for i in perm)
        + "\n\n[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]\n"
        + ("\n".join(f"- `{i}`" for i in unavail) if unavail else "- none")
        + "\n\n[VOICE & MICRO-APP CORE TOOLS]\n- `create_micro_app`"
    )


class TestAddendumHermeticContracts(CrossDeviceTestCase):
    """Hermetic offline + baseline C-ABI contracts for User Addendum (0 skips)."""

    def test_addendum_herm_01_baseline_grant_revoke_and_killswitch_zero_egress(self) -> None:
        client = self.require_ffi_client()
        with client.open_handle(self.make_vault_dir("add_perm_")) as handle:
            # 1. Grant per-Micro-App permissions to two isolated apps
            g1 = client.peripherals_authorize(
                handle,
                {
                    "app_id": "app_alpha",
                    "interface": "haptics",
                    "scope": {"kind": "foreground_session"},
                    "granted_at_ms": 1000,
                    "user_confirmed": True,
                },
            )
            g2 = client.peripherals_authorize(
                handle,
                {
                    "app_id": "app_beta",
                    "interface": "ble_gatt",
                    "scope": {"kind": "foreground_session"},
                    "granted_at_ms": 1000,
                    "allowed_ble_services": ["0x180D"],
                    "user_confirmed": True,
                },
            )
            self.assertTrue(g1.get("ok"), g1)
            self.assertTrue(g2.get("ok"), g2)

            haptic_cmd = {"cmd": "trigger_haptic", "pattern": "click", "intensity": 0.5, "duration_ms": 40}
            ble_cmd = {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000}

            self.assertTrue(client.peripherals_authorize_command(handle, "app_alpha", haptic_cmd, 1010, True).get("allowed"))
            self.assertTrue(client.peripherals_authorize_command(handle, "app_beta", ble_cmd, 1010, True).get("allowed"))

            # 2. Take back (revoke) app_alpha only -> app_alpha refused, app_beta unaffected
            rev_alpha = client.peripherals_revoke(handle, "app_alpha")
            self.assertTrue(rev_alpha.get("ok"))
            self.assertFalse(rev_alpha.get("panic_kill_switch"))
            self.assertEqual(rev_alpha.get("remaining_grants"), 1)
            self.assertFalse(client.peripherals_authorize_command(handle, "app_alpha", haptic_cmd, 1020, True).get("allowed"))
            self.assertTrue(client.peripherals_authorize_command(handle, "app_beta", ble_cmd, 1020, True).get("allowed"))

            # 3. Re-grant app_alpha -> allowed again
            self.assertTrue(
                client.peripherals_authorize(
                    handle,
                    {
                        "app_id": "app_alpha",
                        "interface": "haptics",
                        "scope": {"kind": "foreground_session"},
                        "granted_at_ms": 1030,
                        "user_confirmed": True,
                    },
                ).get("ok")
            )
            self.assertTrue(client.peripherals_authorize_command(handle, "app_alpha", haptic_cmd, 1035, True).get("allowed"))

            # 4. Global instant Revoke All / Kill-Switch -> blocks ALL apps + 0 B egress
            kill = client.peripherals_revoke(handle, None)
            self.assertTrue(kill.get("ok"))
            self.assertTrue(kill.get("panic_kill_switch"))
            self.assertEqual(kill.get("remaining_grants"), 0)
            self.assertFalse(client.peripherals_authorize_command(handle, "app_alpha", haptic_cmd, 1040, True).get("allowed"))
            self.assertFalse(client.peripherals_authorize_command(handle, "app_beta", ble_cmd, 1040, True).get("allowed"))

            audit = client.peripherals_audit(handle)
            self.assertEqual(audit.get("active_grants"), [])
            audit_rust_privacy_ledger(client, handle)

    def test_addendum_herm_02_os_type_version_device_model_prompt_oracles(self) -> None:
        self.assertEqual(len(ADDENDUM_DEVICE_PROFILES), 12)
        expected_ids = {
            "iphone_13_ios18",
            "iphone_14_ios18",
            "iphone_14_pro_max_ios26",
            "iphone_16_pro_ios18",
            "iphone_17_pro_ios26",
            "ipad_pro_ipados26",
            "android_emulator_api34",
            "galaxy_s25_api35",
            "galaxy_s26_api36",
            "solana_seeker_api36",
            "galaxy_tab_s12_plus_api37",
            "pixel_11_pro_api37",
        }
        self.assertEqual(set(ADDENDUM_PROFILE_BY_ID.keys()), expected_ids)

        prompts = set()
        for prof in ADDENDUM_DEVICE_PROFILES:
            cap = prof.to_capability_map()
            validate_device_service_map(cap, require_all_12=True)
            prompt = _render_synthetic_oracle_prompt(prof)
            ok, reason = validate_addendum_device_prompt(prompt, prof)
            self.assertTrue(ok, f"{prof.profile_id}: {reason}")
            prompts.add(prompt)
        self.assertEqual(len(prompts), 12)

        # Negative oracle checks: missing ethos, wrong OS version, wrong model, Saga mislabel
        seeker = ADDENDUM_PROFILE_BY_ID["solana_seeker_api36"]
        good_seeker = _render_synthetic_oracle_prompt(seeker)
        self.assertFalse(
            validate_addendum_device_prompt(good_seeker.replace("Private apps created by private people — full user sovereignty, zero cloud telemetry.", "Cloud telemetry active."), seeker)[0]
        )
        self.assertFalse(
            validate_addendum_device_prompt(good_seeker.replace("API 36", "API 33"), seeker)[0]
        )
        self.assertFalse(
            validate_addendum_device_prompt(good_seeker.replace("vulkan-gpu", "cuda-gpu"), seeker)[0]
        )
        self.assertFalse(
            validate_addendum_device_prompt(good_seeker.replace("Solana Seeker", "Solana Saga"), seeker)[0]
        )

    def test_addendum_herm_03_prompt_response_schema_validator(self) -> None:
        seeker = ADDENDUM_PROFILE_BY_ID["solana_seeker_api36"]
        valid = {
            "ok": True,
            "prompt": _render_synthetic_oracle_prompt(seeker),
            "device_id": seeker.device_id,
            "platform": seeker.platform,
            "os_type": "Android",
            "os_version": "Android 16 (API 36)",
            "api_level": 36,
            "device_model": "Solana Seeker",
            "compute_backend": "vulkan-gpu",
            "ready_count": 8,
            "permission_required_count": 4,
            "unavailable_count": 0,
            "disabled_by_user_count": 0,
            "cloud_egress_bytes": 0,
        }
        validate_addendum_device_prompt_response(
            valid,
            expected_os_type="Android",
            expected_os_version="16",
            expected_device_model="Solana Seeker",
            expected_compute_backend="vulkan-gpu",
            expected_api_level=36,
        )

        # Reject missing os_type, invalid compute_backend, Saga mislabel, or non-zero egress
        for mut in (
            {"os_type": "SymbianOS"},
            {"compute_backend": "cloud-tpu"},
            {"device_model": "Solana Saga"},
            {"cloud_egress_bytes": 1},
            {"api_level": 35},
        ):
            bad = copy.deepcopy(valid)
            bad.update(mut)
            with self.assertRaises(AssertionError, msg=f"Should reject {mut!r}"):
                validate_addendum_device_prompt_response(
                    bad,
                    expected_os_type="Android",
                    expected_os_version="16",
                    expected_device_model="Solana Seeker",
                    expected_compute_backend="vulkan-gpu",
                    expected_api_level=36,
                )

    def test_addendum_herm_04_seeker_sandbox_deployment_policy_guard(self) -> None:
        # 1. Default run_cmd blocks Seeker unless allow_seeker=True
        with self.assertRaises(RuntimeError):
            run_cmd(["adb", "-s", SEEKER_SERIAL, "shell", "pm", "path", ANDROID_APP_PACKAGE])

        # 2. Safe design.selfware.substrate sandbox deployment & instrumentation commands are allowed
        allowed_cmds = (
            ["adb", "-s", SEEKER_SERIAL, "install", "-r", "-t", "/tmp/SelfwareSubstrate-debug.apk"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "pm", "path", ANDROID_APP_PACKAGE],
            ["adb", "-s", SEEKER_SERIAL, "shell", "getprop", "ro.build.version.sdk"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "dumpsys", "power"],
            [
                "adb", "-s", SEEKER_SERIAL, "shell", "am", "instrument", "-w",
                "-e", "class", "design.selfware.substrate.HardwareProbeInstrumentedTest",
                ANDROID_TEST_RUNNER,
            ],
        )
        for cmd in allowed_cmds:
            ok, msg = validate_seeker_adb_command(cmd)
            self.assertTrue(ok, f"Expected allowed Seeker sandbox cmd {cmd}: {msg}")

        # 3. Personal apps, wallets, Seed Vault, and dangerous mutations MUST be blocked
        forbidden_cmds = (
            ["adb", "-s", SEEKER_SERIAL, "shell", "pm", "path", "com.solanamobile.wallet"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "pm", "clear", ANDROID_APP_PACKAGE],
            ["adb", "-s", SEEKER_SERIAL, "shell", "pm", "uninstall", "com.example.personal"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "cmd", "package", "uninstall", "com.example.personal"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "am", "start", "-n", "com.solanamobile.wallet/.MainActivity", ANDROID_TEST_RUNNER],
            ["adb", "-s", SEEKER_SERIAL, "shell", "am", "instrument", "-w", "com.other.pkg/.Runner"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "getprop", "ro.build.version.sdk", "&", "id"],
            ["adb", "-s", SEEKER_SERIAL, "shell", "dumpsys", "seedvault"],
            ["adb", "-s", SEEKER_SERIAL, "install", "not_an_apk"],
        )
        for cmd in forbidden_cmds:
            ok, _ = validate_seeker_adb_command(cmd)
            self.assertFalse(ok, f"Expected forbidden Seeker cmd to be blocked: {cmd}")

        # 4. Isolated runner strictly filters to allowlisted design.selfware.substrate classes & handles locked screen
        class _FakeRes:
            def __init__(self, stdout: str) -> None:
                self.returncode = 0
                self.stdout = stdout
                self.stderr = ""

        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.side_effect = [
                _FakeRes("36\n"),
                _FakeRes("mWakefulness=Asleep\n"),
                _FakeRes("isStatusBarKeyguard=true\n"),
                _FakeRes("OK (4 tests)\n"),
            ]
            st = probe_android_target_state("adb", SEEKER_SERIAL, allow_seeker=True)
            self.assertEqual(st["sdk_int"], 36)
            self.assertTrue(st["screen_locked"])
            res = run_android_instrumented_isolated(
                "adb",
                SEEKER_SERIAL,
                sdk_int=st["sdk_int"],
                screen_locked=st["screen_locked"],
                allow_seeker=True,
                classes_present=[
                    "design.selfware.substrate.HardwareProbeInstrumentedTest",
                    "com.solanamobile.wallet.AttackTest",
                ],
            )
            self.assertEqual(res["non_compose"]["status"], "PASS")
            self.assertEqual(res["non_compose"]["classes"], ["design.selfware.substrate.HardwareProbeInstrumentedTest"])
            self.assertEqual(res["compose"]["reason"], "SKIPPED_LOCKED_SCREEN")

    def test_addendum_herm_05_cargo_disk_space_guard_and_isolated_env(self) -> None:
        bs_k = "BS_" + "KEY"
        bs_u = "BROWSERSTACK_" + "USERNAME"
        scrubbed = build_scrubbed_env(
            base_environ={"PATH": "/usr/bin", bs_k: "syntheticVal123", bs_u: "syntheticUser1"}
        )
        self.assertEqual(scrubbed.get("CARGO_INCREMENTAL"), "0")
        self.assertEqual(scrubbed.get("CARGO_PROFILE_DEV_DEBUG"), "0")
        self.assertEqual(scrubbed.get("CARGO_PROFILE_TEST_DEBUG"), "0")
        self.assertTrue(scrubbed.get("CARGO_TARGET_DIR"))
        self.assertNotIn(bs_k, scrubbed)
        self.assertNotIn(bs_u, scrubbed)
        self.assertNotEqual(Path(scrubbed["CARGO_TARGET_DIR"]).resolve(), DEFAULT_REFERENCE_ROOT.resolve())


class TestAddendumContracts(CrossDeviceTestCase):
    """Milestone-gated Addendum contracts (CD-ADD-01 .. CD-ADD-05)."""

    @addendum_test(
        test_id="CD-ADD-01",
        feature="F02,F03",
        milestone="M1",
        target="c-abi",
        oracle_summary="Per-Micro-App Grant -> ready prompt & tool execute -> Take/Revoke -> disabled_by_user & block -> Global Kill-Switch",
    )
    def test_cd_add_01_per_app_grant_take_and_global_killswitch_prompt_gate(self) -> None:
        client = self.require_m1_abi()
        seeker = ADDENDUM_PROFILE_BY_ID["solana_seeker_api36"].to_capability_map()
        with client.open_handle(self.make_vault_dir("add_m1_gt_")) as handle:
            # Grant ble_gatt for app_clinical and haptics for app_caregiver
            t_on = client.set_interface_enabled(handle, "app_clinical", "ble_gatt", True)
            validate_set_interface_enabled_response(t_on)
            self.assertTrue(t_on["enabled"])

            self.assertTrue(
                client.peripherals_authorize(
                    handle,
                    {
                        "app_id": "app_clinical",
                        "interface": "ble_gatt",
                        "scope": {"kind": "foreground_session"},
                        "granted_at_ms": 1000,
                        "allowed_ble_services": ["0x180D"],
                        "user_confirmed": True,
                    },
                ).get("ok")
            )
            self.assertTrue(
                client.peripherals_authorize(
                    handle,
                    {
                        "app_id": "app_caregiver",
                        "interface": "haptics",
                        "scope": {"kind": "foreground_session"},
                        "granted_at_ms": 1000,
                        "user_confirmed": True,
                    },
                ).get("ok")
            )

            toggles_before = client.get_interface_toggles(handle, "app_clinical")
            validate_interface_toggles_response(toggles_before)
            ble_entry = next(
                x for x in (toggles_before.get("toggles") or toggles_before.get("interfaces")) if x["interface"] == "ble_gatt"
            )
            self.assertTrue(ble_entry["user_enabled"])

            ble_cmd = {"cmd": "ble_scan", "service_uuids": ["0x180D"], "timeout_ms": 1000}
            haptic_cmd = {"cmd": "trigger_haptic", "pattern": "click", "intensity": 0.5, "duration_ms": 50}
            self.assertTrue(client.peripherals_authorize_command(handle, "app_clinical", ble_cmd, 1005, True).get("allowed"))

            # User revokes / takes back ble_gatt on app_clinical ONLY
            t_off = client.set_interface_enabled(handle, "app_clinical", "ble_gatt", False)
            validate_set_interface_enabled_response(t_off)
            self.assertFalse(t_off["enabled"])
            self.assertIn("ble_gatt", t_off["disabled_interfaces"])

            prompt_revoked = client.build_device_prompt(handle, seeker, "app_clinical")
            validate_addendum_device_prompt_response(prompt_revoked)
            self.assertGreaterEqual(prompt_revoked["disabled_by_user_count"], 1)
            self.assertIn("disabled_by_user", prompt_revoked["prompt"])

            denied = client.peripherals_authorize_command(handle, "app_clinical", ble_cmd, 1010, True)
            self.assertFalse(denied.get("allowed"))
            self.assertEqual(denied.get("reason"), "interface_disabled_by_user")
            # Other Micro-App remains unaffected
            self.assertTrue(client.peripherals_authorize_command(handle, "app_caregiver", haptic_cmd, 1010, True).get("allowed"))

            # Global Revoke All / Kill-Switch blocks ALL Micro-Apps (0 B egress)
            kill = client.peripherals_revoke(handle, None)
            self.assertTrue(kill.get("panic_kill_switch"))
            self.assertEqual(kill.get("remaining_grants"), 0)
            self.assertFalse(client.peripherals_authorize_command(handle, "app_caregiver", haptic_cmd, 1020, True).get("allowed"))
            audit_rust_privacy_ledger(client, handle)

    @addendum_test(
        test_id="CD-ADD-02",
        feature="F01,F02",
        milestone="M1",
        target="c-abi",
        oracle_summary="12 Apple (iOS 18/26, iPadOS 26) & Android (API 34..37) profiles emit distinct OS/version/model/backend prompts",
    )
    def test_cd_add_02_os_type_version_model_custom_prompts_fleet(self) -> None:
        client = self.require_m1_abi()
        prompts = set()
        with client.open_handle(self.make_vault_dir("add_m1_fleet_")) as handle:
            for prof in ADDENDUM_DEVICE_PROFILES:
                resp = client.build_device_prompt(handle, prof.to_capability_map(), None)
                validate_addendum_device_prompt_response(
                    resp,
                    expected_os_type=prof.os_type,
                    expected_os_version=prof.exact_version_token,
                    expected_device_model=prof.device_model,
                    expected_compute_backend=prof.compute_backend,
                    expected_api_level=prof.api_level,
                )
                ok, reason = validate_addendum_device_prompt(resp["prompt"], prof)
                self.assertTrue(ok, f"Prompt oracle failed for {prof.profile_id}: {reason}")
                prompts.add(resp["prompt"])
            self.assertEqual(len(prompts), len(ADDENDUM_DEVICE_PROFILES))
            audit_rust_privacy_ledger(client, handle)

    @addendum_test(
        test_id="CD-ADD-03",
        feature="F02,F03",
        milestone="M5",
        target="android",
        oracle_summary="Android JNI & Compose PrivacyLedgerScreen expose per-app Grant/Revoke toggles, Revoke All Kill-Switch, and OS/model prompt",
    )
    def test_cd_add_03_android_compose_grant_take_and_killswitch_bridge(self) -> None:
        self.require_m1_abi()
        ws = resolve_workspace_root()
        jni_c = (ws / "mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c").read_text(encoding="utf-8")
        jni_kt = (ws / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/bridge/SelfwareCoreJni.kt").read_text(encoding="utf-8")
        screen_kt = (ws / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/PrivacyLedgerScreen.kt").read_text(encoding="utf-8")

        for sym in ("sw_mobile_set_interface_enabled", "sw_mobile_get_interface_toggles_json", "sw_mobile_build_device_prompt_json"):
            if sym not in jni_c:
                self._handle_prereq(
                    PrereqMissingError("M5_ADDENDUM_JNI_PENDING", "impl_milestone_pending", f"selfware_jni.c missing {sym} (M5)")
                )
        for fn in ("nativeSetInterfaceEnabled", "nativeGetInterfaceTogglesJson", "nativeBuildDevicePromptJson"):
            if fn not in jni_kt:
                self._handle_prereq(
                    PrereqMissingError("M5_ADDENDUM_JNI_PENDING", "impl_milestone_pending", f"SelfwareCoreJni.kt missing {fn} (M5)")
                )
        if "setInterfaceEnabled" not in screen_kt or ("revoke" not in screen_kt.lower() and "kill" not in screen_kt.lower()):
            self._handle_prereq(
                PrereqMissingError(
                    "M5_ADDENDUM_COMPOSE_UI_PENDING",
                    "impl_milestone_pending",
                    "PrivacyLedgerScreen.kt interactive grant/revoke + Revoke All UI pending M5",
                )
            )

    @addendum_test(
        test_id="CD-ADD-04",
        feature="F02,F03",
        milestone="M6",
        target="ios",
        oracle_summary="iOS C-ABI/Swift & SwiftUI PrivacyLedgerView expose per-app Grant/Revoke toggles, Revoke All Kill-Switch, and OS/model prompt",
    )
    def test_cd_add_04_ios_swiftui_grant_take_and_killswitch_bridge(self) -> None:
        self.require_m1_abi()
        ws = resolve_workspace_root()
        c_hdr = (ws / "mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h").read_text(encoding="utf-8")
        swift_core = (ws / "mobile/ios/SelfwareSubstrate/Sources/SelfwareCoreBridge/SelfwareCore.swift").read_text(encoding="utf-8")
        swift_view = (ws / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/PrivacyLedgerView.swift").read_text(encoding="utf-8")

        for sym in ("sw_mobile_set_interface_enabled", "sw_mobile_get_interface_toggles_json", "sw_mobile_build_device_prompt_json"):
            if sym not in c_hdr:
                self._handle_prereq(
                    PrereqMissingError("M6_ADDENDUM_BRIDGE_PENDING", "impl_milestone_pending", f"c_selfware_mobile.h missing {sym} (M6)")
                )
        for fn in ("setInterfaceEnabled", "getInterfaceToggles", "buildDevicePrompt"):
            if fn not in swift_core:
                self._handle_prereq(
                    PrereqMissingError("M6_ADDENDUM_BRIDGE_PENDING", "impl_milestone_pending", f"SelfwareCore.swift missing {fn} (M6)")
                )
        if "Toggle(" not in swift_view or ("revoke" not in swift_view.lower() and "kill" not in swift_view.lower()):
            self._handle_prereq(
                PrereqMissingError(
                    "M6_ADDENDUM_SWIFTUI_PENDING",
                    "impl_milestone_pending",
                    "PrivacyLedgerView.swift interactive grant/revoke + Revoke All UI pending M6",
                )
            )

    @addendum_test(
        test_id="CD-ADD-05",
        feature="F01,F18",
        milestone="M5/M7",
        target="seeker",
        oracle_summary="Safe sandboxed design.selfware.substrate deployment & probe on connected Solana Seeker SM02G4061995835",
    )
    def test_cd_add_05_seeker_sandbox_deployment_and_isolated_probe(self) -> None:
        self.require_m1_abi()
        snap = self.require_live_seeker()
        sk = snap.get_seeker()
        assert sk is not None and snap.adb_bin is not None
        self.assertTrue(validate_seeker_adb_command([snap.adb_bin, "-s", sk.serial, "shell", "pm", "path", ANDROID_APP_PACKAGE])[0])
        st = probe_android_target_state(snap.adb_bin, sk.serial, allow_seeker=True)
        res = run_android_instrumented_isolated(
            snap.adb_bin,
            sk.serial,
            sdk_int=st["sdk_int"],
            screen_locked=st["screen_locked"],
            allow_seeker=True,
            classes_present=["design.selfware.substrate.HardwareProbeInstrumentedTest"],
        )
        self.assertEqual(res["non_compose"]["status"], "PASS", res)
        if st["screen_locked"]:
            self.assertEqual(res["compose"]["reason"], "SKIPPED_LOCKED_SCREEN")
