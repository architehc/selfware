#!/usr/bin/env python3
"""Hermetic stdlib unit tests for `scripts/mobile_device_matrix.py`."""

from __future__ import annotations

import io
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
from typing import Dict, List, Sequence, Tuple
import unittest
from unittest import mock
import zipfile

# Support running both from `scripts/tests/` and from scratch staging.
_THIS_DIR = Path(__file__).resolve().parent
_CANDIDATE_DIRS = [_THIS_DIR, _THIS_DIR.parent]
for _cand in _CANDIDATE_DIRS:
    if (_cand / "mobile_device_matrix.py").is_file() and str(_cand) not in sys.path:
        sys.path.insert(0, str(_cand))

import mobile_device_matrix as mdm  # noqa: E402


class MobileDeviceMatrixTests(unittest.TestCase):
    def test_canonical_fleet_covers_seeker_androids_and_iphones_honestly(self) -> None:
        fleet = mdm.default_mobile_fleet()
        expected_slugs = {
            "solana_seeker",
            "samsung_galaxy_s24_ultra",
            "samsung_galaxy_s24",
            "google_pixel_9_pro",
            "google_pixel_8",
            "samsung_galaxy_tab_s10_plus",
            "iphone_16_pro",
            "iphone_15",
            "iphone_14",
            "iphone_se_2022",
        }
        self.assertEqual(set(fleet.keys()), expected_slugs)

        for slug, prof in fleet.items():
            # AGENTS.md Rule 3: static reference specs must never report live verification.
            self.assertFalse(prof.verified_live, slug)
            self.assertEqual(prof.measurement_source, "reference_spec_unprobed", slug)

            inv = prof.to_peripheral_inventory_json()
            self.assertEqual(inv["platform"], prof.platform)
            self.assertFalse(inv["verified_live"])
            self.assertFalse(inv["airgap_verified"])
            self.assertEqual(inv["ble_state"], "unmeasured")
            self.assertEqual(inv["nfc_state"], "unmeasured")
            self.assertIsNone(inv["attached_usb_count"])
            self.assertFalse(inv["ram_measured"])
            self.assertEqual(inv["sensor_names"], [], f"unprobed catalog profile '{slug}' must not synthesize sensor_names")
            iface_names = tuple(row["interface"] for row in inv["interfaces"])
            self.assertEqual(iface_names, mdm.ALL_PERIPHERAL_INTERFACES)

            if prof.platform == "ios":
                self.assertFalse(inv["usb_host_supported"], slug)
                usb_row = next(r for r in inv["interfaces"] if r["interface"] == "usb_host")
                self.assertEqual(usb_row["availability"], "hardware_absent")
            else:
                self.assertTrue(inv["usb_host_supported"], slug)
                usb_row = next(r for r in inv["interfaces"] if r["interface"] == "usb_host")
                self.assertEqual(usb_row["availability"], "unmeasured")
            self.assertEqual(prof.web.webgpu, "unmeasured", slug)
            self.assertIsNone(prof.web.webaudio_pcm, slug)
            self.assertIsNone(prof.web.speech_synthesis, slug)
            self.assertIsNone(prof.web.webauthn_passkeys, slug)
            self.assertEqual(prof.solana.seed_vault_tee, "unmeasured", slug)
            self.assertEqual(prof.solana.seeker_genesis_token, "unmeasured", slug)
            self.assertIsNone(prof.solana.solana_dapp_store, slug)
            self.assertIsNone(prof.solana.seed_vault_package, slug)
            self.assertEqual(inv["solana_mobile"]["seed_vault_tee"], "unmeasured", slug)
            self.assertEqual(inv["solana_mobile"]["seeker_genesis_token"], "unmeasured", slug)
            self.assertIsNone(inv["solana_mobile"]["solana_dapp_store"], slug)
            self.assertIsNone(inv["solana_mobile"]["seed_vault_package"], slug)
            self.assertEqual(prof.interface_availability("missing_unread_iface"), "unmeasured", slug)

        seeker = fleet["solana_seeker"]
        self.assertEqual(seeker.display_name, "Solana Seeker (Chapter 2)")
        self.assertIsNone(seeker.browserstack_device_name)
        self.assertEqual(seeker.solana.seed_vault_tee, "unmeasured")
        self.assertEqual(seeker.solana.mobile_wallet_adapter_2, "unmeasured")
        self.assertEqual(seeker.solana.seeker_genesis_token, "unmeasured")
        self.assertIsNone(seeker.solana.solana_dapp_store)
        self.assertIsNone(seeker.solana.seed_vault_package)

        # Unprobed non-Seeker Androids also keep Seed Vault TEE and Seeker Genesis Token unmeasured until probed.
        for slug in ("samsung_galaxy_s24_ultra", "google_pixel_9_pro", "samsung_galaxy_tab_s10_plus"):
            self.assertEqual(fleet[slug].solana.seed_vault_tee, "unmeasured")
            self.assertEqual(fleet[slug].solana.seeker_genesis_token, "unmeasured")

        # Live BrowserStack catalog & IPHONEOS_DEPLOYMENT_TARGET >= 17.0 alignments
        self.assertEqual(fleet["iphone_14"].os_version, "17")
        self.assertEqual(fleet["iphone_14"].browserstack_os_version, "17")
        self.assertEqual(fleet["iphone_se_2022"].os_version, "17")
        self.assertEqual(fleet["iphone_se_2022"].browserstack_os_version, "17")
        tab = fleet["samsung_galaxy_tab_s10_plus"]
        self.assertEqual(tab.display_name, "Samsung Galaxy Tab S10 Plus")
        self.assertEqual(tab.os_version, "15.0")
        self.assertEqual(tab.browserstack_device_name, "Samsung Galaxy Tab S10 Plus")
        self.assertEqual(tab.browserstack_os_version, "15.0")
        self.assertEqual(tab.web.viewport_logical_px, (800, 1280))
        self.assertEqual(tab.web.viewport_class, "tablet")
        self.assertNotIn("2-3 column Grid", " ".join(tab.notes))

    def test_probe_solana_seeker_via_mocked_adb_marks_verified_live(self) -> None:
        calls: List[List[str]] = []

        def fake_runner(cmd: Sequence[str], _timeout: float) -> Tuple[int, str, str]:
            argv = list(cmd)
            calls.append(argv)
            if argv == ["adb", "devices", "-l"]:
                return (
                    0,
                    "List of devices attached\n"
                    "emulator-5554          device product:sdk_gphone64_arm64 model:sdk_gphone64_arm64\n"
                    "SEEKER2026CH2          device usb:1-1 product:seeker model:Seeker device:seeker\n",
                    "",
                )
            shell_cmd = argv[4:]
            table: Dict[Tuple[str, ...], str] = {
                ("getprop", "ro.product.manufacturer"): "Solana Mobile Inc.\n",
                ("getprop", "ro.product.model"): "Seeker\n",
                ("getprop", "ro.build.version.release"): "16\n",
                ("getprop", "ro.build.version.sdk"): "36\n",
                ("getprop", "ro.soc.model"): "MT6878\n",
                ("getprop", "ro.solanamobile.genesis"): "1\n",
                ("pm", "list", "features"): "\n".join(
                    [
                        "feature:android.hardware.microphone",
                        "feature:android.hardware.audio.output",
                        "feature:android.hardware.camera",
                        "feature:android.hardware.camera.front",
                        "feature:android.hardware.camera.flash",
                        "feature:android.hardware.sensor.accelerometer",
                        "feature:android.hardware.sensor.gyroscope",
                        "feature:android.hardware.sensor.compass",
                        "feature:android.hardware.sensor.barometer",
                        "feature:android.hardware.bluetooth_le",
                        "feature:android.hardware.nfc",
                        "feature:android.hardware.usb.host",
                        "feature:android.hardware.fingerprint",
                        "feature:android.hardware.strongbox_keystore=300",
                        "feature:android.hardware.location.gps",
                        "feature:android.hardware.vulkan.compute",
                        "feature:android.hardware.vulkan.version=4206592",
                    ]
                )
                + "\n",
                ("pm", "list", "packages"): (
                    "package:com.android.chrome\n"
                    "package:com.google.android.webview\n"
                    "package:com.solanamobile.seedvaultimpl\n"
                    "package:com.solanamobile.wallet\n"
                    "package:com.solanamobile.genesis\n"
                    "package:com.solanamobile.dappstore\n"
                    "package:com.solanamobile.rewards\n"
                    "package:design.selfware.substrate\n"
                ),
                ("pm", "list", "packages", "com.solanamobile"): (
                    "package:com.solanamobile.seedvaultimpl\n"
                    "package:com.solanamobile.wallet\n"
                    "package:com.solanamobile.genesis\n"
                    "package:com.solanamobile.dappstore\n"
                    "package:com.solanamobile.rewards\n"
                ),
                ("pm", "list", "packages", "design.selfware.substrate"): "package:design.selfware.substrate\n",
                ("cat", "/proc/meminfo"): "MemTotal:        7673856 kB\nMemAvailable:    5120000 kB\n",
                ("cat", "/proc/cpuinfo"): "Features : fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp asimddp\n",
                ("wm", "size"): "Physical size: 1200x2670\n",
                ("wm", "density"): "Physical density: 480\n",
                ("dumpsys", "vibrator_manager"): "VibratorManagerService:\n  vibratorIds: [0]\n",
                ("dumpsys", "battery"): "Current Battery Service state:\n  level: 88\n",
            }
            out = table.get(tuple(shell_cmd), "")
            return 0, out, ""

        res = mdm.probe_android_device_via_adb(runner=fake_runner)
        self.assertTrue(res["ok"])
        self.assertTrue(res["verified_live"])
        self.assertTrue(res["is_solana_seeker"])
        self.assertTrue(res["substrate_installed"])
        self.assertTrue(res["ram_measured"])
        self.assertEqual(res["serial"], "SEEKER2026CH2")
        self.assertIn("com.solanamobile.seedvaultimpl", res["solana_packages"])

        inv = res["peripheral_inventory"]
        self.assertTrue(inv["verified_live"])
        self.assertFalse(inv["airgap_verified"])
        self.assertFalse(inv["hardware_biometric_enrolled"])
        self.assertEqual(inv["ble_state"], "unmeasured")
        self.assertEqual(inv["nfc_state"], "unmeasured")
        self.assertIsNone(inv["attached_usb_count"])
        self.assertEqual(inv["measurement_source"], "adb_live_probe")
        self.assertEqual(inv["solana_mobile"]["seed_vault_tee"], "available")
        self.assertEqual(inv["solana_mobile"]["seeker_genesis_token"], "available")
        self.assertEqual(inv["solana_mobile"]["seed_vault_package"], "com.solanamobile.seedvaultimpl")
        self.assertIs(inv["solana_mobile"]["solana_dapp_store"], True)
        for iface_row in inv["interfaces"]:
            self.assertNotEqual(
                iface_row["permission"],
                "granted",
                f"ADB probe without dumpsys/appops permission read must not claim granted: {iface_row}",
            )
        self.assertEqual(res["profile"]["gpu_backend"], "vulkan_1_3")
        self.assertEqual(res["profile"]["biometric_modality"], "strongbox_biometric")
        self.assertEqual(res["profile"]["web"]["browser_engine"], "blink_chrome")
        self.assertEqual(res["profile"]["web"]["webgpu"], "unmeasured")
        self.assertIsNone(res["profile"]["web"]["webaudio_pcm"])
        self.assertEqual(res["profile"]["web"]["viewport_logical_px"], (400, 890))
        self.assertIsNone(res["profile"]["web"]["speech_synthesis"])
        self.assertIsNone(res["profile"]["web"]["webauthn_passkeys"])
        self.assertIsNone(res["profile"]["web"]["refresh_rate_hz"])
        self.assertEqual(res["profile"]["cpu_simd"], ["neon", "dotprod", "fp16"])
        self.assertGreaterEqual(len(calls), 9)

        # Verify Vulkan 1.1 version integer (4198400) parses to vulkan_1_1 rather than assuming vulkan_1_3
        def vulkan_1_1_runner(cmd: Sequence[str], timeout: float) -> Tuple[int, str, str]:
            rc, out, err = fake_runner(cmd, timeout)
            if list(cmd[4:]) == ["pm", "list", "features"]:
                out = out.replace("vulkan.version=4206592", "vulkan.version=4198400")
            return rc, out, err

        res_v11 = mdm.probe_android_device_via_adb(runner=vulkan_1_1_runner)
        self.assertEqual(res_v11["profile"]["gpu_backend"], "vulkan_1_1")

    def test_probe_sparse_adb_leaves_unread_hardware_unmeasured(self) -> None:
        def make_sparse_runner(
            *,
            model: str = "Seeker",
            features: str = "feature:android.hardware.camera\nfeature:android.hardware.nfc\n",
            solana_pkgs: str = "package:com.solanamobile.seedvaultimpl\npackage:com.solanamobile.rewards\n",
            packages_rc: int = 0,
            cpuinfo_rc: int = 1,
            cpuinfo_out: str = "",
        ):
            def runner(cmd: Sequence[str], _timeout: float) -> Tuple[int, str, str]:
                argv = list(cmd)
                if argv == ["adb", "devices", "-l"]:
                    return 0, f"List of devices attached\nSPARSE01\tdevice usb:1-2 model:{model}\n", ""
                tail = tuple(argv[4:])
                if tail == ("cat", "/proc/cpuinfo"):
                    return cpuinfo_rc, cpuinfo_out, ""
                if tail[:3] == ("pm", "list", "packages") and packages_rc != 0:
                    return packages_rc, "", "Can't find service: package\n"
                table: Dict[Tuple[str, ...], str] = {
                    ("getprop", "ro.product.manufacturer"): "GenericCorp\n",
                    ("getprop", "ro.product.model"): f"{model}\n",
                    ("getprop", "ro.build.version.release"): "15\n",
                    ("getprop", "ro.build.version.sdk"): "35\n",
                    ("getprop", "ro.soc.model"): "   \n",
                    ("pm", "list", "features"): features,
                    ("pm", "list", "packages", "com.solanamobile"): solana_pkgs,
                }
                return 0, table.get(tail, ""), ""

            return runner

        # Even when model name contains "Seeker" and Seed Vault is present,
        # unread SoC, SIMD, Vulkan/WebGPU, Chrome/WebView browser_engine, viewport,
        # speaker/haptics/telemetry, mic, biometric, StrongBox, genesis token,
        # WebAudio PCM, permissions, and sensor_names stay unmeasured / null / not_determined.
        res = mdm.probe_android_device_via_adb(runner=make_sparse_runner())
        self.assertTrue(res["ok"])
        self.assertTrue(res["verified_live"])
        self.assertIs(res["substrate_installed"], False)
        prof = res["profile"]
        inv = res["peripheral_inventory"]

        self.assertEqual(prof["soc"], "unmeasured")
        self.assertEqual(prof["cpu_simd"], [])
        self.assertEqual(prof["gpu_backend"], "unmeasured")
        self.assertEqual(prof["web"]["browser_engine"], "unmeasured")
        self.assertEqual(prof["web"]["webgpu"], "unmeasured")
        self.assertIsNone(prof["web"]["webaudio_pcm"])
        self.assertEqual(prof["web"]["viewport_logical_px"], (0, 0))
        self.assertEqual(prof["web"]["viewport_class"], "unmeasured")

        self.assertEqual(prof["interfaces"]["audio_mic"], "hardware_absent")
        self.assertEqual(prof["interfaces"]["audio_speaker"], "unmeasured")
        self.assertEqual(prof["interfaces"]["haptics"], "unmeasured")
        self.assertEqual(prof["interfaces"]["system_telemetry"], "unmeasured")
        self.assertEqual(prof["interfaces"]["biometric_hsm"], "hardware_absent")
        nfc_row = next(r for r in inv["interfaces"] if r["interface"] == "nfc_ndef")
        self.assertEqual(nfc_row["availability"], "available")
        self.assertEqual(nfc_row["permission"], "not_determined")
        for unmeasured_iface in ("audio_speaker", "haptics", "system_telemetry"):
            u_row = next(r for r in inv["interfaces"] if r["interface"] == unmeasured_iface)
            self.assertEqual(u_row["availability"], "unmeasured")
            self.assertEqual(u_row["permission"], "not_determined", f"{unmeasured_iface} must report not_determined when unmeasured")

        self.assertEqual(prof["biometric_modality"], "none")
        self.assertFalse(prof["strongbox_or_secure_enclave"])
        self.assertEqual(prof["solana"]["seed_vault_tee"], "available")
        self.assertEqual(prof["solana"]["seed_vault_package"], "com.solanamobile.seedvaultimpl")
        self.assertEqual(prof["solana"]["mobile_wallet_adapter_2"], "optional_wallet_app")
        self.assertEqual(prof["solana"]["seeker_genesis_token"], "unmeasured")
        self.assertIs(prof["solana"]["solana_dapp_store"], False)
        self.assertEqual(inv["sensor_names"], [])

        # Feature-only Seed Vault + failed `pm list packages` must leave seed_vault_package,
        # substrate_installed, solana_dapp_store as None and mobile_wallet_adapter_2 as "unmeasured".
        res_pkg_fail = mdm.probe_android_device_via_adb(
            runner=make_sparse_runner(
                model="DevBoard",
                features="feature:com.solanamobile.seedvault\n",
                solana_pkgs="",
                packages_rc=1,
            )
        )
        self.assertTrue(res_pkg_fail["ok"])
        self.assertIsNone(res_pkg_fail["substrate_installed"])
        self.assertEqual(res_pkg_fail["profile"]["solana"]["seed_vault_tee"], "available")
        self.assertIsNone(res_pkg_fail["profile"]["solana"]["seed_vault_package"])
        self.assertEqual(res_pkg_fail["profile"]["solana"]["mobile_wallet_adapter_2"], "unmeasured")
        self.assertIsNone(res_pkg_fail["profile"]["solana"]["solana_dapp_store"])

        # Audio output feature alone must NOT fabricate microphone availability.
        res_spk_only = mdm.probe_android_device_via_adb(
            runner=make_sparse_runner(features="feature:android.hardware.audio.output\n")
        )
        self.assertEqual(res_spk_only["profile"]["interfaces"]["audio_speaker"], "available")
        self.assertEqual(res_spk_only["profile"]["interfaces"]["audio_mic"], "hardware_absent")

        # Biometric sensor without StrongBox reports "biometric" and leaves biometric_hsm "unmeasured",
        # and StrongBox without biometric reports biometric_modality "none" and biometric_hsm "unmeasured".
        res_bio = mdm.probe_android_device_via_adb(
            runner=make_sparse_runner(
                model="DevBoard",
                features="feature:android.hardware.biometrics.face\n",
                solana_pkgs="",
                cpuinfo_rc=0,
                cpuinfo_out="Features : fp asimd aes\n",
            )
        )
        self.assertEqual(res_bio["profile"]["biometric_modality"], "biometric")
        self.assertFalse(res_bio["profile"]["strongbox_or_secure_enclave"])
        self.assertEqual(res_bio["profile"]["interfaces"]["biometric_hsm"], "unmeasured")
        self.assertEqual(res_bio["profile"]["cpu_simd"], ["neon"])

        res_sb_only = mdm.probe_android_device_via_adb(
            runner=make_sparse_runner(
                model="DevBoard",
                features="feature:android.hardware.strongbox_keystore=300\n",
                solana_pkgs="",
            )
        )
        self.assertEqual(res_sb_only["profile"]["biometric_modality"], "none")
        self.assertTrue(res_sb_only["profile"]["strongbox_or_secure_enclave"])
        self.assertEqual(res_sb_only["profile"]["interfaces"]["biometric_hsm"], "unmeasured")

    def test_probe_unauthorized_or_flag_serial_fails_closed_honestly(self) -> None:
        # Reject flag-like `--serial` before invoking adb (`AGENTS.md` Rule 5).
        bad = mdm.probe_android_device_via_adb(serial="-Hattacker.example")
        self.assertFalse(bad["ok"])
        self.assertFalse(bad["verified_live"])
        self.assertEqual(bad["measurement_source"], "invalid_serial_operand")

        def unauth_runner(cmd: Sequence[str], _timeout: float) -> Tuple[int, str, str]:
            if list(cmd) == ["adb", "devices", "-l"]:
                return 0, "List of devices attached\nSEEKER999\tunauthorized usb:1-2\n", ""
            return 1, "", "unexpected"

        unauth = mdm.probe_android_device_via_adb(runner=unauth_runner)
        self.assertFalse(unauth["ok"])
        self.assertFalse(unauth["verified_live"])
        self.assertEqual(unauth["measurement_source"], "no_authorized_adb_device")
        self.assertIn("Allow USB debugging", unauth["remediation"])

    def test_adb_native_tunnel_and_secret_redaction(self) -> None:
        recorded: List[List[str]] = []

        def tunnel_runner(cmd: Sequence[str], _timeout: float) -> Tuple[int, str, str]:
            argv = list(cmd)
            recorded.append(argv)
            if argv == ["adb", "devices", "-l"]:
                return 0, "List of devices attached\nSEEKER2026CH2 device\n", ""
            return 0, "", ""

        res = mdm.setup_adb_native_tunnel(engine_port=8787, phi_port=7777, runner=tunnel_runner)
        self.assertTrue(res["ok"])
        self.assertEqual(res["serial"], "SEEKER2026CH2")
        self.assertEqual(len(res["tunnels"]), 2)
        self.assertIn(
            ["adb", "-s", "SEEKER2026CH2", "reverse", "tcp:8787", "tcp:8787"],
            recorded,
        )
        self.assertIn(
            ["adb", "-s", "SEEKER2026CH2", "reverse", "tcp:7777", "tcp:7777"],
            recorded,
        )
        self.assertIn("--prefix-cache", res["host_commands"]["native_engine_serve"])
        self.assertEqual(res["host_commands"]["stdio_mcp_for_neon"], "selfware mcp-server")

        # Secret scrubbing check (URL basic auth, key=value, and env Scrubbing).
        raw_err = "https://ivo:super_secret_bs_key@api-cloud.browserstack.com token=abc123secret"
        scrubbed = mdm.redact_secrets(raw_err)
        self.assertNotIn("super_secret_bs_key", scrubbed)
        self.assertNotIn("abc123secret", scrubbed)

        scrubbed_env = mdm._scrubbed_adb_env(
            {
                "PATH": "/usr/bin:/bin",
                "HOME": "/Users/test",
                "ANDROID_SERIAL": "SEEKER2026CH2",
                "SELFWARE_API_KEY": "sk-topsecretvalue1234567890",
                "BROWSERSTACK_ACCESS_KEY": "bs_secret_value",
                "AWS_SECRET_ACCESS_KEY": "aws_secret",
            }
        )
        self.assertEqual(scrubbed_env["ANDROID_SERIAL"], "SEEKER2026CH2")
        self.assertNotIn("SELFWARE_API_KEY", scrubbed_env)
        self.assertNotIn("BROWSERSTACK_ACCESS_KEY", scrubbed_env)
        self.assertNotIn("AWS_SECRET_ACCESS_KEY", scrubbed_env)

    def test_browserstack_plan_chunks_batches_and_splits_physical_seeker(self) -> None:
        plan = mdm.build_browserstack_test_plan()
        self.assertEqual(plan["appium_version"], "2.19.0")
        for batch in plan["app_automate_espresso_batches"]:
            self.assertLessEqual(len(batch), 3)
            self.assertGreater(len(batch), 0)
        for batch in plan["app_automate_xcuitest_batches"]:
            self.assertLessEqual(len(batch), 3)
            self.assertGreater(len(batch), 0)

        # 9 BrowserStack cloud phones (5 Android + 4 iOS) and 1 physical USB Solana Seeker.
        self.assertEqual(len(plan["appium_capabilities"]), 9)
        self.assertEqual(len(plan["automate_mobile_web_targets"]), 9)
        self.assertEqual(len(plan["physical_usb_targets"]), 1)
        self.assertEqual(plan["physical_usb_targets"][0]["slug"], "solana_seeker")

        fleet = mdm.default_mobile_fleet()
        for target in plan["automate_mobile_web_targets"]:
            dev = fleet[target["slug"]]
            expected_browser = "iphone" if dev.platform == "ios" else "android"
            self.assertEqual(target["browserName"], expected_browser)
            opts = target["bstack:options"]
            self.assertIsInstance(opts["realMobile"], str)
            self.assertEqual(opts["realMobile"], "true")
            self.assertNotIn("browserVersion", target)
            self.assertNotIn("browserVersion", opts)
            self.assertIn("horizontalOverflow", target["probe_script"])
            self.assertIn("phiOverlapPx", target["probe_script"])

        self.assertIn("horizontalOverflow", mdm.MOBILE_WEB_CAPABILITY_PROBE_JS)
        self.assertIn("phiOverlapPx", mdm.MOBILE_WEB_CAPABILITY_PROBE_JS)
        self.assertIn("viewportClass = width < 390 ? 'compact' : (width >= 700 ? 'tablet' : 'flagship')", mdm.MOBILE_WEB_CAPABILITY_PROBE_JS)

        desktop = plan["desktop_web_targets"]
        oses = {row["os"] for row in desktop}
        self.assertIn("Windows", oses)
        self.assertIn("OS X", oses)
        self.assertIn("Linux (local/container)", oses)
        linux_row = next(row for row in desktop if row["os"] == "Linux (local/container)")
        self.assertFalse(linux_row["browserstack_supported"])
        self.assertEqual(linux_row["runner"], "local_or_container_playwright_chromium")

        safari_rules = plan["ios_safari_webdriver_rules"]
        self.assertEqual(len(safari_rules), 3)
        joined_rules = "\n".join(safari_rules)
        self.assertIn("get_element_attribute", joined_rules)
        self.assertIn("click_element", joined_rules)
        self.assertIn("scroll_to_element", joined_rules)

    def test_declarative_ui_widgets_locked_to_rust_grammar(self) -> None:
        grammar_rs = Path(__file__).resolve().parents[2] / "crates" / "selfware-mobile" / "src" / "grammar.rs"
        self.assertTrue(grammar_rs.is_file(), f"Missing Rust grammar.rs at {grammar_rs}")
        src = grammar_rs.read_text(encoding="utf-8")
        start = src.find("pub const ALLOWED_UI_NODE_TYPES")
        self.assertNotEqual(start, -1)
        after_eq = src[start:]
        open_idx = after_eq.find("= &[")
        self.assertNotEqual(open_idx, -1)
        block_start = open_idx + 4
        close_idx = after_eq.find("];", block_start)
        self.assertNotEqual(close_idx, -1)
        block = after_eq[block_start:close_idx]
        grammar_widgets = [
            line.strip().rstrip(",").strip('"')
            for line in block.splitlines()
            if line.strip().rstrip(",").startswith('"')
        ]

        self.assertEqual(len(mdm.DECLARATIVE_UI_WIDGETS), 27)
        self.assertEqual(list(mdm.DECLARATIVE_UI_WIDGETS), grammar_widgets)
        self.assertNotIn("Grid", mdm.DECLARATIVE_UI_WIDGETS)
        for expected in ("SuggestionChips", "KanbanBoard", "FlashcardDeck"):
            self.assertIn(expected, mdm.DECLARATIVE_UI_WIDGETS)

        rendered = mdm.render_mobile_agent_prompt()
        self.assertTrue(rendered["fits"])
        prompt = rendered["prompt"]
        self.assertIn("27 Native 120 Hz Widgets", prompt)
        self.assertNotIn("25 Native", prompt)
        widget_line = next(ln for ln in prompt.splitlines() if "Native 120 Hz Widgets" in ln)
        layout_line = next(ln for ln in prompt.splitlines() if "Responsive Layout" in ln)
        self.assertNotIn("Grid", widget_line)
        self.assertNotIn("Grid", layout_line)

    def test_prompt_constructor_includes_all_tools_and_fails_closed_over_budget(self) -> None:
        rendered = mdm.render_mobile_agent_prompt()
        self.assertTrue(rendered["fits"])
        self.assertEqual(rendered["device_count"], 10)
        self.assertEqual(rendered["verified_live_count"], 0)
        prompt = rendered["prompt"]
        self.assertIsNotNone(prompt)

        for tool in mdm.FUNCTIONGEMMA_ROUTER_TOOLS:
            self.assertIn(tool, prompt)
        for spec in mdm.PERIPHERAL_COMMANDS_SPEC:
            self.assertIn(spec["cmd"], prompt)
        for widget in mdm.DECLARATIVE_UI_WIDGETS:
            self.assertIn(widget, prompt)
        for action in mdm.DECLARATIVE_SWL_ACTIONS:
            self.assertIn(action, prompt)
        self.assertIn("Solana Seeker (Chapter 2)", prompt)
        self.assertIn("com.solanamobile.seedvaultimpl", prompt)

        # AGENTS.md Rule 3 & Rule 4: must fail closed rather than silently truncating when over budget.
        tight = mdm.render_mobile_agent_prompt(max_tokens=50)
        self.assertFalse(tight["fits"])
        self.assertIsNone(tight["prompt"])
        self.assertGreater(tight["shortfall_tokens"], 0)

    def test_cli_entrypoints_emit_valid_json(self) -> None:
        buf = io.StringIO()
        with mock.patch("sys.stdout", buf):
            rc = mdm.main(["fleet", "--device", "solana_seeker", "--device", "iphone_16_pro"])
        self.assertEqual(rc, 0)
        payload = json.loads(buf.getvalue())
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["device_count"], 2)

        err_buf = io.StringIO()
        with mock.patch("sys.stderr", err_buf):
            rc_over = mdm.main(["prompt", "--max-tokens", "32"])
        self.assertEqual(rc_over, 1)
        over_payload = json.loads(err_buf.getvalue())
        self.assertFalse(over_payload["fits"])

    def test_check_app_ingest_browserstack_and_align_cli_parity(self) -> None:
        # 1. `check-app` accepts all 27 widgets and rejects removed `Grid`.
        ok_spec = {
            "app_id": "top100-parity-check",
            "router_tools": ["create_micro_app"],
            "ui_nodes": [
                {"kind": w, "children_count": 4, "wrap_on_compact": True, "respects_phi_safe_area": True}
                for w in mdm.DECLARATIVE_UI_WIDGETS
            ],
            "swl_actions": ["AppendRecord"],
            "peripheral_commands": [],
            "grants": [],
            "solana_features": [],
            "fallbacks": [],
            "model_tier": "tier1_router_only",
            "app_in_foreground": True,
        }
        buf_ok = io.StringIO()
        fake_stdin_ok = mock.MagicMock()
        fake_stdin_ok.buffer = io.BytesIO(json.dumps(ok_spec).encode("utf-8"))
        with mock.patch("sys.stdin", fake_stdin_ok), mock.patch("sys.stdout", buf_ok):
            rc_ok = mdm.main(["check-app", "-", "--json"])
        self.assertEqual(rc_ok, 0)
        rep_ok = json.loads(buf_ok.getvalue())
        self.assertTrue(rep_ok["overall_ok"])
        self.assertEqual(rep_ok["supported_native_count"], 0)
        self.assertEqual(rep_ok["blocked_device_count"], 0)
        self.assertTrue(all(v["status"] == "unverified_reference" for v in rep_ok["device_verdicts"]))

        # Hardware-assuming spec without fallbacks must fail closed (`overall_ok: False`, `blocked`) on unprobed fleet,
        # and earn `supported_native` ONLY when `verified_live == True` and hardware was measured `"available"`.
        hw_spec = {
            **ok_spec,
            "app_id": "seeker-usb-seedvault-hw",
            "peripheral_commands": [{"cmd": "usb_enumerate"}],
            "grants": [{"interface": "usb_host", "user_confirmed": True, "allowed_usb_vids": [11415]}],
            "solana_features": ["seed_vault_tee"],
            "fallbacks": [],
            "model_tier": "tier2_builder_1gb",
        }
        unprobed_hw = mdm.audit_mobile_app_spec(hw_spec, list(mdm.default_mobile_fleet().values()))
        self.assertFalse(unprobed_hw["overall_ok"])
        self.assertEqual(unprobed_hw["supported_native_count"], 0)
        self.assertEqual(unprobed_hw["blocked_device_count"], 10)

        live_seeker = mdm.default_mobile_fleet()["solana_seeker"]
        live_seeker.verified_live = True
        live_seeker.ram_measured = True
        live_seeker.measurement_source = "adb_live_probe"
        live_seeker.interfaces["usb_host"] = "available"
        live_seeker.solana = mdm.SolanaMobileCapabilities(
            seed_vault_tee="available",
            mobile_wallet_adapter_2="available",
            seeker_genesis_token="available",
            solana_dapp_store=True,
            seed_vault_package="com.solanamobile.seedvaultimpl",
        )
        probed_hw = mdm.audit_mobile_app_spec(hw_spec, [live_seeker])
        self.assertTrue(probed_hw["overall_ok"])
        self.assertEqual(probed_hw["supported_native_count"], 1)
        self.assertEqual(probed_hw["device_verdicts"][0]["status"], "supported_native")

        grid_spec = {**ok_spec, "app_id": "grid-blocked", "ui_nodes": [{"kind": "Grid", "children_count": 2, "wrap_on_compact": True}]}
        buf_grid = io.StringIO()
        fake_stdin_grid = mock.MagicMock()
        fake_stdin_grid.buffer = io.BytesIO(json.dumps(grid_spec).encode("utf-8"))
        with mock.patch("sys.stdin", fake_stdin_grid), mock.patch("sys.stdout", buf_grid):
            rc_grid = mdm.main(["check-app", "-", "--json"])
        self.assertEqual(rc_grid, 1)
        rep_grid = json.loads(buf_grid.getvalue())
        self.assertFalse(rep_grid["overall_ok"])
        self.assertTrue(any("Grid" in err for err in rep_grid["global_errors"]))

        # 2. `ingest-browserstack` fails closed on missing overflow/overlap, unverified app_automate, zero ts, or Linux cloud claim.
        fleet = mdm.default_mobile_fleet()
        s24u_inv = fleet["samsung_galaxy_s24_ultra"].to_peripheral_inventory_json()
        self.assertFalse(s24u_inv["airgap_verified"])
        s24u_inv["verified_live"] = True
        s24u_inv["airgap_verified"] = True
        s24u_inv["probed_at_ms"] = 1765700000000
        s24u_inv["ram_mib"] = 99999
        bad_inv = dict(s24u_inv)
        bad_inv["verified_live"] = False
        bad_forged_zero_ts = dict(s24u_inv)
        bad_forged_zero_ts["probed_at_ms"] = 0
        bad_forged_unverified_airgap = dict(s24u_inv)
        bad_forged_unverified_airgap["verified_live"] = False
        bad_forged_unverified_airgap["airgap_verified"] = True

        mixed_receipts = [
            {
                "slug": "samsung_galaxy_tab_s10_plus",
                "session_id": "bs_tab_1",
                "kind": "mobile_web",
                "status": "passed",
                "probed_at_ms": 1765700000100,
                "web_probe": {
                    "userAgent": "Mozilla/5.0 (Linux; Android 15) Chrome/131.0",
                    "platform": "Linux armv81",
                    "viewport": {"width": 800, "height": 1280, "dpr": 2, "viewportClass": "tablet"},
                    "horizontalOverflow": False,
                    "phiOverlapPx": 0,
                    "capabilities": {"webassembly": True, "webaudio_pcm": True, "webauthn_passkeys": True},
                },
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
            },
            {
                "slug": "samsung_galaxy_s24_ultra",
                "session_id": "bs_app_1",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": s24u_inv,
            },
            {
                "slug": "linux_local_chromium",
                "session_id": "local_linux_1",
                "kind": "desktop_web",
                "status": "passed",
                "os": "Linux (local/container)",
                "probed_at_ms": 1765700000200,
                "provenance": "local_container",
                "runner": "local_or_container_playwright_chromium",
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {"viewport": {"width": 1920, "height": 1080}},
            },
            # Rejects:
            {
                "slug": "iphone_16_pro",
                "session_id": "bs_none_ov",
                "kind": "mobile_web",
                "status": "passed",
                "horizontal_overflow": None,
                "phi_overlap_px": 0,
                "web_probe": {"viewport": {"width": 402, "height": 874}, "capabilities": {"webassembly": True, "webaudio_pcm": True, "webauthn_passkeys": True}},
            },
            {
                "slug": "iphone_15",
                "session_id": "bs_none_phi",
                "kind": "mobile_web",
                "status": "passed",
                "horizontal_overflow": False,
                "phi_overlap_px": None,
                "web_probe": {"viewport": {"width": 393, "height": 852}, "capabilities": {"webassembly": True, "webaudio_pcm": True, "webauthn_passkeys": True}},
            },
            {
                "slug": "samsung_galaxy_s24",
                "session_id": "bs_unverified",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": bad_inv,
            },
            {
                "slug": "linux_fake",
                "session_id": "bs_linux_fake",
                "kind": "desktop_web",
                "status": "passed",
                "os": "Linux",
                "probed_at_ms": 1765700000300,
                "provenance": "browserstack_cloud",
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {"viewport": {"width": 1920, "height": 1080}},
            },
            {
                "slug": "samsung_galaxy_s24",
                "session_id": "bs_forged_zero_ts_airgap",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": bad_forged_zero_ts,
            },
            {
                "slug": "samsung_galaxy_s24",
                "session_id": "bs_forged_unverified_airgap",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": bad_forged_unverified_airgap,
            },
        ]
        buf_ing = io.StringIO()
        fake_stdin_ing = mock.MagicMock()
        fake_stdin_ing.buffer = io.BytesIO(json.dumps(mixed_receipts).encode("utf-8"))
        with mock.patch("sys.stdin", fake_stdin_ing), mock.patch("sys.stdout", buf_ing):
            rc_ing = mdm.main(["ingest-browserstack", "-", "--json"])
        self.assertEqual(rc_ing, 1)
        ing_payload = json.loads(buf_ing.getvalue())
        self.assertFalse(ing_payload["ok"])
        self.assertEqual(ing_payload["ingestion"]["accepted_count"], 3)
        self.assertEqual(ing_payload["ingestion"]["rejected_count"], 6)
        tab_dev = ing_payload["verified_devices"]["samsung_galaxy_tab_s10_plus"]
        self.assertEqual(tab_dev["web_companion"]["viewport_class"], "tablet")
        self.assertEqual(tab_dev["web_companion"]["webgpu"], "unmeasured")
        self.assertEqual(tab_dev["web_companion"]["browser_engine"], "unmeasured")
        self.assertIs(tab_dev["web_companion"]["webaudio_pcm"], True)
        self.assertIs(tab_dev["web_companion"]["webauthn_passkeys"], True)
        self.assertIsNone(tab_dev["web_companion"]["speech_synthesis"])
        self.assertIsNone(tab_dev["web_companion"]["refresh_rate_hz"])
        self.assertFalse(tab_dev["verified_live"])
        self.assertFalse(tab_dev["airgap_verified"])
        self.assertFalse(tab_dev["ram_measured"])
        self.assertTrue(tab_dev["measurement_source"].startswith("receipt_ingested:browserstack_web:"))
        s24u_dev = ing_payload["verified_devices"]["samsung_galaxy_s24_ultra"]
        self.assertFalse(s24u_dev["verified_live"])
        self.assertFalse(s24u_dev["airgap_verified"])
        self.assertFalse(s24u_dev["ram_measured"])
        self.assertEqual(s24u_dev["ram_mib"], 12288)
        self.assertTrue(s24u_dev["measurement_source"].startswith("receipt_ingested:browserstack_app:"))

        # 3. `align --json` matches Rust `build_native_alignment_bundle`.
        buf_align = io.StringIO()
        with mock.patch("sys.stdout", buf_align):
            rc_align = mdm.main(["align", "--engine-port", "8787", "--phi-port", "7777", "--json"])
        self.assertEqual(rc_align, 0)
        align_payload = json.loads(buf_align.getvalue())
        self.assertTrue(align_payload["ok"])
        self.assertEqual(align_payload["architecture"], "zero_middleware_native_rust_stack")
        self.assertEqual(align_payload["engine_endpoint"], "http://127.0.0.1:8787/v1")
        self.assertIn("mcpServers", align_payload["neon_and_peer_mcp_config"])

        # 4. `prompt --include-live-adb` fails closed when no authorized ADB device exists.
        err_adb = io.StringIO()
        with mock.patch.object(mdm, "probe_android_device_via_adb", return_value={"ok": False, "measurement_source": "no_authorized_adb_device", "error": "none"}):
            with mock.patch("sys.stderr", err_adb):
                rc_prompt_adb = mdm.main(["prompt", "--include-live-adb", "--serial", "SEEKER_1"])
        self.assertEqual(rc_prompt_adb, 1)
        self.assertIn("no_authorized_adb_device", err_adb.getvalue())

    def test_m21_polish_private_dirs_and_probe_js_query_selector_all(self) -> None:
        expected_dirs = frozenset({
            ".claude",
            ".codex",
            ".agents",
            ".qwen",
            ".superpowers",
            ".git",
            ".selfware",
        })
        self.assertEqual(mdm._PRIVATE_DISCOVERY_DIRS, expected_dirs)

        for d in expected_dirs:
            for variant in (d, d.upper(), d.capitalize()):
                with self.assertRaises(ValueError, msg=f"expected private dir rejection for {variant}"):
                    mdm._read_cli_json_input(f"/tmp/fake/{variant}/payload.json")

        # Component matching must still allow lookalike non-private filenames like `.claude-example.json`.
        with tempfile.TemporaryDirectory() as td:
            safe_file = Path(td) / ".claude-example.json"
            safe_file.write_text('{"ok": true}', encoding="utf-8")
            self.assertEqual(mdm._read_cli_json_input(str(safe_file)), '{"ok": true}')

        # MOBILE_WEB_CAPABILITY_PROBE_JS uses querySelectorAll + !mascot.contains(caption) and matches Rust 1:1.
        js = mdm.MOBILE_WEB_CAPABILITY_PROBE_JS
        self.assertIn("doc.querySelectorAll('.phi-mascot-wrapper')", js)
        self.assertIn("doc.querySelectorAll('.narration-panel, #transcript, [data-phi-caption]')", js)
        self.assertIn("mascot.contains(caption)", js)
        self.assertNotIn("doc.querySelector(", js)

        mobile_cmd_rs = Path(__file__).resolve().parents[2] / "src" / "cli" / "mobile_cmd.rs"
        self.assertTrue(mobile_cmd_rs.is_file(), f"Missing Rust mobile_cmd.rs at {mobile_cmd_rs}")
        rs_src = mobile_cmd_rs.read_text(encoding="utf-8")
        marker = 'pub(crate) const MOBILE_WEB_CAPABILITY_PROBE_JS: &str = r#"'
        start = rs_src.find(marker)
        self.assertNotEqual(start, -1)
        js_start = start + len(marker)
        js_end = rs_src.find('"#;', js_start)
        self.assertNotEqual(js_end, -1)
        self.assertEqual(js, rs_src[js_start:js_end])

        # Verify actual JS pairwise overlap accumulation and descendant skipping when node is available.
        node_bin = shutil.which("node")
        if node_bin:
            node_check = (
                "const probeSrc = process.argv[1];\n"
                "const makeRect = (l, t, r, b) => ({ left: l, top: t, right: r, bottom: b, width: r - l, height: b - t });\n"
                "const mascot = { getBoundingClientRect: () => makeRect(0, 0, 100, 100), contains: (el) => el === insideCap };\n"
                "const insideCap = { getBoundingClientRect: () => makeRect(10, 10, 50, 50) };\n"
                "const cap1 = { getBoundingClientRect: () => makeRect(80, 0, 110, 10) };\n"
                "const cap2 = { getBoundingClientRect: () => makeRect(0, 90, 20, 120) };\n"
                "global.navigator = {}; global.window = { innerWidth: 400, innerHeight: 800 };\n"
                "global.document = { documentElement: { clientWidth: 400, scrollWidth: 400 }, querySelectorAll: (sel) => sel.includes('phi-mascot-wrapper') ? [mascot] : [insideCap, cap1, cap2] };\n"
                "const res = eval(probeSrc);\n"
                "if (res.phiOverlapPx !== 400) { console.error('unexpected overlap', res.phiOverlapPx); process.exit(1); }\n"
            )
            proc = subprocess.run([node_bin, "-e", node_check, js], capture_output=True, text=True, check=False)
            self.assertEqual(proc.returncode, 0, proc.stderr or proc.stdout)

    def test_m21_polish_receipt_edge_cases_null_caps_nonfinite_failed_cases_and_null_aliases(self) -> None:
        fleet = mdm.default_mobile_fleet()
        ts = 1765700123456
        base_desktop = lambda sid, probe: {
            "slug": sid,
            "session_id": sid,
            "kind": "desktop_web",
            "status": "passed",
            "os": "Windows",
            "probed_at_ms": ts,
            "horizontal_overflow": False,
            "phi_overlap_px": 0,
            "web_probe": probe,
        }
        receipts = [
            # Accepted: desktop_web with omitted capabilities
            base_desktop("desk_omit_caps", {"viewport": {"width": 1280, "height": 800}}),
            # Rejected: desktop_web with capabilities: null
            base_desktop("desk_null_caps", {"viewport": {"width": 1280, "height": 800}, "capabilities": None}),
            # Rejected: desktop_web with capabilities: "bad"
            base_desktop("desk_bad_caps", {"viewport": {"width": 1280, "height": 800}, "capabilities": "bad"}),
            # Rejected: load_test with NaN / Inf / -Inf p95 or error_rate
            {
                "slug": "load_nan_p95",
                "session_id": "load_nan_p95",
                "kind": "load_test",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"requests_total": 100, "error_rate_pct": 0.1, "p95_latency_ms": float("nan")},
            },
            {
                "slug": "load_inf_p95",
                "session_id": "load_inf_p95",
                "kind": "load_test",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"requests_total": 100, "error_rate_pct": 0.1, "p95_latency_ms": float("inf")},
            },
            {
                "slug": "load_nan_err",
                "session_id": "load_nan_err",
                "kind": "load_test",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"requests_total": 100, "error_rate_pct": float("nan"), "p95_latency_ms": 20.0},
            },
            {
                "slug": "load_inf_err",
                "session_id": "load_inf_err",
                "kind": "load_test",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"requests_total": 100, "error_rate_pct": float("inf"), "p95_latency_ms": 20.0},
            },
            # Accepted: test_management with failed_cases omitted or 0
            {
                "slug": "tm_omit_failed",
                "session_id": "tm_omit_failed",
                "kind": "test_management",
                "status": "passed",
                "os": "OS X",
                "probed_at_ms": ts,
                "metrics": {"test_run_id": "run_1", "test_case_id": "tc_1"},
            },
            # Rejected: test_management with malformed failed_cases ("2", -1, True, None, 1.5)
            *[
                {
                    "slug": f"tm_bad_failed_{idx}",
                    "session_id": f"tm_bad_failed_{idx}",
                    "kind": "test_management",
                    "status": "passed",
                    "os": "OS X",
                    "probed_at_ms": ts,
                    "metrics": {"test_run_id": "run_1", "test_case_id": "tc_1", "failed_cases": bad_val},
                }
                for idx, bad_val in enumerate(("2", -1, True, None, 1.5))
            ],
            # Null-alias shadowing:
            # Rejected: percy diff_count=null shadows unapproved_diffs=3
            {
                "slug": "percy_null_alias_fail",
                "session_id": "percy_null_alias_fail",
                "kind": "percy",
                "status": "passed",
                "os": "OS X",
                "probed_at_ms": ts,
                "metrics": {"snapshots_count": 5, "diff_count": None, "unapproved_diffs": 3},
            },
            # Accepted: percy primary keys null, valid alias keys
            {
                "slug": "percy_null_alias_ok",
                "session_id": "percy_null_alias_ok",
                "kind": "percy",
                "status": "passed",
                "os": "OS X",
                "probed_at_ms": ts,
                "metrics": {"snapshots_count": None, "snapshots": 5, "diff_count": None, "unapproved_diffs": 0},
            },
            # Rejected: accessibility critical_issues=null shadows critical=2
            {
                "slug": "a11y_null_alias_fail",
                "session_id": "a11y_null_alias_fail",
                "kind": "accessibility",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"critical_issues": None, "critical": 2, "serious_issues": 0},
            },
            # Accepted: accessibility primary keys null, valid alias keys
            {
                "slug": "a11y_null_alias_ok",
                "session_id": "a11y_null_alias_ok",
                "kind": "accessibility",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"critical_issues": None, "critical": 0, "serious_issues": None, "serious": 0},
            },
            # Rejected: load_test error_rate_pct=null shadows error_rate=8.0
            {
                "slug": "load_null_alias_fail",
                "session_id": "load_null_alias_fail",
                "kind": "load_test",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"requests_total": None, "requests": 100, "error_rate_pct": None, "error_rate": 8.0, "p95_latency_ms": 20.0},
            },
            # Accepted: load_test primary keys null, valid alias keys
            {
                "slug": "load_null_alias_ok",
                "session_id": "load_null_alias_ok",
                "kind": "load_test",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"requests_total": None, "requests": 100, "error_rate_pct": None, "error_rate": 0.5, "p95_latency_ms": 20.0},
            },
        ]
        rep = mdm.ingest_browserstack_receipts(fleet, receipts)
        self.assertEqual(
            rep["accepted_slugs"],
            ["desk_omit_caps", "tm_omit_failed", "percy_null_alias_ok", "a11y_null_alias_ok", "load_null_alias_ok"],
        )
        self.assertEqual(rep["rejected_count"], 14, rep["rejections"])
        rejected_ids = {r["session_id"]: r["reason"] for r in rep["rejections"]}
        self.assertIn("capability check failed", rejected_ids["desk_null_caps"])
        self.assertIn("capability check failed", rejected_ids["desk_bad_caps"])
        self.assertIn("diff_count=3", rejected_ids["percy_null_alias_fail"])
        self.assertIn("critical=2", rejected_ids["a11y_null_alias_fail"])
        self.assertIn("exceeds 5.0% ceiling", rejected_ids["load_null_alias_fail"])

    def test_tier5_gap3_and_gap5_symlinks_and_contradictory_receipts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            priv_claude = root / "priv" / ".claude"
            priv_git = root / "priv" / ".git"
            priv_claude.mkdir(parents=True)
            priv_git.mkdir(parents=True)
            secret_claude = priv_claude / "bs_secret.json"
            secret_git = priv_git / "config.json"
            secret_claude.write_text('[{"slug": "iphone_16_pro"}]', encoding="utf-8")
            secret_git.write_text('[{"slug": "iphone_16_pro"}]', encoding="utf-8")

            links_dir = root / "links"
            links_dir.mkdir()
            file_link = links_dir / "safe_receipts.json"
            file_link.symlink_to(secret_claude)
            dir_link = links_dir / "git_link"
            dir_link.symlink_to(priv_git)

            with self.assertRaises(ValueError):
                mdm._read_cli_json_input(str(file_link))
            with self.assertRaises(ValueError):
                mdm._read_cli_json_input(str(dir_link / "config.json"))

        fleet = mdm.default_mobile_fleet()
        ts = 1765700000000
        ifaces_absent = [
            {
                "interface": name,
                "availability": "hardware_absent" if name == "usb_host" else "available",
            }
            for name in mdm.ALL_PERIPHERAL_INTERFACES
        ]
        ifaces_avail = [
            {
                "interface": name,
                "availability": "available" if name == "usb_host" else "permission_required",
            }
            for name in mdm.ALL_PERIPHERAL_INTERFACES
        ]
        receipts = [
            {
                "slug": "mac_safari",
                "session_id": "desk_nested_zero",
                "kind": "desktop_web",
                "status": "passed",
                "os": "OS X",
                "probed_at_ms": ts,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {"probed_at_ms": 0, "viewport": {"width": 1440, "height": 900}},
            },
            {
                "slug": "win_edge",
                "session_id": "desk_nested_mismatch",
                "kind": "desktop_web",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {"probed_at_ms": ts + 500, "viewport": {"width": 1920, "height": 1080}},
            },
            {
                "slug": "win_a11y",
                "session_id": "a11y_metrics_zero",
                "kind": "accessibility",
                "status": "passed",
                "os": "Windows",
                "probed_at_ms": ts,
                "metrics": {"probed_at_ms": 0, "critical_issues": 0, "serious_issues": 0},
            },
            {
                "slug": "samsung_galaxy_s24_ultra",
                "session_id": "app_usb_true_absent",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": {
                    "platform": "android",
                    "airgap_verified": True,
                    "verified_live": True,
                    "probed_at_ms": ts,
                    "usb_host_supported": True,
                    "interfaces": ifaces_absent,
                },
            },
            {
                "slug": "samsung_galaxy_s24_ultra",
                "session_id": "app_usb_false_avail",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": {
                    "platform": "android",
                    "airgap_verified": True,
                    "verified_live": True,
                    "probed_at_ms": ts,
                    "usb_host_supported": False,
                    "interfaces": ifaces_avail,
                },
            },
        ]
        rep = mdm.ingest_browserstack_receipts(fleet, receipts)
        self.assertEqual(rep["accepted_count"], 0, rep["accepted_slugs"])
        self.assertEqual(rep["rejected_count"], 5, rep["rejections"])
        by_id = {r["session_id"]: r["reason"] for r in rep["rejections"]}
        self.assertIn("web_probe.probed_at_ms", by_id["desk_nested_zero"])
        self.assertIn("mismatches", by_id["desk_nested_mismatch"])
        self.assertIn("metrics.probed_at_ms", by_id["a11y_metrics_zero"])
        self.assertIn("usb_host_supported", by_id["app_usb_true_absent"])
        self.assertIn("usb_host_supported", by_id["app_usb_false_avail"])

    def test_simulator_release_and_ci_harnesses_fail_closed_honestly(self) -> None:
        repo_root = Path(__file__).resolve().parents[2]
        rel_script = repo_root / "scripts" / "release_device_validation.sh"
        sim_script = repo_root / "scripts" / "mobile_simulator_validation.sh"
        ci_workflow = repo_root / ".github" / "workflows" / "mobile-ci.yml"

        # 1. mobile-ci.yml active steps require SelfwareSubstrateUITests and non-zero Executed test counts for both bundles.
        import verify_mobile_artifact_bound_evidence as vma_ci
        ci_src = ci_workflow.read_text(encoding="utf-8")
        parsed_ci = vma_ci.parse_github_workflow_active_steps(ci_src)
        active_ci_runs = "\n".join(st["run_active"] for st in parsed_ci["active_steps"])
        self.assertTrue(all(not st["is_disabled_if"] and not st["has_continue_on_error"] for st in parsed_ci["all_steps"]))
        self.assertIn('if [ "$HAS_UI_TEST_TARGET" != "1" ]; then', active_ci_runs)
        self.assertIn('"-only-testing:SelfwareSubstrateTests"', active_ci_runs)
        self.assertIn('"-only-testing:SelfwareSubstrateUITests"', active_ci_runs)
        self.assertIn("SelfwareSubstrateTests.xctest", active_ci_runs)
        self.assertIn("SelfwareSubstrateUITests.xctest", active_ci_runs)
        self.assertIn("Executed\\s+([1-9][0-9]*)\\s+tests?", active_ci_runs)

        # 2. release_device_validation.sh requires positive decode_tps, non-empty boot --auto model, and exits 2 on skips.
        with tempfile.TemporaryDirectory(prefix="sw_rel_val_test_") as td:
            tmp = Path(td)
            fake_bin = tmp / "fake_selfware"
            fake_bin.write_text(
                "#!/usr/bin/env bash\n"
                "if [[ \"${1:-}\" == \"--version\" ]]; then echo 'selfware 0.9.19'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"boot\" && \"${2:-}\" == \"--bench\" ]]; then\n"
                "  printf '%s\\n' \"${FAKE_BENCH_JSON}\"\n"
                "  exit 0\n"
                "fi\n"
                "if [[ \"${1:-}\" == \"-c\" && \"${3:-}\" == \"boot\" && \"${4:-}\" == \"--auto\" ]]; then\n"
                "  printf '%s\\n' \"${FAKE_AUTO_TOML}\" > \"$2\"\n"
                "  exit 0\n"
                "fi\n"
                "exit 1\n",
                encoding="utf-8",
            )
            fake_bin.chmod(0o755)

            base_bench = {
                "axis1_passed": 12,
                "axis2_passed": 16,
                "zero_fabrication_passed": 8,
                "tool_routing_passed": 8,
                "tool_routing_total": 8,
                "required_tool_routing_passed": 4,
                "required_tool_routing_total": 4,
                "total_elapsed_ms": 42,
            }

            def run_rel(perf_matrix, auto_toml: str) -> subprocess.CompletedProcess:
                env = os.environ.copy()
                payload = dict(base_bench)
                if perf_matrix is not None:
                    payload["perf_matrix"] = perf_matrix
                env["FAKE_BENCH_JSON"] = json.dumps(payload)
                env["FAKE_AUTO_TOML"] = auto_toml
                return subprocess.run(
                    ["bash", str(rel_script), "--bin", str(fake_bin)],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )

            # Empty or zero-tps perf_matrix fails closed before PASS.
            r_empty = run_rel([], 'model = "qwen3-4b"\n')
            self.assertNotEqual(r_empty.returncode, 0)
            self.assertNotIn("Local host: PASS", r_empty.stdout)

            r_zero_tps = run_rel([{"decode_tps": 0.0}], 'model = "qwen3-4b"\n')
            self.assertNotEqual(r_zero_tps.returncode, 0)
            self.assertNotIn("Local host: PASS", r_zero_tps.stdout)

            # Missing or empty model in auto.toml fails closed before boot --auto PASS.
            r_no_model = run_rel([{"decode_tps": 128.4}], 'endpoint = "http://127.0.0.1:8787/v1"\n')
            self.assertNotEqual(r_no_model.returncode, 0)
            self.assertNotIn("Local boot --auto: PASS", r_no_model.stdout)

            r_blank_model = run_rel([{"decode_tps": 128.4}], 'model = "   "\n')
            self.assertNotEqual(r_blank_model.returncode, 0)
            self.assertNotIn("Local boot --auto: PASS", r_blank_model.stdout)

            # Valid bench + valid auto model prints model and exits 2 because Docker/EPYC/ADB/iOS were skipped.
            r_skipped = run_rel([{"decode_tps": 128.4}], 'model = "lfm3-1.7b-gsq-1gb"\n')
            self.assertEqual(r_skipped.returncode, 2, r_skipped.stderr)
            self.assertIn("Local host: PASS", r_skipped.stdout)
            self.assertIn('Local boot --auto: PASS (model = "lfm3-1.7b-gsq-1gb")', r_skipped.stdout)
            self.assertIn("incomplete (fail-closed)", r_skipped.stderr)

        # 3. mobile_simulator_validation.sh fails closed non-zero on skipped stages (even without --strict or with --report-only).
        with tempfile.TemporaryDirectory(prefix="sw_sim_skip_test_") as td:
            tmp = Path(td)
            empty_bin = tmp / "bin"
            empty_bin.mkdir()
            for tool in (
                "bash", "sh", "env", "mktemp", "python3", "uname", "mkdir", "rm", "cp", "mv",
                "cat", "dirname", "basename", "rmdir", "touch", "chmod", "date", "tr", "sed",
                "awk", "grep", "find", "sort", "tail",
            ):
                found = shutil.which(tool)
                if found:
                    (empty_bin / tool).symlink_to(found)
            env = {
                "PATH": str(empty_bin),
                "HOME": str(tmp / "home"),
                "ANDROID_HOME": str(tmp / "no_sdk"),
            }
            os.makedirs(env["HOME"], exist_ok=True)

            for idx, extra_flags in enumerate(([], ["--report-only"])):
                art_dir = tmp / f"art_{idx}"
                proc = subprocess.run(
                    ["bash", str(sim_script), "--android", "--artifacts-dir", str(art_dir), *extra_flags],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(proc.returncode, 0, proc.stderr or proc.stdout)
                self.assertTrue((art_dir / "mobile_validation_report.json").is_file())

        # 4. Android S3 requires executed_tests > 0 (OK (0 tests) or missing summary -> FAIL) AND SWMV vault verification before PASS.
        with tempfile.TemporaryDirectory(prefix="sw_android_s3_test_") as td:
            root = Path(td)
            (root / "scripts").mkdir(parents=True)
            shutil.copy2(sim_script, root / "scripts" / "mobile_simulator_validation.sh")
            (root / "crates/selfware-mobile/include").mkdir(parents=True)
            (root / "crates/selfware-mobile/src").mkdir(parents=True)
            (root / "crates/selfware-mobile/Cargo.toml").write_text("[package]\nname='selfware-mobile'\n", encoding="utf-8")
            (root / "crates/selfware-mobile/include/selfware_mobile.h").write_text("", encoding="utf-8")
            (root / "crates/selfware-mobile/src/lib.rs").write_text("", encoding="utf-8")

            android_proj = root / "mobile/android/SelfwareSubstrate"
            (android_proj / "app/src/androidTest").mkdir(parents=True)
            (android_proj / "app/src/androidTest/SampleTest.kt").write_text("class SampleTest\n", encoding="utf-8")

            valid_apk = root / "app-debug.apk"
            with zipfile.ZipFile(valid_apk, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"ELF_CORE")
                zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"ELF_JNI")

            sdk_dir = root / "sdk"
            (sdk_dir / "platforms/android-35").mkdir(parents=True)

            bin_dir = root / "bin"
            bin_dir.mkdir()
            for tool in (
                "bash", "sh", "env", "mktemp", "python3", "uname", "mkdir", "rm", "cp", "mv",
                "cat", "dirname", "basename", "rmdir", "touch", "chmod", "date", "tr", "sed",
                "awk", "grep", "find", "sort", "tail", "unzip",
            ):
                found = shutil.which(tool)
                if found and not (bin_dir / tool).exists():
                    (bin_dir / tool).symlink_to(found)

            def write_stub(path: Path, body: str) -> None:
                path.write_text(body, encoding="utf-8")
                path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

            write_stub(bin_dir / "sleep", "#!/usr/bin/env bash\nexit 0\n")
            write_stub(
                bin_dir / "git",
                "#!/usr/bin/env bash\n"
                "if [[ \"$*\" == *\"--short\"* ]]; then echo deadbeefcafe; else echo deadbeefcafedeadbeefcafedeadbeefcafe1234; fi\n",
            )
            write_stub(
                bin_dir / "gradle",
                "#!/usr/bin/env bash\n"
                "for arg in \"$@\"; do\n"
                "  if [[ \"$arg\" == \":app:testDebugUnitTest\" ]]; then\n"
                "    unit_mode=\"${UNIT_MODE:-xml_pass}\"\n"
                "    if [[ \"$unit_mode\" == \"xml_pass\" ]]; then\n"
                "      mkdir -p app/build/test-results/testDebugUnitTest\n"
                "      printf '<testsuite name=\"UiNodeParsingTest\" tests=\"8\" skipped=\"0\" failures=\"0\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "    elif [[ \"$unit_mode\" == \"xml_zero\" ]]; then\n"
                "      mkdir -p app/build/test-results/testDebugUnitTest\n"
                "      printf '<testsuite name=\"UiNodeParsingTest\" tests=\"0\" skipped=\"0\" failures=\"0\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "    elif [[ \"$unit_mode\" == \"xml_skipped\" ]]; then\n"
                "      mkdir -p app/build/test-results/testDebugUnitTest\n"
                "      printf '<testsuite name=\"UiNodeParsingTest\" tests=\"4\" skipped=\"1\" failures=\"0\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "    elif [[ \"$unit_mode\" == \"xml_failed\" ]]; then\n"
                "      mkdir -p app/build/test-results/testDebugUnitTest\n"
                "      printf '<testsuite name=\"UiNodeParsingTest\" tests=\"4\" skipped=\"0\" failures=\"1\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "    fi\n"
                "  fi\n"
                "  if [[ \"$arg\" == \":app:connectedDebugAndroidTest\" ]]; then\n"
                "    echo 'FORBIDDEN: connectedDebugAndroidTest must not run over staged APK (MC-2)' >&2\n"
                "    exit 99\n"
                "  fi\n"
                "  if [[ \"$arg\" == \":app:assembleDebugAndroidTest\" ]]; then\n"
                "    mkdir -p app/build/outputs/apk/androidTest/debug\n"
                "    cp \"" + str(valid_apk) + "\" app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk\n"
                "    exit 0\n"
                "  fi\n"
                "done\n"
                "exit 0\n",
            )
            # Minimal valid 1x1 PNG (67 bytes; script verify_png_file requires >= 1024 B padded PNG).
            import struct
            import zlib

            def minimal_png_1k() -> bytes:
                sig = b"\x89PNG\r\n\x1a\n"
                ihdr = struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0)
                def chunk(tag: bytes, data: bytes) -> bytes:
                    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
                raw = b"".join(b"\x00" + (b"\x10\x14\x18" * 16) for _ in range(16))
                pad = chunk(b"tEXt", b"comment\x00" + (b"S" * 1100))
                return sig + chunk(b"IHDR", ihdr) + pad + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

            png_file = root / "screen.png"
            png_file.write_bytes(minimal_png_1k())
            write_stub(
                bin_dir / "adb",
                "#!/usr/bin/env bash\n"
                "if [[ \"${1:-}\" == \"version\" ]]; then echo 'Android Debug Bridge version 1.0.41'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"start-server\" ]]; then exit 0; fi\n"
                "if [[ \"${1:-}\" == \"devices\" ]]; then printf 'List of devices attached\\nemulator-5554\\tdevice\\n'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"-s\" ]]; then shift 2; fi\n"
                "if [[ \"${1:-}\" == \"get-state\" ]]; then echo 'device'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"install\" ]]; then echo 'Success'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"logcat\" ]]; then exit 0; fi\n"
                "if [[ \"${1:-}\" == \"exec-out\" && \"${2:-}\" == \"screencap\" ]]; then cat \"" + str(png_file) + "\"; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"shell\" ]]; then\n"
                "  shift\n"
                "  cmd=\"$*\"\n"
                "  if [[ \"$cmd\" == *\"am instrument\"* ]]; then\n"
                "    if [[ \"${INSTR_MODE:-}\" == \"xml_pass\" || \"${INSTR_MODE:-}\" == \"am_pass\" ]]; then\n"
                "      printf 'INSTRUMENTATION_STATUS: numtests=6\\nOK (6 tests)\\n'\n"
                "    elif [[ \"${INSTR_MODE:-}\" == \"xml_zero\" || \"${INSTR_MODE:-}\" == \"am_zero\" ]]; then\n"
                "      echo 'OK (0 tests)'\n"
                "    fi\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == \"pidof design.selfware.substrate\" ]]; then echo '4242'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"am start\"* ]]; then echo 'Status: ok'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"ls no_backup\"* ]]; then echo 'vault'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"find no_backup/vault -type f\"* ]]; then\n"
                "    if [[ \"${VAULT_COUNT:-1}\" == \"1\" ]]; then echo 'no_backup/vault/apps/a/data.enc'; fi\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"head -c 4\"* ]]; then printf 'SWMV'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"-name '*.key'\"* ]]; then exit 0; fi\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )

            def run_s3(instr_mode: str, vault_count: str, tag: str) -> Tuple[int, Dict]:
                art = root / f"art_{tag}"
                run_env = {
                    "PATH": str(bin_dir),
                    "HOME": str(root / "home"),
                    "ANDROID_HOME": str(sdk_dir),
                    "ANDROID_SDK_ROOT": str(sdk_dir),
                    "INSTR_MODE": instr_mode,
                    "VAULT_COUNT": vault_count,
                }
                os.makedirs(run_env["HOME"], exist_ok=True)
                proc = subprocess.run(
                    [
                        "bash",
                        str(root / "scripts" / "mobile_simulator_validation.sh"),
                        "--android",
                        "--apk",
                        str(valid_apk),
                        "--artifacts-dir",
                        str(art),
                    ],
                    env=run_env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                rep = json.loads((art / "mobile_validation_report.json").read_text(encoding="utf-8"))
                return proc.returncode, rep

            for bad_mode in ("no_summary", "xml_zero", "am_zero"):
                rc_bad, rep_bad = run_s3(bad_mode, "1", bad_mode)
                self.assertNotEqual(rc_bad, 0, f"mode={bad_mode} must exit non-zero")
                s3_bad = next(s for s in rep_bad["stages"] if s["id"] == "android.s3")
                self.assertEqual(s3_bad["status"], "FAIL", f"mode={bad_mode}: {s3_bad}")
                self.assertIn("Android instrumentation executed 0 tests or emitted no test summary", s3_bad["details"])

            # Executed tests > 0 but 0 SWMV vault files -> SKIP (never PASS), exit non-zero.
            rc_no_vault, rep_no_vault = run_s3("xml_pass", "0", "no_vault")
            self.assertNotEqual(rc_no_vault, 0)
            s3_no_vault = next(s for s in rep_no_vault["stages"] if s["id"] == "android.s3")
            self.assertEqual(s3_no_vault["status"], "SKIP")

            # Executed tests > 0 AND >= 1 SWMV vault file -> PASS and exit 0.
            rc_ok, rep_ok = run_s3("xml_pass", "1", "all_ok")
            self.assertEqual(rc_ok, 0, rep_ok)
            s1_ok = next(s for s in rep_ok["stages"] if s["id"] == "android.s1")
            self.assertEqual(s1_ok["status"], "PASS")
            self.assertIn("8 passed", s1_ok["details"])
            s3_ok = next(s for s in rep_ok["stages"] if s["id"] == "android.s3")
            self.assertEqual(s3_ok["status"], "PASS")
            self.assertIn("Executed 6 test(s)", s3_ok["details"])

            # 5. Android S1 clears stale testDebugUnitTest XML and fails closed on missing/zero/skipped/failed JUnit XML.
            stale_dir = android_proj / "app/build/test-results/testDebugUnitTest"
            for unit_bad in ("no_xml", "xml_zero", "xml_skipped", "xml_failed"):
                stale_dir.mkdir(parents=True, exist_ok=True)
                (stale_dir / "TEST-stale-green.xml").write_text(
                    '<testsuite name="StaleGreen" tests="12" skipped="0" failures="0" errors="0"/>\n',
                    encoding="utf-8",
                )
                art_u = root / f"art_s1_{unit_bad}"
                u_env = {
                    "PATH": str(bin_dir),
                    "HOME": str(root / "home"),
                    "ANDROID_HOME": str(sdk_dir),
                    "ANDROID_SDK_ROOT": str(sdk_dir),
                    "UNIT_MODE": unit_bad,
                    "INSTR_MODE": "xml_pass",
                    "VAULT_COUNT": "1",
                }
                proc_u = subprocess.run(
                    [
                        "bash",
                        str(root / "scripts" / "mobile_simulator_validation.sh"),
                        "--android",
                        "--apk",
                        str(valid_apk),
                        "--artifacts-dir",
                        str(art_u),
                    ],
                    env=u_env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(proc_u.returncode, 0, f"unit_mode={unit_bad} must exit non-zero")
                rep_u = json.loads((art_u / "mobile_validation_report.json").read_text(encoding="utf-8"))
                s1_u = next(s for s in rep_u["stages"] if s["id"] == "android.s1")
                self.assertEqual(s1_u["status"], "FAIL", f"unit_mode={unit_bad}: {s1_u}")
                self.assertFalse((stale_dir / "TEST-stale-green.xml").exists())

            # 6. `rust.core` runs without `--skip` filters (`MC-7`), fails closed on 0 passed / all-ignored / unparsed summary,
            #    and explicitly reports `ignored_tests` as IGNORED/UNEXECUTED (never counting them in `executed_tests`).
            write_stub(
                bin_dir / "cargo",
                "#!/usr/bin/env bash\n"
                "printf '%s\\n' \"$*\" > \"" + str(root / "last_cargo_args.txt") + "\"\n"
                "case \"${RUST_MODE:-pass}\" in\n"
                "  pass)\n"
                "    echo 'running 42 tests'\n"
                "    echo 'test result: ok. 42 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s'\n"
                "    exit 0 ;;\n"
                "  zero)\n"
                "    echo 'running 0 tests'\n"
                "    echo 'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'\n"
                "    exit 0 ;;\n"
                "  all_ignored)\n"
                "    echo 'test result: ok. 0 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out'\n"
                "    exit 0 ;;\n"
                "  ignored_reported)\n"
                "    echo 'test result: ok. 10 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out'\n"
                "    exit 0 ;;\n"
                "  unparsed)\n"
                "    echo 'Finished test profile'\n"
                "    exit 0 ;;\n"
                "esac\n"
                "exit 1\n",
            )

            def run_rust_stage(mode: str) -> Tuple[int, Dict]:
                art_r = root / f"art_rust_{mode}"
                r_env = {
                    "PATH": str(bin_dir),
                    "HOME": str(root / "home"),
                    "RUST_MODE": mode,
                }
                proc_r = subprocess.run(
                    [
                        "bash",
                        str(root / "scripts" / "mobile_simulator_validation.sh"),
                        "--rust",
                        "--strict",
                        "--artifacts-dir",
                        str(art_r),
                    ],
                    env=r_env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                rep_r = json.loads((art_r / "mobile_validation_report.json").read_text(encoding="utf-8"))
                return proc_r.returncode, rep_r

            for bad_rust in ("zero", "all_ignored", "unparsed"):
                rc_r, rep_r = run_rust_stage(bad_rust)
                self.assertNotEqual(rc_r, 0, f"rust_mode={bad_rust} must fail closed")
                st_r = next(s for s in rep_r["stages"] if s["id"] == "rust.core")
                self.assertEqual(st_r["status"], "FAIL", f"rust_mode={bad_rust}: {st_r}")

            rc_r_ign, rep_r_ign = run_rust_stage("ignored_reported")
            self.assertEqual(rc_r_ign, 0, rep_r_ign)
            st_r_ign = next(s for s in rep_r_ign["stages"] if s["id"] == "rust.core")
            self.assertEqual(st_r_ign["status"], "PASS")
            self.assertEqual(st_r_ign["executed_tests"], 10)
            self.assertEqual(st_r_ign["passed_tests"], 10)
            self.assertEqual(st_r_ign.get("ignored_tests"), 2)
            self.assertIn("2 ignored (IGNORED/UNEXECUTED)", st_r_ign["details"])

            rc_r_ok, rep_r_ok = run_rust_stage("pass")
            self.assertEqual(rc_r_ok, 0, rep_r_ok)
            st_r_ok = next(s for s in rep_r_ok["stages"] if s["id"] == "rust.core")
            self.assertEqual(st_r_ok["status"], "PASS")
            cargo_args_used = (root / "last_cargo_args.txt").read_text(encoding="utf-8")
            self.assertNotIn("--skip bench_matvec_batch_q8_0_b8_vs_b1_speedup", cargo_args_used)
            self.assertNotIn("--skip bench_kv_compression_and_flash_attention_matrix", cargo_args_used)

    def test_mobile_web_receipt_copies_only_present_probe_keys_and_resets_unread_catalog_fields(self) -> None:
        fleet = mdm.default_mobile_fleet()
        # Sanity-check unprobed catalog concretes before receipt ingestion.
        self.assertEqual(fleet["iphone_16_pro"].web.browser_engine, "webkit_safari")
        self.assertIsNone(fleet["iphone_16_pro"].web.speech_synthesis)
        self.assertIsNone(fleet["iphone_16_pro"].web.webaudio_pcm)
        self.assertIsNone(fleet["iphone_16_pro"].web.webauthn_passkeys)
        self.assertEqual(fleet["iphone_16_pro"].web.refresh_rate_hz, 120)

        receipts = [
            {
                "slug": "iphone_16_pro",
                "session_id": "bs_ip16_partial_probe",
                "kind": "mobile_web",
                "status": "passed",
                "probed_at_ms": 1765700200001,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {
                    "userAgent": "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
                    "viewport": {"width": 402, "height": 874},
                    "capabilities": {
                        "webassembly": True,
                        "webaudio_pcm": True,
                        "webauthn_passkeys": True,
                    },
                },
            },
            {
                "slug": "iphone_15",
                "session_id": "bs_ip15_explicit_false",
                "kind": "mobile_web",
                "status": "passed",
                "probed_at_ms": 1765700200002,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {
                    "browser_engine": "webkit_safari",
                    "refresh_rate_hz": 60,
                    "viewport": {"width": 393, "height": 852},
                    "capabilities": {
                        "webgpu": False,
                        "webassembly": True,
                        "webaudio_pcm": True,
                        "speech_synthesis": False,
                        "webauthn_passkeys": True,
                    },
                },
            },
            {
                "slug": "google_pixel_8",
                "session_id": "bs_p8_nonbool_webgpu",
                "kind": "mobile_web",
                "status": "passed",
                "probed_at_ms": 1765700200003,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {
                    "viewport": {"width": 412, "height": 915},
                    "capabilities": {
                        "webgpu": "not-a-bool",
                        "webassembly": True,
                        "webaudio_pcm": True,
                        "webauthn_passkeys": True,
                    },
                },
            },
        ]
        rep = mdm.ingest_browserstack_receipts(fleet, receipts)
        self.assertEqual(rep["accepted_count"], 3, rep["rejections"])

        ip16_web = fleet["iphone_16_pro"].web
        self.assertEqual(ip16_web.webgpu, "unmeasured")
        self.assertEqual(ip16_web.browser_engine, "unmeasured")
        self.assertIs(ip16_web.webaudio_pcm, True)
        self.assertIs(ip16_web.webauthn_passkeys, True)
        self.assertIsNone(ip16_web.speech_synthesis)
        self.assertIsNone(ip16_web.refresh_rate_hz)

        ip15_web = fleet["iphone_15"].web
        self.assertEqual(ip15_web.webgpu, "unavailable")
        self.assertEqual(ip15_web.browser_engine, "webkit_safari")
        self.assertIs(ip15_web.speech_synthesis, False)
        self.assertEqual(ip15_web.refresh_rate_hz, 60)

        p8_web = fleet["google_pixel_8"].web
        self.assertEqual(p8_web.webgpu, "unmeasured")
        self.assertEqual(p8_web.browser_engine, "unmeasured")
        self.assertIsNone(p8_web.speech_synthesis)
        self.assertIsNone(p8_web.refresh_rate_hz)

        # Unverified caller receipts must NOT promote `webgpu: True` or `app_automate` `"available"` interfaces,
        # and must preserve explicit `viewportClass` even when `width >= 700`.
        s24_avail_inv = fleet["samsung_galaxy_s24"].to_peripheral_inventory_json()
        s24_avail_inv["verified_live"] = True
        s24_avail_inv["airgap_verified"] = True
        s24_avail_inv["probed_at_ms"] = 1765700200004
        for row in s24_avail_inv["interfaces"]:
            row["availability"] = "available"
        extra_receipts = [
            {
                "slug": "samsung_galaxy_s24",
                "session_id": "bs_s24_wide_explicit_flagship",
                "kind": "mobile_web",
                "status": "passed",
                "probed_at_ms": 1765700200004,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {
                    "viewport": {"width": 740, "height": 900, "viewportClass": "flagship"},
                    "capabilities": {
                        "webgpu": True,
                        "webassembly": True,
                        "webaudio_pcm": True,
                        "webauthn_passkeys": True,
                    },
                },
            },
            {
                "slug": "samsung_galaxy_s24",
                "session_id": "bs_s24_app_unverified_clamp",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": s24_avail_inv,
            },
        ]
        rep_extra = mdm.ingest_browserstack_receipts(fleet, extra_receipts)
        self.assertEqual(rep_extra["accepted_count"], 2, rep_extra["rejections"])
        s24_after = fleet["samsung_galaxy_s24"]
        self.assertFalse(s24_after.verified_live)
        self.assertEqual(s24_after.web.viewport_class, "flagship")
        self.assertEqual(s24_after.web.webgpu, "unmeasured")
        for iface_name, avail_val in s24_after.interfaces.items():
            self.assertNotEqual(
                avail_val,
                "available",
                f"unverified app_automate receipt must not promote {iface_name} to available",
            )

    def test_all_ios_targets_enforce_min_ios_major_17_across_matrix(self) -> None:
        self.assertEqual(mdm.MIN_IOS_DEPLOYMENT_MAJOR, 17)
        fleet = mdm.default_mobile_fleet()
        ios_profiles = [p for p in fleet.values() if p.platform == "ios"]
        self.assertGreaterEqual(len(ios_profiles), 4)

        os_majors = []
        for prof in ios_profiles:
            major = mdm.parse_ios_major_version(prof.os_version)
            bs_major = mdm.parse_ios_major_version(prof.browserstack_os_version)
            self.assertIsNotNone(major, f"{prof.slug} missing parseable iOS os_version")
            self.assertIsNotNone(bs_major, f"{prof.slug} missing parseable BrowserStack iOS os_version")
            assert major is not None and bs_major is not None
            self.assertGreaterEqual(major, 17, f"{prof.slug} os_version {prof.os_version} < iOS 17.0")
            self.assertGreaterEqual(bs_major, 17, f"{prof.slug} browserstack_os_version {prof.browserstack_os_version} < iOS 17.0")
            self.assertTrue(mdm.is_supported_ios_deployment_profile(prof), prof.slug)
            os_majors.extend([major, bs_major])

        min_ios_major = min(os_majors)
        self.assertGreaterEqual(min_ios_major, 17)

        plan = mdm.build_browserstack_test_plan(fleet=fleet)
        self.assertEqual(plan["min_ios_deployment_target"], "17.0")
        self.assertEqual(plan["excluded_unsupported_ios_targets"], [])

        for batch in plan["app_automate_xcuitest_batches"]:
            for item in batch:
                item_major = mdm.parse_ios_major_version(item["osVersion"])
                self.assertIsNotNone(item_major)
                self.assertGreaterEqual(item_major or 0, 17, item)

        for cap in plan["appium_capabilities"]:
            if cap["platformName"] == "ios":
                cap_major = mdm.parse_ios_major_version(cap["bstack:options"]["osVersion"])
                self.assertGreaterEqual(cap_major or 0, 17, cap)

        for web_target in plan["automate_mobile_web_targets"]:
            if web_target["browserName"] == "iphone":
                web_major = mdm.parse_ios_major_version(web_target["bstack:options"]["osVersion"])
                self.assertGreaterEqual(web_major or 0, 17, web_target)

        # Custom fleet with legacy iOS 15 and iOS 16 profiles filters them out of BrowserStack batches strictly.
        legacy_fleet = mdm.default_mobile_fleet()
        legacy_fleet["iphone_14"].os_version = "16"
        legacy_fleet["iphone_14"].browserstack_os_version = "16"
        legacy_fleet["iphone_se_2022"].os_version = "15"
        legacy_fleet["iphone_se_2022"].browserstack_os_version = "15"
        filtered_plan = mdm.build_browserstack_test_plan(fleet=legacy_fleet)
        excluded_slugs = {e["slug"] for e in filtered_plan["excluded_unsupported_ios_targets"]}
        self.assertEqual(excluded_slugs, {"iphone_14", "iphone_se_2022"})
        emitted_ios_slugs = {
            cap["slug"] for cap in filtered_plan["appium_capabilities"] if cap["platformName"] == "ios"
        }
        self.assertEqual(emitted_ios_slugs, {"iphone_16_pro", "iphone_15"})

        # Receipt ingestion also rejects < iOS 17 app_automate and mobile_web receipts fail-closed.
        ip15_inv = mdm.default_mobile_fleet()["iphone_15"].to_peripheral_inventory_json()
        ip15_inv["verified_live"] = True
        ip15_inv["airgap_verified"] = True
        ip15_inv["probed_at_ms"] = 1765700500000
        ip15_inv["os_version"] = "16.4"
        bad_ios_receipts = [
            {
                "slug": "iphone_15",
                "session_id": "bs_ios16_app_rejected",
                "kind": "app_automate",
                "status": "passed",
                "os_version": "16",
                "peripheral_inventory": ip15_inv,
            },
            {
                "slug": "iphone_se_2022",
                "session_id": "bs_ios15_web_rejected",
                "kind": "mobile_web",
                "status": "passed",
                "os_version": "15",
                "probed_at_ms": 1765700500001,
                "horizontal_overflow": False,
                "phi_overlap_px": 0,
                "web_probe": {
                    "viewport": {"width": 375, "height": 667},
                    "capabilities": {"webassembly": True, "webaudio_pcm": True, "webauthn_passkeys": True},
                },
            },
        ]
        bad_ing = mdm.ingest_browserstack_receipts(mdm.default_mobile_fleet(), bad_ios_receipts)
        self.assertEqual(bad_ing["accepted_count"], 0)
        self.assertEqual(bad_ing["rejected_count"], 2)

    def test_artifact_bound_receipts_sha256_digests_and_ci_contracts(self) -> None:
        repo_root = Path(__file__).resolve().parents[2]
        ci_src = (repo_root / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        proj_src = (repo_root / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml").read_text(encoding="utf-8")

        # Verify mobile-ci.yml active steps (not commented out, not if:false, not continue-on-error:true)
        # enforce C99/JNI parity, SwiftPM swift test, direct staged-APK am instrument (never connectedDebugAndroidTest), and SHA-256 binding.
        import verify_mobile_artifact_bound_evidence as vma_ci
        parsed_ci = vma_ci.parse_github_workflow_active_steps(ci_src)
        self.assertTrue(parsed_ci["active_steps"])
        for st in parsed_ci["all_steps"]:
            self.assertFalse(st["is_disabled_if"], st)
            self.assertFalse(st["has_continue_on_error"], st)
        active_ci_runs = "\n".join(st["run_active"] for st in parsed_ci["active_steps"])
        for expected_c in (
            "sw_mobile_voice_command_v2",
            "sw_mobile_build_or_edit_micro_app_v2",
            "sw_mobile_cancel_operation",
            "sw_mobile_sign_mesh_poll_headers",
            "sw_mobile_record_network_outcome",
            "sw_mobile_build_widget_action_json",
        ):
            self.assertIn(expected_c, active_ci_runs)
        for expected_jni in (
            "nativeVoiceCommandV2",
            "nativeBuildOrEditMicroAppV2",
            "nativeCancelOperation",
            "nativeSignMeshPollHeaders",
            "nativeRecordNetworkOutcome",
            "nativeBuildWidgetActionJson",
        ):
            self.assertIn(expected_jni, active_ci_runs)
        self.assertIn("swift test", active_ci_runs)
        self.assertIn("adb shell am instrument -w -r", active_ci_runs)
        self.assertNotIn("connectedDebugAndroidTest", active_ci_runs)
        self.assertIn("hash-artifact", active_ci_runs)

        # Verify project.yml targets iOS 17.0 across all targets and aligns MARKETING_VERSION to 0.9.22.
        self.assertIn('MARKETING_VERSION: "0.9.22"', proj_src)
        self.assertIn('iOS: "17.0"', proj_src)
        self.assertGreaterEqual(proj_src.count('deploymentTarget: "17.0"'), 3)

        with tempfile.TemporaryDirectory(prefix="sw_art_sha256_") as td:
            root = Path(td)
            apk = root / "app-debug.apk"
            test_apk = root / "app-debug-androidTest.apk"
            ipa = root / "SelfwareSubstrate.ipa"
            xcfw = root / "SelfwareCore.xcframework"
            (xcfw / "ios-arm64").mkdir(parents=True)
            apk.write_bytes(b"PK\x03\x04DEBUG_APK_PAYLOAD")
            test_apk.write_bytes(b"PK\x03\x04ANDROID_TEST_APK_PAYLOAD")
            ipa.write_bytes(b"PK\x03\x04IOS_IPA_PAYLOAD")
            (xcfw / "Info.plist").write_text("<plist>SelfwareCore</plist>\n", encoding="utf-8")
            (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"!<arch>\nrust_core_ios")

            apk_info = mdm.compute_artifact_sha256(apk)
            test_apk_info = mdm.compute_artifact_sha256(test_apk)
            ipa_info = mdm.compute_artifact_sha256(ipa)
            xcfw_info = mdm.compute_artifact_sha256(xcfw)
            self.assertEqual(len(apk_info["sha256"]), 64)
            self.assertEqual(xcfw_info["kind"], "directory_tree")
            self.assertEqual(xcfw_info["file_count"], 2)
            import verify_mobile_artifact_bound_evidence as vma_parity
            self.assertEqual(xcfw_info["sha256"], vma_parity.compute_artifact_sha256(xcfw))
            self.assertEqual(apk_info["sha256"], vma_parity.compute_artifact_sha256(apk))

            # Mutating a nested file inside xcframework MUST change its directory tree SHA-256.
            (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"!<arch>\nrust_core_ios_v2")
            xcfw_info_v2 = mdm.compute_artifact_sha256(xcfw)
            self.assertNotEqual(xcfw_info["sha256"], xcfw_info_v2["sha256"])

            # Empty file and symlinked artifact fail closed.
            empty_file = root / "empty.apk"
            empty_file.write_bytes(b"")
            with self.assertRaises(ValueError):
                mdm.compute_artifact_sha256(empty_file)
            sym_apk = root / "sym.apk"
            sym_apk.symlink_to(apk)
            with self.assertRaises(ValueError):
                mdm.compute_artifact_sha256(sym_apk)

            fleet = mdm.default_mobile_fleet()
            s24u_inv = fleet["samsung_galaxy_s24_ultra"].to_peripheral_inventory_json()
            s24u_inv["verified_live"] = True
            s24u_inv["airgap_verified"] = True
            s24u_inv["probed_at_ms"] = 1765700600000

            ip16_inv = fleet["iphone_16_pro"].to_peripheral_inventory_json()
            ip16_inv["verified_live"] = True
            ip16_inv["airgap_verified"] = True
            ip16_inv["probed_at_ms"] = 1765700600001

            # Honest passing receipts require exit_code == 0, build_status == "passed", passed_tests > 0, failed_tests == 0, build/target identity, session log, and measured hashes.
            ok_android_log = root / "bs_s24u_bound_ok.log"
            ok_android_log.write_text("Ran 14 tests in 21.4s\n\nOK\n", encoding="utf-8")
            ok_ios_log = root / "bs_ip16_bound_ok.log"
            ok_ios_log.write_text("Ran 12 tests in 19.8s\n\nOK\n", encoding="utf-8")
            ok_android_rec = mdm.build_artifact_bound_browserstack_receipt(
                slug="samsung_galaxy_s24_ultra",
                session_id="bs_s24u_bound_ok",
                build_id="bs_build_wave20_001",
                exit_code=0,
                build_status="passed",
                passed_tests=14,
                failed_tests=0,
                artifacts={"apk": apk, "android_test_apk": test_apk},
                session_log_path=ok_android_log,
                probed_at_ms=1765700600000,
                peripheral_inventory=s24u_inv,
            )
            self.assertEqual(ok_android_rec["status"], "passed")
            self.assertTrue(ok_android_rec["verified"])
            self.assertEqual(ok_android_rec["artifacts"]["apk"]["sha256"], apk_info["sha256"])
            self.assertEqual(ok_android_rec["artifacts"]["android_test_apk"]["sha256"], test_apk_info["sha256"])

            ok_ios_rec = mdm.build_artifact_bound_browserstack_receipt(
                slug="iphone_16_pro",
                session_id="bs_ip16_bound_ok",
                build_id="bs_build_wave20_001",
                exit_code=0,
                build_status="passed",
                passed_tests=12,
                failed_tests=0,
                artifacts={"ipa": ipa, "xcframework": xcfw},
                session_log_path=ok_ios_log,
                probed_at_ms=1765700600001,
                peripheral_inventory=ip16_inv,
            )
            self.assertEqual(ok_ios_rec["status"], "passed")
            self.assertTrue(ok_ios_rec["verified"])
            self.assertEqual(ok_ios_rec["artifacts"]["ipa"]["sha256"], ipa_info["sha256"])
            self.assertEqual(ok_ios_rec["artifacts"]["xcframework"]["sha256"], xcfw_info_v2["sha256"])

            # Non-zero exit_code, failed build_status, failed_tests > 0, passed_tests == 0, or missing artifact NEVER emits passed/verified.
            for bad_kwargs in (
                {"exit_code": 1},
                {"build_status": "failed"},
                {"failed_tests": 1},
                {"passed_tests": 0},
                {"artifacts": {"apk": apk}},  # missing android_test_apk
                {"artifacts": {"apk": root / "missing.apk", "android_test_apk": test_apk}},
            ):
                params = {
                    "slug": "samsung_galaxy_s24_ultra",
                    "session_id": "bs_s24u_bound_fail",
                    "exit_code": 0,
                    "build_status": "passed",
                    "passed_tests": 10,
                    "failed_tests": 0,
                    "artifacts": {"apk": apk, "android_test_apk": test_apk},
                    "probed_at_ms": 1765700600000,
                    "peripheral_inventory": s24u_inv,
                }
                params.update(bad_kwargs)
                bad_rec = mdm.build_artifact_bound_browserstack_receipt(**params)
                self.assertEqual(bad_rec["status"], "failed", bad_kwargs)
                self.assertFalse(bad_rec["verified"], bad_kwargs)
                self.assertTrue(bad_rec["failure_reasons"], bad_kwargs)

            # Strict ingestion accepts matching SHA-256 receipts and rejects forged status='passed' with bad exit_code/failed/hash mismatch.
            strict_ok = mdm.ingest_browserstack_receipts(
                mdm.default_mobile_fleet(),
                [ok_android_rec, ok_ios_rec],
                require_artifact_hashes=True,
                expected_artifact_hashes={
                    "apk": apk_info["sha256"],
                    "android_test_apk": test_apk_info["sha256"],
                    "ipa": ipa_info["sha256"],
                    "xcframework": xcfw_info_v2["sha256"],
                },
            )
            self.assertEqual(strict_ok["accepted_count"], 2, strict_ok["rejections"])
            self.assertEqual(strict_ok["rejected_count"], 0)

            forged_exit = dict(ok_android_rec, session_id="forged_exit", exit_code=2, status="passed")
            forged_build = dict(ok_android_rec, session_id="forged_build", build_status="error", status="passed")
            forged_fail = dict(ok_android_rec, session_id="forged_fail", failed=1, status="passed")
            forged_no_hash = {
                "slug": "samsung_galaxy_s24_ultra",
                "session_id": "forged_no_hash",
                "kind": "app_automate",
                "status": "passed",
                "peripheral_inventory": s24u_inv,
            }
            strict_bad = mdm.ingest_browserstack_receipts(
                mdm.default_mobile_fleet(),
                [forged_exit, forged_build, forged_fail, forged_no_hash],
                require_artifact_hashes=True,
            )
            self.assertEqual(strict_bad["accepted_count"], 0)
            self.assertEqual(strict_bad["rejected_count"], 4)

            mismatch_ing = mdm.ingest_browserstack_receipts(
                mdm.default_mobile_fleet(),
                [ok_android_rec],
                require_artifact_hashes=True,
                expected_artifact_hashes={"apk": "a" * 64},
            )
            self.assertEqual(mismatch_ing["accepted_count"], 0)
            self.assertEqual(mismatch_ing["rejected_count"], 1)

    def test_explicit_apk_rebuild_substitution_refusal_and_sha256_pinning(self) -> None:
        repo_root = Path(__file__).resolve().parents[2]
        sim_script = repo_root / "scripts" / "mobile_simulator_validation.sh"
        rel_script = repo_root / "scripts" / "release_device_validation.sh"
        ci_src = (repo_root / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")

        # 1. Verify broadened mobile-ci.yml push & pull_request path filters and iOS 146-symbol nm -gU gate.
        for required_ci_path in (
            '"Cargo.toml"',
            '"Cargo.lock"',
            '"src/engine/**"',
            '"src/evolve/server/device_mesh.rs"',
            '"src/cli/mobile_cmd.rs"',
            '"formal/**"',
            '"scripts/*mobile*"',
            '"scripts/release_device_validation.sh"',
            '".github/workflows/mobile-ci.yml"',
        ):
            self.assertGreaterEqual(
                ci_src.count(required_ci_path),
                2,
                f"Expected {required_ci_path} in both on.push.paths and on.pull_request.paths",
            )
        import verify_mobile_artifact_bound_evidence as vma_ci
        parsed_ci = vma_ci.parse_github_workflow_active_steps(ci_src)
        active_ci_runs = "\n".join(st["run_active"] for st in parsed_ci["active_steps"])
        self.assertIn("nm -gU", active_ci_runs)
        self.assertIn("--verify-nm-c99-exports", active_ci_runs)

        with tempfile.TemporaryDirectory(prefix="sw_explicit_apk_guard_") as td:
            root = Path(td)
            (root / "scripts").mkdir(parents=True)
            shutil.copy2(sim_script, root / "scripts" / "mobile_simulator_validation.sh")

            android_proj = root / "mobile/android/SelfwareSubstrate"
            (android_proj / "app/src/androidTest").mkdir(parents=True)
            (android_proj / "app/src/androidTest/SampleTest.kt").write_text("class SampleTest\n", encoding="utf-8")

            sdk_dir = root / "sdk"
            (sdk_dir / "platforms/android-35").mkdir(parents=True)
            ndk_dir = sdk_dir / "ndk" / "27.0.0"
            ndk_dir.mkdir(parents=True)

            explicit_apk = root / "pinned-ci.apk"
            with zipfile.ZipFile(explicit_apk, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"ELF_PINNED_CORE_V1")
                zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"ELF_PINNED_JNI_V1")
            pinned_sha = mdm.compute_artifact_sha256(explicit_apk)["sha256"]

            explicit_test_apk = root / "pinned-ci-androidTest.apk"
            with zipfile.ZipFile(explicit_test_apk, "w") as zf:
                zf.writestr("classes.dex", b"DEX_ANDROID_TEST_V1")
            pinned_test_sha = mdm.compute_artifact_sha256(explicit_test_apk)["sha256"]

            outside_dir = root / "outside_escape"
            outside_dir.mkdir()
            outside_apk = outside_dir / "escaped.apk"
            shutil.copy2(explicit_apk, outside_apk)
            symlink_file_apk = root / "symlink.apk"
            symlink_file_apk.symlink_to(explicit_apk)
            symlink_parent_dir = root / "workspace_link"
            symlink_parent_dir.symlink_to(outside_dir)
            empty_apk = root / "empty.apk"
            empty_apk.write_bytes(b"")

            bin_dir = root / "bin"
            bin_dir.mkdir()
            for tool in (
                "bash", "sh", "env", "mktemp", "python3", "uname", "mkdir", "rm", "cp", "mv",
                "cat", "dirname", "basename", "rmdir", "touch", "chmod", "date", "tr", "sed",
                "awk", "grep", "find", "sort", "tail", "unzip", "shasum",
            ):
                found = shutil.which(tool)
                if found and not (bin_dir / tool).exists():
                    (bin_dir / tool).symlink_to(found)

            def write_stub(path: Path, body: str) -> None:
                path.write_text(body, encoding="utf-8")
                path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

            import struct
            import zlib

            def minimal_png_1k() -> bytes:
                sig = b"\x89PNG\r\n\x1a\n"
                ihdr = struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0)

                def chunk(tag: bytes, data: bytes) -> bytes:
                    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

                raw = b"".join(b"\x00" + (b"\x10\x14\x18" * 16) for _ in range(16))
                pad = chunk(b"tEXt", b"comment\x00" + (b"P" * 1100))
                return sig + chunk(b"IHDR", ihdr) + pad + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

            png_file = root / "screen.png"
            png_file.write_bytes(minimal_png_1k())
            gradle_invocations = root / "gradle_invocations.log"
            cargo_invocations = root / "cargo_invocations.log"

            write_stub(bin_dir / "sleep", "#!/usr/bin/env bash\nexit 0\n")
            write_stub(
                bin_dir / "git",
                "#!/usr/bin/env bash\n"
                "if [[ \"$*\" == *\"--short\"* ]]; then echo cafe1234beef; else echo cafe1234beefcafe1234beefcafe1234beef5678; fi\n",
            )
            write_stub(
                bin_dir / "cargo",
                "#!/usr/bin/env bash\n"
                f"printf '%s\\n' \"$*\" >> \"{cargo_invocations}\"\n"
                "exit 99\n",
            )
            write_stub(
                bin_dir / "cargo-ndk",
                "#!/usr/bin/env bash\n"
                f"printf 'cargo-ndk %s\\n' \"$*\" >> \"{gradle_invocations}\"\n"
                "exit 98\n",
            )
            write_stub(
                bin_dir / "gradle",
                "#!/usr/bin/env bash\n"
                f"printf '%s\\n' \"$*\" >> \"{gradle_invocations}\"\n"
                "for arg in \"$@\"; do\n"
                "  if [[ \"$arg\" == *\"assemble\"* ]]; then\n"
                "    echo 'FORBIDDEN: Gradle assemble* invoked when explicit --apk was passed!' >&2\n"
                "    exit 97\n"
                "  fi\n"
                "  if [[ \"$arg\" == \":app:testDebugUnitTest\" ]]; then\n"
                "    mkdir -p app/build/test-results/testDebugUnitTest\n"
                "    printf '<testsuite name=\"Unit\" tests=\"5\" skipped=\"0\" failures=\"0\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "    if [[ -n \"${TAMPER_APK_DURING_S1:-}\" ]]; then\n"
                "      printf 'SUBSTITUTED_APK_BYTES' >> \"${TAMPER_APK_DURING_S1}\"\n"
                "    fi\n"
                "  fi\n"
                "done\n"
                "exit 0\n",
            )
            write_stub(
                bin_dir / "adb",
                "#!/usr/bin/env bash\n"
                "if [[ \"${1:-}\" == \"version\" ]]; then echo 'Android Debug Bridge version 1.0.41'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"start-server\" ]]; then exit 0; fi\n"
                "if [[ \"${1:-}\" == \"devices\" ]]; then printf 'List of devices attached\\nemulator-5554\\tdevice\\n'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"-s\" ]]; then shift 2; fi\n"
                "if [[ \"${1:-}\" == \"get-state\" ]]; then echo 'device'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"install\" ]]; then echo 'Success'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"logcat\" ]]; then exit 0; fi\n"
                f"if [[ \"${{1:-}}\" == \"exec-out\" && \"${{2:-}}\" == \"screencap\" ]]; then cat \"{png_file}\"; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"shell\" ]]; then\n"
                "  shift\n"
                "  cmd=\"$*\"\n"
                "  if [[ \"$cmd\" == *\"am instrument\"* ]]; then printf 'OK (4 tests)\\n'; exit 0; fi\n"
                "  if [[ \"$cmd\" == \"pidof design.selfware.substrate\" ]]; then echo '7777'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"am start\"* ]]; then echo 'Status: ok'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"ls no_backup\"* ]]; then echo 'vault'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"find no_backup/vault -type f\"* ]]; then echo 'no_backup/vault/apps/a/data.enc'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"head -c 4\"* ]]; then printf 'SWMV'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"-name '*.key'\"* ]]; then exit 0; fi\n"
                "fi\n"
                "exit 0\n",
            )

            base_env = {
                "PATH": str(bin_dir),
                "HOME": str(root / "home"),
                "ANDROID_HOME": str(sdk_dir),
                "ANDROID_SDK_ROOT": str(sdk_dir),
                "ANDROID_NDK_HOME": str(ndk_dir),
            }
            os.makedirs(base_env["HOME"], exist_ok=True)

            # 2. Missing, empty, symlinked file, symlinked parent directory, or '..' traversal fail closed BEFORE any step runs!
            bad_apk_cases: List[Tuple[str, str]] = [
                ("missing", str(root / "does_not_exist.apk")),
                ("empty", str(empty_apk)),
                ("file_symlink", str(symlink_file_apk)),
                ("parent_dir_symlink_escape", str(symlink_parent_dir / "escaped.apk")),
                ("dotdot_traversal", str(root / "scripts" / ".." / "pinned-ci.apk")),
            ]
            if hasattr(os, "geteuid") and os.geteuid() != 0:
                unreadable_apk = root / "unreadable.apk"
                shutil.copy2(explicit_apk, unreadable_apk)
                unreadable_apk.chmod(0)
                bad_apk_cases.append(("unreadable", str(unreadable_apk)))
            else:
                unreadable_apk = None

            try:
                for label, bad_path in bad_apk_cases:
                    gradle_invocations.unlink(missing_ok=True)
                    cargo_invocations.unlink(missing_ok=True)
                    proc_sim = subprocess.run(
                        [
                            "bash",
                            str(root / "scripts" / "mobile_simulator_validation.sh"),
                            "--rust",
                            "--android",
                            "--apk",
                            bad_path,
                            "--artifacts-dir",
                            str(root / f"art_bad_{label}"),
                        ],
                        env=base_env,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(proc_sim.returncode, 0, f"mobile_simulator_validation.sh must fail closed for {label}")
                    self.assertFalse(gradle_invocations.exists(), f"Gradle must NEVER run when explicit --apk is invalid ({label})")
                    self.assertFalse(cargo_invocations.exists(), f"Rust stage must NEVER run before explicit --apk preflight ({label})")

                    fake_selfware_log = root / f"selfware_ran_{label}.log"
                    fake_selfware = root / f"fake_selfware_{label}"
                    write_stub(
                        fake_selfware,
                        "#!/usr/bin/env bash\n"
                        f"echo ran > \"{fake_selfware_log}\"\n"
                        "exit 0\n",
                    )
                    proc_rel = subprocess.run(
                        [
                            "bash",
                            str(rel_script),
                            "--bin",
                            str(fake_selfware),
                            "--with-android",
                            "--apk",
                            bad_path,
                        ],
                        env=os.environ.copy(),
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(proc_rel.returncode, 0, f"release_device_validation.sh must fail closed for {label}")
                    self.assertFalse(
                        fake_selfware_log.exists(),
                        f"release_device_validation.sh must fail closed BEFORE running selfware binary for {label}",
                    )
            finally:
                if unreadable_apk is not None and unreadable_apk.exists():
                    unreadable_apk.chmod(0o644)

            # 3. Valid explicit --apk + --test-apk runs end-to-end WITHOUT invoking Gradle assemble* or connectedDebugAndroidTest,
            #    and binds the exact pinned SHA-256 into mobile_validation_report.json.
            gradle_invocations.unlink(missing_ok=True)
            art_ok = root / "art_pinned_ok"
            proc_ok = subprocess.run(
                [
                    "bash",
                    str(root / "scripts" / "mobile_simulator_validation.sh"),
                    "--android",
                    "--apk",
                    str(explicit_apk),
                    "--test-apk",
                    str(explicit_test_apk),
                    "--artifacts-dir",
                    str(art_ok),
                ],
                env=base_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_ok.returncode, 0, proc_ok.stderr or proc_ok.stdout)
            gradle_log_txt = gradle_invocations.read_text(encoding="utf-8") if gradle_invocations.exists() else ""
            self.assertNotIn("assemble", gradle_log_txt)
            self.assertNotIn("cargo-ndk", gradle_log_txt)
            self.assertNotIn("connectedDebugAndroidTest", gradle_log_txt)
            rep_pinned = json.loads((art_ok / "mobile_validation_report.json").read_text(encoding="utf-8"))
            self.assertTrue(rep_pinned["verified"])
            self.assertEqual(rep_pinned["artifacts"]["apk"]["sha256"], pinned_sha)
            self.assertEqual(rep_pinned["artifacts"]["android_test_apk"]["sha256"], pinned_test_sha)

            # 4. Mid-run substitution / mutation of explicit --apk fails closed before adb install & receipt binding!
            tampered_apk = root / "tampered-midrun.apk"
            shutil.copy2(explicit_apk, tampered_apk)
            tamper_env = dict(base_env, TAMPER_APK_DURING_S1=str(tampered_apk))
            art_tamper = root / "art_tampered"
            proc_tamper = subprocess.run(
                [
                    "bash",
                    str(root / "scripts" / "mobile_simulator_validation.sh"),
                    "--android",
                    "--apk",
                    str(tampered_apk),
                    "--test-apk",
                    str(explicit_test_apk),
                    "--artifacts-dir",
                    str(art_tamper),
                ],
                env=tamper_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(proc_tamper.returncode, 0, "Mid-run APK substitution must fail closed")
            rep_tamper = json.loads((art_tamper / "mobile_validation_report.json").read_text(encoding="utf-8"))
            self.assertFalse(rep_tamper["verified"])
            self.assertEqual(rep_tamper["overall_status"], "FAIL")

    def test_honest_appium_and_live_receipt_derivation_and_nm_symbol_gate(self) -> None:
        import verify_mobile_artifact_bound_evidence as vma

        repo_root = Path(__file__).resolve().parents[2]
        header_text = (repo_root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h").read_text(encoding="utf-8")
        declared_syms = vma.extract_c99_header_symbols(header_text)
        self.assertEqual(len(declared_syms), 146)

        # 1. `verify_nm_c99_symbol_exports` verifies all 146 `_sw_mobile_*` Mach-O global text symbols and rejects missing/extra exports.
        full_nm_out = "\n".join(f"000000010000{idx:04x} T _{sym}" for idx, sym in enumerate(declared_syms)) + "\n"
        nm_ok = vma.verify_nm_c99_symbol_exports(repo_root, full_nm_out, label="ios_linked_app_binary")
        self.assertTrue(nm_ok["ok"], nm_ok)
        self.assertEqual(nm_ok["exported_c99_symbol_count"], 146)

        partial_nm_out = "\n".join(f"000000010000{idx:04x} T _{sym}" for idx, sym in enumerate(declared_syms[:-1])) + "\n"
        nm_missing = vma.verify_nm_c99_symbol_exports(repo_root, partial_nm_out, label="ios_linked_app_binary")
        self.assertFalse(nm_missing["ok"])
        self.assertEqual(nm_missing["missing_symbols"], [declared_syms[-1]])

        # Undefined `U` symbols in nm output must NOT be counted as defined exports.
        undef_nm_out = partial_nm_out + f"                 U _{declared_syms[-1]}\n"
        nm_undef = vma.verify_nm_c99_symbol_exports(repo_root, undef_nm_out, label="ios_linked_app_binary")
        self.assertFalse(nm_undef["ok"])

        # 2. Honest receipt derivation across passed, dry_run, skipped, unverified (missing/empty logs, simulated, unexecuted), and failed assertions.
        with tempfile.TemporaryDirectory(prefix="sw_honest_receipts_") as td:
            root = Path(td)
            apk = root / "selfware-debug.apk"
            test_apk = root / "selfware-debug-androidTest.apk"
            apk.write_bytes(b"PK\x03\x04HONEST_APK_BYTES")
            test_apk.write_bytes(b"PK\x03\x04HONEST_TEST_APK_BYTES")
            apk_sha = mdm.compute_artifact_sha256(apk)["sha256"]
            test_apk_sha = mdm.compute_artifact_sha256(test_apk)["sha256"]
            arts = {"apk": apk, "android_test_apk": test_apk}
            pass_log = root / "appium_pass.log"
            pass_log.write_text("Ran 5 tests in 14.20s\n\nOK\n", encoding="utf-8")

            fleet = mdm.default_mobile_fleet()
            s24u_inv = fleet["samsung_galaxy_s24_ultra"].to_peripheral_inventory_json()
            s24u_inv["verified_live"] = True
            s24u_inv["airgap_verified"] = True
            s24u_inv["probed_at_ms"] = 1765800000100

            # Strictly passing session with real log, exit_code=0, assertions=True, build_id, and verified SHA-256 digests.
            rec_pass = mdm.derive_live_session_receipt(
                slug="samsung_galaxy_s24_ultra",
                session_id="bs_real_appium_001",
                build_id="bs_build_wave20_appium_001",
                exit_code=0,
                artifacts=arts,
                expected_artifact_hashes={"apk": apk_sha, "android_test_apk": test_apk_sha},
                session_log_path=pass_log,
                assertions={"widget_27_tree": True, "airgap_zero_tx": True},
                probed_at_ms=1765800000100,
                peripheral_inventory=s24u_inv,
            )
            self.assertEqual(rec_pass["status"], "passed")
            self.assertTrue(rec_pass["verified"])
            self.assertTrue(rec_pass["all_assertions_passed"])
            self.assertNotEqual(rec_pass["status"], "VERIFIED")

            # Dry-run session -> status == "dry_run", verified == False, passed_tests == 0.
            rec_dry = mdm.derive_live_session_receipt(
                slug="samsung_galaxy_s24_ultra",
                session_id="bs_dry_001",
                exit_code=0,
                dry_run=True,
                artifacts=arts,
                session_log="[DRY-RUN] Planned 5 Appium checks without cloud execution\nRan 5 tests in 0.01s\nOK\n",
                probed_at_ms=1765800000100,
            )
            self.assertEqual(rec_dry["status"], "dry_run")
            self.assertFalse(rec_dry["verified"])
            self.assertFalse(rec_dry["all_assertions_passed"])
            self.assertEqual(rec_dry["passed_tests"], 0)

            # Full skip & partial skip (`OK (skipped=1)`) -> status == "skipped", verified == False.
            for sk_kwargs in (
                {"skipped": True, "session_log": "SKIPPED: BROWSERSTACK_ACCESS_KEY absent\n"},
                {"session_log": "Ran 5 tests in 8.10s\n\nOK (skipped=1)\n"},
                {"skipped_tests": 1, "session_log_path": pass_log},
            ):
                rec_skip = mdm.derive_live_session_receipt(
                    slug="samsung_galaxy_s24_ultra",
                    session_id="bs_skip_001",
                    exit_code=0,
                    artifacts=arts,
                    probed_at_ms=1765800000100,
                    **sk_kwargs,
                )
                self.assertEqual(rec_skip["status"], "skipped", sk_kwargs)
                self.assertFalse(rec_skip["verified"], sk_kwargs)
                self.assertNotEqual(rec_skip.get("passed"), True)

            # Missing log file, empty log, unparseable log, simulated session, or unexecuted session -> status == "unverified".
            empty_log = root / "empty.log"
            empty_log.write_text("   \n", encoding="utf-8")
            sym_log = root / "sym.log"
            sym_log.symlink_to(pass_log)
            for unv_kwargs in (
                {"session_log_path": root / "missing.log"},
                {"session_log_path": empty_log},
                {"session_log_path": sym_log},
                {"session_log": None},
                {"session_log": "Appium session connected; closing driver without running assertions.\n"},
                {"session_log_path": pass_log, "simulated": True},
                {"session_log_path": pass_log, "executed": False},
                {"session_log_path": pass_log, "exit_code": None},
                {"session_log_path": pass_log, "artifacts": {"apk": apk}},  # missing android_test_apk
            ):
                rec_unv = mdm.derive_live_session_receipt(
                    slug="samsung_galaxy_s24_ultra",
                    session_id="bs_unv_001",
                    exit_code=unv_kwargs.get("exit_code", 0) if "exit_code" in unv_kwargs else 0,
                    artifacts=unv_kwargs.get("artifacts", arts),
                    probed_at_ms=1765800000100,
                    **{k: v for k, v in unv_kwargs.items() if k not in ("exit_code", "artifacts")},
                )
                self.assertEqual(rec_unv["status"], "unverified", unv_kwargs)
                self.assertFalse(rec_unv["verified"], unv_kwargs)
                self.assertFalse(rec_unv["all_assertions_passed"], unv_kwargs)

            # Partial assertion failure, log failure marker, non-zero exit_code, or drifted APK SHA-256 -> status == "failed".
            for fail_kwargs in (
                {"assertions": {"widget_27_tree": True, "airgap_zero_tx": False}},
                {"session_log": "Ran 5 tests in 9.2s\n\nFAILED (failures=1)\n"},
                {"session_log": "Traceback (most recent call last):\nAssertionError: badge mismatch\n"},
                {"exit_code": 1},
                {"expected_artifact_hashes": {"apk": "f" * 64}},
            ):
                kw = {
                    "slug": "samsung_galaxy_s24_ultra",
                    "session_id": "bs_fail_001",
                    "exit_code": 0,
                    "artifacts": arts,
                    "session_log_path": pass_log,
                    "probed_at_ms": 1765800000100,
                }
                kw.update(fail_kwargs)
                if "session_log" in fail_kwargs:
                    kw.pop("session_log_path", None)
                rec_fail = mdm.derive_live_session_receipt(**kw)
                self.assertEqual(rec_fail["status"], "failed", fail_kwargs)
                self.assertFalse(rec_fail["verified"], fail_kwargs)
                self.assertFalse(rec_fail["all_assertions_passed"], fail_kwargs)

            # 3. Both `ingest_browserstack_receipts` and `verify_receipt_bound_to_artifacts` reject forged optimistic receipts.
            forged_cases = [
                dict(rec_pass, session_id="forged_verified_upper", status="VERIFIED"),
                dict(rec_pass, session_id="forged_dry_run", status="passed", dry_run=True),
                dict(rec_pass, session_id="forged_simulated", status="passed", simulated=True),
                dict(rec_pass, session_id="forged_skipped", status="passed", skipped_tests=1),
                dict(rec_pass, session_id="forged_no_log", status="passed", session_log_present=False),
                dict(rec_pass, session_id="forged_partial_assert", status="passed", assertions={"a": True, "b": False}),
                dict(rec_pass, session_id="dry_run", status="passed"),
            ]
            ing_forged = mdm.ingest_browserstack_receipts(
                mdm.default_mobile_fleet(),
                forged_cases,
                require_artifact_hashes=True,
            )
            self.assertEqual(ing_forged["accepted_count"], 0, ing_forged)
            self.assertEqual(ing_forged["rejected_count"], len(forged_cases))

            vma_arts = {"apk": apk, "android_test_apk": test_apk}
            vma_digests = {k: vma.compute_artifact_sha256(p) for k, p in vma_arts.items()}
            for bad_vma_rec in (
                {"artifacts": vma_digests, "status": "VERIFIED"},
                {"artifacts": vma_digests, "status": "passed", "dry_run": True},
                {"artifacts": vma_digests, "status": "passed", "simulated": True},
                {"artifacts": vma_digests, "status": "passed", "skipped_tests": 1},
                {"artifacts": vma_digests, "status": "passed", "log_missing": True},
                {"artifacts": vma_digests, "status": "passed", "assertions": {"ok_check": True, "bad_check": False}},
                {
                    "artifacts": vma_digests,
                    "sessions": [{"session_id": "s1", "status": "passed", "dry_run": True}],
                },
            ):
                res_vma = vma.verify_receipt_bound_to_artifacts(
                    bad_vma_rec,
                    vma_arts,
                    required_artifacts=("apk", "android_test_apk"),
                )
                self.assertFalse(res_vma["ok"], f"Expected fail-closed for {bad_vma_rec}: {res_vma}")
                self.assertEqual(res_vma["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

            # `vma.derive_session_receipt_status` also classifies all 5 canonical statuses without optimistic 'VERIFIED'.
            self.assertEqual(vma.derive_session_receipt_status(exit_code=0, passed_tests=4)["status"], "passed")
            self.assertEqual(vma.derive_session_receipt_status(exit_code=0, passed_tests=4, dry_run=True)["status"], "dry_run")
            self.assertEqual(vma.derive_session_receipt_status(exit_code=0, passed_tests=4, skipped_tests=1)["status"], "skipped")
            self.assertEqual(vma.derive_session_receipt_status(exit_code=0, passed_tests=4, log_present=False)["status"], "unverified")
            self.assertEqual(
                vma.derive_session_receipt_status(
                    exit_code=0,
                    passed_tests=4,
                    assertions={"a": True, "b": False},
                )["status"],
                "failed",
            )

    def test_p1_p2_8_canonical_xcframework_fifo_refusal_release_receipt_gates_and_backups(self) -> None:
        import verify_mobile_artifact_bound_evidence as vma

        repo_root = Path(__file__).resolve().parents[2]
        sim_script = repo_root / "scripts" / "mobile_simulator_validation.sh"
        rel_script = repo_root / "scripts" / "release_device_validation.sh"

        with tempfile.TemporaryDirectory(prefix="sw_p1_p2_8_") as td:
            root = Path(td)

            # 1. Canonical SELFWARE_DIR_BUNDLE_SHA256_V1 across all implementations + fail-closed FIFO refusal
            xcfw = root / "SelfwareCore.xcframework"
            (xcfw / "ios-arm64" / "Headers").mkdir(parents=True)
            (xcfw / "Info.plist").write_text("<plist version=\"1.0\"></plist>\n", encoding="utf-8")
            (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"!<arch>\ncanonical_archive_v1")
            (xcfw / "ios-arm64" / "Headers" / "selfware_mobile.h").write_text("void sw_mobile_destroy(void*);\n", encoding="utf-8")

            sha_mdm = mdm.compute_artifact_sha256(xcfw)["sha256"]
            sha_vma = vma.compute_artifact_sha256(xcfw)
            self.assertEqual(sha_mdm, sha_vma)

            if hasattr(os, "mkfifo"):
                fifo_path = xcfw / "ios-arm64" / "rogue.fifo"
                os.mkfifo(fifo_path)
                try:
                    with self.assertRaises(ValueError):
                        mdm.compute_artifact_sha256(xcfw)
                    with self.assertRaises(ValueError):
                        vma.compute_artifact_sha256(xcfw)

                    fake_bin_log = root / "fake_bin_fifo.log"
                    fake_bin = root / "fake_selfware_fifo"
                    fake_bin.write_text(
                        f"#!/usr/bin/env bash\necho ran > \"{fake_bin_log}\"\nexit 0\n",
                        encoding="utf-8",
                    )
                    fake_bin.chmod(0o755)
                    valid_ipa = root / "SelfwareSubstrate.ipa"
                    valid_ipa.write_bytes(b"PK\x03\x04VALID_IPA_BYTES")
                    proc_fifo_rel = subprocess.run(
                        [
                            "bash",
                            str(rel_script),
                            "--bin",
                            str(fake_bin),
                            "--with-ios",
                            "--ipa",
                            str(valid_ipa),
                            "--xcframework",
                            str(xcfw),
                        ],
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(proc_fifo_rel.returncode, 0)
                    self.assertFalse(fake_bin_log.exists(), "release_device_validation.sh must reject FIFO inside --xcframework before running --bin")
                finally:
                    fifo_path.unlink(missing_ok=True)

            # 2. release_device_validation.sh pre-flight refuses symlinked --ipa / --xcframework and missing --ipa on --with-ios
            valid_ipa = root / "SelfwareSubstrate.ipa"
            valid_ipa.write_bytes(b"PK\x03\x04SIGNED_IPA_PAYLOAD")
            sym_ipa = root / "symlink.ipa"
            sym_ipa.symlink_to(valid_ipa)
            sym_xcfw = root / "symlink.xcframework"
            sym_xcfw.symlink_to(xcfw)

            for label, extra_flags in (
                ("missing_ipa_on_with_ios", ["--with-ios", "--xcframework", str(xcfw)]),
                ("symlink_ipa", ["--with-ios", "--ipa", str(sym_ipa), "--xcframework", str(xcfw)]),
                ("symlink_xcframework", ["--with-ios", "--ipa", str(valid_ipa), "--xcframework", str(sym_xcfw)]),
            ):
                ran_marker = root / f"ran_{label}.log"
                stub_bin = root / f"bin_{label}"
                stub_bin.write_text(f"#!/usr/bin/env bash\necho ran > \"{ran_marker}\"\nexit 0\n", encoding="utf-8")
                stub_bin.chmod(0o755)
                proc_pre = subprocess.run(
                    ["bash", str(rel_script), "--bin", str(stub_bin)] + extra_flags,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(proc_pre.returncode, 0, f"Expected fail-closed preflight for {label}")
                self.assertFalse(ran_marker.exists(), f"--bin must not execute when {label} fails preflight")

            # 3. Reject boolean "passed": True, missing build_id/target ID, missing session_log_sha256, and missing iOS xcframework in strict BrowserStack ingestion
            apk = root / "app.apk"
            test_apk = root / "app-androidTest.apk"
            apk.write_bytes(b"PK\x03\x04APK_BYTES")
            test_apk.write_bytes(b"PK\x03\x04TEST_APK_BYTES")
            apk_sha = mdm.compute_artifact_sha256(apk)["sha256"]
            test_apk_sha = mdm.compute_artifact_sha256(test_apk)["sha256"]
            ipa_sha = mdm.compute_artifact_sha256(valid_ipa)["sha256"]
            log_f = root / "bs_exec.log"
            log_f.write_text("Ran 6 tests in 11.2s\n\nOK\n", encoding="utf-8")
            fleet = mdm.default_mobile_fleet()
            s24u_inv = fleet["samsung_galaxy_s24_ultra"].to_peripheral_inventory_json()
            s24u_inv["verified_live"] = True
            s24u_inv["airgap_verified"] = True
            s24u_inv["probed_at_ms"] = 1765900000100
            ip16_inv = fleet["iphone_16_pro"].to_peripheral_inventory_json()
            ip16_inv["verified_live"] = True
            ip16_inv["airgap_verified"] = True
            ip16_inv["probed_at_ms"] = 1765900000101

            good_bs_android = mdm.build_artifact_bound_browserstack_receipt(
                slug="samsung_galaxy_s24_ultra",
                session_id="bs_s24u_strict_01",
                build_id="bs_build_strict_01",
                exit_code=0,
                build_status="passed",
                passed_tests=6,
                failed_tests=0,
                artifacts={"apk": apk, "android_test_apk": test_apk},
                session_log_path=log_f,
                probed_at_ms=1765900000100,
                peripheral_inventory=s24u_inv,
            )
            good_bs_ios = mdm.build_artifact_bound_browserstack_receipt(
                slug="iphone_16_pro",
                session_id="bs_ip16_strict_01",
                build_id="bs_build_strict_01",
                exit_code=0,
                build_status="passed",
                passed_tests=6,
                failed_tests=0,
                artifacts={"ipa": valid_ipa, "xcframework": xcfw},
                session_log_path=log_f,
                probed_at_ms=1765900000101,
                peripheral_inventory=ip16_inv,
            )
            ing_rel_ok = mdm.ingest_browserstack_receipts(
                mdm.default_mobile_fleet(),
                [good_bs_android, good_bs_ios],
                require_artifact_hashes=True,
                require_release_grade_evidence=True,
                expected_artifact_hashes={
                    "apk": apk_sha,
                    "android_test_apk": test_apk_sha,
                    "ipa": ipa_sha,
                    "xcframework": sha_mdm,
                },
            )
            self.assertEqual(ing_rel_ok["accepted_count"], 2, ing_rel_ok["rejections"])

            bool_passed_bs = dict(good_bs_android, session_id="bs_bool_passed")
            bool_passed_bs.pop("passed_tests", None)
            bool_passed_bs["passed"] = True
            no_build_bs = dict(good_bs_android, session_id="bs_no_build", build_id=None)
            no_log_sha_bs = dict(good_bs_android, session_id="bs_no_log_sha")
            no_log_sha_bs.pop("session_log_sha256", None)
            no_log_sha_bs.pop("session_log_path", None)
            ios_no_xcfw_bs = dict(good_bs_ios, session_id="bs_ios_no_xcfw", artifacts={"ipa": {"sha256": ipa_sha}})

            ing_rel_bad = mdm.ingest_browserstack_receipts(
                mdm.default_mobile_fleet(),
                [bool_passed_bs, no_build_bs, no_log_sha_bs, ios_no_xcfw_bs],
                require_artifact_hashes=True,
                require_release_grade_evidence=True,
            )
            self.assertEqual(ing_rel_bad["accepted_count"], 0, ing_rel_bad)
            self.assertEqual(ing_rel_bad["rejected_count"], 4)

            # 4. mobile_simulator_validation.sh backs up & restores pre-existing libselfware_mobile_jni.so + libselfware_mobile.so,
            #    honors --keep-xcodeproj cleanly, and emits release-grade MS8 receipts verified by verify_mobile_artifact_bound_evidence.py!
            sim_ws = root / "sim_workspace"
            (sim_ws / "scripts").mkdir(parents=True)
            shutil.copy2(sim_script, sim_ws / "scripts" / "mobile_simulator_validation.sh")

            jni_arm64 = sim_ws / "mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a"
            jni_arm64.mkdir(parents=True)
            pre_core_bytes = b"\x7fELFPSEUDO_PREEXISTING_CORE_SO"
            pre_jni_bytes = b"\x7fELFPSEUDO_PREEXISTING_JNI_SO"
            (jni_arm64 / "libselfware_mobile.so").write_bytes(pre_core_bytes)
            (jni_arm64 / "libselfware_mobile_jni.so").write_bytes(pre_jni_bytes)

            sdk_dir = sim_ws / "sdk"
            (sdk_dir / "platforms/android-35").mkdir(parents=True)
            (sdk_dir / "ndk/27.0.0").mkdir(parents=True)

            built_apk = sim_ws / "built-app-debug.apk"
            with zipfile.ZipFile(built_apk, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"BUILT_CORE")
                zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"BUILT_JNI")
            built_test_apk = sim_ws / "built-androidTest.apk"
            with zipfile.ZipFile(built_test_apk, "w") as zf:
                zf.writestr("classes.dex", b"DEX_TEST")

            bin_dir = sim_ws / "bin"
            bin_dir.mkdir()
            for tool in (
                "bash", "sh", "env", "mktemp", "python3", "uname", "mkdir", "rm", "cp", "mv",
                "cat", "dirname", "basename", "rmdir", "touch", "chmod", "date", "tr", "sed",
                "awk", "grep", "find", "sort", "tail", "unzip", "shasum",
            ):
                found = shutil.which(tool)
                if found and not (bin_dir / tool).exists():
                    (bin_dir / tool).symlink_to(found)

            def write_exe(p: Path, content: str) -> None:
                if p.is_symlink() or p.exists():
                    p.unlink()
                p.write_text(content, encoding="utf-8")
                p.chmod(0o755)

            import struct
            import zlib

            def minimal_png() -> bytes:
                sig = b"\x89PNG\r\n\x1a\n"
                ihdr = struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0)

                def chunk(tag: bytes, data: bytes) -> bytes:
                    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

                raw = b"".join(b"\x00" + (b"\x10\x14\x18" * 16) for _ in range(16))
                pad = chunk(b"tEXt", b"comment\x00" + (b"P" * 1100))
                return sig + chunk(b"IHDR", ihdr) + pad + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

            png_path = sim_ws / "screen.png"
            png_path.write_bytes(minimal_png())

            write_exe(bin_dir / "sleep", "#!/usr/bin/env bash\nexit 0\n")
            write_exe(
                bin_dir / "git",
                "#!/usr/bin/env bash\n"
                "if [[ \"$*\" == *\"--short\"* ]]; then echo abcd1234ef56; else echo abcd1234ef56abcd1234ef56abcd1234ef569012; fi\n",
            )
            # Stub gradle overwrites both .so files during :app:assembleDebug to prove backup/restore restores pre-existing bytes!
            write_exe(
                bin_dir / "gradle",
                "#!/usr/bin/env bash\n"
                "for arg in \"$@\"; do\n"
                "  if [[ \"$arg\" == \":app:testDebugUnitTest\" ]]; then\n"
                "    mkdir -p app/build/test-results/testDebugUnitTest\n"
                "    printf '<testsuite name=\"Unit\" tests=\"6\" skipped=\"0\" failures=\"0\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "  fi\n"
                "  if [[ \"$arg\" == \":app:assembleDebug\" ]]; then\n"
                "    printf 'OVERWRITTEN_CORE' > app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so\n"
                "    printf 'OVERWRITTEN_JNI' > app/src/main/jniLibs/arm64-v8a/libselfware_mobile_jni.so\n"
                "    mkdir -p app/build/outputs/apk/debug app/build/outputs/apk/androidTest/debug\n"
                f"    cp \"{built_apk}\" app/build/outputs/apk/debug/app-debug.apk\n"
                f"    cp \"{built_test_apk}\" app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk\n"
                "  fi\n"
                "done\n"
                "exit 0\n",
            )
            write_exe(
                bin_dir / "adb",
                "#!/usr/bin/env bash\n"
                "if [[ \"${1:-}\" == \"version\" ]]; then echo 'Android Debug Bridge version 1.0.41'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"start-server\" ]]; then exit 0; fi\n"
                "if [[ \"${1:-}\" == \"devices\" ]]; then printf 'List of devices attached\\nemulator-5554\\tdevice\\n'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"-s\" ]]; then shift 2; fi\n"
                "if [[ \"${1:-}\" == \"get-state\" ]]; then echo 'device'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"install\" ]]; then echo 'Success'; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"logcat\" ]]; then exit 0; fi\n"
                f"if [[ \"${{1:-}}\" == \"exec-out\" && \"${{2:-}}\" == \"screencap\" ]]; then cat \"{png_path}\"; exit 0; fi\n"
                "if [[ \"${1:-}\" == \"shell\" ]]; then\n"
                "  shift\n"
                "  cmd=\"$*\"\n"
                "  if [[ \"$cmd\" == *\"am instrument\"* ]]; then printf 'OK (3 tests)\\n'; exit 0; fi\n"
                "  if [[ \"$cmd\" == \"pidof design.selfware.substrate\" ]]; then echo '8888'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"am start\"* ]]; then echo 'Status: ok'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"ls no_backup\"* ]]; then echo 'vault'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"find no_backup/vault -type f\"* ]]; then echo 'no_backup/vault/apps/a/data.enc'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"head -c 4\"* ]]; then printf 'SWMV'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"-name '*.key'\"* ]]; then exit 0; fi\n"
                "fi\n"
                "exit 0\n",
            )

            sim_env = {
                "PATH": str(bin_dir),
                "HOME": str(sim_ws / "home"),
                "ANDROID_HOME": str(sdk_dir),
                "ANDROID_SDK_ROOT": str(sdk_dir),
                "ANDROID_NDK_HOME": str(sdk_dir / "ndk/27.0.0"),
            }
            os.makedirs(sim_env["HOME"], exist_ok=True)
            art_dir = sim_ws / "artifacts_android"
            proc_android = subprocess.run(
                [
                    "bash",
                    str(sim_ws / "scripts" / "mobile_simulator_validation.sh"),
                    "--android",
                    "--artifacts-dir",
                    str(art_dir),
                ],
                env=sim_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_android.returncode, 0, proc_android.stderr or proc_android.stdout)
            self.assertEqual((jni_arm64 / "libselfware_mobile.so").read_bytes(), pre_core_bytes)
            self.assertEqual((jni_arm64 / "libselfware_mobile_jni.so").read_bytes(), pre_jni_bytes)
            self.assertEqual(sorted(p.name for p in jni_arm64.iterdir()), ["libselfware_mobile.so", "libselfware_mobile_jni.so"])

            rep_obj = json.loads((art_dir / "mobile_validation_report.json").read_text(encoding="utf-8"))
            rec_obj = json.loads((art_dir / "mobile_artifact_bound_receipt.json").read_text(encoding="utf-8"))
            for doc_obj in (rep_obj, rec_obj):
                self.assertTrue(doc_obj["verified"])
                self.assertEqual(doc_obj["device_serial"], "emulator-5554")
                self.assertTrue(doc_obj["session_id"])
                self.assertEqual(len(doc_obj["session_log_sha256"]), 64)
                self.assertEqual(doc_obj["executed_tests"], 10)
                self.assertEqual(doc_obj["passed_tests"], 10)
                self.assertIn("android.s1", doc_obj["suite_evidence"])
                self.assertIn("android.s3", doc_obj["suite_evidence"])

            vma_ver = vma.verify_receipt_bound_to_artifacts(
                rec_obj,
                {
                    "apk": sim_ws / "mobile/android/SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk",
                    "android_test_apk": sim_ws / "mobile/android/SelfwareSubstrate/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk",
                },
                required_artifacts=("apk", "android_test_apk"),
                require_release_grade_evidence=True,
            )
            self.assertTrue(vma_ver["ok"], vma_ver)

            # Also verify --keep-xcodeproj preserves newly generated .xcodeproj even when an older .xcodeproj pre-existed,
            # while default mode restores the pre-existing .xcodeproj and both modes restore pre-existing SelfwareCore.xcframework!
            ios_app_dir = sim_ws / "mobile/ios/SelfwareSubstrateApp"
            (ios_app_dir / "Frameworks/SelfwareCore.xcframework").mkdir(parents=True)
            (ios_app_dir / "project.yml").write_text("name: SelfwareSubstrate\n", encoding="utf-8")
            (ios_app_dir / "Frameworks/SelfwareCore.xcframework/Info.plist").write_text("<plist>PREEXISTING_XCFW</plist>\n", encoding="utf-8")
            (ios_app_dir / "SelfwareSubstrate.xcodeproj").mkdir(parents=True)
            (ios_app_dir / "SelfwareSubstrate.xcodeproj/project.pbxproj").write_text("// PREEXISTING_PBXPROJ\n", encoding="utf-8")

            write_exe(bin_dir / "uname", "#!/usr/bin/env bash\necho Darwin\n")
            write_exe(bin_dir / "kill", "#!/usr/bin/env bash\nexit 0\n")
            write_exe(
                bin_dir / "xcodegen",
                "#!/usr/bin/env bash\n"
                f"mkdir -p \"{ios_app_dir}/SelfwareSubstrate.xcodeproj\"\n"
                f"printf '// NEWLY_GENERATED_PBXPROJ\\n' > \"{ios_app_dir}/SelfwareSubstrate.xcodeproj/project.pbxproj\"\n"
                "exit 0\n",
            )
            write_exe(
                bin_dir / "xcodebuild",
                "#!/usr/bin/env bash\n"
                "if [[ \"${1:-}\" == \"-version\" ]]; then echo 'Xcode 16.2'; exit 0; fi\n"
                "if [[ \"$*\" == *\"-list -json\"* ]]; then printf '{\"project\":{\"targets\":[\"SelfwareSubstrate\",\"SelfwareSubstrateTests\"]}}\\n'; exit 0; fi\n"
                "if [[ \"$*\" == *\" test \"* || \"${1:-}\" == \"test\" ]]; then\n"
                "  dd=\"\"\n"
                "  prev=\"\"\n"
                "  for a in \"$@\"; do\n"
                "    if [[ \"$prev\" == \"-derivedDataPath\" ]]; then dd=\"$a\"; fi\n"
                "    prev=\"$a\"\n"
                "  done\n"
                "  mkdir -p \"$dd/Build/Products/Debug-iphonesimulator/SelfwareSubstrate.app\"\n"
                "  printf 'MACH_O_SIM_BIN' > \"$dd/Build/Products/Debug-iphonesimulator/SelfwareSubstrate.app/SelfwareSubstrate\"\n"
                "  printf \"Test Suite 'Selected tests' passed at 2026-12-18.\\n\\t Executed 5 tests, with 0 failures (0 unexpected) in 0.42 (0.43) seconds\\n\"\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            sim_container = sim_ws / "sim_installed_container/SelfwareSubstrate.app"
            sim_container.mkdir(parents=True)
            (sim_container / "SelfwareSubstrate").write_bytes(b"MACH_O_SIM_BIN")
            write_exe(
                bin_dir / "xcrun",
                "#!/usr/bin/env bash\n"
                "if [[ \"${1:-}\" == \"simctl\" ]]; then\n"
                "  shift\n"
                "  if [[ \"${1:-}\" == \"help\" ]]; then exit 0; fi\n"
                "  if [[ \"${1:-}\" == \"list\" ]]; then\n"
                "    printf '{\"devices\":{\"com.apple.CoreSimulator.SimRuntime.iOS-18-0\":[{\"udid\":\"SIM-UDID-1234\",\"name\":\"iPhone 16 Pro\",\"state\":\"Booted\",\"isAvailable\":true}]}}\\n'\n"
                "    exit 0\n"
                "  fi\n"
                f"  if [[ \"${{1:-}}\" == \"get_app_container\" ]]; then echo \"{sim_container}\"; exit 0; fi\n"
                f"  if [[ \"${{1:-}}\" == \"launch\" ]]; then echo 'design.selfware.substrate: {os.getpid()}'; exit 0; fi\n"
                f"  if [[ \"${{1:-}}\" == \"spawn\" ]]; then echo '{os.getpid()} 0 UIKitApplication:design.selfware.substrate[1]'; exit 0; fi\n"
                f"  if [[ \"${{1:-}}\" == \"io\" ]]; then cp \"{png_path}\" \"${{4}}\"; exit 0; fi\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )

            # Default mode (no --keep-xcodeproj): restores pre-existing .xcodeproj and pre-existing .xcframework
            art_ios_default = sim_ws / "artifacts_ios_default"
            proc_ios_def = subprocess.run(
                [
                    "bash",
                    str(sim_ws / "scripts" / "mobile_simulator_validation.sh"),
                    "--ios",
                    "--xcframework",
                    str(xcfw),
                    "--ipa",
                    str(valid_ipa),
                    "--artifacts-dir",
                    str(art_ios_default),
                ],
                env=sim_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_ios_def.returncode, 0, proc_ios_def.stderr or proc_ios_def.stdout)
            self.assertEqual(
                (ios_app_dir / "SelfwareSubstrate.xcodeproj/project.pbxproj").read_text(encoding="utf-8"),
                "// PREEXISTING_PBXPROJ\n",
            )
            self.assertEqual(
                (ios_app_dir / "Frameworks/SelfwareCore.xcframework/Info.plist").read_text(encoding="utf-8"),
                "<plist>PREEXISTING_XCFW</plist>\n",
            )

            # --keep-xcodeproj mode: keeps newly generated .xcodeproj while still restoring pre-existing .xcframework and leaving 0 backup dotfiles
            art_ios_keep = sim_ws / "artifacts_ios_keep"
            proc_ios_keep = subprocess.run(
                [
                    "bash",
                    str(sim_ws / "scripts" / "mobile_simulator_validation.sh"),
                    "--ios",
                    "--keep-xcodeproj",
                    "--xcframework",
                    str(xcfw),
                    "--ipa",
                    str(valid_ipa),
                    "--artifacts-dir",
                    str(art_ios_keep),
                ],
                env=sim_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_ios_keep.returncode, 0, proc_ios_keep.stderr or proc_ios_keep.stdout)
            self.assertEqual(
                (ios_app_dir / "SelfwareSubstrate.xcodeproj/project.pbxproj").read_text(encoding="utf-8"),
                "// NEWLY_GENERATED_PBXPROJ\n",
            )
            self.assertEqual(
                (ios_app_dir / "Frameworks/SelfwareCore.xcframework/Info.plist").read_text(encoding="utf-8"),
                "<plist>PREEXISTING_XCFW</plist>\n",
            )
            self.assertEqual(
                [p.name for p in ios_app_dir.iterdir() if p.name.startswith(".")],
                [],
            )

            ios_rec_obj = json.loads((art_ios_keep / "mobile_artifact_bound_receipt.json").read_text(encoding="utf-8"))
            self.assertEqual(ios_rec_obj["simulator_udid"], "SIM-UDID-1234")
            ios_vma_ver = vma.verify_receipt_bound_to_artifacts(
                ios_rec_obj,
                {"xcframework": xcfw, "ipa": valid_ipa},
                required_artifacts=("xcframework", "ipa"),
                require_release_grade_evidence=True,
            )
            self.assertTrue(ios_vma_ver["ok"], ios_vma_ver)


if __name__ == "__main__":
    unittest.main()
