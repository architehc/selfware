#!/usr/bin/env python3
"""Stdlib-only unit tests for scripts/verify_experiment_and_style_readiness.py.

Verifies both live repository readiness (7/7 checks PASS) and fail-closed
detection of mutations across:
  1. Catalog consistency (Mirage-UI hash/size/device-group drift, duplicate IDs)
  2. Style-Pack LoRA invariants (missing pack, safety anchor, <= 8 MiB cap, Rule 3 status)
  3. Default-bundle cold-install budget (<= 250 MiB, overflow fail-closed)
  4. Zero ambient egress (Air-Gap lock, iOS PrivacyInfo.xcprivacy, AndroidManifest.xml)
  5. Lean 4 DH2 4-bit KV floor lock (q8_0/f16/f32/bf16 rejected fail-closed)
  6. RX-only RF hardware policy (missing RF head, transmit_capable=True in spec/catalog)
  7. Architecture spec completeness & CLI output modes (`--json`, `--out-json`, `--out-md`)

Compatible with Python 3.9+ in a bare `--without-pip` venv.
"""

from __future__ import annotations

import contextlib
import dataclasses
import io
import json
import pathlib
import plistlib
import sys
import tempfile
import unittest
from typing import List, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verified_model_catalog as catalog  # noqa: E402
import verify_experiment_and_style_readiness as readiness  # noqa: E402


def _run_cli(argv: List[str]) -> Tuple[int, str, str]:
    out = io.StringIO()
    err = io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        rc = readiness.main(argv)
    return rc, out.getvalue(), err.getvalue()


