#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/probe_execution_substrates.py`.
100% Python 3.9+ stdlib-only.
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import probe_execution_substrates as mod  # noqa: E402


class TestProbeExecutionSubstrates(unittest.TestCase):
    def test_four_tier_os_honesty_ios_android_avf_lan_and_thermal(self) -> None:
        iphone_x = mod.DeviceSubstrateProfile("iPhone X", "ios", 0, False, 1500, 0, 80, False, 0)
        sel_x = mod.select_execution_substrate(iphone_x)
        self.assertEqual(sel_x.tier_code, "in_process_wasi")
        self.assertFalse(sel_x.local_dockerd_allowed)
        self.assertFalse(sel_x.avf_pkvm_allowed)

        pixel_8 = mod.DeviceSubstrateProfile("Pixel 8", "android", 34, True, 3400, 0, 80, False, 0)
        sel_p8 = mod.select_execution_substrate(pixel_8)
        self.assertEqual(sel_p8.tier_code, "in_process_wasi")
        self.assertFalse(sel_p8.avf_pkvm_allowed)
        self.assertFalse(sel_p8.local_dockerd_allowed)

        pixel_10 = mod.DeviceSubstrateProfile("Pixel 10 Pro", "android", 36, True, 4800, 0, 85, False, 0)
        sel_p10 = mod.select_execution_substrate(pixel_10)
        self.assertEqual(sel_p10.tier_code, "android_avf_pkvm_podman")
        self.assertTrue(sel_p10.avf_pkvm_allowed)
        self.assertFalse(sel_p10.local_dockerd_allowed)

        hot_s26 = mod.DeviceSubstrateProfile("Galaxy S26 Hot", "android", 36, True, 5000, 3, 85, False, 0)
        sel_hot = mod.select_execution_substrate(hot_s26)
        self.assertEqual(sel_hot.tier_code, "in_process_wasi")
        self.assertFalse(sel_hot.avf_pkvm_allowed)

        low_bat = mod.DeviceSubstrateProfile("Pixel 10 LowBat", "android", 36, True, 4800, 0, 10, False, 0)
        self.assertEqual(mod.select_execution_substrate(low_bat).tier_code, "in_process_wasi")

        ipad_lan = mod.DeviceSubstrateProfile("iPad Pro + LAN", "ios", 0, False, 5100, 0, 90, True, 64)
        sel_lan = mod.select_execution_substrate(ipad_lan)
        self.assertEqual(sel_lan.tier_code, "paired_lan_microvm")
        self.assertFalse(sel_lan.local_dockerd_allowed)
        self.assertTrue(sel_lan.paired_lan_allowed)

        mac = mod.DeviceSubstrateProfile("Mac Studio", "desktop", 0, False, 40960, 0, 100, True, 0)
        sel_mac = mod.select_execution_substrate(mac)
        self.assertEqual(sel_mac.tier_code, "desktop_workstation_hypervisor")
        self.assertTrue(sel_mac.local_dockerd_allowed)

    def test_hardened_container_cmd_passes_strict_audit(self) -> None:
        img = "ghcr.io/selfware/sandbox@sha256:" + ("0" * 64)
        cmd = mod.build_hardened_container_cmd(
            runtime="podman",
            image_digest_ref=img,
            workspace_mount_dir="/tmp/ws_safe",
            command=["python3", "-m", "unittest"],
        )
        audit = mod.audit_container_spec(cmd)
        self.assertTrue(audit["ok"], f"Unexpected violations: {audit}")
        self.assertEqual(audit["egress_bytes_policy"], 0)
        self.assertEqual(audit["image"], img)

    def test_auditor_rejects_privileged_latest_socket_net_host_and_missing_rm(self) -> None:
        bad_cases = [
            ["docker", "run", "--privileged", "--network=none", "alpine:latest", "sh"],
            ["podman", "run", "--net=host", "--cap-drop=ALL", "--read-only", "--rm", "ghcr.io/a/b@sha256:" + "1" * 64, "sh"],
            ["docker", "run", "-v", "/var/run/docker.sock:/var/run/docker.sock", "--network=none", "ghcr.io/a/b@sha256:" + "1" * 64, "sh"],
            ["podman", "run", "--cap-drop=ALL", "--read-only", "--pids-limit=64", "--memory=256m", "--security-opt=no-new-privileges:true", "ghcr.io/a/b@sha256:" + "1" * 64, "sh"],
        ]
        for argv in bad_cases:
            res = mod.audit_container_spec(argv)
            self.assertFalse(res["ok"], f"Expected failure for {argv}")
            self.assertGreater(len(res["violations"]), 0)

        with self.assertRaises(ValueError):
            mod.build_hardened_container_cmd(
                image_digest_ref="alpine:latest",
                workspace_mount_dir="/tmp/ws",
                command=["sh"],
            )
        with self.assertRaises(ValueError):
            mod.build_hardened_container_cmd(
                image_digest_ref="ghcr.io/a/b@sha256:" + ("f" * 64),
                workspace_mount_dir="/",
                command=["sh"],
            )

    def test_full_probe_generates_json_and_markdown_reports(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            md = Path(td) / "rep.md"
            js = Path(td) / "rep.json"
            rep = mod.run_full_probe(report_md=md, report_json=js)
            self.assertTrue(rep["ok"])
            self.assertEqual(rep["host_probe"]["ambient_egress_bytes"], 0)
            self.assertEqual(len(rep["device_substrate_matrix"]), len(mod.CANONICAL_DEVICE_PROFILES))
            self.assertTrue(md.is_file() and "4-Tier OS-Honest" in md.read_text(encoding="utf-8"))
            self.assertTrue(js.is_file())


if __name__ == "__main__":
    unittest.main()
