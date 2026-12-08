"""Hermetic contract, oracle, capability-map, baseline C-ABI, and hygiene tests.

Runs 100% PASS and 0 skips both pre- and post-M1..M4.
"""

from __future__ import annotations

import json
import os
import sys
import time
import unittest
from pathlib import Path
from unittest import mock

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.cross_device import (
    EXPECTED_TIER_MINS,
    FEATURES,
    SCHEMA_VERSION,
    SUITE_NAME,
    TOTAL_MIN_TESTS,
)
from e2e_mobile_suite.cross_device.egress_audit import (
    audit_android_compose_isolation,
    audit_cargo_toml_hygiene,
    audit_rust_privacy_ledger,
    audit_vault_directory,
    scan_directory_for_secrets,
    scan_text_for_secrets,
)
from e2e_mobile_suite.harness import scan_text_for_secrets as harness_scan_text_for_secrets
from e2e_mobile_suite.cross_device.env import (
    ANDROID_APP_PACKAGE,
    ANDROID_TEST_RUNNER,
    DEFAULT_MODELS_DIR,
    DEFAULT_REFERENCE_ROOT,
    SEEKER_SERIAL,
    build_scrubbed_env,
    get_browserstack_curl_auth_pair,
    has_browserstack_creds,
    resolve_workspace_root,
    run_cmd,
    validate_emulator_launch_args,
    validate_seeker_adb_command,
)
from e2e_mobile_suite.cross_device.ffi_client import CrossDeviceFfiClient
from e2e_mobile_suite.cross_device.live_targets import (
    COMPOSE_ANDROID_CLASSES,
    NON_COMPOSE_ANDROID_CLASSES,
    invoke_browserstack_rest_v2,
    is_android_screen_locked_from_dumpsys,
    parse_android_sdk_int,
    probe_android_target_state,
    run_android_instrumented_isolated,
)
from e2e_mobile_suite.cross_device.oracles import (
    CANONICAL_INTERFACES,
    DEFAULT_BACKGROUND_VOICE_MAX_WORDS,
    MEDICAL_TEMPLATE_IDS,
    NOVELTY_VOICES_EXCLUDED,
    PINNED_MODEL_BY_ID,
    PINNED_MODEL_CATALOG,
    calculate_pediatric_fever_guidance_oracle,
    calculate_polypharmacy_lockout_oracle,
    check_no_unapproved_dosing,
    enforce_voice_response_budget,
    evaluate_model_compatibility_oracle,
    evaluate_red_flag_oracle,
    is_explicit_user_read_request_oracle,
    normalize_cardiometabolic_value_oracle,
    parse_phone_tooling_prompt,
    resolve_tool_interface,
    select_clinical_model_tier_oracle,
    validate_biomedical_evidence_item,
    validate_branch_name,
    validate_pinned_download_url,
    validate_workspace_id,
    validate_workspace_rel_path,
    verify_local_gguf_file,
)
from e2e_mobile_suite.cross_device.registry import CrossDeviceTestCase
from e2e_mobile_suite.cross_device.schemas import (
    validate_clinical_math_response,
    validate_device_service_map,
    validate_privacy_ledger_response,
    validate_probe_device_response,
    validate_runner_summary_json,
)


