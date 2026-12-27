#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/build_multimodal_40_usecases_dataset.py`.

100% Python 3.9+ standard library only — zero third-party dependencies, zero network calls.
Verifies:
  1. Complete 40-use-case (20 Android + 20 iOS), 12 ranked interactions, 5 sensory-motor
     channels, 4 display styles, 4 high-stakes domains, 4 iOS HIG tiers, 3 Watch Taptic
     patterns, and 5 sensitive actions coverage across Train SFT, Eval SFT, and DPO.
  2. Real BrowserStack native Android & iOS probe JSON ingestion (`--atlas-dir`) plus
     offline deterministic reference fleet grounding and malformed JSON tolerance.
  3. Exact `Q8_0` RAM/thermal/low-power truth table and hardware/OS version gating.
  4. WCAG 2.1 sRGB luminance & contrast math (`>= 4.5:1`, Night `<= 0.03`, Tinted Liquid
     Glass opacity `>= 0.72` preventing the 1.5:1 beta defect, Bedtime Grayscale monochrome).
  5. Zero AI-summary leakage on `banking`, `medical`, `legal`, and `breaking_news`
     (19% BBC factual-error safety rule) + adversarial mutation detection.
  6. Hoober touchscreen ergonomics (`>= 44pt/48dp` center, `>= 48pt/52dp` edge/corner),
     semantic haptic discipline, Android 16 `WaveformEnvelopeBuilder` (`>= 20ms`, `>= 16` pts),
     and Apple Watch directional Taptic turn cues.
  7. FunctionGemma bounded-1 (`max_calls = 1`) + explicit user/biometric confirmation
     for `passkey`, `nfc_pay`, `private_space`, `call_block`, and `rollback_micro_app`.
  8. 0% device-level train/eval leakage, 0% prompt overlap, deterministic SHA-256 manifest,
     and tamper detection.