class TestLiveRepositoryReadinessAudit(unittest.TestCase):
    def test_live_worktree_passes_all_seven_readiness_checks(self) -> None:
        report = readiness.run_readiness_audit(
            repo_root=REPO_ROOT,
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertTrue(report.ok, f"Unexpected audit failure: {report.to_dict()}")
        self.assertEqual(report.passed_count, 7)
        self.assertEqual(report.failed_count, 0)
        self.assertEqual(report.ambient_egress_bytes, 0)

        by_id = {c.check_id: c for c in report.checks}
        self.assertEqual(
            list(by_id.keys()),
            [
                "catalog_consistency",
                "style_pack_lora_invariants",
                "default_bundle_budget",
                "zero_ambient_egress_invariant",
                "dh2_four_bit_kv_lock",
                "rf_rx_only_hardware_policy",
                "architecture_and_spec_readiness",
            ],
        )
        for chk in report.checks:
            self.assertTrue(chk.passed, f"Check {chk.check_id} failed: {chk.violations}")
            self.assertEqual(chk.violations, ())

        # Verify measured default-bundle details
        budget_details = by_id["default_bundle_budget"].details
        self.assertEqual(budget_details["core_bundle"]["core_bundle_mib"], 202.57)
        self.assertEqual(budget_details["full_bundle"]["total_mib"], 232.57)
        self.assertLessEqual(budget_details["full_bundle"]["total_mib"], 250.0)


class TestFailClosedNegativeMutations(unittest.TestCase):
    def setUp(self) -> None:
        self.llms = catalog.load_verified_catalog(
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.visions = catalog.load_verified_vision_models()
        self.loras = catalog.load_style_pack_lora_adapters()
        self.dsp_heads = catalog.load_hardware_dsp_heads()

    def test_catalog_consistency_detects_mirage_drift_missing_dg_and_duplicates(self) -> None:
        mirage = self.visions[0]
        # 1. Tampered Mirage SHA-256 + missing 2 GB Android device group
        bad_mirage = dataclasses.replace(
            mirage,
            sha256="f" * 64,
            compatible_device_groups=tuple(
                dg for dg in mirage.compatible_device_groups if dg != "dg5_android_floor_tablet"
            ),
        )
        res = readiness.audit_catalog_consistency(
            llms=self.llms,
            vision_models=(bad_mirage,),
            style_packs=self.loras,
            dsp_heads=self.dsp_heads,
            repo_root=REPO_ROOT,
        )
        self.assertFalse(res.passed)
        joined = " ".join(res.violations)
        self.assertIn("mirage_sha256_drift", joined)
        self.assertIn("mirage_missing_device_groups", joined)
        self.assertIn("mirage_missing_low_ram_device_group:dg5_android_floor_tablet", joined)

        # 2. Duplicate artifact ID caught
        dup_res = readiness.audit_catalog_consistency(
            llms=self.llms + (self.llms[0],),
            vision_models=self.visions,
            style_packs=self.loras,
            dsp_heads=self.dsp_heads,
            repo_root=REPO_ROOT,
        )
        self.assertFalse(dup_res.passed)
        self.assertTrue(any("duplicate_artifact_id:" in v for v in dup_res.violations))

    def test_style_pack_audit_detects_missing_adapter_and_missing_base_model(self) -> None:
        # Dropping one required Style-Pack LoRA MUST fail
        res_missing = readiness.audit_style_pack_lora_invariants(
            llms=self.llms,
            style_packs=self.loras[:-1],
        )
        self.assertFalse(res_missing.passed)
        self.assertTrue(
            any("missing_required_style_pack:lora-style-a11y-sunlight" in v for v in res_missing.violations)
        )

        # Missing base catalog LLM for LoRAs MUST fail
        llms_without_v5 = tuple(m for m in self.llms if m.model_id != "functiongemma-270m-v5.0-master")
        res_base = readiness.audit_style_pack_lora_invariants(
            llms=llms_without_v5,
            style_packs=self.loras,
        )
        self.assertFalse(res_base.passed)
        self.assertTrue(any("base_catalog_model_missing" in v for v in res_base.violations))

    def test_default_bundle_budget_audit_fails_on_overflow(self) -> None:
        res_over = readiness.audit_default_bundle_budget(
            llms=self.llms,
            vision_models=self.visions,
            budget_mib=250.0,
            include_optional_offline_stt=True,
            optional_stt_bytes=60 * 1024 * 1024,
        )
        self.assertFalse(res_over.passed)
        self.assertTrue(any("default_bundle_exceeds_budget" in v for v in res_over.violations))

        res_tight = readiness.audit_default_bundle_budget(
            llms=self.llms,
            vision_models=self.visions,
            budget_mib=195.0,
            include_optional_offline_stt=False,
        )
        self.assertFalse(res_tight.passed)

    def test_zero_ambient_egress_audit_detects_broken_ios_and_android_manifests(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_root = pathlib.Path(tmp)
            xc_path = (
                fake_root
                / "mobile"
                / "ios"
                / "SelfwareSubstrateApp"
                / "Resources"
                / "PrivacyInfo.xcprivacy"
            )
            xc_path.parent.mkdir(parents=True)
            xc_path.write_bytes(
                plistlib.dumps(
                    {
                        "NSPrivacyTracking": True,
                        "NSPrivacyTrackingDomains": ["tracker.example.com"],
                        "NSPrivacyCollectedDataTypes": ["UsageData"],
                    }
                )
            )

            am_path = (
                fake_root
                / "mobile"
                / "android"
                / "SelfwareSubstrate"
                / "app"
                / "src"
                / "main"
                / "AndroidManifest.xml"
            )
            am_path.parent.mkdir(parents=True)
            am_path.write_text(
                (
                    '<?xml version="1.0" encoding="utf-8"?>\n'
                    '<manifest xmlns:android="http://schemas.android.com/apk/res/android">\n'
                    '  <application android:allowBackup="true" android:usesCleartextTraffic="true" />\n'
                    "</manifest>\n"
                ),
                encoding="utf-8",
            )

            res = readiness.audit_zero_ambient_egress(
                llms=self.llms,
                vision_models=self.visions,
                style_packs=self.loras,
                dsp_heads=self.dsp_heads,
                repo_root=fake_root,
            )
            self.assertFalse(res.passed)
            joined = " ".join(res.violations)
            self.assertIn("ios_privacy_manifest:NSPrivacyTracking_not_false", joined)
            self.assertIn("android_manifest:AD_ID_tools_remove_missing", joined)
            self.assertIn("android_manifest:allowBackup_not_false", joined)
            self.assertIn("android_manifest:usesCleartextTraffic_not_false", joined)

    def test_rf_rx_only_audit_detects_missing_rf_head_and_tx_doc_declaration(self) -> None:
        # 1. Removing the RF RX-only head MUST fail
        non_rf_only = tuple(h for h in self.dsp_heads if h.sensor_modality != "rf_sdr_iq")
        res_no_rf = readiness.audit_rf_rx_only_hardware_policy(
            dsp_heads=non_rf_only,
            repo_root=REPO_ROOT,
        )
        self.assertFalse(res_no_rf.passed)
        self.assertIn("missing_rx_only_rf_dsp_head_entry", res_no_rf.violations)

        # 2. Spec doc declaring transmit_capable: true MUST fail
        with tempfile.TemporaryDirectory() as tmp:
            fake_root = pathlib.Path(tmp)
            bad_doc = fake_root / "docs" / "mobile" / "EXPERIMENT_AND_SIGNAL_LAB_SPEC.md"
            bad_doc.parent.mkdir(parents=True)
            bad_doc.write_text("rf_config: transmit_capable = true\n", encoding="utf-8")

            res_bad_doc = readiness.audit_rf_rx_only_hardware_policy(
                dsp_heads=self.dsp_heads,
                repo_root=fake_root,
            )
            self.assertFalse(res_bad_doc.passed)
            self.assertTrue(
                any("declares_transmit_capable_true" in v for v in res_bad_doc.violations)
            )

    def test_architecture_doc_audit_detects_missing_docs_and_missing_tokens(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            empty_root = pathlib.Path(tmp)
            res_empty = readiness.audit_architecture_and_spec_readiness(repo_root=empty_root)
            self.assertFalse(res_empty.passed)
            self.assertEqual(len(res_empty.violations), 2)

            # Incomplete OS entry-point doc missing required tokens
            docs_dir = empty_root / "docs" / "mobile"
            docs_dir.mkdir(parents=True)
            (docs_dir / "MIRAGE_UI_SEGMENTATION_DEFAULT_PACKAGE_SPEC.md").write_text(
                f"21,611,043 {catalog.MIRAGE_UI_UPSTREAM_SHA256}\n",
                encoding="utf-8",
            )
            (docs_dir / "OS_ENTRY_POINTS_AND_CALM_LAUNCH_ARCHITECTURE.md").write_text(
                "Incomplete draft\n",
                encoding="utf-8",
            )
            res_partial = readiness.audit_architecture_and_spec_readiness(repo_root=empty_root)
            self.assertFalse(res_partial.passed)
            self.assertTrue(
                any("os_entry_doc_missing_required_token:" in v for v in res_partial.violations)
            )


class TestReadinessAuditorCli(unittest.TestCase):
    def test_cli_json_markdown_file_exports_and_exit_codes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_json = pathlib.Path(tmp) / "audit.json"
            out_md = pathlib.Path(tmp) / "audit.md"

            # 1. Passing JSON + file export run -> rc == 0
            rc, out, err = _run_cli(
                [
                    "--repo-root",
                    str(REPO_ROOT),
                    "--json",
                    "--out-json",
                    str(out_json),
                    "--out-md",
                    str(out_md),
                ]
            )
            self.assertEqual(rc, 0, err)
            parsed = json.loads(out)
            self.assertTrue(parsed["ok"])
            self.assertEqual(parsed["passed_count"], 7)
            self.assertEqual(parsed["ambient_egress_bytes"], 0)
            self.assertTrue(out_json.is_file())
            self.assertTrue(out_md.is_file())
            self.assertIn("Readiness Audit: PASS", out_md.read_text(encoding="utf-8"))

            # 2. Tight budget failure -> rc == 1
            rc_fail, out_fail, _err_fail = _run_cli(
                [
                    "--repo-root",
                    str(REPO_ROOT),
                    "--budget-mib",
                    "190",
                    "--json",
                ]
            )
            self.assertEqual(rc_fail, 1)
            parsed_fail = json.loads(out_fail)
            self.assertFalse(parsed_fail["ok"])
            self.assertGreaterEqual(parsed_fail["failed_count"], 1)

            # 3. Invalid negative budget -> rc == 2
            rc_err, _out_err, err_text = _run_cli(
                [
                    "--repo-root",
                    str(REPO_ROOT),
                    "--budget-mib",
                    "-5",
                ]
            )
            self.assertEqual(rc_err, 2)
            self.assertIn("error:", err_text)


if __name__ == "__main__":
    unittest.main()