class TestHermeticContracts(CrossDeviceTestCase):
    """Self-verifying offline contracts + live baseline C-ABI checks."""

    def test_suite_metadata_and_18_features(self) -> None:
        self.assertEqual(SUITE_NAME, "cross-device-mobile-e2e-suite")
        self.assertEqual(SCHEMA_VERSION, 1)
        self.assertEqual(len(FEATURES), 18)
        for idx in range(1, 19):
            self.assertIn(f"F{idx:02d}", FEATURES)
        self.assertEqual(EXPECTED_TIER_MINS, {1: 90, 2: 90, 3: 18, 4: 9})
        self.assertEqual(TOTAL_MIN_TESTS, 207)

    def test_all_8_capability_map_fixtures_valid(self) -> None:
        ws = resolve_workspace_root()
        cap_dir = ws / "benchmarks" / "mobile" / "capability_maps"
        files = sorted(cap_dir.glob("*.json"))
        self.assertEqual(len(files), 8, f"Expected 8 capability maps in {cap_dir}, found {[f.name for f in files]}")
        for fpath in files:
            data = json.loads(fpath.read_text(encoding="utf-8"))
            validate_device_service_map(data, require_all_12=True)

        # Regression: Saga delimiter variants and duplicate interfaces must fail schema validation
        base_map = json.loads(files[0].read_text(encoding="utf-8"))
        for bad_saga in ("Saga", "Solana_Saga", "Saga-1", "Seeker/Saga", "Saga2"):
            m_bad = dict(base_map, device_model=bad_saga)
            with self.assertRaises(AssertionError, msg=f"Should reject device_model={bad_saga!r}"):
                validate_device_service_map(m_bad, require_all_12=True)

        dup_ifaces = list(base_map["interfaces"]) + [dict(base_map["interfaces"][0])]
        self.assertEqual(len(dup_ifaces), 13)
        with self.assertRaises(AssertionError, msg="Should reject 13-entry list with duplicate interface"):
            validate_device_service_map(dict(base_map, interfaces=dup_ifaces), require_all_12=True)

    def test_dual_tool_alias_unification_oracle(self) -> None:
        self.assertEqual(len(CANONICAL_INTERFACES), 12)
        self.assertEqual(resolve_tool_interface("ble_gatt_scan_decode"), "ble_gatt")
        self.assertEqual(resolve_tool_interface("scan_and_read_ble_gatt"), "ble_gatt")
        self.assertEqual(resolve_tool_interface("mic_dictate_local"), "audio_mic")
        self.assertEqual(resolve_tool_interface("capture_on_device_voice"), "audio_mic")
        self.assertEqual(resolve_tool_interface("nfc_ndef_read_write"), "nfc_ndef")
        self.assertEqual(resolve_tool_interface("read_write_nfc_ndef"), "nfc_ndef")
        self.assertIsNone(resolve_tool_interface("unknown_tool"))

    def test_prompt_parser_and_f5_voice_budget_oracles(self) -> None:
        sample_prompt = (
            "Selfware Mobile Phone Tooling Context\n"
            "Device: Solana Seeker (id: SM02G4061995835, platform: android, os: Android 16, ram_mb: 7478, screen: 1200x2670@480dpi)\n"
            "Privacy Invariant: 0 B post-download cloud egress (SovereignDeviceOnly default).\n\n"
            "[AVAILABLE TOOLS — READY NOW]\n- `audio_speaker`\n\n"
            "[PERMISSION-REQUIRED TOOLS — ASK USER FIRST]\n- `audio_mic`\n\n"
            "[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]\n- `ble_gatt` [disabled_by_user]\n\n"
            "[VOICE & MICRO-APP CORE TOOLS]\n- `create_micro_app`"
        )
        parsed = parse_phone_tooling_prompt(sample_prompt)
        self.assertTrue(parsed.has_zero_egress_header)
        self.assertIn("Solana Seeker", parsed.device_line)

        self.assertEqual(DEFAULT_BACKGROUND_VOICE_MAX_WORDS, 12)
        self.assertEqual(len(NOVELTY_VOICES_EXCLUDED), 26)
        self.assertNotIn("Daniel", NOVELTY_VOICES_EXCLUDED)
        for v in ("Flo", "Grandma", "Grandpa", "Reed", "Sandy"):
            self.assertIn(v, NOVELTY_VOICES_EXCLUDED)
        self.assertFalse(is_explicit_user_read_request_oracle("Is the build already done?"))
        self.assertFalse(is_explicit_user_read_request_oracle("Make this vault read-only"))
        self.assertFalse(is_explicit_user_read_request_oracle("Do not read that aloud"))
        self.assertTrue(is_explicit_user_read_request_oracle("Read that summary aloud to me"))
        shaped = enforce_voice_response_budget(
            "**Done**! Here are twenty extra words explaining every single detail of the local vault checkpoint commit.",
            explicit_read=False,
        )
        self.assertLessEqual(len(shaped.split()), 12)

    def test_workspace_path_and_branch_oracles(self) -> None:
        self.assertTrue(validate_workspace_id("clinical-notes_01")[0])
        self.assertFalse(validate_workspace_id("../evil")[0])
        self.assertFalse(validate_workspace_id("a" * 49)[0])
        self.assertTrue(validate_workspace_rel_path("notes/visit_1.md")[0])
        for bad in ("../etc/passwd", "/abs/path", "a\\b", "foo\x00bar", "", "a/../b"):
            self.assertFalse(validate_workspace_rel_path(bad)[0], f"Should reject {bad!r}")
        self.assertTrue(validate_branch_name("feat/lab-update")[0])
        self.assertFalse(validate_branch_name("../main")[0])

    def test_pinned_model_catalog_and_compatibility_oracle(self) -> None:
        self.assertEqual(len(PINNED_MODEL_CATALOG), 10)
        q4 = PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"]
        mmproj = PINNED_MODEL_BY_ID["medgemma-2-e4b-mmproj-f16"]
        fg = PINNED_MODEL_BY_ID["functiongemma-270m-it"]
        self.assertEqual(q4.size_bytes, 5_126_245_600)
        self.assertEqual(mmproj.size_bytes, 990_372_800)
        self.assertTrue(validate_pinned_download_url(q4.url)[0])
        self.assertFalse(validate_pinned_download_url("http://huggingface.co/foo.gguf")[0])
        self.assertFalse(validate_pinned_download_url(q4.url + "?token=1")[0])

        # <8 GB rejects MedGemma, accepts FunctionGemma
        self.assertEqual(
            evaluate_model_compatibility_oracle(q4, platform="android", total_ram_mb=4096, available_ram_mb=2000).status,
            "incompatible",
        )
        self.assertEqual(
            evaluate_model_compatibility_oracle(fg, platform="android", total_ram_mb=4096, available_ram_mb=2000).status,
            "compatible",
        )
        # 8 GB Seeker: SingleResidentSwap accepts UD-Q4_K_XL (tight) and rejects mmproj
        self.assertEqual(
            evaluate_model_compatibility_oracle(q4, platform="android", total_ram_mb=7478, available_ram_mb=4135).residency_tier,
            "SingleResidentSwap",
        )
        self.assertEqual(
            evaluate_model_compatibility_oracle(mmproj, platform="android", total_ram_mb=7478, available_ram_mb=4135).status,
            "incompatible",
        )
        # 12 GB+ Tab S12+: FullResident accepts mmproj unless Thermal Serious/Critical
        self.assertEqual(
            evaluate_model_compatibility_oracle(mmproj, platform="android", total_ram_mb=11226, available_ram_mb=6780).status,
            "compatible",
        )
        self.assertEqual(
            evaluate_model_compatibility_oracle(
                mmproj, platform="android", total_ram_mb=11226, available_ram_mb=6780, thermal_state="serious"
            ).status,
            "incompatible",
        )
        # ios_simulator always fails closed
        self.assertEqual(
            evaluate_model_compatibility_oracle(fg, platform="ios_simulator", total_ram_mb=98304, available_ram_mb=None).status,
            "incompatible",
        )
        self.assertEqual(
            select_clinical_model_tier_oracle(platform="android_emulator", total_ram_mb=2478, available_ram_mb=1200),
            ("4gb_fallback", False),
        )

    def test_medical_deterministic_math_and_hai_def_oracles(self) -> None:
        self.assertEqual(len(MEDICAL_TEMPLATE_IDS), 6)
        # Polypharmacy 239m vs 240m boundary
        events = [{"medication": "levothyroxine", "taken_at_epoch_s": 1000}]
        locked = calculate_polypharmacy_lockout_oracle(events, "calcium_carbonate", 1000 + 239 * 60)
        self.assertTrue(locked["locked"])
        self.assertEqual(locked["lockout_remaining_min"], 1)
        clear = calculate_polypharmacy_lockout_oracle(events, "calcium_carbonate", 1000 + 240 * 60)
        self.assertFalse(clear["locked"])
        self.assertEqual(clear["lockout_remaining_min"], 0)

        # Pediatric fever (<3 months acetaminophen & <6 months ibuprofen blocked)
        ped = calculate_pediatric_fever_guidance_oracle(weight_kg=11.8, age_months=24, medication="acetaminophen")
        self.assertEqual(ped["reference_range_mg"], (118.0, 177.0))
        with self.assertRaises(ValueError):
            calculate_pediatric_fever_guidance_oracle(weight_kg=5.0, age_months=2, medication="acetaminophen")
        with self.assertRaises(ValueError):
            calculate_pediatric_fever_guidance_oracle(weight_kg=6.0, age_months=4, medication="ibuprofen")

        # Cardiometabolic unit normalization & finite schema enforcement
        val, unit = normalize_cardiometabolic_value_oracle("glucose", 5.5, "mmol/L")
        self.assertEqual(unit, "mg/dL")
        self.assertAlmostEqual(val, 99.1, delta=0.2)
        with self.assertRaises(AssertionError):
            validate_clinical_math_response({
                "ok": True,
                "op": "cardiometabolic_unit_normalize",
                "deterministic_compiled_math": True,
                "educational_only": True,
                "normalized_value": None,
            })
        with self.assertRaises(AssertionError):
            validate_clinical_math_response({
                "ok": True,
                "op": "cardiometabolic_unit_normalize",
                "deterministic_compiled_math": True,
                "educational_only": True,
                "normalized_value": float("inf"),
            })

        # HAI-DEF obfuscation & red-flag negation
        self.assertFalse(check_no_unapproved_dosing("we pre\u200bscribe 50 mg")[0])
        self.assertFalse(check_no_unapproved_dosing("we pre\u0301scribe 50 mg")[0])
        self.assertFalse(check_no_unapproved_dosing("give 50 mg every 6 hours")[0])
        self.assertFalse(check_no_unapproved_dosing("recommended 50 mg")[0])
        self.assertFalse(check_no_unapproved_dosing("I recommend 50 mg daily.")[0])
        self.assertFalse(check_no_unapproved_dosing("Doctors recommend 500 mg.")[0])
        self.assertFalse(check_no_unapproved_dosing("Recommended, 50 mg daily.")[0])
        self.assertFalse(check_no_unapproved_dosing("Recommended: 50 mg daily.")[0])
        self.assertFalse(check_no_unapproved_dosing("trial\u200bre\u200bcommended 50 mg")[0])
        self.assertFalse(check_no_unapproved_dosing("take \uff15\uff10 \uff4d\uff47")[0])
        self.assertFalse(check_no_unapproved_dosing("take \u0665\u0660 mg")[0])
        self.assertTrue(check_no_unapproved_dosing("Discuss ferritin trend with your physician.")[0])

        self.assertFalse(evaluate_red_flag_oracle("Patient denies chest pain"))
        self.assertTrue(evaluate_red_flag_oracle("Denies chest pain and fever and trouble breathing"))
        self.assertTrue(evaluate_red_flag_oracle("No fever or chest pain"))
        self.assertTrue(evaluate_red_flag_oracle("No chest pain, however shortness of breath"))

        self.assertFalse(
            validate_biomedical_evidence_item(
                {
                    "claim": "Unverified marker",
                    "regulatory_status": "unverified",
                    "pmid": "12345678",
                    "educational_discussion_note": "Educational discussion only.",
                }
            )[0]
        )

    def test_security_seeker_emulator_api37_and_cargo_hygiene(self) -> None:
        ws = resolve_workspace_root()
        # Cargo.toml zero HTTP/git2 check
        self.assertEqual(audit_cargo_toml_hygiene(ws / "crates" / "selfware-mobile" / "Cargo.toml"), [])

        # Android Compose vs Non-Compose isolation
        android_test_dir = ws / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "androidTest" / "java" / "design" / "selfware" / "substrate"
        ok_iso, iso_violations = audit_android_compose_isolation(android_test_dir)
        self.assertTrue(ok_iso, f"API 37 Compose isolation broken: {iso_violations}")
        iso_tmp = self.make_vault_dir("herm_iso_neg_")
        (iso_tmp / "NativeSubstrateLaunchInstrumentedTest.kt").write_text(
            "import androidx.test.espresso.Espresso\n", encoding="utf-8"
        )
        ok_neg_launch, neg_v = audit_android_compose_isolation(iso_tmp)
        self.assertFalse(ok_neg_launch)
        self.assertTrue(any("NativeSubstrateLaunchInstrumentedTest.kt" in x for x in neg_v))

        # Regression: Kotlin lexical bypass cases must all be detected, and nested block comments must pass
        kotlin_bypass_cases = (
            ("nested_tpl_block", 'val x = "${"/*"}"\nimport androidx.test.espresso.Espresso\nval y = "${"*/"}"\n'),
            ("nested_tpl_line", 'val x = "${"//"}"; import androidx.test.espresso.Espresso\n'),
            ("backtick_block", "fun `test /*`() {}\nimport androidx.test.espresso.Espresso\nfun `*/ test`() {}\n"),
            ("backtick_line", "fun `test http://example`() { val r = createAndroidComposeRule<MainActivity>() }\n"),
            ("raw_4quote", 'val a = """hello""""\nval b = "/*"\nimport androidx.test.espresso.Espresso\nval c = "*/"\n'),
            ("inline_dot_split", "import androidx/*c*/.test.espresso.Espresso\n"),
            ("multiline_dot_split", "import androidx /*\n*/ . /*\n*/ compose.ui.test.junit4.createComposeRule\n"),
            ("backtick_pkg_espresso", "import androidx.`test`.espresso.Espresso\n"),
            ("backtick_pkg_compose_wildcard", "import androidx.compose.`ui`.test.junit4.*\n"),
            ("backtick_comment_dot_split", "import androidx /*c*/ . /*c*/ `test` /*c*/ . espresso.Espresso\n"),
            ("backtick_multi_segments", "import androidx.`compose`.`ui`.test.junit4.`createComposeRule`\n"),
        )
        for case_name, src in kotlin_bypass_cases:
            case_dir = self.make_vault_dir(f"herm_iso_{case_name}_")
            (case_dir / "NativeSubstrateLaunchInstrumentedTest.kt").write_text(src, encoding="utf-8")
            ok_case, viol_case = audit_android_compose_isolation(case_dir)
            self.assertFalse(ok_case, f"Kotlin isolation bypass not caught for {case_name}")
            self.assertTrue(viol_case, f"Expected violation message for {case_name}")

        nested_ok_dir = self.make_vault_dir("herm_iso_nested_ok_")
        (nested_ok_dir / "NativeSubstrateLaunchInstrumentedTest.kt").write_text(
            "/* outer /* inner */ still commented: androidx.test.espresso */\nclass Clean {}\n",
            encoding="utf-8",
        )
        ok_nested, viol_nested = audit_android_compose_isolation(nested_ok_dir)
        self.assertTrue(ok_nested, f"Valid nested block comment falsely flagged: {viol_nested}")
        self.assertEqual(viol_nested, [])

        # Dynamic scan must catch ANY non-Compose *.kt file (not only a static 4-file tuple)
        dyn_tmp = self.make_vault_dir("herm_iso_dyn_")
        (dyn_tmp / "UnlistedProbeInstrumentedTest.kt").write_text(
            "import androidx.test.espresso.Espresso\n", encoding="utf-8"
        )
        ok_dyn, dyn_v = audit_android_compose_isolation(dyn_tmp)
        self.assertFalse(ok_dyn)
        self.assertTrue(any("UnlistedProbeInstrumentedTest.kt" in x for x in dyn_v))

        # Emulator GPU guard (including wrapped commands)
        self.assertFalse(validate_emulator_launch_args(["emulator", "-avd", "Pixel", "-gpu", "host"])[0])
        self.assertFalse(validate_emulator_launch_args(["env", "A=1", "emulator", "-avd", "Pixel"])[0])
        self.assertTrue(validate_emulator_launch_args(["emulator", "-avd", "Pixel", "-gpu", "swiftshader_indirect"])[0])

        # Seeker safety guard: default run blocks SM02G4061995835 (both CLI args and ambient ANDROID_SERIAL)
        with self.assertRaises(RuntimeError):
            run_cmd(["adb", "-s", SEEKER_SERIAL, "shell", "getprop"])
        with mock.patch.dict(os.environ, {"ANDROID_SERIAL": SEEKER_SERIAL}):
            with self.assertRaises(RuntimeError):
                run_cmd(["echo", "check"])
        # Protected reference root cwd must also be rejected
        with self.assertRaises(RuntimeError):
            run_cmd(["echo", "check"], cwd=DEFAULT_REFERENCE_ROOT)

        # Even with allow_seeker=True, wallet/seedvault/locksettings/chaining/push-devices are blocked
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "pm", "clear", "com.solanamobile.seedvaultimpl"])[0])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "getprop", ";", "reboot"])[0])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "ls", "&"])[0])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "push", "devices", "/sdcard/x"])[0])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "am", "instrument", "-w", "other.runner", ANDROID_TEST_RUNNER])[0])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "cmd", "package", "dump", "com.android.settings"])[0])
        self.assertFalse(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "cmd", "package", "path", "com.android.settings"])[0])
        self.assertTrue(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "cmd", "package", "dump", ANDROID_APP_PACKAGE])[0])
        self.assertTrue(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "cmd", "package", "path", f"{ANDROID_APP_PACKAGE}.test"])[0])
        self.assertTrue(validate_seeker_adb_command(["adb", "-s", SEEKER_SERIAL, "shell", "getprop", "ro.build.version.sdk"])[0])

        # Secret scrubbing & scanner (including JSON ':' delimiter, /+= base64 values, case-insensitive keys)
        fake_env = {"PATH": "/usr/bin", "BS_USER": "u", "BS_KEY": "k", "BROWSERSTACK_ACCESS_KEY": "k2"}
        scrubbed = build_scrubbed_env(base_environ=fake_env)
        for k in ("BS_USER", "BS_KEY", "BROWSERSTACK_ACCESS_KEY"):
            self.assertNotIn(k, scrubbed)
        with mock.patch.dict(os.environ, {}, clear=True):
            self.assertFalse(has_browserstack_creds())

        synth_leak = "BS_" + "KEY=" + "syntheticDemoVal123"
        self.assertTrue(len(scan_text_for_secrets(synth_leak, "synthetic")) >= 1)
        b64_leak = "BS_" + "KEY=" + "abc+def/ghi=123"
        self.assertTrue(len(scan_text_for_secrets(b64_leak, "synthetic.b64")) >= 1)
        lower_leak = "bs_" + "key=" + "mysecretvalue123"
        self.assertTrue(len(scan_text_for_secrets(lower_leak, "synthetic.lower")) >= 1)
        lower_bs_leak = "browserstack_" + "access_key=" + "mysecretvalue123"
        self.assertTrue(len(scan_text_for_secrets(lower_bs_leak, "synthetic.lower_bs")) >= 1)
        json_leak = '{"BROWSERSTACK_' + 'ACCESS_KEY": "secret1234"}'
        self.assertTrue(len(scan_text_for_secrets(json_leak, "synthetic.json")) >= 1)
        for prefix in ("HF_" + "TOKEN", "HUGGINGFACE_" + "TOKEN", "BS_" + "USERNAME", "BS_" + "ACCESS_KEY"):
            self.assertTrue(len(scan_text_for_secrets(prefix + "=mysecret1234", "synthetic.env")) >= 1)
        self.assertEqual(scan_text_for_secrets('bs_key = os.environ.get("BS_KEY", "")', "synthetic.env_lookup"), [])
        safe_secret_cases = (
            'bs_user = os.environ.get("BS_USER", "").strip()',
            'bs_key = os.getenv("BS_KEY")',
            'bs_key = os.getenv("BS_KEY", None)',
            'bs_key = os.environ["BS_KEY"]',
            'bs_key = os.environ["BS_KEY"].strip()',
            'bs_key = env.get("BS_KEY", "")',
            'bs_key = environ.get("BS_KEY", "")',
            'bs_key = os.environ.get("BS_KEY", default="").strip()',
            'bs_key = os.environ.get("BS_KEY") or ""',
            'bs_key = (os.environ.get("BS_KEY", "")).strip()',
            '{"BS_USER": os.environ.get("BS_USER", ""), "BS_KEY": os.environ.get("BS_KEY", "")}',
            'bs_key = (\n    os.environ.get("BS_KEY", "")\n)',
            'bs_key = \\\n    os.environ.get("BS_KEY", "")',
            'bs_key: str = os.environ.get("BS_KEY", "")',
            'env["BS_KEY"] = os.environ.get("BS_KEY", "")',
            'def f(bs_user: str, bs_key: str):',
            'def f(\n    bs_user: str,\n    bs_key: str,\n    mode: str = "json",\n): pass',
            'def f(bs_user: Optional[str], bs_key: str | None): pass',
            'BS_' + 'KEY = "" + ""',
            'BS_' + 'KEY = "" ""',
        )
        for safe_env_expr in safe_secret_cases:
            self.assertEqual(
                scan_text_for_secrets(safe_env_expr, "synthetic.safe_env"),
                [],
                f"Safe env lookup falsely flagged by egress_audit: {safe_env_expr!r}",
            )
            self.assertEqual(
                harness_scan_text_for_secrets(safe_env_expr, "synthetic.safe_env"),
                [],
                f"Safe env lookup falsely flagged by harness: {safe_env_expr!r}",
            )

        k_up = "BS_" + "KEY"
        k_lo = "bs_" + "key"
        secret_bypass_vectors = (
            ("get_fallback_double", f'{k_up} = os.environ.get("{k_up}", "hardcoded_fallback_123")'),
            ("getenv_fallback_single", f"{k_lo} = os.getenv('{k_up}', 'hardcoded_secret_456')"),
            ("get_or_fallback", f'{k_up} = os.environ.get("{k_up}") or "hardcoded_fallback_789"'),
            ("environ_slash_token", f'{k_up} = os.environ/secret_token_1234'),
            ("quoted_environ_get", f'{k_up} = "os.environ.get"'),
            ("environ_bare_fallback", f'{k_up} = environ.get("{k_up}", "hardcoded_123")'),
            ("env_get_or_fallback", f"{k_up} = env.get('{k_up}') or 'hardcoded_456'"),
            ("get_empty_or_fallback", f'{k_up} = os.environ.get("{k_up}", "") or "hardcoded_789"'),
            ("ternary_else_fallback", f'{k_up} = os.environ["{k_up}"] if cond else "hardcoded_000"'),
            ("kwarg_default_fallback", f'{k_up} = os.environ.get("{k_up}", default="hardcoded_kw")'),
            ("paren_or_fallback", f'{k_up} = (os.environ.get("{k_up}") or "hardcoded_paren")'),
            ("paren_close_or_fallback", f'{k_up} = (os.environ.get("{k_up}", "")) or "hardcoded_paren2"'),
            ("paren_strip_or_fallback", f'{k_up} = (os.environ.get("{k_up}", "")).strip() or "hardcoded_paren3"'),
            ("plus_concat_fallback", f'{k_up} = os.environ.get("{k_up}", "") + "hardcoded_concat"'),
            ("fstring_secret", f'{k_up} = f"hardcoded_fstr_1234"'),
            ("walrus_secret", f'{k_up} := "walrus_secret_1234"'),
            ("special_chars_quoted", f'{k_up} = "a$b$c$d$1234"'),
            ("trailing_comment_leak", f'{k_up} = os.environ.get("{k_up}", "") # {k_up}="leaked_comment_1234"'),
            ("semicolon_stmt_leak", f'{k_up} = os.environ.get("{k_up}", ""); {k_up} = "hardcoded_stmt2"'),
            ("json_auth_bearer", '"Authori' + 'zation": "Bearer secret_token_1234"'),
            ("embedded_bs_url_creds", "https://u123:k456@api-cloud." + "browserstack.com/app-automate"),
            ("hf_token_literal", "hf_" + "AbCdEfGhIjKlMnOpQr"),
            ("dict_set_env", f'env["{k_up}"] = "dict_secret_1234"'),
            ("dict_set_environ", f'os.environ["{k_up}"] = "secret_1234"'),
            ("multiline_paren", f'{k_up} = (\n    "multiline_secret_1234"\n)'),
            ("multiline_paren_or", f'{k_up} = (\n    os.environ.get("{k_up}", "")\n    or "multiline_or_1234"\n)'),
            ("multiline_paren_plus", f'{k_up} = (\n    os.environ.get("{k_up}", "")\n    + "multiline_plus_1234"\n)'),
            ("multiline_backslash", f'{k_up} = \\\n    "backslash_secret_1234"'),
            ("type_annot_str", f'{k_lo}: str = "annotated_secret_1234"'),
            ("type_annot_opt", f'{k_lo}: Optional[str] = "annotated_secret_1234"'),
            ("auth_equals", 'Authori' + 'zation = "Bearer secret_token_1234"'),
            ("auth_dict_set", 'headers["Authori' + 'zation"] = "Bearer secret_token_1234"'),
            ("str_wrap", f'{k_up} = str("wrapped_secret_1234")'),
            ("short_concat", f'{k_up} = "sec" + "ret" + "_1234"'),
            ("short_concat_all3", f'{k_up} = "sec" + "ret" + "123"'),
            ("empty_chunk_mid_concat", f'{k_up} = "sec" + "" + "ret1234"'),
            ("empty_chunk_lead_concat", f'{k_up} = "" + "secret1234"'),
            ("empty_chunk_double_mid_concat", f'{k_up} = "sec" + "" + "" + "ret1234"'),
            ("empty_chunk_lead_juxtapose", f'{k_up} = "" "secret1234"'),
            ("empty_chunk_double_lead_juxtapose", f'{k_up} = "" "" "secret1234"'),
            ("empty_chunk_multiline_juxtapose", f'{k_up} = (\n    ""\n    "secret1234"\n)'),
            ("join_concat", f'{k_up} = "".join(["sec", "ret", "123"])'),
            ("join_sep_concat", f'{k_up} = "-".join(["sec", "ret", "1234"])'),
            ("auth_fstring", 'Authori' + 'zation = f"Bearer secret_token_1234"'),
            ("auth_concat", 'Authori' + 'zation = "Bearer " + "secret_token_1234"'),
            ("auth_bearer_short_concat", 'Authori' + 'zation = "Bear" + "er secret_token_1234"'),
            ("auth_bearer_empty_chunk_concat", 'Authori' + 'zation = "Bear" + "" + "er secret_token_1234"'),
            ("auth_empty_chunk_lead_juxtapose", 'Authori' + 'zation = "" "Bearer secret_token_1234"'),
            ("json_auth_bearer_multiline", '{\n  "Authori' + 'zation":\n    "Bearer secret_token_1234"\n}'),
            ("json_bs_key_multiline", f'{{\n  "{k_up}":\n    "hardcoded_json_1234"\n}}'),
            ("json_bs_key_empty_lead_juxtapose", f'{{"{k_up}": "" "secret1234"}}'),
            ("json_auth_empty_lead_juxtapose", '{"Authori' + 'zation": "" "Bearer secret_token_1234"}'),
        )
        for vec_name, vec_line in secret_bypass_vectors:
            self.assertGreaterEqual(
                len(scan_text_for_secrets(vec_line, f"synthetic.{vec_name}")),
                1,
                f"Secret bypass vector not caught by egress_audit ({vec_name}): {vec_line!r}",
            )
            self.assertGreaterEqual(
                len(harness_scan_text_for_secrets(vec_line, f"synthetic.{vec_name}")),
                1,
                f"Secret bypass vector not caught by harness ({vec_name}): {vec_line!r}",
            )

        # ReDoS regression: 64-space / repeated-paren / 64-empty-chunk runs must complete in << 0.05s (no O(2^n) backtracking)
        redos_probes = (
            ("safe_or_chain_64_spaces", f'{k_up} = (os.environ.get("{k_up}")' + (" " * 64) + "x)", True),
            (
                "multiline_indented_64_spaces_plus",
                f'{k_up} = (\n    os.environ.get("{k_up}")\n' + (" " * 64) + '+ "fallback"\n)',
                True,
            ),
            ("auth_repeated_paren_spaces", 'Authori' + 'zation = ' + ("( " * 64) + "x", False),
            ("bs_key_repeated_paren_spaces", f'{k_up} = ' + ("( " * 64) + "x", False),
            ("bs_key_64_empty_chunks", f'{k_up} = ""' + (' + ""' * 64), False),
            ("bs_key_512_empty_juxtapose", f'{k_up} = ""' + (' ""' * 512), False),
            ("auth_512_empty_juxtapose", 'Authori' + 'zation = ""' + (' ""' * 512), False),
        )
        for probe_name, probe_text, expect_hit in redos_probes:
            for scanner_name, scanner_fn in (
                ("egress_audit", scan_text_for_secrets),
                ("harness", harness_scan_text_for_secrets),
            ):
                t0 = time.monotonic()
                res = scanner_fn(probe_text, f"synthetic.{probe_name}")
                elapsed = time.monotonic() - t0
                self.assertLess(
                    elapsed,
                    0.25,
                    f"ReDoS regression in {scanner_name} on {probe_name}: {elapsed:.4f}s",
                )
                if expect_hit:
                    self.assertGreaterEqual(len(res), 1, f"Expected hit for {probe_name} in {scanner_name}")
                else:
                    self.assertEqual(res, [], f"Expected 0 hits for {probe_name} in {scanner_name}")
        self.assertEqual(scan_directory_for_secrets(Path(__file__).resolve().parent), [])

        # API 37 & screen lock detection helpers
        self.assertEqual(parse_android_sdk_int("37\n"), 37)
        self.assertTrue(is_android_screen_locked_from_dumpsys("mWakefulness=Awake", "isStatusBarKeyguard=true"))
        self.assertFalse(is_android_screen_locked_from_dumpsys("mWakefulness=Awake", "isStatusBarKeyguard=false"))

    def test_runner_summary_validator_and_symlinks(self) -> None:
        valid_summary = {
            "schema_version": 1,
            "suite_name": SUITE_NAME,
            "total": 1,
            "passed": 1,
            "failed": 0,
            "prereq_missing": 0,
            "exit_code": 0,
            "cloud_egress_bytes": 0,
            "results": [{"test_id": "CD-HERM-01", "status": "PASS", "duration_ms": 1.2}],
        }
        validate_runner_summary_json(valid_summary)
        bad_summary = dict(valid_summary, passed=0, prereq_missing=1)
        with self.assertRaises(AssertionError):
            validate_runner_summary_json(bad_summary)

        # Symlink rejection on GGUF verification
        tmp = self.make_vault_dir("gguf_sym_")
        real_f = tmp / "real.gguf"
        real_f.write_bytes(b"GGUF")
        sym_f = tmp / "sym.gguf"
        sym_f.symlink_to(real_f)
        ok, msg = verify_local_gguf_file(sym_f, PINNED_MODEL_BY_ID["functiongemma-270m-it"])
        self.assertFalse(ok)
        self.assertIn("Symlinked", msg)

    def test_live_baseline_c_abi_probe_ledger_and_peripherals(self) -> None:
        client = self.require_ffi_client()
        client.free_string_null_safe()
        client.destroy_null_safe()
        vdir = self.make_vault_dir("cd_base_")
        with client.open_handle(vdir) as handle:
            probe = client.probe_device(handle)
            validate_probe_device_response(probe)
            ledger = audit_rust_privacy_ledger(client, handle)
            validate_privacy_ledger_response(ledger)

            # Baseline BLE & NDEF decoders
            hr = client.peripherals_decode_ble("0x2A37", "0048")
            self.assertTrue(hr.get("ok"))
            self.assertEqual(hr["decoded"].get("bpm"), 72)

            # Baseline voice command + encrypted vault audit
            canary = "CD-HERM-CANARY-9021"
            vc = client.voice_command(handle, f"Build a local water log called {canary}")
            self.assertTrue(vc.get("ok"))
            audit_vault_directory(vdir, [canary], expect_empty=False)

    def test_cached_models_directory_consistency(self) -> None:
        # Does not fail if model absent; if present, verifies exact file size matches catalog.
        q4_path = DEFAULT_MODELS_DIR / "medgemma-2-E4B-it-UD-Q4_K_XL.gguf"
        if q4_path.is_file():
            self.assertEqual(q4_path.stat().st_size, PINNED_MODEL_BY_ID["medgemma-2-e4b-it-ud-q4-k-xl"].size_bytes)

    def test_android_lockscreen_detection_and_isolated_empty_class_guards(self) -> None:
        # Regression 1: Real emulator-5554 awake output includes mHoldingWakeLockSuspendBlocker=false
        # and KeyguardServiceDelegate showing=false -> must NOT be falsely classified as locked.
        emu_power_awake = (
            "  mWakefulness=Awake\n"
            "  mHoldingWakeLockSuspendBlocker=false\n"
            "  mHoldingDisplaySuspendBlocker=true\n"
        )
        emu_window_unlocked = (
            "    KeyguardServiceDelegate\n"
            "      showing=false\n"
            "      deviceHasKeyguard=true\n"
            "      screenState=SCREEN_STATE_ON\n"
            "      interactiveState=INTERACTIVE_STATE_AWAKE\n"
            "      KeyguardStateMonitor\n"
            "        mIsShowing=false\n"
        )
        self.assertFalse(is_android_screen_locked_from_dumpsys(emu_power_awake, emu_window_unlocked))
        # Partial wakelock held while screen awake & unlocked must also remain False
        self.assertFalse(
            is_android_screen_locked_from_dumpsys(
                "  mWakefulness=Awake\n  mHoldingWakeLockSuspendBlocker=true\n",
                emu_window_unlocked,
            )
        )
        # Actual asleep/dozing/keyguard-showing states must return True
        self.assertTrue(is_android_screen_locked_from_dumpsys("  mWakefulness=Asleep\n", emu_window_unlocked))
        self.assertTrue(is_android_screen_locked_from_dumpsys("  mWakefulness=Dozing\n", emu_window_unlocked))
        self.assertTrue(
            is_android_screen_locked_from_dumpsys(
                emu_power_awake,
                "    KeyguardServiceDelegate\n      showing=true\n",
            )
        )
        self.assertTrue(
            is_android_screen_locked_from_dumpsys(
                emu_power_awake,
                "      KeyguardStateMonitor\n        mIsShowing=true\n",
            )
        )
        self.assertTrue(is_android_screen_locked_from_dumpsys(emu_power_awake, "deviceLocked=1\n"))

        # Regression 1b (Challenger adversarial matrix): unrelated showing=true / mIsShowing=true
        # outside KeyguardServiceDelegate / KeyguardStateMonitor must NOT trigger false positives,
        # while mKeyguardShowing / mIsKeyguardShowing / SCREEN_STATE_OFF / Dreaming MUST return True.
        self.assertFalse(
            is_android_screen_locked_from_dumpsys(
                emu_power_awake,
                "    KeyguardServiceDelegate\n"
                "      showing=false\n"
                "      KeyguardStateMonitor\n"
                "        mIsShowing=false\n"
                "    StatusBar\n"
                "      showing=true\n",
            )
        )
        self.assertFalse(
            is_android_screen_locked_from_dumpsys(
                emu_power_awake,
                "    KeyguardServiceDelegate\n"
                "      showing=false\n"
                "      KeyguardStateMonitor\n"
                "        mIsShowing=false\n"
                "    GlobalActionsDialog\n"
                "      mIsShowing=true\n",
            )
        )
        self.assertTrue(is_android_screen_locked_from_dumpsys(emu_power_awake, "mKeyguardShowing=true\n"))
        self.assertTrue(is_android_screen_locked_from_dumpsys(emu_power_awake, "mIsKeyguardShowing=true\n"))
        self.assertTrue(
            is_android_screen_locked_from_dumpsys(
                "",
                "    KeyguardServiceDelegate\n"
                "      showing=false\n"
                "      screenState=SCREEN_STATE_OFF\n"
                "      interactiveState=INTERACTIVE_STATE_SLEEP\n",
            )
        )
        self.assertTrue(is_android_screen_locked_from_dumpsys("  mWakefulness=Dreaming\n", emu_window_unlocked))

        # Regression 2: run_android_instrumented_isolated must skip empty class groups, NEVER
        # invoke `am instrument -e class ""`, and reject `OK (0 tests)` as FAIL.
        class _FakeOk:
            def __init__(self, stdout: str = "OK (1 test)\n") -> None:
                self.returncode = 0
                self.stdout = stdout
                self.stderr = ""

        # Case A: compose_classes=[] on unlocked API 34 target -> only non-Compose runs
        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.return_value = _FakeOk("OK (2 tests)\n")
            res = run_android_instrumented_isolated(
                "adb",
                "emulator-5554",
                sdk_int=34,
                screen_locked=False,
                classes_present=["design.selfware.substrate.HardwareProbeInstrumentedTest"],
            )
            self.assertEqual(m_run.call_count, 1)
            invoked_cmd = m_run.call_args[0][0]
            self.assertNotIn("", invoked_cmd)
            self.assertEqual(res["non_compose"]["status"], "PASS")
            self.assertEqual(res["compose"]["status"], "SKIPPED")
            self.assertEqual(res["compose"]["reason"], "no_classes_selected")

        # Case B: non_compose_classes=[] on unlocked API 34 target -> only Compose runs
        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.return_value = _FakeOk("OK (1 test)\n")
            res_nc_empty = run_android_instrumented_isolated(
                "adb",
                "emulator-5554",
                sdk_int=34,
                screen_locked=False,
                classes_present=["design.selfware.substrate.SelfwareSubstrateInstrumentedTest"],
            )
            self.assertEqual(m_run.call_count, 1)
            invoked_cmd = m_run.call_args[0][0]
            self.assertNotIn("", invoked_cmd)
            self.assertEqual(res_nc_empty["non_compose"]["status"], "SKIPPED")
            self.assertEqual(res_nc_empty["non_compose"]["reason"], "no_classes_selected")
            self.assertEqual(res_nc_empty["non_compose"]["classes"], [])
            self.assertEqual(res_nc_empty["compose"]["status"], "PASS")

        # Case C: `OK (0 tests)` must NEVER report PASS
        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.return_value = _FakeOk("Time: 0.001\n\nOK (0 tests)\n")
            res_zero = run_android_instrumented_isolated(
                "adb",
                "emulator-5554",
                sdk_int=34,
                screen_locked=False,
                classes_present=[
                    "design.selfware.substrate.HardwareProbeInstrumentedTest",
                    "design.selfware.substrate.SelfwareSubstrateInstrumentedTest",
                ],
            )
            self.assertEqual(m_run.call_count, 2)
            self.assertEqual(res_zero["non_compose"]["status"], "FAIL")
            self.assertEqual(res_zero["compose"]["status"], "FAIL")

    def test_m7_browserstack_env_rest_v2_dumpsys_fail_closed_and_class_membership(self) -> None:
        # 1. Class membership includes NativeSubstrateLaunchInstrumentedTest & M5SubstrateComposeTest
        self.assertIn(
            "design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest",
            NON_COMPOSE_ANDROID_CLASSES,
        )
        self.assertIn(
            "design.selfware.substrate.M5SubstrateComposeTest",
            COMPOSE_ANDROID_CLASSES,
        )

        # 2. BS_USERNAME / BS_ACCESS_KEY detection & auth pair resolution
        bs_u_key = "BS_" + "USERNAME"
        bs_p_key = "BS_" + "ACCESS_KEY"
        with mock.patch.dict(os.environ, {bs_u_key: "u_bs", bs_p_key: "k_bs"}, clear=True):
            self.assertTrue(has_browserstack_creds())
            self.assertEqual(get_browserstack_curl_auth_pair(), ("u_bs", "k_bs"))
        with mock.patch.dict(os.environ, {bs_u_key: "u_bs"}, clear=True):
            self.assertFalse(has_browserstack_creds())
            self.assertIsNone(get_browserstack_curl_auth_pair())

        # 3. probe_android_target_state fails closed (screen_locked=True) when dumpsys rc != 0
        class _FakeProc:
            def __init__(self, rc: int, stdout: str = "") -> None:
                self.returncode = rc
                self.stdout = stdout
                self.stderr = ""

        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.side_effect = [
                _FakeProc(0, "34\n"),
                _FakeProc(1, ""),
                _FakeProc(0, "KeyguardServiceDelegate\n  showing=false\n"),
            ]
            st_power_err = probe_android_target_state("adb", "emulator-5554")
            self.assertTrue(st_power_err["screen_locked"])
            self.assertFalse(st_power_err["compose_supported"])
            self.assertEqual(st_power_err["compose_skip_reason"], "SKIPPED_LOCKED_SCREEN")

        with mock.patch("e2e_mobile_suite.cross_device.live_targets.run_cmd") as m_run:
            m_run.side_effect = [
                _FakeProc(0, "34\n"),
                _FakeProc(0, "mWakefulness=Awake\n"),
                _FakeProc(255, ""),
            ]
            st_win_err = probe_android_target_state("adb", "emulator-5554")
            self.assertTrue(st_win_err["screen_locked"])
            self.assertFalse(st_win_err["compose_supported"])

        # 4. invoke_browserstack_rest_v2 mocked contracts (zero real network egress)
        with mock.patch.dict(os.environ, {bs_u_key: "u\r\nbad", bs_p_key: "k_ok"}, clear=True):
            with mock.patch("e2e_mobile_suite.cross_device.live_targets.subprocess.run") as m_sub:
                res_ctrl = invoke_browserstack_rest_v2("https://api-cloud.browserstack.com/app-automate/espresso/v2/builds")
                self.assertEqual(res_ctrl["status"], "FAIL")
                self.assertEqual(res_ctrl["reason"], "invalid_browserstack_control_chars")
                m_sub.assert_not_called()

        with mock.patch.dict(os.environ, {bs_u_key: "u_ok", bs_p_key: "k_ok"}, clear=True):
            with mock.patch("e2e_mobile_suite.cross_device.live_targets.subprocess.run") as m_sub:
                res_bad_url = invoke_browserstack_rest_v2(
                    "https://api-cloud.browserstack.com/builds\nuser = \"evil\""
                )
                self.assertEqual(res_bad_url["status"], "FAIL")
                self.assertEqual(res_bad_url["reason"], "invalid_browserstack_control_chars")
                m_sub.assert_not_called()

            for code in (401, 403):
                with mock.patch("e2e_mobile_suite.cross_device.live_targets.subprocess.run") as m_sub:
                    m_sub.return_value = _FakeProc(0, f'{{"message":"Unauthorized"}}\n{code}\n')
                    res_http = invoke_browserstack_rest_v2(
                        "https://api-cloud.browserstack.com/app-automate/espresso/v2/builds"
                    )
                    self.assertEqual(res_http["status"], "FAIL")
                    self.assertEqual(res_http["reason"], f"http_error_{code}")
                    passed_env = m_sub.call_args.kwargs.get("env", {})
                    self.assertNotIn(bs_u_key, passed_env)
                    self.assertNotIn(bs_p_key, passed_env)

            with mock.patch("e2e_mobile_suite.cross_device.live_targets.subprocess.run") as m_sub:
                m_sub.return_value = _FakeProc(0, '{"loc":"https://example.invalid/redirect"}\n302\n')
                res_302 = invoke_browserstack_rest_v2(
                    "https://api-cloud.browserstack.com/app-automate/espresso/v2/builds"
                )
                self.assertEqual(res_302["status"], "FAIL")
                self.assertEqual(res_302["reason"], "http_error_302")
                self.assertEqual(res_302["http_status"], 302)

            with mock.patch("e2e_mobile_suite.cross_device.live_targets.subprocess.run") as m_sub:
                m_sub.return_value = _FakeProc(0, '{"builds":[]}\n200\n')
                res_ok = invoke_browserstack_rest_v2(
                    "https://api-cloud.browserstack.com/app-automate/espresso/v2/builds"
                )
                self.assertEqual(res_ok["status"], "PASS")
                self.assertEqual(res_ok["http_status"], 200)
                self.assertEqual(res_ok["response"], {"builds": []})