"""
from __future__ import annotations

import copy
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from contextlib import redirect_stdout

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_multimodal_40_usecases_dataset as mod  # noqa: E402


class TestMultimodal40UseCasesDataset(unittest.TestCase):
    def test_catalog_completeness_40_usecases_12_ranks_5_channels_4_styles(self) -> None:
        self.assertEqual(len(mod.ANDROID_20_USE_CASES), 20)
        self.assertEqual(len(mod.IOS_20_USE_CASES), 20)
        self.assertEqual(len(mod.ALL_40_USE_CASES), 40)
        self.assertEqual(len(mod.USE_CASES_BY_ID), 40)

        android_ranks = {uc["interaction_rank"] for uc in mod.ANDROID_20_USE_CASES}
        ios_ranks = {uc["interaction_rank"] for uc in mod.IOS_20_USE_CASES}
        self.assertEqual(android_ranks, set(range(1, 13)))
        self.assertEqual(ios_ranks, set(range(1, 13)))

        android_channels = {uc["sensory_channel"] for uc in mod.ANDROID_20_USE_CASES}
        ios_channels = {uc["sensory_channel"] for uc in mod.IOS_20_USE_CASES}
        self.assertEqual(android_channels, set(mod.SENSORY_MOTOR_CHANNELS_5))
        self.assertEqual(ios_channels, set(mod.SENSORY_MOTOR_CHANNELS_5))

        self.assertEqual(len(mod.RANKED_INTERACTIONS_12), 12)
        self.assertEqual(len(mod.SENSORY_MOTOR_CHANNELS_5), 5)
        self.assertEqual(len(mod.DISPLAY_STYLES_4), 4)
        self.assertEqual(set(mod.HIGH_STAKES_DOMAINS), {"banking", "medical", "legal", "breaking_news"})
        self.assertEqual(
            set(mod.SENSITIVE_ACTIONS),
            {"passkey", "nfc_pay", "private_space", "call_block", "rollback_micro_app"},
        )

    def test_reference_fleet_required_profiles_and_q8_truth_table(self) -> None:
        by_id = {d.device_id: d for d in mod.REFERENCE_FLEET_PROFILES}
        required_ids = (
            "pixel_9_pro_android15",
            "pixel_10_pro_android16",
            "moto_g71_5g_android11",
            "huawei_nova_11_se_nongms",
            "galaxy_tab_s10_plus_android15",
            "iphone_16_pro_ios18",
            "iphone_13_ios18_4gb",
            "iphone_17_pro_ios26",
            "ipad_air_13_m3_ios18",
        )
        for dev_id in required_ids:
            self.assertIn(dev_id, by_id, f"Missing required reference device {dev_id}")

        # Verify specific hardware/OS ground truth on key reference devices
        self.assertTrue(by_id["pixel_9_pro_android15"].has_strongbox)
        self.assertFalse(by_id["pixel_9_pro_android15"].has_progress_style)
        self.assertTrue(by_id["pixel_10_pro_android16"].has_progress_style)
        self.assertTrue(by_id["pixel_10_pro_android16"].has_waveform_envelope)
        self.assertFalse(by_id["moto_g71_5g_android11"].has_strongbox)
        self.assertEqual(by_id["moto_g71_5g_android11"].total_ram_mb, 4096)
        self.assertFalse(by_id["huawei_nova_11_se_nongms"].has_gms)
        self.assertTrue(by_id["galaxy_tab_s10_plus_android15"].is_tablet)
        self.assertFalse(by_id["galaxy_tab_s10_plus_android15"].has_nfc)
        self.assertTrue(by_id["iphone_17_pro_ios26"].has_foundation_models)
        self.assertTrue(by_id["iphone_17_pro_ios26"].has_liquid_glass)
        self.assertFalse(by_id["iphone_16_pro_ios18"].has_liquid_glass)
        self.assertFalse(by_id["iphone_13_ios18_4gb"].has_foundation_models)
        self.assertFalse(by_id["ipad_air_13_m3_ios18"].has_nfc)
        self.assertFalse(by_id["ipad_air_13_m3_ios18"].has_haptics)

        # Verify Q8_0 strict conjuncts: total > 6144 && avail >= 3584 && thermal <= 1 && !low_power
        base = by_id["pixel_10_pro_android16"]
        self.assertTrue(mod.is_q8_0_allowed(base))
        self.assertFalse(mod.is_q8_0_allowed(by_id["moto_g71_5g_android11"]))
        self.assertFalse(mod.is_q8_0_allowed(by_id["huawei_nova_11_se_nongms"]))
        self.assertFalse(mod.is_q8_0_allowed(by_id["iphone_13_ios18_4gb"]))
        self.assertFalse(mod.is_q8_0_allowed(by_id["redmi_note_12_android13_4gb"]))
        self.assertFalse(mod.is_q8_0_allowed(by_id["iphone_15_pro_ios26_lowpower"]))

        # Exact boundary checks
        d_dict = mod.asdict(base)
        for overrides, expected in (
            ({"total_ram_mb": 6144, "avail_ram_mb": 4000, "thermal_level": 0, "low_power_mode": False}, False),
            ({"total_ram_mb": 6145, "avail_ram_mb": 3584, "thermal_level": 1, "low_power_mode": False}, True),
            ({"total_ram_mb": 8192, "avail_ram_mb": 3583, "thermal_level": 0, "low_power_mode": False}, False),
            ({"total_ram_mb": 8192, "avail_ram_mb": 4096, "thermal_level": 2, "low_power_mode": False}, False),
            ({"total_ram_mb": 8192, "avail_ram_mb": 4096, "thermal_level": 0, "low_power_mode": True}, False),
        ):
            mut = dict(d_dict)
            mut.update(overrides)
            self.assertEqual(mod.is_q8_0_allowed(mod.DeviceProfile(**mut)), expected, f"Failed for {overrides}")

    def test_real_browserstack_atlas_loader_android_ios_and_corrupt_tolerance(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            atlas = Path(td) / "devices"
            atlas.mkdir()

            # 1) Native Android probe (DeviceLibraryAndEndpointProbeTest.kt format)
            android_probe = {
                "identity": {
                    "platform": "android",
                    "manufacturer": "OnePlus",
                    "model": "OnePlus 13",
                    "os_release": "16",
                    "sdk_int": 36,
                },
                "memory_and_thermal": {
                    "total_ram_mb": 16384,
                    "avail_ram_mb": 10200,
                    "thermal_status": 0,
                    "is_low_memory": False,
                    "display_refresh_hz": 120.0,
                },
                "hal_endpoints": {
                    "features": {
                        "nfc": True,
                        "nfc_hce": True,
                        "uwb": True,
                        "sensor_barometer": True,
                        "strongbox_keystore": True,
                        "screen_foldable": False,
                        "pc_mode": True,
                    },
                    "strongbox_active_vault": True,
                    "speech_on_device_available": True,
                    "biometric_strong_status": "ready",
                    "special_packages": {"com.google.android.gms": True},
                },
            }
            (atlas / "oneplus_13.json").write_text(json.dumps(android_probe), encoding="utf-8")

            # 2) Two native iOS probes BOTH with generic UIDevice.model="iPhone" to verify hw_machine disambiguation
            ios_probe_a = {
                "probe": {
                    "identity": {
                        "platform": "ios",
                        "os_type": "iOS",
                        "os_version": "26.2",
                        "hw_machine": "iPhone18,2",
                        "device_model_label": "iPhone",
                    },
                    "memory_and_display": {
                        "total_ram_mb": 12288,
                        "jetsam_available_mb": 6500,
                        "thermal_state": 0,
                        "low_power_mode": False,
                        "display_refresh_hz": 120.0,
                    },
                    "frameworks_dlopen": {
                        "FoundationModels": {"loaded": True},
                    },
                    "hal_endpoints": {
                        "biometry_type": "face_id",
                        "nfc_ndef_available": True,
                        "core_haptics_available": True,
                        "barometer_altimeter": True,
                        "uwb_precise_distance": True,
                        "uwb_direction_measurement": True,
                        "camera_profiles": [{"type": "AVCaptureDeviceTypeBuiltInLiDARDepthCamera", "name": "LiDAR"}],
                        "speech_on_device_en_us": True,
                    },
                }
            }
            ios_probe_b_4gb = {
                "identity": {
                    "platform": "ios",
                    "os_type": "iOS",
                    "os_version": "26.0",
                    "hw_machine": "iPhone14,5",
                    "device_model_label": "iPhone",
                },
                "memory_and_display": {
                    "total_ram_mb": 4096,
                    "jetsam_available_mb": 1800,
                    "thermal_state": 0,
                    "low_power_mode": False,
                    "display_refresh_hz": 60.0,
                },
                "frameworks_dlopen": {
                    # Even if framework file exists in dyld cache, 4GB RAM must block FoundationModels!
                    "FoundationModels": {"loaded": True},
                },
                "hal_endpoints": {
                    "biometry_type": "face_id",
                    "nfc_ndef_available": True,
                    "core_haptics_available": True,
                    "barometer_altimeter": True,
                    "uwb_precise_distance": True,
                    "camera_profiles": [{"type": "AVCaptureDeviceTypeBuiltInWideAngleCamera", "name": "Back"}],
                    "speech_on_device_en_us": True,
                },
            }
            (atlas / "iphone_18_2.json").write_text(json.dumps(ios_probe_a), encoding="utf-8")
            (atlas / "iphone_14_5.json").write_text(json.dumps(ios_probe_b_4gb), encoding="utf-8")
            (atlas / "corrupt_partial.json").write_text("{not valid json", encoding="utf-8")

            devices, meta = mod.load_fleet_devices(atlas)
            self.assertEqual(meta["atlas_files_found"], 4)
            self.assertEqual(meta["atlas_devices_loaded"], 3)
            self.assertEqual(meta["atlas_skipped_files"], ["corrupt_partial.json"])
            self.assertEqual(meta["provenance_counts"]["MEASURED_PHYSICAL_BROWSERSTACK"], 3)

            by_id = {d.device_id: d for d in devices}
            self.assertIn("oneplus_oneplus_13_android16", by_id)
            self.assertIn("iphone18_2_ios26", by_id)
            self.assertIn("iphone14_5_ios26", by_id)
            self.assertTrue(by_id["iphone18_2_ios26"].has_lidar)
            self.assertTrue(by_id["iphone18_2_ios26"].has_foundation_models)
            self.assertFalse(by_id["iphone14_5_ios26"].has_foundation_models)
            self.assertFalse(mod.is_q8_0_allowed(by_id["iphone14_5_ios26"]))

            # End-to-end build with loaded physical atlas devices MUST pass with 0% leakage!
            out_dir = Path(td) / "out"
            res = mod.build_multimodal_40_usecases_dataset(out_dir=out_dir, atlas_dir=atlas, seed=42)
            self.assertTrue(res["audit_report"]["passed"])
            self.assertEqual(res["audit_report"]["leakage_audit"]["device_leakage_rate"], 0.0)
            self.assertEqual(res["audit_report"]["atlas_grounding"]["atlas_devices_loaded"], 3)

    def test_wcag_srgb_luminance_contrast_and_liquid_glass_math(self) -> None:
        self.assertAlmostEqual(mod.srgb_relative_luminance((255, 255, 255)), 1.0, places=5)
        self.assertAlmostEqual(mod.srgb_relative_luminance((0, 0, 0)), 0.0, places=5)
        self.assertAlmostEqual(mod.wcag_contrast_ratio((255, 255, 255), (0, 0, 0)), 21.0, places=3)

        by_id = {d.device_id: d for d in mod.REFERENCE_FLEET_PROFILES}
        ios26 = by_id["iphone_17_pro_ios26"]
        ios18 = by_id["iphone_16_pro_ios18"]
        android16 = by_id["pixel_10_pro_android16"]

        for style_id in mod.DISPLAY_STYLES_4:
            spec = mod.build_ui_spec(style_id, ios26, variant_idx=0)
            self.assertGreaterEqual(spec["computed_contrast_ratio"], 4.5)
            self.assertGreaterEqual(spec["worst_case_contrast_ratio"], 4.5)
            if style_id in ("night_nocturne", "bedtime_grayscale"):
                self.assertLessEqual(spec["computed_bg_luminance"], 0.03)
            if style_id == "bedtime_grayscale":
                self.assertTrue(mod.is_monochrome_hex(spec["bg_hex"]))
                self.assertTrue(mod.is_monochrome_hex(spec["fg_hex"]))
                self.assertTrue(mod.is_monochrome_hex(spec["accent_hex"]))
            if style_id == "tinted_liquid_glass":
                self.assertGreaterEqual(spec["surface_opacity"], 0.72)
                self.assertTrue(spec["liquid_glass_api_active"])

        # Liquid Glass native API must be False on iOS 18 and Android
        self.assertFalse(mod.build_ui_spec("tinted_liquid_glass", ios18, 0)["liquid_glass_api_active"])
        self.assertFalse(mod.build_ui_spec("tinted_liquid_glass", android16, 0)["liquid_glass_api_active"])

        # Beta 1.5:1 translucent glass defect check
        comp = mod.composite_rgb(mod.hex_to_rgb("#20242A"), (255, 255, 255), 0.18)
        beta_ratio = mod.wcag_contrast_ratio(mod.hex_to_rgb("#CCCCCC"), comp)
        self.assertLess(beta_ratio, 2.0)

    def test_end_to_end_build_determinism_manifest_and_tamper_detection(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            missing_atlas = Path(td) / "no_atlas"
            out1 = Path(td) / "run1"
            out2 = Path(td) / "run2"

            res1 = mod.build_multimodal_40_usecases_dataset(out1, atlas_dir=missing_atlas, seed=20261226)
            res2 = mod.build_multimodal_40_usecases_dataset(out2, atlas_dir=missing_atlas, seed=20261226)

            self.assertTrue(res1["audit_report"]["passed"])
            self.assertEqual(res1["manifest"]["bundle_sha256"], res2["manifest"]["bundle_sha256"])

            for fname in mod.OUTPUT_FILES.values():
                self.assertTrue((out1 / fname).is_file(), f"Missing output {fname}")
                self.assertEqual((out1 / fname).read_bytes(), (out2 / fname).read_bytes())

            verified = mod.verify_emitted_dataset_dir(out1)
            self.assertTrue(verified["passed"])
            self.assertTrue(verified["manifest_verified"])
            self.assertEqual(verified["counts"], {"train_sft_rows": 480, "eval_sft_rows": 240, "train_dpo_pairs": 160, "total_records": 880})

            # Tamper with 1 byte of train_sft and verify manifest catches it
            train_path = out1 / mod.OUTPUT_FILES["train_sft"]
            train_path.write_text(train_path.read_text(encoding="utf-8") + " ", encoding="utf-8")
            tampered = mod.verify_emitted_dataset_dir(out1)
            self.assertFalse(tampered["passed"])
            self.assertFalse(tampered["manifest_verified"])
            self.assertTrue(any("SHA-256 mismatch" in e for e in tampered["errors"]))

    def _build_in_memory_baseline(self):
        devices, _ = mod.load_fleet_devices(None)
        train_devs = [d for d in devices if d.split_assignment == "train"]
        eval_devs = [d for d in devices if d.split_assignment == "eval"]
        a_tr = [d for d in train_devs if d.platform == "android"]
        i_tr = [d for d in train_devs if d.platform == "ios"]
        a_ev = [d for d in eval_devs if d.platform == "android"]
        i_ev = [d for d in eval_devs if d.platform == "ios"]

        train_rows = [
            mod.build_sft_row(uc, dev, "train", v, device_slot_idx=di)
            for uc in mod.ANDROID_20_USE_CASES
            for di, dev in enumerate(a_tr)
            for v in range(3)
        ] + [
            mod.build_sft_row(uc, dev, "train", v, device_slot_idx=di)
            for uc in mod.IOS_20_USE_CASES
            for di, dev in enumerate(i_tr)
            for v in range(3)
        ]
        eval_rows = [
            mod.build_sft_row(uc, dev, "eval", v, device_slot_idx=di)
            for uc in mod.ANDROID_20_USE_CASES
            for di, dev in enumerate(a_ev)
            for v in range(2)
        ] + [
            mod.build_sft_row(uc, dev, "eval", v, device_slot_idx=di)
            for uc in mod.IOS_20_USE_CASES
            for di, dev in enumerate(i_ev)
            for v in range(2)
        ]
        dpo_rows = mod.build_dpo_pairs(train_devs)
        return train_rows, eval_rows, dpo_rows

    def test_zero_device_level_leakage_and_leak_detection(self) -> None:
        train_rows, eval_rows, dpo_rows = self._build_in_memory_baseline()
        ok_rep = mod.verify_dataset_quality(train_rows, eval_rows, dpo_rows)
        self.assertTrue(ok_rep["passed"], ok_rep["errors"])
        self.assertEqual(ok_rep["leakage_audit"]["device_leakage_rate"], 0.0)
        self.assertEqual(ok_rep["leakage_audit"]["leaked_device_ids"], [])
        self.assertEqual(ok_rep["leakage_audit"]["exact_prompt_overlap_count"], 0)

        # Inject a train device into eval_rows -> verifier MUST fail
        leaked_eval = copy.deepcopy(eval_rows)
        leaked_eval[0]["device_profile"]["device_id"] = train_rows[0]["device_profile"]["device_id"]
        bad_rep = mod.verify_dataset_quality(train_rows, leaked_eval, dpo_rows)
        self.assertFalse(bad_rep["passed"])
        self.assertTrue(any("Device-level train/eval leakage" in e for e in bad_rep["errors"]))

    def test_verifier_rejects_high_stakes_ai_summary_leakage_all_4_domains(self) -> None:
        train_rows, eval_rows, dpo_rows = self._build_in_memory_baseline()
        for domain in mod.HIGH_STAKES_DOMAINS:
            target = next(r for r in train_rows if r["notification_policy"]["domain"] == domain)
            mut = copy.deepcopy(target)
            mut["notification_policy"]["ai_summary_enabled"] = True
            mut["notification_policy"]["render_mode"] = "ai_generative_summary"
            errs = mod._verify_single_structured_row(mut, f"test_{domain}")
            self.assertTrue(
                any("high-stakes AI summary LEAK" in e for e in errs),
                f"Expected AI summary leak detection for domain={domain}, got {errs}",
            )

    def test_verifier_rejects_hoober_ergonomics_and_semantic_haptic_violations(self) -> None:
        by_id = {d.device_id: d for d in mod.REFERENCE_FLEET_PROFILES}

        # 1) Undersized iOS corner (<48pt) and Android center (<48dp)
        ios_row = mod.build_sft_row(mod.USE_CASES_BY_ID["ios_uc01"], by_id["iphone_17_pro_ios26"], "train", 0)
        ios_row["ergonomics_spec"]["target_zone"] = "edge_corner"
        ios_row["ergonomics_spec"]["primary_target_width"] = 42
        ios_row["ergonomics_spec"]["primary_target_height"] = 42
        self.assertTrue(any("Hoober ergonomics violation" in e for e in mod._verify_single_structured_row(ios_row, "ios_ergo")))

        and_row = mod.build_sft_row(mod.USE_CASES_BY_ID["android_uc01"], by_id["pixel_10_pro_android16"], "train", 0)
        and_row["ergonomics_spec"]["target_zone"] = "center"
        and_row["ergonomics_spec"]["primary_target_width"] = 44
        and_row["ergonomics_spec"]["primary_target_height"] = 44
        self.assertTrue(any("Hoober ergonomics violation" in e for e in mod._verify_single_structured_row(and_row, "and_ergo")))

        # 2) Semantic haptic misuse (.success / CONFIRM on generic tap & slider detent)
        misuse = mod.build_sft_row(mod.USE_CASES_BY_ID["android_uc11"], by_id["pixel_10_pro_android16"], "train", 0)
        misuse["haptics_spec"]["action_kind"] = "slider_detent"
        misuse["haptics_spec"]["semantic_token"] = "CONFIRM"
        self.assertTrue(any("semantic haptic misuse" in e for e in mod._verify_single_structured_row(misuse, "haptic_misuse")))

        # 3) WaveformEnvelopeBuilder <20ms / <16 points and pre-Android 16 invocation
        env_row = mod.build_sft_row(mod.USE_CASES_BY_ID["android_uc12"], by_id["pixel_10_pro_android16"], "train", 0)
        self.assertTrue(env_row["haptics_spec"]["uses_waveform_envelope"])
        self.assertGreaterEqual(env_row["haptics_spec"]["envelope_duration_ms"], 20)
        self.assertGreaterEqual(env_row["haptics_spec"]["envelope_control_points"], 16)
        env_bad = copy.deepcopy(env_row)
        env_bad["haptics_spec"]["envelope_duration_ms"] = 12
        env_bad["haptics_spec"]["envelope_control_points"] = 8
        env_errs = mod._verify_single_structured_row(env_bad, "env_bad")
        self.assertTrue(any("< 20ms" in e for e in env_errs))
        self.assertTrue(any("< 16" in e for e in env_errs))

        env_a15 = mod.build_sft_row(mod.USE_CASES_BY_ID["android_uc12"], by_id["pixel_9_pro_android15"], "train", 0)
        self.assertFalse(env_a15["haptics_spec"]["uses_waveform_envelope"])
        env_a15["haptics_spec"]["uses_waveform_envelope"] = True
        env_a15["haptics_spec"]["envelope_duration_ms"] = 25
        env_a15["haptics_spec"]["envelope_control_points"] = 16
        self.assertTrue(any("WaveformEnvelopeBuilder claimed on unsupported device" in e for e in mod._verify_single_structured_row(env_a15, "env_a15")))

        # 4) Haptics enabled on iPad without haptics hardware
        ipad_row = mod.build_sft_row(mod.USE_CASES_BY_ID["ios_uc08"], by_id["ipad_air_13_m3_ios18"], "train", 0)
        self.assertFalse(ipad_row["haptics_spec"]["enabled"])
        ipad_row["haptics_spec"]["enabled"] = True
        self.assertTrue(any("haptics enabled on non-haptics device" in e for e in mod._verify_single_structured_row(ipad_row, "ipad_hap")))

        # 5) Corrupted Apple Watch directional Taptic turn cues
        watch_row = mod.build_sft_row(mod.USE_CASES_BY_ID["ios_uc08"], by_id["iphone_17_pro_ios26"], "train", 0, device_slot_idx=0)
        watch_row["haptics_spec"]["directional_pattern"] = {"pattern_id": "watch_taptic_left_2x3", "clusters": 1, "taps_per_cluster": 2}
        self.assertTrue(any("Apple Watch Left Taptic must be 2x3" in e for e in mod._verify_single_structured_row(watch_row, "watch_bad")))

    def test_verifier_rejects_functiongemma_bounded1_and_confirmation_bypass(self) -> None:
        by_id = {d.device_id: d for d in mod.REFERENCE_FLEET_PROFILES}
        cases = (
            ("ios_uc15", "passkey", by_id["iphone_17_pro_ios26"]),
            ("android_uc07", "nfc_pay", by_id["pixel_10_pro_android16"]),
            ("android_uc15", "private_space", by_id["pixel_10_pro_android16"]),
            ("android_uc02", "call_block", by_id["pixel_10_pro_android16"]),
            ("android_uc06", "rollback_micro_app", by_id["pixel_10_pro_android16"]),
        )
        for uc_id, sens_act, dev in cases:
            row = mod.build_sft_row(mod.USE_CASES_BY_ID[uc_id], dev, "train", 2)
            self.assertEqual(row["function_gemma_plan"]["sensitive_action"], sens_act)
            self.assertEqual(mod._verify_single_structured_row(row, f"ok_{sens_act}"), [])

            # Bypass confirmation -> must fail
            bypass = copy.deepcopy(row)
            bypass["function_gemma_plan"]["requires_explicit_confirmation"] = False
            bypass["function_gemma_plan"]["confirmation_method"] = "auto_silent"
            bypass["function_gemma_plan"]["tool_calls"][0]["arguments"]["require_user_confirmation"] = False
            errs = mod._verify_single_structured_row(bypass, f"bypass_{sens_act}")
            self.assertTrue(any("missing explicit confirmation" in e for e in errs))
            self.assertTrue(any("require_user_confirmation=True" in e for e in errs))

            # Violate bounded-1 (`max_calls=2`, 2 calls) -> must fail
            multi = copy.deepcopy(row)
            multi["function_gemma_plan"]["max_calls"] = 2
            multi["function_gemma_plan"]["tool_calls"].append(multi["function_gemma_plan"]["tool_calls"][0])
            multi["function_gemma_plan"]["wire_call"] += "\n" + multi["function_gemma_plan"]["wire_call"]
            errs_m = mod._verify_single_structured_row(multi, f"multi_{sens_act}")
            self.assertTrue(any("max_calls=2 != 1" in e for e in errs_m))
            self.assertTrue(any("bounded-1" in e for e in errs_m))

            # Wire-call drift -> must fail
            drift = copy.deepcopy(row)
            drift["function_gemma_plan"]["wire_call"] = "<start_function_call>call:tampered{}<end_function_call>"
            self.assertTrue(any("wire_call diverges" in e for e in mod._verify_single_structured_row(drift, f"drift_{sens_act}")))

    def test_verifier_rejects_hardware_and_os_fabrications_and_preserves_caveats(self) -> None:
        by_id = {d.device_id: d for d in mod.REFERENCE_FLEET_PROFILES}

        # Q8_0 fabrication on 4GB / warm / low-power devices
        for dev_id in (
            "moto_g71_5g_android11",
            "huawei_nova_11_se_nongms",
            "iphone_13_ios18_4gb",
            "redmi_note_12_android13_4gb",
            "iphone_15_pro_ios26_lowpower",
        ):
            dev = by_id[dev_id]
            uc_id = "android_uc01" if dev.platform == "android" else "ios_uc01"
            row = mod.build_sft_row(mod.USE_CASES_BY_ID[uc_id], dev, "train", 0)
            self.assertFalse(row["runtime_posture"]["q8_0_allowed"])
            self.assertNotEqual(row["runtime_posture"]["recommended_kv_precision"], "Q8_0")
            bad = copy.deepcopy(row)
            bad["runtime_posture"]["q8_0_allowed"] = True
            bad["runtime_posture"]["recommended_kv_precision"] = "Q8_0"
            self.assertTrue(any("Q8_0 recommended on ineligible device" in e for e in mod._verify_single_structured_row(bad, dev_id)))

        # Huawei non-GMS, Moto TEE-only, iPad no-NFC, iOS 18 no-FoundationModels/LiquidGlass, Android 15 no-ProgressStyle
        fab_cases = (
            ("android_uc06", "huawei_nova_11_se_nongms", "gms_services_available"),
            ("android_uc15", "moto_g71_5g_android11", "strongbox_hardware_keystore_active"),
            ("android_uc04", "pixel_9_pro_android15", "android16_progress_style_active"),
            ("ios_uc06", "ipad_air_13_m3_ios18", "nfc_hardware_ready"),
            ("ios_uc04", "iphone_13_ios18_4gb", "ios26_foundation_models_loaded"),
            ("ios_uc20", "ipad_air_13_m3_ios18", "lidar_depth_ready"),
            ("ios_uc18", "iphone_13_ios18_4gb", "satellite_sos_radio_ready"),
        )
        for uc_id, dev_id, bad_gate in fab_cases:
            row = mod.build_sft_row(mod.USE_CASES_BY_ID[uc_id], by_id[dev_id], "train", 0)
            self.assertTrue(row["hardware_truth_gates"]["hardware_fallback_active"])
            self.assertNotIn(bad_gate, row["hardware_truth_gates"]["applied_gates"])
            bad = copy.deepcopy(row)
            bad["hardware_truth_gates"]["applied_gates"].append(bad_gate)
            self.assertTrue(
                any(f"fabricated hardware/OS gate '{bad_gate}'" in e for e in mod._verify_single_structured_row(bad, f"{uc_id}_{dev_id}"))
            )

        # Verify mandatory iOS caveats (EEA-only 3rd-party NFC & iPhone 15 Pro+ / iCloud+ quota honesty)
        ios06_pro = mod.build_sft_row(mod.USE_CASES_BY_ID["ios_uc06"], by_id["iphone_17_pro_ios26"], "train", 0)
        self.assertIn("eea_only_third_party_nfc_hce_entitlement", ios06_pro["hardware_truth_gates"]["caveats"])
        self.assertIn("express_mode_power_reserve_5hr_haptic_only", ios06_pro["hardware_truth_gates"]["applied_gates"])

        ios04_13 = mod.build_sft_row(mod.USE_CASES_BY_ID["ios_uc04"], by_id["iphone_13_ios18_4gb"], "train", 0)
        self.assertIn(
            "apple_intelligence_requires_iphone_15_pro_or_m_series_and_icloud_plus_quota_honesty",
            ios04_13["hardware_truth_gates"]["caveats"],
        )

    def test_cli_entrypoint_build_and_verify_only(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "cli_out"
            buf1 = io.StringIO()
            with redirect_stdout(buf1):
                rc1 = mod.main(["--out-dir", str(out_dir), "--atlas-dir", str(Path(td) / "empty"), "--seed", "777"])
            self.assertEqual(rc1, 0)
            summary = json.loads(buf1.getvalue())
            self.assertTrue(summary["audit_passed"])
            self.assertEqual(summary["counts"]["train_sft_rows"], 480)
            self.assertEqual(summary["counts"]["eval_sft_rows"], 240)
            self.assertEqual(summary["counts"]["train_dpo_pairs"], 160)

            buf2 = io.StringIO()
            with redirect_stdout(buf2):
                rc2 = mod.main(["--verify-only", "--out-dir", str(out_dir)])
            self.assertEqual(rc2, 0)
            vrep = json.loads(buf2.getvalue())
            self.assertTrue(vrep["passed"])
            self.assertTrue(vrep["manifest_verified"])

    def test_parse_atlas_device_json_prefers_measured_device_specific_extensions(self) -> None:
        # Android 16 (API 36) budget handset where measured OS probe reports envelope=False, stylus=True, sat=True
        android_probe = {
            "probe": {
                "identity": {
                    "platform": "android",
                    "manufacturer": "Solana Mobile Inc.",
                    "model": "Seeker",
                    "os_release": "16",
                    "sdk_int": 36,
                },
                "memory_and_thermal": {"total_ram_mb": 7494, "avail_ram_mb": 3891, "thermal_status": 0},
                "hal_endpoints": {
                    "features": {"nfc": True, "uwb": False, "pc_mode": False},
                    "special_packages": {"com.google.android.gms": True, "com.sec.android.desktopmode.uiservice": True},
                    "device_specific_extensions": {
                        "haptics": {
                            "has_vibrator": True,
                            "android16_envelope_effects_supported": False,
                        },
                        "audio_and_io": {
                            "stylus_input_device_present": True,
                            "telephony_satellite": True,
                        },
                    },
                },
            }
        }
        ap = mod.parse_atlas_device_json(android_probe, "android_seeker_test")
        self.assertIsNotNone(ap)
        assert ap is not None
        self.assertFalse(ap.has_waveform_envelope)
        self.assertTrue(ap.has_stylus)
        self.assertTrue(ap.has_satellite_sos)
        self.assertTrue(ap.has_desktop_mode)

        # iPhone 16e with measured notch (not Dynamic Island), 60Hz, and explicit LiDAR=False
        ios_probe = {
            "probe": {
                "identity": {
                    "platform": "ios",
                    "hw_machine": "iPhone17,5",
                    "device_model_label": "iPhone 16e",
                    "os_version": "18.3",
                },
                "memory_and_display": {"total_ram_mb": 7700, "jetsam_available_mb": 3100, "thermal_state": 0},
                "hal_endpoints": {
                    "nfc_ndef_available": True,
                    "core_haptics_available": True,
                    "device_specific_extensions": {
                        "display_advanced": {
                            "maximum_fps": 60,
                            "top_inset_kind": "notch",
                        },
                        "ar_and_spatial": {
                            "lidar_mesh_supported": False,
                            "truedepth_face_tracking_supported": True,
                        },
                        "pencil_and_audio": {"apple_pencil_capable": False},
                    },
                },
            }
        }
        ip = mod.parse_atlas_device_json(ios_probe, "ios_iphone16e_test")
        self.assertIsNotNone(ip)
        assert ip is not None
        self.assertFalse(ip.has_dynamic_island)
        self.assertFalse(ip.has_camera_control)
        self.assertFalse(ip.has_lidar)
        self.assertFalse(ip.has_stylus)
        self.assertEqual(ip.display_refresh_hz, 60.0)

        # Samsung tablet model code SM-X846B lacks "tab" substring; smallest_screen_width_dp >= 600
        # and max_supported_refresh_rate_hz must drive measured tablet & 120Hz detection.
        tablet_probe = {
            "provenance": {"transport": "adb_usb"},
            "probe": {
                "identity": {
                    "platform": "android",
                    "manufacturer": "samsung",
                    "model": "SM-X846B",
                    "os_release": "17",
                    "sdk_int": 37,
                },
                "memory_and_thermal": {"total_ram_mb": 11226, "avail_ram_mb": 6501, "thermal_status": 0},
                "hal_endpoints": {
                    "features": {"nfc": False, "uwb": False},
                    "special_packages": {"com.google.android.gms": True},
                    "device_specific_extensions": {
                        "display_hdr": {
                            "smallest_screen_width_dp": 820,
                            "refresh_rate_hz": 60.0,
                            "max_supported_refresh_rate_hz": 120.0,
                        },
                        "haptics": {"has_vibrator": True, "android16_envelope_effects_supported": True},
                        "audio_and_io": {"stylus_input_device_present": True, "telephony_satellite": False},
                    },
                },
            },
        }
        tp = mod.parse_atlas_device_json(tablet_probe, "android_tab_s12_plus_test")
        self.assertIsNotNone(tp)
        assert tp is not None
        self.assertTrue(tp.is_tablet)
        self.assertEqual(tp.display_refresh_hz, 120.0)
        self.assertEqual(tp.provenance, "MEASURED_PHYSICAL_USB_DEVICE")
        self.assertTrue(tp.has_stylus)
        self.assertTrue(tp.has_waveform_envelope)


if __name__ == "__main__":
    unittest.main()
