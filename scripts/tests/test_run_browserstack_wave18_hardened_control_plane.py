#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave18_hardened_control_plane.py`.
"""
from __future__ import annotations

import ast
import io
import json
import pathlib
import struct
import sys
import tempfile
import tokenize
import unittest
import zipfile
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave18_hardened_control_plane as wave18  # noqa: E402
import verify_mobile_artifact_bound_evidence as ms8  # noqa: E402


def _make_synthetic_ui_png(
    *,
    width: int = 140,
    height: int = 190,
    bg_rgb: Tuple[int, int, int] = (14, 18, 26),
    ink_rgb: Tuple[int, int, int] = (238, 242, 248),
    accent_rgb: Tuple[int, int, int] = (56, 139, 253),
    variant: int = 0,
    pillarbox_px: int = 0,
    blank: bool = False,
) -> bytes:
    """Create a deterministic pure-stdlib PNG with status bar, distinct cards & optional pillarbox."""
    c = wave9._Canvas(width, height, (0, 0, 0) if pillarbox_px > 0 else bg_rgb)
    x0 = pillarbox_px
    x1 = width - pillarbox_px
    if x1 <= x0 + 8:
        x0, x1 = 0, width
    c.fill_rect(x0, 0, x1, height, bg_rgb)
    if not blank:
        sb_h = max(6, int(height * 0.06))
        c.fill_rect(x0 + 6, 2, x0 + 28, max(4, sb_h - 1), ink_rgb)
        c.fill_rect(x1 - 28, 2, x1 - 6, max(4, sb_h - 1), ink_rgb)
        card_top = sb_h + 10 + (variant % 5) * 14
        card_bot = min(height - 16, card_top + 46)
        c.fill_rect(x0 + 8, card_top, x1 - 8, card_bot, accent_rgb)
        c.stroke_rect(x0 + 8, card_top, x1 - 8, card_bot, ink_rgb, t=2)
        low_y = min(height - 26, sb_h + 80 + ((variant * 17) % 42))
        c.fill_rect(x0 + 12 + (variant % 3) * 8, low_y, x1 - 12, low_y + 18, ink_rgb)
    return c.to_png_bytes()


def _make_wave18_logs(
    *,
    platform: str = "android",
    is_ipad: bool = False,
    assertion_overrides: Optional[Dict[str, Any]] = None,
    tx_delta_bytes: int = 0,
) -> List[str]:
    assertions: Dict[str, Any] = {k: True for k in wave18.REQUIRED_COMMON_ASSERTIONS}
    if is_ipad:
        for ik in wave18.REQUIRED_IPAD_ASSERTIONS:
            assertions[ik] = True
    if assertion_overrides:
        assertions.update(assertion_overrides)

    receipt: Dict[str, Any] = {
        "suite": f"Wave18HardenedControlPlane_{platform}",
        "testcase_name": "test01Wave18HardenedControlPlaneSixFramesZeroEgress",
        "wave": "wave18_hardened_control_plane",
        "platform": platform,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": tx_delta_bytes,
        "cloud_egress_bytes": tx_delta_bytes,
        "zero_egress_verified": tx_delta_bytes == 0,
        "violations": [],
        "assertions": assertions,
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": 0.14 + 0.01 * idx,
                "std_luminance": 0.18,
            }
            for idx, name in enumerate(wave18.EXPECTED_WAVE18_MILESTONES, 1)
        ],
    }
    newline = "\n"
    return [
        f"I/Wave18ControlPlane: TrafficStats UID TX delta={tx_delta_bytes} B (test01)"
        + newline
        + f"{wave18.RECEIPT_MARKER}{json.dumps(receipt)}"
        + newline
    ]


def _populate_audit_device_dir(
    dev_dir: pathlib.Path,
    *,
    slot: Any,
    blank_milestone: Optional[str] = None,
    freeze_pair: bool = False,
    assertion_overrides: Optional[Dict[str, Any]] = None,
    tx_delta_bytes: int = 0,
) -> None:
    shots_dir = dev_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    is_ipad = slot.platform == "ios" and slot.form_factor == "tablet"

    meta = {
        "slot_id": slot.slot_id,
        "platform": slot.platform,
        "form_factor": slot.form_factor,
        "device_group": slot.device_group,
        "device_key": slot.preferred,
        "role": slot.role,
    }
    (dev_dir / "device_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    logs = _make_wave18_logs(
        platform=slot.platform,
        is_ipad=is_ipad,
        assertion_overrides=assertion_overrides,
        tx_delta_bytes=tx_delta_bytes,
    )
    (dev_dir / "device.log").write_text("".join(logs), encoding="utf-8")

    pb = 16 if slot.platform == "android" else 0
    prev_png: Optional[bytes] = None
    for idx, ms_name in enumerate(wave18.EXPECTED_WAVE18_MILESTONES):
        if freeze_pair and idx == 1 and prev_png is not None:
            png_data = prev_png
        else:
            png_data = _make_synthetic_ui_png(
                variant=idx,
                pillarbox_px=pb,
                blank=(ms_name == blank_milestone),
            )
        (shots_dir / f"{ms_name}.png").write_bytes(png_data)
        prev_png = png_data


class Wave18HardenedControlPlaneRunnerTests(unittest.TestCase):
    def test_01_four_physical_slots_and_six_canonical_milestones(self) -> None:
        self.assertEqual(len(wave18.WAVE18_SLOTS), 4)
        self.assertEqual(
            {s.preferred for s in wave18.WAVE18_SLOTS},
            {
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
                "iPhone 16 Pro-18",
                "iPad Air 13 2025-18",
            },
        )
        self.assertEqual(
            wave18.EXPECTED_WAVE18_MILESTONES,
            (
                "01_hardened_hero_centered_shell",
                "02_control_plane_modes_pdvr_and_sandbox",
                "03_transactional_diff_sheet_fullpage_and_block",
                "04_models_zero_key_recipes_idiom_tier",
                "05_pinned_lan_pair_sheet_rebind_guard",
                "06_airgap_quiescence_and_honest_privacy_ledger",
            ),
        )
        self.assertEqual(wave18.MASTER_BOARD_FILENAME, "wave18_hardened_control_plane_board.png")

    def test_02_concurrency_cap_and_ios18_ppq_runner_trust_payloads(self) -> None:
        self.assertEqual(wave18.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave18.clamp_batch_size(0), 1)
        self.assertEqual(wave18.clamp_batch_size(10), 2)

        resolved = wave18.resolve_wave18_slots(
            wave18.WAVE18_SLOTS, None, allow_unverified=True
        )
        and_batches = wave18.plan_wave18_batches(resolved, "android", batch_size=8)
        ios_batches = wave18.plan_wave18_batches(resolved, "ios", batch_size=8)
        self.assertEqual([len(b) for b in and_batches], [2])
        self.assertEqual([len(b) for b in ios_batches], [1, 1])

        p_and = wave18.build_wave18_payload(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0", "Samsung Galaxy Tab A9 Plus-14.0"],
            app_url="bs://apk18",
            test_suite_url="bs://test18",
        )
        self.assertEqual(p_and["networkProfile"], "airplane-mode")
        self.assertEqual(p_and["class"], list(wave18.ANDROID_TEST_CLASSES))

        p_ios18 = wave18.build_wave18_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa18",
            test_suite_url="bs://runner18",
        )
        self.assertNotIn("networkProfile", p_ios18)
        self.assertEqual(p_ios18["only-testing"], list(wave18.IOS_ONLY_TESTING))

        p_ios17 = wave18.build_wave18_payload(
            platform="ios",
            devices=["iPhone 15 Pro-17"],
            app_url="bs://ipa18",
            test_suite_url="bs://runner18",
        )
        self.assertEqual(p_ios17["networkProfile"], "no-network")

    def test_03_parse_wave18_logs_chunked_reassembly_and_ipad_findings_gate(self) -> None:
        logs = _make_wave18_logs(platform="ios", is_ipad=True)
        parsed = wave18.parse_wave18_logs(logs, is_ipad_slot=True)
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave18_assertions_verified"])
        self.assertTrue(parsed["ipad_findings_abc_verified"])

        # Split receipt across SELFWARE_WAVE18_RECEIPT_PART chunks
        raw_json = logs[0].split(wave18.RECEIPT_MARKER, 1)[1].strip()
        half = len(raw_json) // 2
        chunked = [
            f"I/Wave18: {wave18.RECEIPT_PART_MARKER}1/2:{raw_json[:half]}",
            f"I/Wave18: {wave18.RECEIPT_PART_MARKER}2/2:{raw_json[half:]}",
        ]
        parsed_chunked = wave18.parse_wave18_logs(chunked, is_ipad_slot=True)
        self.assertTrue(parsed_chunked["all_wave18_assertions_verified"])

        # Missing Finding B on iPad fails closed
        bad_ipad = _make_wave18_logs(
            platform="ios",
            is_ipad=True,
            assertion_overrides={"finding_b_ipad_page_sheets_verified": False},
        )
        parsed_bad = wave18.parse_wave18_logs(bad_ipad, is_ipad_slot=True)
        self.assertFalse(parsed_bad["all_wave18_assertions_verified"])
        self.assertFalse(parsed_bad["ipad_findings_abc_verified"])

    def test_04_ms8_artifact_sha256_binding_and_offline_audit_dir_pass_and_fail_closed(self) -> None:
        def build_signed_v2_apk_bytes(payload_label: bytes, cert_der: bytes) -> bytes:
            buf = io.BytesIO()
            with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_STORED) as zf:
                zf.writestr("AndroidManifest.xml", b"manifest-" + payload_label)
                zf.writestr("classes.dex", b"dex-" + payload_label)
            raw_zip = buf.getvalue()
            eocd_pos = raw_zip.rfind(b"PK\x05\x06")
            cd_size, cd_offset = struct.unpack_from("<II", raw_zip, eocd_pos + 12)
            cert_lp = struct.pack("<I", len(cert_der)) + cert_der
            certs_seq = struct.pack("<I", len(cert_lp)) + cert_lp
            signed_data = struct.pack("<III", 0, len(certs_seq), 0)
            signed_data_full = signed_data[:8] + certs_seq + signed_data[8:]
            signer = (
                struct.pack("<I", len(signed_data_full))
                + signed_data_full
                + struct.pack("<I", 0)
                + struct.pack("<I", 4)
                + b"\x30\x82\x00\x00"
            )
            signers_seq = struct.pack("<I", len(signer)) + signer
            v2_val = struct.pack("<I", len(signers_seq)) + signers_seq
            pair = struct.pack("<QI", 4 + len(v2_val), 0x7109871A) + v2_val
            block_size = len(pair) + 8 + 16
            sig_block = (
                struct.pack("<Q", block_size)
                + pair
                + struct.pack("<Q", block_size)
                + b"APK Sig Block 42"
            )
            new_eocd = (
                raw_zip[eocd_pos : eocd_pos + 16]
                + struct.pack("<I", cd_offset + len(sig_block))
                + raw_zip[eocd_pos + 20 :]
            )
            return raw_zip[:cd_offset] + sig_block + raw_zip[cd_offset:eocd_pos] + new_eocd

        git_sha = "c3d4e5f6a1b20718293a4b5c6d7e8f9012345678"
        cert_der = b"\x30\x82\x01\x22wave18-release-signing-cert-der-v2"

        with tempfile.TemporaryDirectory(prefix="sw_w18_test_") as td:
            root = pathlib.Path(td)
            pkg = root / "pkg"
            pkg.mkdir()
            apk = pkg / "app-debug.apk"
            test_apk = pkg / "app-debug-androidTest.apk"
            ipa = pkg / "SelfwareSubstrate-ios-arm64.ipa"
            runner_zip = pkg / "SelfwareSubstrateRealDeviceUITests-Runner.zip"
            xcfw = pkg / "SelfwareCore.xcframework"
            (xcfw / "ios-arm64").mkdir(parents=True)
            apk.write_bytes(build_signed_v2_apk_bytes(b"android-apk-v0923", cert_der))
            test_apk.write_bytes(build_signed_v2_apk_bytes(b"android-test-apk-v0923", cert_der))
            ipa.write_bytes(b"ios-ipa-v0923")
            runner_zip.write_bytes(b"ios-runner-v0923")
            (xcfw / "Info.plist").write_bytes(b"<plist>wave18</plist>")
            (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"arm64-archive")

            audit_in = root / "audit_in"
            out_standalone = root / "out_standalone"
            for slot in wave18.WAVE18_SLOTS:
                _populate_audit_device_dir(audit_in / slot.slot_id, slot=slot)

            # 1. Standalone Wave 18 BrowserStack receipt honestly certifies only the physical-device UI suites
            standalone_summary, _ = wave18.run_audit_dir_mode(
                audit_in,
                out_standalone,
                android_apk=apk,
                android_test_apk=test_apk,
                ios_ipa=ipa,
                ios_runner_zip=runner_zip,
                xcframework=xcfw,
                git_sha=git_sha,
            )
            subset_res = ms8.verify_receipt_bound_to_artifacts(
                standalone_summary,
                {"apk": apk, "android_test_apk": test_apk, "ipa": ipa},
                required_artifacts=("apk", "android_test_apk", "ipa"),
                required_suites=("android_instrumentation", "ios_ui_tests"),
                expected_git_sha=git_sha,
            )
            self.assertTrue(subset_res["ok"], f"Standalone BrowserStack subset check failed: {subset_res}")
            self.assertEqual(subset_res["decision"], ms8.DECISION_VERIFIED_CI_SUBSET)

            missing_host_res = ms8.verify_receipt_bound_to_artifacts(
                standalone_summary,
                {"apk": apk, "android_test_apk": test_apk, "ipa": ipa, "xcframework": xcfw},
                expected_git_sha=git_sha,
            )
            self.assertFalse(missing_host_res["ok"])
            self.assertIn("missing_required_canonical_suite:rust_mobile_core", missing_host_res["errors"])

            # 2. Full 4-artifact MS8 release certification passes when paired with verified upstream host suites
            host_logs = root / "host_logs"
            host_logs.mkdir()
            rust_log = host_logs / "rust_mobile_core.log"
            ignored_lines = "\n".join(
                f"test {bench_name} ... ignored" for bench_name in ms8.ALLOWED_EXPLICIT_IGNORED_BENCHMARKS
            )
            rust_log.write_text(
                f"running 46 tests\n{ignored_lines}\n"
                f"test result: ok. 44 passed; 0 failed; {len(ms8.ALLOWED_EXPLICIT_IGNORED_BENCHMARKS)} ignored; 0 measured; 0 filtered out\n",
                encoding="utf-8",
            )
            and_unit_log = host_logs / "android_unit_tests.log"
            and_unit_log.write_text("BUILD SUCCESSFUL: 18 tests completed, 0 failed, 0 skipped\n", encoding="utf-8")
            ios_unit_log = host_logs / "ios_unit_tests.log"
            ios_unit_log.write_text("Executed 24 tests, with 0 failures (0 unexpected)\n", encoding="utf-8")

            upstream_receipt = ms8.emit_artifact_bound_receipt(
                root / "upstream_host_receipt.json",
                {"apk": apk, "xcframework": xcfw},
                {
                    "rust_mobile_core": "passed",
                    "android_unit_tests": "passed",
                    "ios_unit_tests": "passed",
                },
                git_sha=git_sha,
                suite_executed_tests={"android_unit_tests": 18, "ios_unit_tests": 24},
                suite_ignored_tests={"android_unit_tests": 0, "ios_unit_tests": 0},
                suite_log_paths={
                    "rust_mobile_core": rust_log,
                    "android_unit_tests": and_unit_log,
                    "ios_unit_tests": ios_unit_log,
                },
            )

            out_dir = root / "out_ok"
            summary, _ = wave18.run_audit_dir_mode(
                audit_in,
                out_dir,
                android_apk=apk,
                android_test_apk=test_apk,
                ios_ipa=ipa,
                ios_runner_zip=runner_zip,
                xcframework=xcfw,
                git_sha=git_sha,
                upstream_receipt=upstream_receipt,
            )
            self.assertEqual(summary["trust_state"], "local_audit_verified")
            self.assertEqual(summary["devices_passing"], 4)
            self.assertEqual(summary["total_screenshots_pulled"], 24)
            self.assertTrue(summary["ipad_findings_abc_verified"])
            self.assertTrue((out_dir / wave18.MASTER_BOARD_FILENAME).is_file())

            # Verify direct MS8 compatibility with verify_mobile_artifact_bound_evidence.py!
            ms8_res = ms8.verify_receipt_bound_to_artifacts(
                summary,
                {
                    "apk": apk,
                    "android_test_apk": test_apk,
                    "ipa": ipa,
                    "xcframework": xcfw,
                },
                expected_git_sha=git_sha,
            )
            self.assertTrue(ms8_res["ok"], f"MS8 verification failed: {ms8_res}")
            self.assertEqual(ms8_res["decision"], ms8.DECISION_CERTIFIED_RELEASE)

            # Upstream receipt from a different git SHA fails closed
            bad_up = dict(upstream_receipt, git_sha="f" * 40)
            with self.assertRaises(ValueError):
                wave18.run_audit_dir_mode(
                    audit_in,
                    root / "out_bad_up",
                    android_apk=apk,
                    android_test_apk=test_apk,
                    ios_ipa=ipa,
                    ios_runner_zip=runner_zip,
                    xcframework=xcfw,
                    git_sha=git_sha,
                    upstream_receipt=bad_up,
                )

            # Frozen transition or non-zero egress fails closed
            bad_in = root / "audit_bad"
            out_bad = root / "out_bad"
            for idx, slot in enumerate(wave18.WAVE18_SLOTS):
                _populate_audit_device_dir(
                    bad_in / slot.slot_id,
                    slot=slot,
                    freeze_pair=(idx == 0),
                    tx_delta_bytes=(64 if idx == 1 else 0),
                )
            bad_summary, _ = wave18.run_audit_dir_mode(bad_in, out_bad)
            self.assertEqual(bad_summary["trust_state"], "fail_closed")
            self.assertLess(bad_summary["devices_passing"], 4)

    def test_05_python39_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        targets = (
            SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py",
            pathlib.Path(__file__).resolve(),
        )
        for fp in targets:
            src = fp.read_text(encoding="utf-8")
            ast.parse(src, filename=str(fp))
            with fp.open("rb") as fh:
                for tok in tokenize.tokenize(fh.readline):
                    if tok.type == tokenize.STRING:
                        s = tok.string
                        prefix = s.split('"', 1)[0].split("'", 1)[0].lower()
                        if "f" in prefix and "{" in s:
                            # Ensure zero backslashes inside {...} expressions for Python < 3.12
                            depth = 0
                            expr_chars: List[str] = []
                            for ch in s:
                                if ch == "{":
                                    depth += 1
                                elif ch == "}":
                                    depth = max(0, depth - 1)
                                elif depth > 0:
                                    expr_chars.append(ch)
                            self.assertNotIn(
                                chr(92),
                                "".join(expr_chars),
                                f"Python <3.12 forbidden backslash inside f-string expression in {fp.name}:{tok.start[0]}",
                            )

    def test_06_emit_receipt_json_dry_run_honesty_and_stdout_stderr_separation(self) -> None:
        import contextlib
        import subprocess

        with tempfile.TemporaryDirectory(prefix="sw_w18_cli_dry_") as td:
            out_dir = pathlib.Path(td) / "out_dry"
            cmd = [
                sys.executable,
                str(SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py"),
                "--dry-run",
                "--emit-receipt-json",
                "--device-action",
                "deploy",
                "--output-dir",
                str(out_dir),
            ]
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            self.assertEqual(proc.returncode, 0, f"stderr={proc.stderr}")
            receipt = json.loads(proc.stdout.strip())
            self.assertEqual(receipt["schema_version"], wave18.RECEIPT_SCHEMA_VERSION)
            self.assertEqual(receipt["tool_name"], "device_deploy")
            self.assertEqual(receipt["verification_plane"], "local_fixture_dry_run")
            self.assertEqual(receipt["trust_state"], "dry_run_plan_only")
            self.assertFalse(receipt["passed"], "AGENTS.md Rule 3: dry_run_plan_only must NEVER pass")
            self.assertEqual(receipt["cloud_egress_bytes"], 0)
            self.assertTrue(receipt["run_id"].startswith("run_"))
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["verification_plane"], "local_fixture_dry_run")
            self.assertEqual(summary["cloud_egress_bytes"], 0)

    def test_07_emit_receipt_json_audit_dir_passes_and_routes_logs_to_stderr(self) -> None:
        import subprocess

        with tempfile.TemporaryDirectory(prefix="sw_w18_cli_audit_") as td:
            root = pathlib.Path(td)
            audit_in = root / "audit_in"
            out_dir = root / "out_audit"
            for slot in wave18.WAVE18_SLOTS:
                _populate_audit_device_dir(audit_in / slot.slot_id, slot=slot)

            cmd = [
                sys.executable,
                str(SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py"),
                "--audit-dir",
                str(audit_in),
                "--output-dir",
                str(out_dir),
                "--emit-receipt-json",
                "--device-action",
                "visual_diff",
            ]
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            self.assertEqual(proc.returncode, 0, f"stderr={proc.stderr} stdout={proc.stdout}")
            self.assertIn("[audit]", proc.stderr)
            lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
            self.assertEqual(len(lines), 1, f"Expected strictly one JSON line on stdout: {proc.stdout}")
            receipt = json.loads(lines[0])
            self.assertEqual(receipt["tool_name"], "device_visual_diff")
            self.assertEqual(receipt["verification_plane"], "local_fixture_dry_run")
            self.assertEqual(receipt["trust_state"], "local_audit_verified")
            self.assertTrue(receipt["passed"])
            self.assertEqual(receipt["cloud_egress_bytes"], 0)
            self.assertTrue(receipt["artifact_hashes"])
            self.assertTrue(receipt["log_digests"])

    def test_08_live_without_opt_in_cloud_fails_closed_exit_2(self) -> None:
        import subprocess

        with tempfile.TemporaryDirectory(prefix="sw_w18_optin_") as td:
            out_dir = pathlib.Path(td) / "out"
            for flag in ("--live", "--execute-android", "--execute-ios", "--execute-all"):
                cmd = [
                    sys.executable,
                    str(SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py"),
                    flag,
                    "--emit-receipt-json",
                    "--output-dir",
                    str(out_dir),
                ]
                proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
                self.assertEqual(proc.returncode, 2, f"flag={flag} stdout={proc.stdout} stderr={proc.stderr}")
                payload = json.loads(proc.stdout.strip())
                self.assertEqual(payload["error"], "browserstack_opt_in_required")
                self.assertFalse(payload["ok"])
                self.assertFalse(payload["passed"])
                self.assertEqual(payload["cloud_egress_bytes"], 0)

    def test_09_secret_scrubbing_across_receipts_summaries_and_reports(self) -> None:
        import subprocess

        secrets = [
            "sk-proj-abc1234567890SECRET",
            "ghp_1234567890abcdefSECRET",
            "AKIAIOSFODNN7EXAMPLE",
            "swpq1qdeadbeefcafebabe1234",
            "Bearer topsecrettoken987654",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtest\n-----END RSA PRIVATE KEY-----",
        ]
        with tempfile.TemporaryDirectory(prefix="sw_w18_scrub_") as td:
            root = pathlib.Path(td)
            audit_in = root / "audit_in"
            out_dir = root / "out"
            slot = wave18.WAVE18_SLOTS[0]
            _populate_audit_device_dir(
                audit_in / slot.slot_id,
                slot=slot,
                assertion_overrides={"secret_leak_check": " ".join(secrets)},
            )
            log_path = audit_in / slot.slot_id / "device.log"
            orig_log = log_path.read_text(encoding="utf-8")
            # Inject raw secrets inside a receipt violation so they flow into parsed_receipt, summary, report, and stdout JSON
            marker_pos = orig_log.index(wave18.RECEIPT_MARKER) + len(wave18.RECEIPT_MARKER)
            rec_obj = json.loads(orig_log[marker_pos:])
            rec_obj["violations"] = [f"leaked:{s}" for s in secrets]
            log_path.write_text(
                f"{wave18.RECEIPT_MARKER}{json.dumps(rec_obj)}\n",
                encoding="utf-8",
            )

            cmd = [
                sys.executable,
                str(SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py"),
                "--audit-dir",
                str(audit_in),
                "--output-dir",
                str(out_dir),
                "--emit-receipt-json",
                "--device-action",
                "logs",
            ]
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            self.assertEqual(proc.returncode, 1)
            stdout_text = proc.stdout
            summary_text = (out_dir / "summary.json").read_text(encoding="utf-8")
            report_text = (out_dir / "report.md").read_text(encoding="utf-8")
            for haystack_name, haystack in (
                ("stdout_receipt", stdout_text),
                ("summary.json", summary_text),
                ("report.md", report_text),
            ):
                for secret in secrets:
                    needle = secret.splitlines()[0]
                    self.assertNotIn(
                        needle,
                        haystack,
                        f"Secret {needle!r} leaked in {haystack_name}",
                    )
            # Also verify direct sanitize_wave18_text helper on all required shapes
            for secret in secrets:
                scrubbed = wave18.sanitize_wave18_text(f"payload={secret}")
                self.assertNotIn(secret.splitlines()[0], scrubbed)
            # Prefixed path/filename shapes & non-secret hyphenated words
            prefixed = (
                "/tmp/audit_AKIAIOSFODNN7EXAMPLE/out-sk-proj-ArgLeak1234567890/"
                "log_gho_OauthLeak1234567890.txt task-1234567890 disk-1234567890"
            )
            scrubbed_prefixed = wave18.sanitize_wave18_text(prefixed)
            self.assertNotIn("AKIAIOSFODNN7EXAMPLE", scrubbed_prefixed)
            self.assertNotIn("sk-proj-ArgLeak1234567890", scrubbed_prefixed)
            self.assertNotIn("gho_OauthLeak1234567890", scrubbed_prefixed)
            self.assertIn("task-1234567890", scrubbed_prefixed)
            self.assertIn("disk-1234567890", scrubbed_prefixed)

    def test_10_corrupted_and_zero_byte_audit_png_fails_closed_cleanly(self) -> None:
        import subprocess

        with tempfile.TemporaryDirectory(prefix="sw_w18_corrupt_") as td:
            root = pathlib.Path(td)
            audit_in = root / "audit_corrupt"
            out_dir = root / "out_corrupt"
            slot = wave18.WAVE18_SLOTS[0]
            _populate_audit_device_dir(audit_in / slot.slot_id, slot=slot)
            (audit_in / slot.slot_id / "screenshots" / f"{wave18.EXPECTED_WAVE18_MILESTONES[0]}.png").write_bytes(
                b"\x89PNG\r\n\x1a\nCORRUPT"
            )
            (audit_in / slot.slot_id / "screenshots" / f"{wave18.EXPECTED_WAVE18_MILESTONES[1]}.png").write_bytes(
                b""
            )

            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT_DIR / "run_browserstack_wave18_hardened_control_plane.py"),
                    "--audit-dir",
                    str(audit_in),
                    "--output-dir",
                    str(out_dir),
                    "--emit-receipt-json",
                    "--device-action",
                    "visual_diff",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            self.assertNotIn("Traceback (most recent call last)", proc.stderr)
            receipt = json.loads(proc.stdout.strip())
            self.assertEqual(receipt["trust_state"], "fail_closed")
            self.assertFalse(receipt["passed"])
            self.assertTrue(any("corrupt_png_frame" in v for v in receipt["violations"]))

    def test_11_status_bar_contrast_threshold_unified_to_3_0(self) -> None:
        self.assertEqual(wave18.MIN_STATUS_BAR_CONTRAST, 3.0)
        with tempfile.TemporaryDirectory(prefix="sw_w18_contrast_") as td:
            root = pathlib.Path(td)
            # Low status-bar contrast (~2.2:1): fails the unified 3.0 threshold (would have passed old 2.0)
            low_png = root / "low_sb.png"
            low_png.write_bytes(
                _make_synthetic_ui_png(
                    bg_rgb=(55, 60, 68),
                    ink_rgb=(128, 134, 142),
                    accent_rgb=(200, 210, 220),
                )
            )
            low_audit = wave18.analyze_wave18_frame(low_png, crop_pillarbox=False)
            self.assertGreater(low_audit["status_bar_contrast"], 1.8)
            self.assertLess(low_audit["status_bar_contrast"], 3.0)
            self.assertFalse(low_audit["status_bar_contrast_ok"])

            # High status-bar contrast (> 3.0:1): passes
            ok_png = root / "ok_sb.png"
            ok_png.write_bytes(_make_synthetic_ui_png())
            ok_audit = wave18.analyze_wave18_frame(ok_png, crop_pillarbox=False)
            self.assertGreaterEqual(ok_audit["status_bar_contrast"], 3.0)
            self.assertTrue(ok_audit["status_bar_contrast_ok"])

    def test_12_video_clipping_guard_catches_6_17s_of_509s_fail_closed_and_passes_intact(self) -> None:
        from unittest import mock

        # Pure evaluator edge cases
        clipped_flag, clipped_ratio = wave18.evaluate_video_clipping(6.17, 509.0)
        self.assertTrue(clipped_flag)
        self.assertAlmostEqual(clipped_ratio, 0.0121, places=4)

        intact_flag, intact_ratio = wave18.evaluate_video_clipping(107.945, 114.0)
        self.assertFalse(intact_flag)
        self.assertAlmostEqual(intact_ratio, 0.9469, places=4)

        short_flag, short_ratio = wave18.evaluate_video_clipping(8.0, 20.0)
        self.assertFalse(short_flag)
        self.assertAlmostEqual(short_ratio, 0.4, places=4)

        none_flag, none_ratio = wave18.evaluate_video_clipping(6.17, None)
        self.assertFalse(none_flag)
        self.assertIsNone(none_ratio)

        import subprocess as _real_sp

        real_subprocess_run = _real_sp.run

        def _fake_ffmpeg_run(cmd: List[str], **kwargs: Any) -> Any:
            if not cmd or pathlib.Path(str(cmd[0])).name != "ffmpeg":
                return real_subprocess_run(cmd, **kwargs)
            out_pattern = pathlib.Path(cmd[-1])
            out_dir = out_pattern.parent
            out_dir.mkdir(parents=True, exist_ok=True)
            for idx in range(1, 5):
                (out_dir / f"frame_{idx:04d}.png").write_bytes(
                    _make_synthetic_ui_png(variant=idx)
                )
            return mock.Mock(returncode=0, stdout="", stderr="")

        with tempfile.TemporaryDirectory(prefix="sw_w18_vidclip_") as td:
            root = pathlib.Path(td)
            fake_mp4 = root / "session_video.mp4"
            fake_mp4.write_bytes(b"\x00\x00\x00\x18ftypmp42")

            # 1. Empirical BrowserStack silent MP4 clipping (6.17s / 509s) MUST fail closed
            with mock.patch.object(wave9, "_probe_video_duration", return_value=6.17), mock.patch.object(
                wave18.subprocess, "run", side_effect=_fake_ffmpeg_run
            ):
                clipped_manifest = wave18.inspect_video_frame_by_frame(
                    fake_mp4,
                    frames_dir=root / "frames_clipped",
                    crop_pillarbox=False,
                    session_duration_sec=509.0,
                )
            self.assertTrue(clipped_manifest["video_clipped"])
            self.assertAlmostEqual(clipped_manifest["video_duration_ratio"], 0.0121, places=4)
            self.assertFalse(clipped_manifest["all_frames_healthy"])
            self.assertTrue(any(v.startswith("video_clipped:") for v in clipped_manifest["violations"]))

            # 2. Intact recording (107.945s / 114.0s) passes cleanly
            with mock.patch.object(wave9, "_probe_video_duration", return_value=107.945), mock.patch.object(
                wave18.subprocess, "run", side_effect=_fake_ffmpeg_run
            ):
                intact_manifest = wave18.inspect_video_frame_by_frame(
                    fake_mp4,
                    frames_dir=root / "frames_intact",
                    crop_pillarbox=False,
                    session_duration_sec=114.0,
                )
            self.assertFalse(intact_manifest["video_clipped"])
            self.assertAlmostEqual(intact_manifest["video_duration_ratio"], 0.9469, places=4)
            self.assertTrue(intact_manifest["all_frames_healthy"])
            self.assertEqual(intact_manifest["violations"], [])

            # 3. End-to-end audit-dir + build_device_tool_receipt fail-closed propagation
            audit_clipped = root / "audit_clipped"
            slot = wave18.WAVE18_SLOTS[0]
            dev_dir = audit_clipped / slot.slot_id
            _populate_audit_device_dir(dev_dir, slot=slot)
            (dev_dir / "session_video.mp4").write_bytes(b"\x00\x00\x00\x18ftypmp42")
            (dev_dir / "session_detail.json").write_text(
                json.dumps({"id": "sess_clip_509", "duration": 509, "status": "passed"}),
                encoding="utf-8",
            )
            with mock.patch.object(wave9, "_probe_video_duration", return_value=6.17), mock.patch.object(
                wave18.subprocess, "run", side_effect=_fake_ffmpeg_run
            ):
                sum_clipped, _ = wave18.run_audit_dir_mode(audit_clipped, root / "out_clipped")
            self.assertEqual(sum_clipped["trust_state"], "fail_closed")
            self.assertEqual(sum_clipped["devices_passing"], 0)
            self.assertTrue(sum_clipped["devices"][0]["video_clipped"])
            self.assertAlmostEqual(sum_clipped["devices"][0]["video_duration_ratio"], 0.0121, places=4)

            receipt_clipped = wave18.build_device_tool_receipt(
                sum_clipped, device_action="visual_diff", audit_dir=audit_clipped
            )
            self.assertFalse(receipt_clipped["passed"])
            self.assertFalse(receipt_clipped["payload"]["visual_passed"])
            self.assertTrue(receipt_clipped["payload"]["video_clipped"])
            self.assertAlmostEqual(receipt_clipped["payload"]["video_duration_ratio"], 0.0121, places=4)
            self.assertTrue(any("video_clipped" in v for v in receipt_clipped["violations"]))

            # 4. End-to-end intact session passes visual_passed=True and video_clipped=False
            audit_intact = root / "audit_intact"
            dev_dir_ok = audit_intact / slot.slot_id
            _populate_audit_device_dir(dev_dir_ok, slot=slot)
            (dev_dir_ok / "session_video.mp4").write_bytes(b"\x00\x00\x00\x18ftypmp42")
            (dev_dir_ok / "session_detail.json").write_text(
                json.dumps({"id": "sess_intact_114", "duration": 114, "status": "passed"}),
                encoding="utf-8",
            )
            with mock.patch.object(wave9, "_probe_video_duration", return_value=107.945), mock.patch.object(
                wave18.subprocess, "run", side_effect=_fake_ffmpeg_run
            ):
                sum_intact, _ = wave18.run_audit_dir_mode(audit_intact, root / "out_intact")
            self.assertEqual(sum_intact["trust_state"], "local_audit_verified")
            self.assertEqual(sum_intact["devices_passing"], 1)
            self.assertFalse(sum_intact["devices"][0]["video_clipped"])
            receipt_intact = wave18.build_device_tool_receipt(
                sum_intact, device_action="visual_diff", audit_dir=audit_intact
            )
            self.assertTrue(receipt_intact["passed"])
            self.assertTrue(receipt_intact["payload"]["visual_passed"])
            self.assertFalse(receipt_intact["payload"]["video_clipped"])
            self.assertAlmostEqual(receipt_intact["payload"]["video_duration_ratio"], 0.9469, places=4)


if __name__ == "__main__":
    unittest.main()
