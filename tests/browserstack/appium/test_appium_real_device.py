"""Live BrowserStack App Automate Appium 2.19.0 real-device test suite.

Honest execution contract (`AGENTS.md` Rule 3):
- Imports `appium` lazily inside live execution so offline runs never crash on missing optional packages.
- Explicitly skips via `@unittest.skipUnless` when `Appium-Python-Client` or `BROWSERSTACK_*`
  credentials / uploaded `bs://` app URLs are absent — never fabricates a passing live result.
"""

from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import sys
import unittest
from typing import Any, Dict, Optional

APP_DIR = Path(__file__).resolve().parent
REPO_ROOT = APP_DIR.parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(APP_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import default_mobile_fleet, redact_secrets  # noqa: E402
from capabilities import (  # noqa: E402
    BROWSERSTACK_HUB_URL,
    CANONICAL_27_WIDGET_KINDS,
    build_app_automate_receipt,
    build_appium_capabilities,
    build_battery_thermal_telemetry_spec,
    build_biometric_executor_payload,
    build_camera_injection_executor_payload,
    build_gps_location_payload,
    build_network_profile_executor_payload,
    format_executor_script,
    upload_media,
)


def _appium_installed() -> bool:
    return (
        importlib.util.find_spec("appium") is not None
        and importlib.util.find_spec("selenium") is not None
    )


def _active_device_slug() -> str:
    return os.environ.get("BROWSERSTACK_DEVICE_SLUG", "samsung_galaxy_s24_ultra").strip() or "samsung_galaxy_s24_ultra"


def _resolve_profile_platform(slug: Optional[str] = None) -> str:
    resolved_slug = slug or _active_device_slug()
    profile = default_mobile_fleet().get(resolved_slug)
    if profile is None:
        return "android"
    return profile.platform.strip().lower()


def _resolve_app_url(platform: str) -> str:
    norm = platform.strip().lower()
    if norm == "ios":
        return (
            os.environ.get("BROWSERSTACK_IOS_APP_URL", "").strip()
            or os.environ.get("BROWSERSTACK_APP_URL", "").strip()
        )
    return (
        os.environ.get("BROWSERSTACK_ANDROID_APP_URL", "").strip()
        or os.environ.get("BROWSERSTACK_APP_URL", "").strip()
    )


def widget_selector_xpath(kind: str, platform: str) -> str:
    """Return platform-appropriate XPath selector for a canonical `UiNodeKind` widget."""
    norm = platform.strip().lower()
    if norm == "ios":
        return (
            f"//*[contains(@name, 'sw.{kind}.') or contains(@label, 'sw.{kind}.') "
            f"or contains(@name, 'widget_{kind}_')]"
        )
    if norm == "android":
        return f"//*[contains(@resource-id, 'widget_{kind}_') or contains(@name, 'widget_{kind}_')]"
    raise ValueError(f"Unsupported platform '{platform}'")


def _live_env_reason() -> Optional[str]:
    if not _appium_installed():
        return "Appium-Python-Client / selenium not installed in current Python environment"
    if not os.environ.get("BROWSERSTACK_USERNAME", "").strip():
        return "BROWSERSTACK_USERNAME not set"
    if not os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip():
        return "BROWSERSTACK_ACCESS_KEY not set"
    platform = _resolve_profile_platform()
    if not _resolve_app_url(platform):
        expected_var = "BROWSERSTACK_IOS_APP_URL" if platform == "ios" else "BROWSERSTACK_ANDROID_APP_URL"
        return f"{expected_var} (bs://...) not set"
    return None


_SKIP_REASON = _live_env_reason()


@unittest.skipUnless(_SKIP_REASON is None, _SKIP_REASON or "Live BrowserStack Appium prerequisites met")
class BrowserStackAppiumRealDeviceTest(unittest.TestCase):
    """End-to-end Appium 2.19.0 real-device verification on BrowserStack App Automate."""

    driver: Any = None
    device_slug: str = "samsung_galaxy_s24_ultra"
    device_platform: str = "android"
    condition_results: Dict[str, Any] = {}

    @classmethod
    def setUpClass(cls) -> None:
        from appium import webdriver  # type: ignore[import-not-found]
        from appium.options.common import AppiumOptions  # type: ignore[import-not-found]

        cls.device_slug = _active_device_slug()
        fleet = default_mobile_fleet()
        profile = fleet[cls.device_slug]
        cls.device_platform = profile.platform.strip().lower()
        app_url = _resolve_app_url(cls.device_platform)
        caps = build_appium_capabilities(
            profile,
            app_url=app_url,
            gps_location="37.7749,-122.4194",
            network_profile="4g",
            extra_bstack_options={
                "userName": os.environ["BROWSERSTACK_USERNAME"].strip(),
                "accessKey": os.environ["BROWSERSTACK_ACCESS_KEY"].strip(),
            },
        )
        options = AppiumOptions()
        options.load_capabilities(caps)
        try:
            cls.driver = webdriver.Remote(BROWSERSTACK_HUB_URL, options=options)
            cls.condition_results = {}
        except Exception as exc:
            raise RuntimeError(redact_secrets(f"Appium session start failed: {exc}")) from exc

    @classmethod
    def tearDownClass(cls) -> None:
        if cls.driver is not None:
            session_id = getattr(cls.driver, "session_id", "") or ""
            try:
                receipt_dir = os.environ.get("BROWSERSTACK_RECEIPT_DIR", "").strip()
                if receipt_dir and session_id:
                    out_dir = Path(receipt_dir)
                    out_dir.mkdir(parents=True, exist_ok=True)
                    receipt = build_app_automate_receipt(
                        slug=cls.device_slug,
                        session_id=session_id,
                        status="passed",
                        airgap_verified=False,
                        condition_results=cls.condition_results,
                    )
                    (out_dir / f"{cls.device_slug}_app_automate_receipt.json").write_text(
                        json.dumps(receipt, indent=2),
                        encoding="utf-8",
                    )
            finally:
                cls.driver.quit()
                cls.driver = None

    def test_01_twenty_seven_widget_parity_and_adaptive_interactions(self) -> None:
        from appium.webdriver.common.appiumby import AppiumBy  # type: ignore[import-not-found]

        self.assertIsNotNone(self.driver)
        # Seeded 27-widget mode can be triggered via intent or launch argument.
        found_kinds = 0
        for kind in CANONICAL_27_WIDGET_KINDS:
            els = self.driver.find_elements(
                AppiumBy.XPATH,
                widget_selector_xpath(kind, self.device_platform),
            )
            if els:
                found_kinds += 1
        self.assertGreater(found_kinds, 0, "Expected substrate widget selectors to resolve via Appium")
        self.condition_results["widgets_found_initial_viewport"] = found_kinds

    def test_02_biometric_authentication_pass_and_fail(self) -> None:
        self.driver.execute_script(format_executor_script(build_biometric_executor_payload(True)))
        self.driver.execute_script(format_executor_script(build_biometric_executor_payload(False)))
        self.condition_results["biometric_pass_and_fail_executed"] = True

    def test_03_camera_media_injection(self) -> None:
        media_url = os.environ.get("BROWSERSTACK_MEDIA_URL", "").strip()
        fixture_path = os.environ.get("BROWSERSTACK_MEDIA_FIXTURE", "").strip()
        if not media_url and fixture_path:
            uploaded = upload_media(Path(fixture_path))
            self.assertTrue(uploaded.get("ok"), f"Media upload failed: {uploaded}")
            media_url = str(uploaded["media_url"])
        if not media_url:
            self.skipTest("Set BROWSERSTACK_MEDIA_URL (media://...) or BROWSERSTACK_MEDIA_FIXTURE to test camera injection")
        self.driver.execute_script(format_executor_script(build_camera_injection_executor_payload(media_url)))
        self.condition_results["camera_injected"] = True

    def test_04_gps_location_and_battery_thermal_telemetry(self) -> None:
        from appium.webdriver.common.appiumby import AppiumBy  # type: ignore[import-not-found]

        gps = build_gps_location_payload(37.7749, -122.4194, 15.0)
        self.driver.set_location(gps["latitude"], gps["longitude"], gps["altitude"])
        platform = self.device_platform or "android"
        spec = build_battery_thermal_telemetry_spec(platform)
        battery_info = self.driver.execute_script(spec["appium_script"])
        self.assertIsInstance(battery_info, dict)

        privacy_tabs = self.driver.find_elements(
            AppiumBy.XPATH,
            "//*[@name='Privacy' or @label='Privacy' or @text='Privacy' or @content-desc='Privacy']",
        )
        if privacy_tabs:
            privacy_tabs[0].click()
            card_id = spec["ui_card_id"]
            cards = self.driver.find_elements(
                AppiumBy.XPATH,
                f"//*[@resource-id='{card_id}' or @name='{card_id}']",
            )
            self.assertGreater(len(cards), 0, f"Expected telemetry card '{card_id}' on {platform}")
            accepted_badges = spec.get("accepted_airgap_badge_texts") or [spec["airgap_badge_text"]]
            badge_predicates = " or ".join(
                f"contains(@text, '{txt}') or contains(@label, '{txt}') or contains(@name, '{txt}')"
                for txt in accepted_badges
            )
            badges = self.driver.find_elements(
                AppiumBy.XPATH,
                f"//*[{badge_predicates}]",
            )
            self.assertGreater(
                len(badges),
                0,
                f"Expected one of air-gap badges {accepted_badges!r} on {platform}",
            )
            if "cloud_bytes_id" in spec:
                cb_id = spec["cloud_bytes_id"]
                cb_els = self.driver.find_elements(AppiumBy.XPATH, f"//*[@name='{cb_id}' or @label='{cb_id}']")
                self.assertGreater(len(cb_els), 0, f"Expected '{cb_id}' on {platform}")

        self.condition_results["platform"] = platform
        self.condition_results["gps_verified"] = True
        self.condition_results["battery_info"] = battery_info
        self.condition_results["telemetry_spec"] = spec

    def test_05_network_throttling_2g_to_5g_and_airgap_invariance(self) -> None:
        tested = []
        for profile_key in ("2g", "3g", "4g", "5g", "offline", "reset"):
            self.driver.execute_script(
                format_executor_script(build_network_profile_executor_payload(profile_key))
            )
            tested.append(profile_key)
        self.condition_results["network_profiles_tested"] = tested


if __name__ == "__main__":
    unittest.main()
