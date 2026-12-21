"""Offline contract tests for BrowserStack Appium 2.19.0 capabilities, executors, and receipts.

Zero optional third-party dependencies: executes cleanly with both `python3 -m unittest`
and `python3 -m pytest`.
"""

from __future__ import annotations

from dataclasses import replace
import json
import os
from pathlib import Path
import sys
import unittest
from unittest import mock
import urllib.error

APP_DIR = Path(__file__).resolve().parent
REPO_ROOT = APP_DIR.parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(APP_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import (  # noqa: E402
    ALL_PERIPHERAL_INTERFACES,
    default_mobile_fleet,
    ingest_browserstack_receipts,
    redact_secrets,
)
from capabilities import (  # noqa: E402
    APPIUM_VERSION,
    CANONICAL_27_WIDGET_KINDS,
    DEFAULT_GSQ_RCO_KV_PRECISION,
    DEFAULT_MOBILE_MODEL_ID,
    KV_CACHE_FALLBACK_ORDER,
    NETWORK_PROFILES,
    build_app_automate_receipt,
    build_appium_capabilities,
    build_battery_thermal_telemetry_spec,
    build_biometric_executor_payload,
    build_camera_injection_executor_payload,
    build_fleet_appium_capabilities,
    build_gps_location_payload,
    build_network_profile_executor_payload,
    chunk_capability_batches,
    format_executor_script,
    resolve_device_kv_cache_plan,
    upload_media,
)
from test_appium_real_device import (  # noqa: E402
    _resolve_app_url,
    _resolve_profile_platform,
    widget_selector_xpath,
)


class AppiumCapabilitiesAndReceiptContractTests(unittest.TestCase):
    """Verify Appium 2.19.0 capabilities, 5 real-world condition executors, and receipt schema."""

    def test_canonical_27_widget_contract_excludes_grid(self) -> None:
        self.assertEqual(len(CANONICAL_27_WIDGET_KINDS), 27)
        self.assertEqual(len(set(CANONICAL_27_WIDGET_KINDS)), 27)
        self.assertNotIn("Grid", CANONICAL_27_WIDGET_KINDS)
        for required in ("SuggestionChips", "KanbanBoard", "FlashcardDeck"):
            self.assertIn(required, CANONICAL_27_WIDGET_KINDS)

    def test_fleet_capabilities_cover_all_9_browserstack_devices_in_batches_of_3(self) -> None:
        fleet = default_mobile_fleet()
        caps_list = build_fleet_appium_capabilities(
            fleet=fleet,
            android_app_url="bs://android-selfware-test",
            ios_app_url="bs://ios-selfware-test",
            network_profile="4g",
        )
        # 5 Android cloud + 4 iOS cloud = 9 devices (solana_seeker is USB-only).
        self.assertEqual(len(caps_list), 9)
        slugs = {slug for slug, _ in caps_list}
        self.assertNotIn("solana_seeker", slugs)

        for slug, caps in caps_list:
            prof = fleet[slug]
            self.assertEqual(caps["platformName"], prof.platform)
            expected_auto = "UiAutomator2" if prof.platform == "android" else "XCUITest"
            self.assertEqual(caps["appium:automationName"], expected_auto)
            expected_app = "bs://android-selfware-test" if prof.platform == "android" else "bs://ios-selfware-test"
            self.assertEqual(caps["appium:app"], expected_app)

            bstack = caps["bstack:options"]
            self.assertEqual(bstack["appiumVersion"], APPIUM_VERSION)
            self.assertEqual(bstack["deviceName"], prof.browserstack_device_name)
            self.assertEqual(bstack["osVersion"], prof.browserstack_os_version)
            self.assertTrue(bstack["enableBiometric"])
            self.assertTrue(bstack["enableCameraImageInjection"])
            self.assertEqual(bstack["networkProfile"], "4g-lte-advanced-good")
            self.assertTrue(bstack["accessibility"])
            self.assertTrue(bstack["local"])

        batches = chunk_capability_batches(caps_list, max_batch_size=5)
        self.assertTrue(all(len(batch) <= 3 for batch in batches))
        self.assertEqual(sum(len(batch) for batch in batches), 9)

        with self.assertRaises(ValueError):
            build_appium_capabilities(fleet["solana_seeker"])

    def test_five_real_world_condition_executors_serialize_valid_json(self) -> None:
        # 1. Biometric pass/fail
        bio_pass = build_biometric_executor_payload(True)
        bio_fail = build_biometric_executor_payload(False)
        self.assertEqual(bio_pass["action"], "biometric")
        self.assertTrue(bio_pass["arguments"]["biometricMatch"])
        self.assertFalse(bio_fail["arguments"]["biometricMatch"])
        script = format_executor_script(bio_pass)
        self.assertTrue(script.startswith("browserstack_executor: "))
        parsed_bio = json.loads(script.split("browserstack_executor: ", 1)[1])
        self.assertEqual(parsed_bio, bio_pass)

        # 2. Camera image injection
        cam = build_camera_injection_executor_payload("media://qr12345")
        self.assertEqual(cam["action"], "cameraImageInjection")
        self.assertEqual(cam["arguments"]["imageUrl"], "media://qr12345")
        with self.assertRaises(ValueError):
            build_camera_injection_executor_payload("https://example.com/bad.png")

        # 3. GPS location
        gps = build_gps_location_payload(37.7749, -122.4194)
        self.assertEqual(gps["bstack_gps_location"], "37.774900,-122.419400")
        with self.assertRaises(ValueError):
            build_gps_location_payload(95.0, 0.0)
        with self.assertRaises(ValueError):
            build_gps_location_payload(float("nan"), 0.0)
        with self.assertRaises(ValueError):
            build_gps_location_payload(0.0, float("inf"))

        # 4. Battery & thermal telemetry spec (Android + iOS real UI identifiers)
        android_spec = build_battery_thermal_telemetry_spec("android")
        ios_spec = build_battery_thermal_telemetry_spec("ios")
        self.assertEqual(android_spec["ui_card_id"], "device_conditions_card")
        self.assertEqual(android_spec["airgap_badge_text"], "AIR-GAP 0 B OK")
        self.assertIn("AIR-GAP 0 B OK", android_spec["accepted_airgap_badge_texts"])
        self.assertIn("OS TX UNSUPPORTED", android_spec["accepted_airgap_badge_texts"])
        self.assertEqual(ios_spec["ui_card_id"], "sw.deviceConditionsCard")
        self.assertEqual(ios_spec["airgap_badge_text"], "HARD-LOCKED (UNMEASURED)")
        self.assertEqual(ios_spec["accepted_airgap_badge_texts"], ["HARD-LOCKED (UNMEASURED)"])
        self.assertEqual(ios_spec["cloud_bytes_id"], "sw.privacy.cloudBytes")

        # 5. 2G-5G / offline / reset network profiles
        for key in ("2g", "3g", "4g", "5g", "offline", "reset"):
            payload = build_network_profile_executor_payload(key)
            self.assertEqual(payload["action"], "updateNetworkProfile")
            self.assertEqual(payload["arguments"]["networkProfile"], NETWORK_PROFILES[key])
        with self.assertRaises(ValueError):
            build_network_profile_executor_payload("6g-magic")

    def test_app_automate_receipt_matches_rust_ingestion_schema(self) -> None:
        receipt = build_app_automate_receipt(
            slug="samsung_galaxy_s24_ultra",
            session_id="bs_sess_987654321",
            status="passed",
            airgap_verified=True,
            condition_results={
                "widgets_verified": 27,
                "biometric_pass": True,
                "camera_injected": True,
                "gps_verified": True,
                "network_profiles_tested": ["2g", "3g", "4g", "5g", "offline", "reset"],
            },
        )
        self.assertEqual(receipt["slug"], "samsung_galaxy_s24_ultra")
        self.assertEqual(receipt["session_id"], "bs_sess_987654321")
        self.assertEqual(receipt["kind"], "app_automate")
        self.assertEqual(receipt["pillar"], "app_automate")
        self.assertEqual(receipt["os"], "Android")
        self.assertEqual(receipt["status"], "passed")
        self.assertGreater(receipt["probed_at_ms"], 0)

        inv = receipt["peripheral_inventory"]
        self.assertEqual(inv["probed_at_ms"], receipt["probed_at_ms"])
        self.assertGreater(inv["probed_at_ms"], 0)
        # Rule 2 approved (2026-12-14T16:59:43Z): unprobed fleet receipt cannot claim live/air-gap/RAM verification.
        self.assertFalse(inv["airgap_verified"])
        self.assertFalse(inv["verified_live"])
        self.assertFalse(inv["ram_measured"])
        self.assertEqual(inv["measurement_source"], "receipt_ingested:browserstack_app:bs_sess_987654321")
        iface_names = [row["interface"] for row in inv["interfaces"]]
        self.assertEqual(tuple(iface_names), ALL_PERIPHERAL_INTERFACES)
        self.assertTrue(all("availability" in row for row in inv["interfaces"]))

        # Unprobed receipts are rejected fail-closed by ingest_browserstack_receipts.
        android_ingest = ingest_browserstack_receipts(default_mobile_fleet(), [receipt])
        self.assertEqual(android_ingest["accepted_count"], 0, f"Unexpected acceptance: {android_ingest}")
        self.assertEqual(android_ingest["rejected_count"], 1)

        ios_receipt = build_app_automate_receipt(
            slug="iphone_16_pro",
            session_id="bs_sess_ios_12345",
            status="passed",
            probed_at_ms=1734170400000,
        )
        self.assertEqual(ios_receipt["os"], "iOS")
        self.assertEqual(ios_receipt["pillar"], "app_automate")
        self.assertEqual(ios_receipt["probed_at_ms"], 1734170400000)
        self.assertFalse(ios_receipt["peripheral_inventory"]["airgap_verified"])
        self.assertFalse(ios_receipt["peripheral_inventory"]["verified_live"])
        self.assertFalse(ios_receipt["peripheral_inventory"]["ram_measured"])
        self.assertEqual(
            ios_receipt["peripheral_inventory"]["measurement_source"],
            "receipt_ingested:browserstack_app:bs_sess_ios_12345",
        )
        ios_ingest = ingest_browserstack_receipts(default_mobile_fleet(), [ios_receipt])
        self.assertEqual(ios_ingest["accepted_count"], 0, f"Unexpected acceptance: {ios_ingest}")
        self.assertEqual(ios_ingest["rejected_count"], 1)

        # Explicitly probed profile + airgap_verified=True is accepted into accepted_slugs
        # while keeping fleet[slug].verified_live False (never promoted from caller JSON).
        probed_profile = replace(
            default_mobile_fleet()["samsung_galaxy_s24_ultra"],
            verified_live=True,
            ram_measured=True,
            measurement_source="adb_live_probe",
            probed_at_ms=1734170400123,
        )
        probed_receipt = build_app_automate_receipt(
            slug="samsung_galaxy_s24_ultra",
            session_id="bs_sess_probed_001",
            status="passed",
            profile=probed_profile,
            airgap_verified=True,
            probed_at_ms=1734170400123,
        )
        probed_inv = probed_receipt["peripheral_inventory"]
        self.assertTrue(probed_inv["airgap_verified"])
        self.assertTrue(probed_inv["verified_live"])
        self.assertTrue(probed_inv["ram_measured"])
        self.assertEqual(probed_inv["measurement_source"], "adb_live_probe")

        target_fleet = default_mobile_fleet()
        probed_ingest = ingest_browserstack_receipts(target_fleet, [probed_receipt])
        self.assertEqual(probed_ingest["accepted_count"], 1, f"Unexpected rejections: {probed_ingest}")
        self.assertEqual(probed_ingest["rejected_count"], 0)
        self.assertEqual(probed_ingest["accepted_slugs"], ["samsung_galaxy_s24_ultra"])
        self.assertFalse(target_fleet["samsung_galaxy_s24_ultra"].verified_live)
        self.assertFalse(target_fleet["samsung_galaxy_s24_ultra"].ram_measured)
        self.assertEqual(
            target_fleet["samsung_galaxy_s24_ultra"].measurement_source,
            "receipt_ingested:browserstack_app:bs_sess_probed_001",
        )

        with self.assertRaises(ValueError):
            build_app_automate_receipt(slug="samsung_galaxy_s24_ultra", session_id="bad id with space")
        for bad_ts in (0, -1, False):
            with self.assertRaises(ValueError):
                build_app_automate_receipt(
                    slug="samsung_galaxy_s24_ultra",
                    session_id="bs_sess_bad_ts",
                    status="passed",
                    probed_at_ms=bad_ts,
                )

    def test_upload_media_handles_timeout_json_and_url_errors_safely(self) -> None:
        fixture = Path(__file__)
        env = {
            "BROWSERSTACK_USERNAME": "alice_user",
            "BROWSERSTACK_ACCESS_KEY": "super_secret_access_key_999",
        }
        with mock.patch.dict(os.environ, env, clear=False):
            with mock.patch("urllib.request.urlopen", side_effect=TimeoutError("timed out super_secret_access_key_999")):
                res = upload_media(fixture)
            self.assertFalse(res["ok"])
            self.assertEqual(res["reason"], "timeout_error")
            self.assertNotIn("super_secret_access_key_999", res["error"])

            bad_resp = mock.MagicMock()
            bad_resp.__enter__.return_value = bad_resp
            bad_resp.__exit__.return_value = False
            bad_resp.read.return_value = b"{not valid json"
            with mock.patch("urllib.request.urlopen", return_value=bad_resp):
                res = upload_media(fixture)
            self.assertFalse(res["ok"])
            self.assertEqual(res["reason"], "invalid_json_response")

            url_err = urllib.error.URLError("https://alice_user:super_secret_access_key_999@api-cloud.browserstack.com failed")
            with mock.patch("urllib.request.urlopen", side_effect=url_err):
                res = upload_media(fixture)
            self.assertFalse(res["ok"])
            self.assertEqual(res["reason"], "http_error")
            self.assertNotIn("super_secret_access_key_999", res["error"])
            self.assertIn("[REDACTED]", res["error"])

            with mock.patch("urllib.request.urlopen", side_effect=OSError("connection reset")):
                res = upload_media(fixture)
            self.assertFalse(res["ok"])
            self.assertEqual(res["reason"], "os_error")

    def test_real_device_suite_platform_routing_and_selectors(self) -> None:
        self.assertEqual(_resolve_profile_platform("iphone_16_pro"), "ios")
        self.assertEqual(_resolve_profile_platform("samsung_galaxy_s24_ultra"), "android")

        with mock.patch.dict(
            os.environ,
            {
                "BROWSERSTACK_IOS_APP_URL": "bs://ios-app-123",
                "BROWSERSTACK_ANDROID_APP_URL": "bs://android-app-456",
            },
            clear=False,
        ):
            self.assertEqual(_resolve_app_url("ios"), "bs://ios-app-123")
            self.assertEqual(_resolve_app_url("android"), "bs://android-app-456")

        ios_xpath = widget_selector_xpath("SuggestionChips", "ios")
        android_xpath = widget_selector_xpath("SuggestionChips", "android")
        self.assertIn("sw.SuggestionChips.", ios_xpath)
        self.assertIn("widget_SuggestionChips_", android_xpath)

    def test_secret_redaction_scrubs_basic_auth_and_keys(self) -> None:
        raw = "POST https://alice:super_secret_token@hub-cloud.browserstack.com/wd/hub access_key=my_key_123"
        scrubbed = redact_secrets(raw)
        self.assertNotIn("super_secret_token", scrubbed)
        self.assertNotIn("my_key_123", scrubbed)
        self.assertIn("[REDACTED]", scrubbed)

    def test_functiongemma_default_model_and_gsq_rco_kv_plan_across_entire_mobile_fleet(self) -> None:
        self.assertEqual(DEFAULT_MOBILE_MODEL_ID, "functiongemma-270m-it")
        self.assertEqual(DEFAULT_GSQ_RCO_KV_PRECISION, "gsq_q4_0")
        self.assertEqual(
            KV_CACHE_FALLBACK_ORDER,
            ("gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"),
        )

        fleet = default_mobile_fleet()
        self.assertGreaterEqual(len(fleet), 10)
        seen_platforms = set()
        seen_low_ram = False
        seen_standard_ram = False

        for slug, prof in fleet.items():
            seen_platforms.add(prof.platform)
            auto_plan = resolve_device_kv_cache_plan(prof)
            self.assertEqual(auto_plan["default_model_id"], "functiongemma-270m-it")
            self.assertEqual(auto_plan["default_kv_precision"], "gsq_q4_0")
            self.assertEqual(auto_plan["fallback_kv_precision"], "gsq_q4_0")
            self.assertEqual(
                auto_plan["fallback_order"],
                ["gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"],
            )
            if prof.ram_mib <= 4096:
                seen_low_ram = True
                self.assertEqual(
                    auto_plan["effective_kv_precision"],
                    "turboquant_k3v2",
                    f"<=4096 MiB profile {slug} should auto-select turboquant_k3v2",
                )
            else:
                seen_standard_ram = True
                self.assertEqual(
                    auto_plan["effective_kv_precision"],
                    "gsq_q4_0",
                    f">4096 MiB profile {slug} should default to gsq_q4_0",
                )

            # Explicit GSQ-RCO and unknown fallback options resolve to gsq_q4_0 on every iOS & Android device
            for token in ("gsq_q4_0", "gsq_rco", "GSQ-RCO", "unknown_fallback"):
                explicit_plan = resolve_device_kv_cache_plan(prof, requested_kv=token)
                self.assertEqual(explicit_plan["effective_kv_precision"], "gsq_q4_0")

            self.assertEqual(
                resolve_device_kv_cache_plan(prof, requested_kv="rotated_q4_0")["effective_kv_precision"],
                "rotated_q4_0",
            )
            self.assertEqual(
                resolve_device_kv_cache_plan(prof, requested_kv="turboquant_k3v2")["effective_kv_precision"],
                "turboquant_k3v2",
            )

        self.assertEqual(seen_platforms, {"android", "ios"})
        self.assertTrue(seen_low_ram)
        self.assertTrue(seen_standard_ram)


if __name__ == "__main__":
    unittest.main()
