#!/usr/bin/env python3
"""Hermetic stdlib unit tests for `scripts/mobile_device_matrix.py`."""

from __future__ import annotations

import io
import json
import os
from pathlib import Path
import sys
from typing import Dict, List, Sequence, Tuple
import unittest
from unittest import mock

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
            "samsung_galaxy_z_fold_6",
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
            self.assertTrue(inv["airgap_verified"])
            iface_names = tuple(row["interface"] for row in inv["interfaces"])
            self.assertEqual(iface_names, mdm.ALL_PERIPHERAL_INTERFACES)

            if prof.platform == "ios":
                self.assertFalse(inv["usb_host_supported"], slug)
                usb_row = next(r for r in inv["interfaces"] if r["interface"] == "usb_host")
                self.assertEqual(usb_row["availability"], "hardware_absent")
                self.assertEqual(inv["solana_mobile"]["seed_vault_tee"], "hardware_absent")
            else:
                self.assertTrue(inv["usb_host_supported"], slug)

        seeker = fleet["solana_seeker"]
        self.assertEqual(seeker.display_name, "Solana Seeker (Chapter 2)")
        self.assertIsNone(seeker.browserstack_device_name)
        self.assertEqual(seeker.solana.seed_vault_tee, "available")
        self.assertEqual(seeker.solana.mobile_wallet_adapter_2, "available")
        self.assertEqual(seeker.solana.seeker_genesis_token, "available")
        self.assertTrue(seeker.solana.solana_dapp_store)
        self.assertEqual(seeker.solana.seed_vault_package, "com.solanamobile.seedvaultimpl")

        # Non-Seeker Androids do not claim hardware Seed Vault TEE or Seeker Genesis Token.
        for slug in ("samsung_galaxy_s24_ultra", "google_pixel_9_pro", "samsung_galaxy_z_fold_6"):
            self.assertEqual(fleet[slug].solana.seed_vault_tee, "hardware_absent")
            self.assertEqual(fleet[slug].solana.seeker_genesis_token, "hardware_absent")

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
                ("pm", "list", "features"): "\n".join(
                    [
                        "feature:android.hardware.camera",
                        "feature:android.hardware.camera.front",
                        "feature:android.hardware.camera.flash",
                        "feature:android.hardware.sensor.accelerometer",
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
                ("pm", "list", "packages", "com.solanamobile"): (
                    "package:com.solanamobile.seedvaultimpl\n"
                    "package:com.solanamobile.wallet\n"
                    "package:com.solanamobile.dappstore\n"
                    "package:com.solanamobile.rewards\n"
                ),
                ("pm", "list", "packages", "design.selfware.substrate"): "package:design.selfware.substrate\n",
                ("cat", "/proc/meminfo"): "MemTotal:        7673856 kB\nMemAvailable:    5120000 kB\n",
                ("cat", "/proc/cpuinfo"): "Features : fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp asimddp\n",
                ("wm", "size"): "Physical size: 1200x2670\n",
                ("wm", "density"): "Physical density: 480\n",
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
        self.assertEqual(inv["measurement_source"], "adb_live_probe")
        self.assertEqual(inv["solana_mobile"]["seed_vault_tee"], "available")
        self.assertEqual(inv["solana_mobile"]["seeker_genesis_token"], "available")
        self.assertEqual(res["profile"]["gpu_backend"], "vulkan_1_3")
        self.assertEqual(res["profile"]["biometric_modality"], "strongbox_biometric")
        self.assertEqual(res["profile"]["web"]["viewport_logical_px"], (400, 890))
        self.assertEqual(res["profile"]["cpu_simd"], ["neon", "dotprod", "fp16"])
        self.assertGreaterEqual(len(calls), 9)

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


if __name__ == "__main__":
    unittest.main()
