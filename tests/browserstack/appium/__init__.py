"""BrowserStack App Automate Appium 2.19.0 capabilities, condition executors, and test suite."""

from .capabilities import (
    APPIUM_VERSION,
    BROWSERSTACK_HUB_URL,
    CANONICAL_27_WIDGET_KINDS,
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
    upload_media,
)

__all__ = [
    "APPIUM_VERSION",
    "BROWSERSTACK_HUB_URL",
    "CANONICAL_27_WIDGET_KINDS",
    "NETWORK_PROFILES",
    "build_app_automate_receipt",
    "build_appium_capabilities",
    "build_battery_thermal_telemetry_spec",
    "build_biometric_executor_payload",
    "build_camera_injection_executor_payload",
    "build_fleet_appium_capabilities",
    "build_gps_location_payload",
    "build_network_profile_executor_payload",
    "chunk_capability_batches",
    "format_executor_script",
    "upload_media",
]
