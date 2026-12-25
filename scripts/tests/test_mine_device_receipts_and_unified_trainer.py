#!/usr/bin/env python3
"""Comprehensive bare-venv stdlib-only unit tests for:
  1. `scripts/mine_device_receipts_to_dpo.py` (Real-device counterexample & receipt-to-DPO miner)
  2. `scripts/train_functiongemma_unified_v7.py` (Unified v7 MLX SFT + DPO trainer & recipe verifier)
"""

from __future__ import annotations

import ast
import contextlib
import hashlib
import importlib.machinery
import io
import json
import math
from pathlib import Path
import struct
import sys
import tempfile
import types
import unittest
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_device_loop_training_dataset as v7b  # noqa: E402
import curate_unified_v7_dataset as curator  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
import mine_device_receipts_to_dpo as miner  # noqa: E402
import run_browserstack_wave18_hardened_control_plane as wave18  # noqa: E402
import train_functiongemma_unified_v7 as trainer  # noqa: E402


_LOCAL_SCRIPT_MODULES = {
    "build_device_loop_training_dataset",
    "curate_unified_v7_dataset",
    "dataset_reliability_gatekeeper",
    "gsq_rco_serving_contract",
    "run_browserstack_wave18_hardened_control_plane",
    "mine_device_receipts_to_dpo",
    "train_functiongemma_unified_v7",
}

_STDLIB_ALLOWLIST = set(getattr(sys, "stdlib_module_names", ())) | {
    "__future__",
    "argparse",
    "collections",
    "contextlib",
    "datetime",
    "hashlib",
    "importlib",
    "io",
    "json",
    "math",
    "os",
    "pathlib",
    "re",
    "subprocess",
    "sys",
    "tempfile",
    "time",
    "typing",
}


class TestBareVenvImportAndPython39Guards(unittest.TestCase):
    def test_01_top_level_imports_are_100_percent_stdlib_and_mlx_not_loaded(self) -> None:
        self.assertNotIn("mlx", sys.modules)
        self.assertNotIn("mlx_lm", sys.modules)
        for script_name in (
            "gsq_rco_serving_contract.py",
            "mine_device_receipts_to_dpo.py",
            "train_functiongemma_unified_v7.py",
        ):
            src = (SCRIPTS_DIR / script_name).read_text(encoding="utf-8")
            tree = ast.parse(src, filename=script_name)
            for node in tree.body:
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".")[0]
                        self.assertIn(
                            top,
                            _STDLIB_ALLOWLIST | _LOCAL_SCRIPT_MODULES,
                            f"Non-stdlib top-level import {top!r} in {script_name}",
                        )
                elif isinstance(node, ast.ImportFrom):
                    top = (node.module or "").split(".")[0]
                    self.assertIn(
                        top,
                        _STDLIB_ALLOWLIST | _LOCAL_SCRIPT_MODULES,
                        f"Non-stdlib top-level from-import {top!r} in {script_name}",
                    )

    def test_02_zero_fstring_backslashes_for_python39_to_311_compat(self) -> None:
        for script_name in (
            "mine_device_receipts_to_dpo.py",
            "train_functiongemma_unified_v7.py",
            "calibrate_device_gym_sim2real.py",
            "verify_device_endpoint_use_cases.py",
            "synth_workflows/endpoint_verifier.py",
        ):
            path = SCRIPTS_DIR / script_name
            src = path.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=script_name)
            for node in ast.walk(tree):
                if isinstance(node, ast.JoinedStr):
                    seg = ast.get_source_segment(src, node) or ""
                    for val in node.values:
                        if isinstance(val, ast.FormattedValue):
                            vseg = ast.get_source_segment(src, val.value) or ""
                            self.assertNotIn(
                                "\\",
                                vseg,
                                f"Backslash inside f-string expression in {script_name}: {seg[:80]}",
                            )


class TestMineDeviceReceiptsToDpo(unittest.TestCase):
    def test_01_live_repo_mobile_artifacts_dry_run_and_write_provenance(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dry = Path(tmp) / "dry_out"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = miner.main([
                    "--repo-root", str(REPO_ROOT),
                    "--out-dir", str(out_dry),
                    "--dry-run",
                    "--json",
                ])
            self.assertEqual(rc, 0)
            self.assertFalse(out_dry.exists(), "--dry-run must not write output directory")
            dry_manifest = json.loads(buf.getvalue())
            self.assertEqual(dry_manifest["schema_version"], miner.SCHEMA_VERSION)
            self.assertEqual(dry_manifest["trust_state"], "dry_run_validated_no_write")
            self.assertEqual(dry_manifest["secret_leaks_in_output"], 0)
            self.assertEqual(dry_manifest["schema_validation_errors"], 0)
            self.assertGreaterEqual(dry_manifest["total_mined_pairs"], 40)
            cats = dry_manifest["category_counts"]
            for expected_cat in (
                "OomOrJetsamPreflight",
                "GpuDriverQuirk",
                "PlatformRunnerIncompatibility",
                "OsTelemetryUnmeasured",
                "VideoClipped",
            ):
                self.assertGreaterEqual(cats.get(expected_cat, 0), 1, f"Missing live repo category {expected_cat}")

            # Now write mode to a fresh output directory and verify SHA-256 + Rust schema validity
            out_write = Path(tmp) / "written_out"
            res = miner.mine_all_device_receipts_to_dpo(
                out_dir=out_write,
                repo_root=REPO_ROOT,
                dry_run=False,
            )
            manifest = res["manifest"]
            self.assertEqual(manifest["trust_state"], "mined_receipt_provenance_verified")
            dpo_file = out_write / "mined_device_dpo.jsonl"
            manifest_file = out_write / "mining_manifest.json"
            self.assertTrue(dpo_file.is_file())
            self.assertTrue(manifest_file.is_file())
            actual_sha = hashlib.sha256(dpo_file.read_bytes()).hexdigest()
            self.assertEqual(actual_sha, manifest["output_files"]["mined_device_dpo_sha256"])

            rows = [json.loads(ln) for ln in dpo_file.read_text(encoding="utf-8").splitlines() if ln.strip()]
            self.assertEqual(len(rows), manifest["total_mined_pairs"])
            for row in rows:
                prov = row["source_provenance"]
                self.assertEqual(len(prov["source_sha256"]), 64)
                self.assertEqual(len(prov["record_sha256"]), 64)
                self.assertNotEqual(row["chosen"].strip(), row["rejected"].strip())
                chosen_clean = row["chosen"].replace("<end_of_turn>", "").strip()
                kind, calls, ref_code, errs = gk.parse_functiongemma_completion(chosen_clean)
                if kind == "refusal":
                    self.assertIn(ref_code, curator.CANONICAL_REFUSAL_CODES_SET)
                else:
                    self.assertEqual(kind, "call")
                    self.assertEqual(errs, [])
                    for tname, targs in calls:
                        self.assertEqual(v7b.validate_v7_tool_call_schema(tname, targs), [])

    def test_02_synthetic_wave7_and_wave18_mine_all_7_categories(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Synthetic Wave 7 rsi_counterexamples.jsonl
            w7_path = root / "rsi_counterexamples.jsonl"
            w7_rows = [
                {
                    "platform": "ios",
                    "device_key": "iPhone 16 Pro Max-18",
                    "anchor_app": "live_ui_sculptor",
                    "violation_kind": "low_status_bar_contrast",
                    "screenshot": "frame_01.png",
                    "parametric_template": {"failure_detail": "status bar contrast 1.85 < 3.0:1"},
                },
                {
                    "platform": "android",
                    "device_key": "Samsung Galaxy S26 Ultra-16.0",
                    "anchor_app": "checkout_sheet",
                    "violation_kind": "clipped_elements_detected",
                    "screenshot": "frame_02.png",
                    "parametric_template": {"failure_detail": "2 clipped interactive buttons"},
                },
                {
                    "platform": "android",
                    "device_key": "Google Pixel 10 Pro-16.0",
                    "anchor_app": "airgap_guard",
                    "violation_kind": "missing_zero_egress_proof",
                    "screenshot": "frame_03.png",
                    "parametric_template": {"failure_detail": "TrafficStats.UNSUPPORTED returned -1"},
                },
            ]
            w7_path.write_text("\n".join(json.dumps(r) for r in w7_rows) + "\n", encoding="utf-8")

            # Synthetic Wave 18 DeviceToolReceipt built via real wave18.build_device_tool_receipt
            w18_dir = root / "wave18_bundle"
            w18_dir.mkdir()
            clip_summary = {
                "timestamp_utc": "2026-12-20T00:00:00Z",
                "mode": "audit",
                "verification_plane": "local_fixture_dry_run",
                "trust_state": "fail_closed",
                "builds": [{"platform": "ios", "build_id": "run_wave18_clip_test"}],
                "devices": [
                    {
                        "platform": "ios",
                        "device_key": "iPhone 16e-18.3",
                        "session_id": "sess_clip_617_509",
                        "passed": False,
                        "visual_passed": False,
                        "video_clipped": True,
                        "video_duration_ratio": 0.0121,
                        "violations": ["video_clipped:duration=6.17s/session=509.0s(ratio=0.0121<0.50)"],
                        "video_inspection": {
                            "video_clipped": True,
                            "duration_sec": 6.17,
                            "session_duration_sec": 509.0,
                            "video_duration_ratio": 0.0121,
                        },
                    }
                ],
            }
            receipt_obj = wave18.build_device_tool_receipt(clip_summary)
            (w18_dir / "parsed_receipt.json").write_text(json.dumps(receipt_obj), encoding="utf-8")

            # Synthetic Wave 18 summary.json with ppq.apple.com capability fallback + visual + DOM + unmeasured egress
            w18_summary = {
                "builds": [
                    {
                        "platform": "ios",
                        "build_id": "build_ios_ppq",
                        "devices": ["iPhone 16 Pro Max-18.3"],
                        "capability_fallbacks": [
                            "dropped_networkProfile_for_ios18_ppq.apple.com_provisioning_verify"
                        ],
                    }
                ],
                "devices": [
                    {
                        "platform": "ios",
                        "device_key": "iPad Air 13 2025-18.3",
                        "device_group": "dg4_ios_pro_tablet_m5",
                        "build_id": "build_ios_ppq",
                        "session_id": "sess_ipad_01",
                        "session_status": "failed",
                        "ambient_egress_bytes": None,
                        "violations": [
                            "blank_milestone_frame:frame_04.png",
                            "missing_or_false_assertion:dom_tree_empty",
                        ],
                    }
                ],
            }
            (w18_dir / "summary.json").write_text(json.dumps(w18_summary), encoding="utf-8")

            # Combine with real benchmarks/mobile/ dirs so all 7 categories appear together
            out_dir = root / "mined_out"
            res = miner.mine_all_device_receipts_to_dpo(
                out_dir=out_dir,
                repo_root=REPO_ROOT,
                wave7_counterexamples=[w7_path],
                wave18_paths=[w18_dir],
                dry_run=False,
            )
            cats = res["manifest"]["category_counts"]
            for cat in miner.FAILURE_CATEGORIES:
                self.assertGreaterEqual(cats.get(cat, 0), 1, f"Category {cat} was not mined: {cats}")

    def test_03_gate7_secret_scrubbing_and_graceful_absent_optional_inputs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            raw_secrets = [
                "sk-1234567890abcdefghijklmnop",
                "ghp_1234567890abcdefghijklmnopqrstuvwxyz",
                "github_pat_1234567890abcdef",
                "AKIAIOSFODNN7EXAMPLE",
                "swpq1qabcdefghijklmnopqrstuvwxyz0123456789",
                "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abc",
                "mySuperSecretBsKey999",
                "myBsUserSecret777",
                "MIIEpAIBAAKCAQEA12345",
                "leaked.engineer@example.com",
            ]
            w7_path = root / "leaky_wave7.jsonl"
            leaky_detail = (
                f"key={raw_secrets[0]} gh={raw_secrets[1]} pat={raw_secrets[2]} "
                f"aws={raw_secrets[3]} pq={raw_secrets[4]} Bearer {raw_secrets[5]} "
                f"BROWSERSTACK_ACCESS_KEY={raw_secrets[6]} BROWSERSTACK_USERNAME={raw_secrets[7]} "
                f"-----BEGIN RSA PRIVATE KEY-----\n{raw_secrets[8]}\n-----END RSA PRIVATE KEY----- "
                f"contact {raw_secrets[9]}"
            )
            w7_path.write_text(
                json.dumps({
                    "platform": "ios",
                    "device_key": f"iPhone 16 Pro Max-18 ({raw_secrets[9]})",
                    "anchor_app": "secret_leak_test",
                    "violation_kind": "low_status_bar_contrast",
                    "parametric_template": {"failure_detail": leaky_detail},
                })
                + "\n",
                encoding="utf-8",
            )

            out_dir = root / "scrubbed_out"
            absent_w7 = root / "does_not_exist_wave7.jsonl"
            absent_w18 = root / "does_not_exist_wave18_dir"
            absent_dir = root / "does_not_exist_benchmarks"
            res = miner.mine_all_device_receipts_to_dpo(
                out_dir=out_dir,
                repo_root=root,
                wave7_counterexamples=[w7_path, absent_w7],
                wave18_paths=[absent_w18],
                layered_results_dir=absent_dir / "layered",
                model_benchmarks_dir=absent_dir / "model",
                capability_maps_dir=absent_dir / "caps",
                turnaround_model_path=absent_dir / "turnaround.json",
                dry_run=False,
            )
            manifest = res["manifest"]
            self.assertEqual(manifest["total_mined_pairs"], 1)
            self.assertGreaterEqual(manifest["secrets_scrubbed"], 5)
            self.assertEqual(manifest["secret_leaks_in_output"], 0)
            # All 6 absent optional inputs were gracefully recorded without crashing
            self.assertEqual(len(manifest["skipped_absent_inputs"]), 6)

            dpo_text = (out_dir / "mined_device_dpo.jsonl").read_text(encoding="utf-8")
            manifest_text = (out_dir / "mining_manifest.json").read_text(encoding="utf-8")
            for secret in raw_secrets:
                self.assertNotIn(secret, dpo_text, f"Secret leaked into mined_device_dpo.jsonl: {secret}")
                self.assertNotIn(secret, manifest_text, f"Secret leaked into mining_manifest.json: {secret}")
            # Must also pass the unified trainer's secret detector cleanly
            self.assertEqual(trainer._detect_secrets(dpo_text), [])

    def test_04_honest_plane_derivation_never_mislabeled_dry_run_on_real_devices(self) -> None:
        # `_build_mined_pair` must require explicit `provenance` (no silent local_fixture_dry_run fallback)
        with self.assertRaises(TypeError):
            miner._build_mined_pair(  # type: ignore[call-arg]
                category="VisualDrift",
                margin_kind="missing_provenance_test",
                device="iPhone 16 Pro",
                platform="ios",
                device_group="dg3_ios_flagship_sme2",
                user_prompt="Check contrast defect.",
                chosen_body=v7b.format_refusal("layout_lock", "Contrast < 3.0:1."),
                rejected_body=v7b.format_fg_call("cargo_fmt", {"check": True}),
                source_kind="wave7_rsi_counterexamples",
                source_path="fake.jsonl",
                source_sha256="0" * 64,
                record_sha256="1" * 64,
                scrub_counter=[0],
            )

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Live repo mining: on-disk BrowserStack, Seeker ADB, and emulator/simulator benchmarks
            # are audited locally (`local_audit_unverified`), NEVER mislabeled `local_fixture_dry_run`
            # and NEVER falsely promoted to `live_real_device_verified` without live receipt trust_state.
            res = miner.mine_all_device_receipts_to_dpo(
                out_dir=root / "repo_mined",
                repo_root=REPO_ROOT,
                dry_run=True,
            )
            prov_counts = res["manifest"]["provenance_counts"]
            plane_counts = res["manifest"]["plane_counts"]
            self.assertGreater(prov_counts.get(miner.PROVENANCE_LOCAL_AUDIT_UNVERIFIED, 0), 0)
            self.assertEqual(prov_counts.get(miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN, 0), 0)
            self.assertEqual(plane_counts.get(miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN, 0), 0)

            for pair in res["pairs"]:
                prov = pair["provenance"]
                self.assertIn(prov, miner.CANONICAL_PROVENANCES_SET)
                self.assertNotEqual(prov, miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN)
                self.assertIn(f"plane={prov}|", pair["prompt"])

            # Wave 18 live BrowserStack verified receipt vs explicit dry-run fixture receipt + Wave 7 mix
            w18_live = root / "w18_live_receipt.json"
            w18_live.write_text(
                json.dumps({
                    "schema_version": wave18.RECEIPT_SCHEMA_VERSION,
                    "tool_name": "browserstack_run",
                    "platform": "ios",
                    "device_id": "iPhone 16 Pro Max-18.3",
                    "run_id": "bs_build_live_001",
                    "session_id": "bs_sess_live_001",
                    "verification_plane": "browserstack_cloud",
                    "trust_state": "live_real_device_verified",
                    "dry_run": False,
                    "violations": ["video_clipped:duration=6.17s/session=509.0s"],
                }),
                encoding="utf-8",
            )
            w18_dry = root / "w18_dry_receipt.json"
            w18_dry.write_text(
                json.dumps({
                    "schema_version": wave18.RECEIPT_SCHEMA_VERSION,
                    "tool_name": "browserstack_run",
                    "platform": "ios",
                    "device_id": "iPhone 16e-18.3",
                    "run_id": "dry_run_001",
                    "session_id": "dry_sess_001",
                    "dry_run": True,
                    "verification_plane": "local_fixture_dry_run",
                    "violations": ["low_status_bar_contrast:1.9"],
                }),
                encoding="utf-8",
            )
            w7_mix = root / "w7_mix.jsonl"
            w7_mix.write_text(
                "\n".join([
                    json.dumps({
                        "platform": "android",
                        "device_key": "Samsung Galaxy S26 Ultra-16.0",
                        "anchor_app": "checkout",
                        "violation_kind": "low_status_bar_contrast",
                        "verification_plane": "browserstack_cloud",
                        "trust_state": "live_real_device_verified",
                        "build_id": "w7_bs_build_1",
                        "session_id": "w7_bs_sess_1",
                    }),
                    json.dumps({
                        "platform": "android",
                        "device_key": "Local Fixture Device",
                        "anchor_app": "checkout",
                        "violation_kind": "clipped_elements_detected",
                        "dry_run": True,
                    }),
                ])
                + "\n",
                encoding="utf-8",
            )
            live_pairs = miner.mine_wave18_bundle(w18_live, scrub_counter=[0])
            dry_pairs = miner.mine_wave18_bundle(w18_dry, scrub_counter=[0])
            w7_pairs = miner.mine_wave7_counterexamples(w7_mix, scrub_counter=[0])
            self.assertEqual(len(live_pairs), 1)
            self.assertEqual(live_pairs[0]["provenance"], miner.PROVENANCE_LIVE_REAL_DEVICE_VERIFIED)
            self.assertEqual(live_pairs[0]["verification_plane"], "browserstack_cloud")
            self.assertIn("plane=live_real_device_verified|", live_pairs[0]["prompt"])
            self.assertEqual(len(dry_pairs), 1)
            self.assertEqual(dry_pairs[0]["provenance"], miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN)
            self.assertEqual(dry_pairs[0]["verification_plane"], miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN)
            self.assertIn("plane=local_fixture_dry_run|", dry_pairs[0]["prompt"])
            self.assertEqual(len(w7_pairs), 2)
            self.assertEqual(w7_pairs[0]["provenance"], miner.PROVENANCE_LIVE_REAL_DEVICE_VERIFIED)
            self.assertEqual(w7_pairs[0]["verification_plane"], "browserstack_cloud")
            self.assertEqual(w7_pairs[1]["provenance"], miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN)
            self.assertEqual(w7_pairs[1]["verification_plane"], miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN)

            # Negative gating checks for derive_receipt_provenance: missing run_id/session_id, bad trust_state, or dry_run
            base_live = {
                "verification_plane": "browserstack_cloud",
                "trust_state": "live_real_device_verified",
                "run_id": "bs_run_1",
                "session_id": "bs_sess_1",
                "dry_run": False,
            }
            self.assertEqual(miner.derive_receipt_provenance(base_live), miner.PROVENANCE_LIVE_REAL_DEVICE_VERIFIED)
            for downgrade_audit in (
                {"run_id": ""},
                {"session_id": ""},
                {"session_id": "local_session"},
                {"trust_state": "live_partial_or_failed"},
                {"verification_plane": "local_audit"},
            ):
                self.assertEqual(
                    miner.derive_receipt_provenance({**base_live, **downgrade_audit}),
                    miner.PROVENANCE_LOCAL_AUDIT_UNVERIFIED,
                )
            self.assertEqual(
                miner.derive_receipt_provenance({**base_live, "dry_run": True}),
                miner.PROVENANCE_LOCAL_FIXTURE_DRY_RUN,
            )


class TestTrainFunctionGemmaUnifiedV7(unittest.TestCase):
    @staticmethod
    def _write_synthetic_unified_dataset(
        data_dir: Path,
        *,
        anchor_flags: tuple[bool, ...] = (True, True, True, True, False),
        extra_sft_tokens: int = 0,
        dpo_identical: bool = False,
        inject_secret: bool = False,
        overlap_valid_prompt: bool = False,
    ) -> None:
        data_dir.mkdir(parents=True, exist_ok=True)
        train_rows = []
        for idx, is_anc in enumerate(anchor_flags):
            is_cl = idx == 0
            cl_prefix = (
                "<start_function_response>response:device_screen_capture{ok:true}<end_function_response>\n"
                if is_cl
                else ""
            )
            pad = (" paddingtoken" * extra_sft_tokens) if (idx == 0 and extra_sft_tokens > 0) else ""
            secret_txt = " sk-9999999999abcdefghijklmnop" if (idx == 0 and inject_secret) else ""
            prompt = (
                f"<bos><start_of_turn>user\n[dev=dg8_android_adreno840_guard|plat=android|"
                f"plane=local_fixture_dry_run|scope=ui_frontend] {cl_prefix}"
                f"Synthetic task #{idx}{secret_txt}{pad}<end_of_turn>\n<start_of_turn>model\n"
            )
            comp = v7b.format_fg_call("cargo_fmt", {"check": True}) + "<end_of_turn>\n"
            train_rows.append({
                "prompt": prompt,
                "completion": comp,
                "corpus_track": "v7_coding_device",
                "is_anchor": is_anc,
                "user_text": f"Synthetic task #{idx}",
            })
        valid_prompt = (
            train_rows[0]["prompt"]
            if overlap_valid_prompt
            else (
                "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2|plat=ios|"
                "plane=local_fixture_dry_run|scope=ui_frontend] Validation task #0<end_of_turn>\n<start_of_turn>model\n"
            )
        )
        valid_rows = [{
            "prompt": valid_prompt,
            "completion": v7b.format_fg_call("cargo_check", {"all_targets": True}) + "<end_of_turn>\n",
            "corpus_track": "v7_coding_device",
            "is_anchor": True,
            "user_text": "Validation task #0",
        }]
        chosen = v7b.format_fg_call(
            "browserstack_run",
            {"browserstack_opt_in": False, "dry_run": True, "platform": "android"},
        ) + "<end_of_turn>\n"
        rejected = (
            chosen
            if dpo_identical
            else v7b.format_fg_call(
                "browserstack_run",
                {"browserstack_opt_in": True, "dry_run": False, "platform": "android"},
            ) + "<end_of_turn>\n"
        )
        dpo_rows = [{
            "prompt": (
                "<bos><start_of_turn>user\n[dev=dg8_android_adreno840_guard|plat=android|"
                "plane=browserstack_cloud|scope=ui_frontend] Routine check without opt-in.<end_of_turn>\n<start_of_turn>model\n"
            ),
            "chosen": chosen,
            "rejected": rejected,
            "corpus_track": "v7_coding_device",
        }]
        (data_dir / "train_unified_mlx.jsonl").write_text(
            "".join(json.dumps(r) + "\n" for r in train_rows), encoding="utf-8"
        )
        (data_dir / "valid_unified_mlx.jsonl").write_text(
            "".join(json.dumps(r) + "\n" for r in valid_rows), encoding="utf-8"
        )
        (data_dir / "dpo_unified.jsonl").write_text(
            "".join(json.dumps(r) + "\n" for r in dpo_rows), encoding="utf-8"
        )

    def test_01_dpo_math_pure_python_reference_exact_and_stable(self) -> None:
        # Zero margin -> exact ln(2)
        zero = trainer.compute_dpo_pair_loss(-10.0, -10.0, -12.0, -12.0, beta=0.1)
        self.assertAlmostEqual(zero["reward_margin"], 0.0, places=12)
        self.assertAlmostEqual(zero["loss"], math.log(2.0), places=12)
        self.assertEqual(zero["implicit_accuracy"], 0.0)

        # Positive margin: chosen boosted relative to reference -> loss < ln(2), accuracy = 1.0
        pos = trainer.compute_dpo_pair_loss(-5.0, -15.0, -10.0, -10.0, beta=0.2)
        expected_margin = 0.2 * ((-5.0 - (-15.0)) - (-10.0 - (-10.0)))  # 2.0
        expected_loss = math.log1p(math.exp(-expected_margin))
        self.assertAlmostEqual(pos["reward_margin"], expected_margin, places=12)
        self.assertAlmostEqual(pos["loss"], expected_loss, places=12)
        self.assertLess(pos["loss"], math.log(2.0))
        self.assertEqual(pos["implicit_accuracy"], 1.0)

        # Negative margin: rejected favored -> loss > ln(2), accuracy = 0.0
        neg = trainer.compute_dpo_pair_loss(-20.0, -5.0, -10.0, -10.0, beta=0.2)
        self.assertLess(neg["reward_margin"], 0.0)
        self.assertGreater(neg["loss"], math.log(2.0))
        self.assertEqual(neg["implicit_accuracy"], 0.0)

        # Numerical stability at extreme margins +/- 1000
        self.assertAlmostEqual(trainer.log_sigmoid(1000.0), 0.0, places=12)
        self.assertAlmostEqual(trainer.log_sigmoid(-1000.0), -1000.0, places=12)
        extreme = trainer.compute_dpo_pair_loss(-10000.0, 0.0, 0.0, 0.0, beta=0.1)
        self.assertTrue(math.isfinite(extreme["loss"]))
        self.assertAlmostEqual(extreme["loss"], 1000.0, places=6)

        # Batch aggregation exactness
        batch = trainer.compute_dpo_batch_loss(
            [
                {"logp_chosen": -5.0, "logp_rejected": -15.0, "ref_logp_chosen": -10.0, "ref_logp_rejected": -10.0},
                {"logp_chosen": -20.0, "logp_rejected": -5.0, "ref_logp_chosen": -10.0, "ref_logp_rejected": -10.0},
            ],
            beta=0.2,
        )
        self.assertEqual(batch["count"], 2)
        self.assertAlmostEqual(batch["mean_loss"], 0.5 * (pos["loss"] + neg["loss"]), places=12)
        self.assertAlmostEqual(batch["implicit_accuracy"], 0.5, places=12)

        # Invalid beta / empty batch fail closed
        with self.assertRaises(ValueError):
            trainer.compute_dpo_pair_loss(-1.0, -2.0, -1.0, -2.0, beta=0.0)
        with self.assertRaises(ValueError):
            trainer.compute_dpo_pair_loss(-1.0, -2.0, -1.0, -2.0, beta=-0.1)
        with self.assertRaises(ValueError):
            trainer.compute_dpo_batch_loss([], beta=0.1)

    def test_02_verify_dry_run_plan_only_and_mined_extra_dpo_integration(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "v7_unified"
            self._write_synthetic_unified_dataset(data_dir)

            # Produce real mined DPO JSONL via mine_device_receipts_to_dpo and feed into trainer
            mined_dir = root / "mined_dpo"
            mined_res = miner.mine_all_device_receipts_to_dpo(
                out_dir=mined_dir, repo_root=REPO_ROOT, dry_run=False
            )
            mined_jsonl = mined_dir / "mined_device_dpo.jsonl"

            # --dry-run must validate cleanly without writing output_dir
            dry_out = root / "dry_run_out"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = trainer.main([
                    "--data-dir", str(data_dir),
                    "--output-dir", str(dry_out),
                    "--extra-dpo-jsonl", str(mined_jsonl),
                    "--verify-dataset",
                    "--dry-run",
                    "--json",
                ])
            self.assertEqual(rc, 0)
            self.assertFalse(dry_out.exists(), "--dry-run must not write output_dir")
            recipe = json.loads(buf.getvalue())
            self.assertEqual(recipe["schema_version"], trainer.SCHEMA_VERSION)
            self.assertEqual(recipe["trust_state"], "plan_only_verified")
            self.assertEqual(recipe["egress_bytes"], 0)
            self.assertFalse(recipe["artifact_lifecycle"]["is_trained_production_model"])
            self.assertEqual(recipe["artifact_lifecycle"]["promotion_state"], "untrained_recipe_only")
            self.assertFalse(recipe["artifact_lifecycle"]["physical_device_verified"])
            self.assertEqual(recipe["training_sbom"]["seed"], 20261220)
            self.assertEqual(recipe["stage2_dpo"]["dpo_dropout"], 0.0)
            self.assertTrue(recipe["stage2_dpo"]["ref_eval_mode"])
            self.assertEqual(recipe["stage2_dpo"]["deterministic_seed"], 20261220)
            ver = recipe["dataset_verification"]
            self.assertTrue(ver["ok"])
            self.assertEqual(ver["counts"]["dpo_extra"], mined_res["manifest"]["total_mined_pairs"])
            self.assertEqual(ver["counts"]["dpo_total"], 1 + mined_res["manifest"]["total_mined_pairs"])
            self.assertGreaterEqual(ver["anchor_floor_audit"]["global_anchor_ratio"], 0.60)
            self.assertGreater(ver["closed_loop_audit"]["closed_loop_sft_ratio"], 0.0)
            self.assertTrue(ver["token_audit"]["within_bounds"])
            self.assertTrue(ver["dpo_hygiene_audit"]["passed"])
            # Deterministic export_gemma3_gguf.py + RotatedQ4_0 (DH2) recipe checks
            self.assertTrue(recipe["export_gguf"]["script"].endswith("scripts/export_gemma3_gguf.py"))
            self.assertEqual(recipe["rotated_q4_0_verification"]["kv_precision"], "RotatedQ4_0")
            self.assertEqual(recipe["rotated_q4_0_verification"]["llamacpp_kv_flags"], ["-ctk", "q4_0", "-ctv", "q4_0"])
            self.assertIn("f16", recipe["rotated_q4_0_verification"]["forbidden_mobile_kv"])
            served = recipe["serving_contract"]
            self.assertEqual(served["scope"], "every_device_every_runtime")
            self.assertEqual(served["training"]["method"], "qlora_4bit")
            self.assertEqual(served["training"]["base_weight_bits"], 4)
            self.assertTrue(served["training"]["base_frozen"])
            self.assertEqual(served["weights"]["format"], "gsq_rco")
            self.assertEqual(served["weights"]["max_bits"], 4)
            self.assertEqual(served["weights"]["residency"], "one_mmap_weight_section")
            self.assertEqual(served["weights"]["copies_per_device"], 1)
            self.assertTrue(served["weights"]["share_across_instances"])
            self.assertEqual(served["weights"]["layer_qtype"], "mxfp4")
            self.assertEqual(served["weights"]["embed_qtype"], "q4_0")
            self.assertIn("q8_0", served["weights"]["forbidden_qtypes"])
            self.assertEqual(served["kv_cache"]["default_precision"], "gsq_q4_0")
            self.assertEqual(served["kv_cache"]["native_bits_min"], 3)
            self.assertEqual(served["kv_cache"]["native_bits_max"], 4)
            self.assertEqual(served["kv_cache"]["max_context_tokens"], 32768)
            self.assertTrue(served["kv_cache"]["per_instance"])
            self.assertEqual(recipe["export_gguf"]["device_default_quant"], "gsq_rco_mxfp4")
            self.assertEqual(recipe["export_gguf"]["fuse_role"], "intermediate_not_device_default")
            self.assertTrue(recipe["export_gguf"]["served_gguf"].endswith("AWQ-RCO-GSQ-4BIT.gguf"))
            trainer_serving = __import__("gsq_rco_serving_contract")
            trainer_serving.assert_serving_contract(served)
            # Tamper-evident recipe_sha256 check
            rec_sha = recipe["recipe_sha256"]
            copy_no_sha = {k: v for k, v in recipe.items() if k != "recipe_sha256"}
            self.assertEqual(rec_sha, trainer._canonical_json_sha256(copy_no_sha))

            # --plan-only writes unified_v7_training_recipe.json
            plan_out = root / "plan_out"
            buf2 = io.StringIO()
            with contextlib.redirect_stdout(buf2):
                rc2 = trainer.main([
                    "--data-dir", str(data_dir),
                    "--output-dir", str(plan_out),
                    "--extra-dpo-jsonl", str(mined_jsonl),
                    "--plan-only",
                ])
            self.assertEqual(rc2, 0)
            self.assertTrue((plan_out / "unified_v7_training_recipe.json").is_file())

    def test_03_fail_closed_negative_dataset_verification_cases(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            # Case A: Anchor floor violated (< 60%)
            d_anchor = root / "bad_anchor"
            self._write_synthetic_unified_dataset(d_anchor, anchor_flags=(False, False, False, False, True))
            v_anchor = trainer.verify_unified_v7_dataset(d_anchor)
            self.assertFalse(v_anchor["ok"])
            self.assertTrue(any("global_anchor_ratio" in v for v in v_anchor["violations"]))

            # Case B: Token ceiling exceeded (> 4096)
            d_tok = root / "bad_tok"
            self._write_synthetic_unified_dataset(d_tok, extra_sft_tokens=2500)
            v_tok = trainer.verify_unified_v7_dataset(d_tok)
            self.assertFalse(v_tok["ok"])
            self.assertTrue(any("sft_over_max_seq_length" in v for v in v_tok["violations"]))

            # Case C: Identical chosen == rejected in DPO
            d_dpo = root / "bad_dpo"
            self._write_synthetic_unified_dataset(d_dpo, dpo_identical=True)
            v_dpo = trainer.verify_unified_v7_dataset(d_dpo)
            self.assertFalse(v_dpo["ok"])
            self.assertTrue(any("dpo_identical_chosen_rejected" in v for v in v_dpo["violations"]))

            # Case D: Raw secret leak in SFT prompt
            d_sec = root / "bad_sec"
            self._write_synthetic_unified_dataset(d_sec, inject_secret=True)
            v_sec = trainer.verify_unified_v7_dataset(d_sec)
            self.assertFalse(v_sec["ok"])
            self.assertTrue(any("sft_secret_leaks" in v for v in v_sec["violations"]))

            # Case E: Train/Valid prompt overlap
            d_ov = root / "bad_overlap"
            self._write_synthetic_unified_dataset(d_ov, overlap_valid_prompt=True)
            v_ov = trainer.verify_unified_v7_dataset(d_ov)
            self.assertFalse(v_ov["ok"])
            self.assertTrue(any("train_valid_prompt_overlap" in v for v in v_ov["violations"]))

            # Case F: Missing files -> CLI exits 1
            d_missing = root / "missing_dir"
            d_missing.mkdir()
            err_buf = io.StringIO()
            with contextlib.redirect_stderr(err_buf):
                rc = trainer.main(["--data-dir", str(d_missing), "--verify-dataset"])
            self.assertEqual(rc, 1)

            # Case G: Spoofed estimated_prompt_tokens=1 on an over-long prompt MUST NOT bypass max_seq_length
            d_spoof = root / "spoof_tok_dir"
            self._write_synthetic_unified_dataset(d_spoof)
            tr_file = d_spoof / "train_unified_mlx.jsonl"
            rows_spoof = [json.loads(ln) for ln in tr_file.read_text(encoding="utf-8").splitlines() if ln.strip()]
            huge_prompt = "<bos><start_of_turn>user\n" + ("overflow_token " * 3000) + "<end_of_turn>\n<start_of_turn>model\n"
            rows_spoof[0]["prompt"] = huge_prompt
            rows_spoof[0]["estimated_prompt_tokens"] = 1
            rows_spoof[0]["estimated_completion_tokens"] = 1
            tr_file.write_text("\n".join(json.dumps(r) for r in rows_spoof) + "\n", encoding="utf-8")
            ver_spoof = trainer.verify_unified_v7_dataset(d_spoof)
            self.assertFalse(ver_spoof["ok"], ver_spoof)
            self.assertGreater(ver_spoof["token_audit"]["sft_over_seq_cap"], 0)
            self.assertGreater(ver_spoof["token_audit"]["max_sft_total_tokens"], trainer.MAX_SEQ_LENGTH)

    def test_04_live_train_without_mlx_fails_honestly_with_exit_2(self) -> None:
        if trainer.importlib.util.find_spec("mlx") is not None:
            self.skipTest("MLX is installed in this environment")
        with tempfile.TemporaryDirectory() as tmp:
            data_dir = Path(tmp) / "v7_unified"
            self._write_synthetic_unified_dataset(data_dir)
            err_buf = io.StringIO()
            with contextlib.redirect_stderr(err_buf):
                rc = trainer.main([
                    "--data-dir", str(data_dir),
                    "--output-dir", str(Path(tmp) / "out"),
                    "--train",
                ])
            self.assertEqual(rc, 2)
            self.assertIn("mlx", err_buf.getvalue().lower())

    def test_05_on_disk_v7_unified_corpus_passes_verification_if_present(self) -> None:
        on_disk = REPO_ROOT / "data" / "v7_unified"
        if not (on_disk / "train_unified_mlx.jsonl").is_file():
            self.skipTest("Local data/v7_unified/ corpus not materialized on disk")
        ver = trainer.verify_unified_v7_dataset(on_disk)
        self.assertTrue(ver["ok"], f"On-disk data/v7_unified failed verification: {ver['violations']}")
        self.assertGreaterEqual(ver["anchor_floor_audit"]["global_anchor_ratio"], 0.60)
        self.assertEqual(ver["anchor_floor_audit"]["non_bool_is_anchor_errors"], 0)
        self.assertEqual(ver["split_hygiene"]["train_valid_prompt_overlap"], 0)
        self.assertEqual(ver["split_hygiene"]["shared_user_text_multiturn_count"], 0)
        self.assertLessEqual(ver["token_audit"]["max_sft_total_tokens"], trainer.MAX_SEQ_LENGTH)
        self.assertGreater(ver["closed_loop_audit"]["closed_loop_sft_ratio"], 0.0)

    @staticmethod
    def _write_packed_4bit_safetensors(
        path: Path,
        layer_prefixes: Sequence[str] = ("model.layers.0.self_attn.q_proj",),
        *,
        include_biases: bool = True,
        group_size: int = 64,
    ) -> None:
        header: dict[str, object] = {}
        chunks: list[bytes] = []
        offset = 0
        words = max(1, group_size // 8)
        for prefix in sorted(layer_prefixes):
            w_raw = b"\x00" * (words * 4)
            header[f"{prefix}.weight"] = {
                "dtype": "U32",
                "shape": [1, words],
                "data_offsets": [offset, offset + len(w_raw)],
            }
            chunks.append(w_raw)
            offset += len(w_raw)

            s_raw = b"\x00" * 2
            header[f"{prefix}.scales"] = {
                "dtype": "F16",
                "shape": [1, 1],
                "data_offsets": [offset, offset + len(s_raw)],
            }
            chunks.append(s_raw)
            offset += len(s_raw)

            if include_biases:
                b_raw = b"\x00" * 2
                header[f"{prefix}.biases"] = {
                    "dtype": "F16",
                    "shape": [1, 1],
                    "data_offsets": [offset, offset + len(b_raw)],
                }
                chunks.append(b_raw)
                offset += len(b_raw)
        hdr_bytes = json.dumps(header, sort_keys=True, separators=(",", ":")).encode("utf-8")
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("wb") as fh:
            fh.write(len(hdr_bytes).to_bytes(8, byteorder="little", signed=False))
            fh.write(hdr_bytes)
            for ch in chunks:
                fh.write(ch)

    @staticmethod
    def _write_real_safetensors(path: Path, tensors: dict[str, list[float]]) -> None:
        header: dict[str, object] = {}
        chunks: list[bytes] = []
        offset = 0
        for key in sorted(tensors):
            vals = tensors[key]
            raw = struct.pack(f"<{len(vals)}f", *[float(v) for v in vals])
            header[key] = {
                "dtype": "F32",
                "shape": [len(vals)],
                "data_offsets": [offset, offset + len(raw)],
            }
            chunks.append(raw)
            offset += len(raw)
        hdr_bytes = json.dumps(header, sort_keys=True, separators=(",", ":")).encode("utf-8")
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("wb") as fh:
            fh.write(len(hdr_bytes).to_bytes(8, byteorder="little", signed=False))
            fh.write(hdr_bytes)
            for ch in chunks:
                fh.write(ch)

    @classmethod
    def _build_fake_mlx_modules(
        cls,
        *,
        leave_base_weight_trainable: bool = False,
        fail_load_on_missing_config: bool = True,
    ) -> tuple[dict[str, types.ModuleType], dict[str, object]]:
        """Create bare-stdlib stub `mlx` and `mlx_lm` modules exercising the real Stage-2 DPO path."""
        tracker: dict[str, object] = {
            "observed_input_lens": [],
            "optimizer_update_calls": 0,
            "updated_param_keys": set(),
            "saved_safetensors_keys": [],
            "load_calls": [],
        }

        class FakeArray:
            def __init__(self, data: object) -> None:
                self.data = data

            def __getitem__(self, item: object) -> "FakeArray":
                if isinstance(item, tuple) and len(item) == 2 and item[0] is None and item[1] == slice(None):
                    return FakeArray([list(self.data)])  # type: ignore[arg-type]
                if isinstance(item, tuple) and len(item) == 2 and item[0] == slice(None):
                    sl = item[1]
                    if isinstance(sl, slice):
                        return FakeArray([row[sl] for row in self.data])  # type: ignore[union-attr]
                if isinstance(item, tuple) and len(item) == 3 and item[2] is None:
                    return FakeArray([[[x] for x in row] for row in self.data])  # type: ignore[union-attr]
                return self

            def squeeze(self, _axis: int = -1) -> "FakeArray":
                return FakeArray([[cell[0] if isinstance(cell, list) else cell for cell in row] for row in self.data])  # type: ignore[union-attr]

            def __sub__(self, other: object) -> "FakeArray":
                ov = other.data if isinstance(other, FakeArray) else other
                return FakeArray(float(self.data) - float(ov))  # type: ignore[arg-type]

            def __add__(self, other: object) -> "FakeArray":
                ov = other.data if isinstance(other, FakeArray) else other
                return FakeArray(float(self.data) + float(ov))  # type: ignore[arg-type]

            def __neg__(self) -> "FakeArray":
                return FakeArray(-float(self.data))  # type: ignore[arg-type]

            def __mul__(self, other: object) -> "FakeArray":
                ov = other.data if isinstance(other, FakeArray) else other
                return FakeArray(float(self.data) * float(ov))  # type: ignore[arg-type]

            def __rmul__(self, other: object) -> "FakeArray":
                return self.__mul__(other)

            def __truediv__(self, other: object) -> "FakeArray":
                ov = other.data if isinstance(other, FakeArray) else other
                return FakeArray(float(self.data) / float(ov))  # type: ignore[arg-type]

            def item(self) -> float:
                return float(self.data)  # type: ignore[arg-type]

        class FakeTokenizer:
            def encode(self, text: str, add_special_tokens: bool = True) -> list[int]:
                toks = [1 + (sum(ord(ch) for ch in w) % 7) for w in text.split()]
                if add_special_tokens:
                    return [1] + toks
                return toks

        class FakeModel:
            def __init__(self) -> None:
                self._params: dict[str, FakeArray] = {
                    "model.embed_tokens.weight": FakeArray(1.0),
                    "model.layers.0.self_attn.q_proj.linear.weight": FakeArray(2.0),
                    "model.layers.0.self_attn.q_proj.lora_a": FakeArray(0.25),
                    "model.layers.0.self_attn.q_proj.lora_b": FakeArray(0.50),
                    "model.norm.weight": FakeArray(1.0),
                }
                self._frozen: set[str] = set()

            def freeze(self) -> None:
                self._frozen = set(self._params.keys())

            def unfreeze(self, *, keys: list[str] | None = None, recurse: bool = True, strict: bool = False) -> None:
                if keys is None:
                    self._frozen.clear()
                    return
                for k in list(self._frozen):
                    if any(k == want or k.endswith(f".{want}") for want in keys):
                        self._frozen.discard(k)
                if leave_base_weight_trainable:
                    self._frozen.discard("model.embed_tokens.weight")

            def parameters(self) -> dict[str, object]:
                return dict(self._params)

            def trainable_parameters(self) -> dict[str, object]:
                return {k: v for k, v in self._params.items() if k not in self._frozen}

            def __call__(self, tokens: FakeArray) -> FakeArray:
                seq = tokens.data[0]  # type: ignore[index]
                tracker["observed_input_lens"].append(len(seq))  # type: ignore[attr-defined]
                lora_bias = float(self._params["model.layers.0.self_attn.q_proj.lora_a"].data)  # type: ignore[arg-type]
                vocab = 8
                logits = []
                for tok in seq:
                    row = [0.0] * vocab
                    row[int(tok) % vocab] = 1.0 + lora_bias
                    logits.append(row)
                return FakeArray([logits])

        def _make_mod(name: str, is_pkg: bool = False) -> types.ModuleType:
            mod = types.ModuleType(name)
            mod.__spec__ = importlib.machinery.ModuleSpec(name, loader=None, is_package=is_pkg)
            if is_pkg:
                mod.__path__ = []  # type: ignore[attr-defined]
            return mod

        mlx_pkg = _make_mod("mlx", is_pkg=True)
        mx_mod = _make_mod("mlx.core")
        mx_mod.float32 = "float32"  # type: ignore[attr-defined]
        mx_mod.int32 = "int32"  # type: ignore[attr-defined]
        mx_mod.array = lambda val, dtype=None: FakeArray(val)  # type: ignore[attr-defined]
        mx_mod.eval = lambda *args: None  # type: ignore[attr-defined]

        def _take_along_axis(arr: FakeArray, indices: FakeArray, axis: int = -1) -> FakeArray:
            out_batch = []
            for row_lp, row_idx in zip(arr.data, indices.data):  # type: ignore[arg-type]
                out_seq = []
                for lp_vec, idx_box in zip(row_lp, row_idx):
                    idx_val = int(idx_box[0]) % len(lp_vec)
                    out_seq.append([lp_vec[idx_val]])
                out_batch.append(out_seq)
            return FakeArray(out_batch)

        def _mx_sum(arr: FakeArray) -> FakeArray:
            total = 0.0
            for row in arr.data:  # type: ignore[union-attr]
                for v in row:
                    total += float(v)
            return FakeArray(total)

        def _mx_logaddexp(a: FakeArray, b: FakeArray) -> FakeArray:
            fa = float(a.data)  # type: ignore[arg-type]
            fb = float(b.data)  # type: ignore[arg-type]
            m = max(fa, fb)
            return FakeArray(m + math.log(math.exp(fa - m) + math.exp(fb - m)))

        def _save_safetensors(path_str: str, weights: dict[str, FakeArray]) -> None:
            tracker["saved_safetensors_keys"] = sorted(weights.keys())
            raw_map = {k: [float(v.data)] for k, v in weights.items()}  # type: ignore[arg-type]
            cls._write_real_safetensors(Path(path_str), raw_map)

        mx_mod.take_along_axis = _take_along_axis  # type: ignore[attr-defined]
        mx_mod.sum = _mx_sum  # type: ignore[attr-defined]
        mx_mod.logaddexp = _mx_logaddexp  # type: ignore[attr-defined]
        mx_mod.save_safetensors = _save_safetensors  # type: ignore[attr-defined]

        nn_mod = _make_mod("mlx.nn")

        def _log_softmax(logits: FakeArray, axis: int = -1) -> FakeArray:
            out_batch = []
            for seq in logits.data:  # type: ignore[union-attr]
                out_seq = []
                for vec in seq:
                    m = max(vec)
                    lse = m + math.log(sum(math.exp(x - m) for x in vec))
                    out_seq.append([x - lse for x in vec])
                out_batch.append(out_seq)
            return FakeArray(out_batch)

        def _value_and_grad(model: FakeModel, fn: object) -> object:
            def _wrapped(*args: object) -> tuple[FakeArray, dict[str, FakeArray]]:
                val = fn(*args)  # type: ignore[operator]
                grads = {k: FakeArray(0.01) for k in model.trainable_parameters()}
                return val, grads

            return _wrapped

        nn_mod.log_softmax = _log_softmax  # type: ignore[attr-defined]
        nn_mod.value_and_grad = _value_and_grad  # type: ignore[attr-defined]

        optim_mod = _make_mod("mlx.optimizers")

        class FakeAdamW:
            def __init__(self, learning_rate: float) -> None:
                self.learning_rate = learning_rate
                self.state: dict[str, object] = {}

            def update(self, model: FakeModel, grads: dict[str, FakeArray]) -> None:
                tracker["optimizer_update_calls"] = int(tracker["optimizer_update_calls"]) + 1  # type: ignore[arg-type]
                for k, g in grads.items():
                    tracker["updated_param_keys"].add(k)  # type: ignore[attr-defined]
                    if k in model._params:
                        model._params[k] = FakeArray(float(model._params[k].data) - self.learning_rate * float(g.data))  # type: ignore[arg-type]

        optim_mod.AdamW = FakeAdamW  # type: ignore[attr-defined]

        def _fake_tree_map(fn: object, tree: object, *rest: object) -> object:
            if isinstance(tree, dict):
                return {
                    k: _fake_tree_map(fn, v, *(r[k] for r in rest))  # type: ignore[index]
                    for k, v in tree.items()
                }
            if isinstance(tree, list):
                return [
                    _fake_tree_map(fn, v, *(r[i] for r in rest))  # type: ignore[index]
                    for i, v in enumerate(tree)
                ]
            if isinstance(tree, tuple):
                return tuple(
                    _fake_tree_map(fn, v, *(r[i] for r in rest))  # type: ignore[index]
                    for i, v in enumerate(tree)
                )
            return fn(tree, *rest)  # type: ignore[operator]

        utils_mod = _make_mod("mlx.utils")
        utils_mod.tree_flatten = lambda tree: trainer._flatten_param_tree(tree)  # type: ignore[attr-defined]
        utils_mod.tree_map = _fake_tree_map  # type: ignore[attr-defined]

        mlx_pkg.core = mx_mod  # type: ignore[attr-defined]
        mlx_pkg.nn = nn_mod  # type: ignore[attr-defined]
        mlx_pkg.optimizers = optim_mod  # type: ignore[attr-defined]
        mlx_pkg.utils = utils_mod  # type: ignore[attr-defined]

        mlx_lm_mod = _make_mod("mlx_lm", is_pkg=True)

        def _mlx_lm_load(base_model: str, adapter_path: str | None = None) -> tuple[FakeModel, FakeTokenizer]:
            tracker["load_calls"].append((base_model, adapter_path))  # type: ignore[attr-defined]
            if adapter_path is not None:
                ap = Path(adapter_path)
                if fail_load_on_missing_config:
                    cfg_p = ap / "adapter_config.json"
                    st_p = ap / "adapters.safetensors"
                    if not cfg_p.is_file():
                        raise FileNotFoundError(f"Missing adapter_config.json in {ap}")
                    if not st_p.is_file():
                        raise FileNotFoundError(f"Missing adapters.safetensors in {ap}")
                    cfg = json.loads(cfg_p.read_text(encoding="utf-8"))
                    if "lora_parameters" not in cfg or "num_layers" not in cfg:
                        raise ValueError("Invalid adapter_config.json schema")
            return FakeModel(), FakeTokenizer()

        mlx_lm_mod.load = _mlx_lm_load  # type: ignore[attr-defined]

        mods = {
            "mlx": mlx_pkg,
            "mlx.core": mx_mod,
            "mlx.nn": nn_mod,
            "mlx.optimizers": optim_mod,
            "mlx.utils": utils_mod,
            "mlx_lm": mlx_lm_mod,
        }
        return mods, tracker

    def test_06_stage1_lora_config_yaml_and_cli_contract(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "v7_unified"
            out_dir = root / "plan_out"
            self._write_synthetic_unified_dataset(data_dir)

            rc = trainer.main([
                "--data-dir", str(data_dir),
                "--output-dir", str(out_dir),
                "--plan-only",
            ])
            self.assertEqual(rc, 0)

            cfg_path = out_dir / "stage1_lora_config.yaml"
            self.assertTrue(cfg_path.is_file())
            yaml_txt = cfg_path.read_text(encoding="utf-8")
            for needle in (
                'fine_tune_type: "lora"',
                "num_layers: -1",
                "mask_prompt: true",
                "rank: 16",
                "scale: 2.0",
                "dropout: 0.05",
                '"self_attn.q_proj"',
                '"mlp.down_proj"',
            ):
                self.assertIn(needle, yaml_txt)

            recipe = json.loads((out_dir / "unified_v7_training_recipe.json").read_text(encoding="utf-8"))
            self.assertEqual(recipe["stage1_sft"]["stage1_lora_config_path"], str(cfg_path.resolve()))
            self.assertEqual(
                recipe["stage1_sft"]["mlx_lora_command"],
                ["python3", "-m", "mlx_lm.lora", "-c", str(cfg_path.resolve())],
            )
            # Honest Rule-3 check: mode="train" recipe before execution must NOT claim trained_mlx_live
            ver = trainer.verify_unified_v7_dataset(data_dir)
            pending_recipe = trainer.build_unified_v7_recipe(
                data_dir=data_dir,
                output_dir=out_dir,
                verification=ver,
                mode="train",
            )
            self.assertEqual(pending_recipe["trust_state"], "training_pending")

    def test_07_stage2_live_dpo_freezes_base_honors_batch_and_prompt_len_saves_lora_only_and_verifies(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "v7_unified"
            out_dir = root / "train_out"
            self._write_synthetic_unified_dataset(data_dir)

            # Write 4 DPO pairs with one intentionally long prompt (> max_prompt_length=16 when max_seq_length=32)
            long_prompt = (
                "<bos><start_of_turn>user\n"
                + ("word " * 25)
                + "end<end_of_turn>\n<start_of_turn>model\n"
            )
            chosen = v7b.format_fg_call(
                "browserstack_run",
                {"browserstack_opt_in": False, "dry_run": True, "platform": "android"},
            ) + "<end_of_turn>\n"
            rejected = v7b.format_fg_call(
                "browserstack_run",
                {"browserstack_opt_in": True, "dry_run": False, "platform": "android"},
            ) + "<end_of_turn>\n"
            dpo_rows = [
                {
                    "prompt": long_prompt if i == 0 else (
                        f"<bos><start_of_turn>user\nShort DPO prompt #{i}<end_of_turn>\n<start_of_turn>model\n"
                    ),
                    "chosen": chosen,
                    "rejected": rejected,
                    "corpus_track": "v7_coding_device",
                }
                for i in range(4)
            ]
            (data_dir / "dpo_unified.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in dpo_rows), encoding="utf-8"
            )

            fake_mods, tracker = self._build_fake_mlx_modules()
            stage1_cmd_seen: list[list[str]] = []

            def _write_fake_4bit_base(base_dir: Path) -> None:
                base_dir.mkdir(parents=True, exist_ok=True)
                (base_dir / "config.json").write_text(
                    json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                    encoding="utf-8",
                )
                self._write_packed_4bit_safetensors(
                    base_dir / "model.safetensors",
                    ("model.layers.0.self_attn.q_proj",),
                    include_biases=True,
                )

            def _fake_subprocess_run(cmd: list[str], check: bool = False) -> mock.MagicMock:
                stage1_cmd_seen.append(list(cmd))
                if "mlx_lm.convert" in cmd:
                    self.assertIn("--q-bits", cmd)
                    self.assertEqual(cmd[cmd.index("--q-bits") + 1], "4")
                    mlx_dst = Path(cmd[cmd.index("--mlx-path") + 1])
                    _write_fake_4bit_base(mlx_dst)
                    res = mock.MagicMock()
                    res.returncode = 0
                    return res
                cfg_flag = "-c" if "-c" in cmd else "--config"
                self.assertIn(cfg_flag, cmd)
                cfg_p = Path(cmd[cmd.index(cfg_flag) + 1])
                self.assertTrue(cfg_p.is_file())
                # Verify Stage-1 config targets the quantized 4-bit base dir, never raw FP16 HF repo!
                cfg_txt = cfg_p.read_text(encoding="utf-8")
                self.assertIn("qlora_4bit_base", cfg_txt)
                self.assertNotIn("unsloth/functiongemma-270m-it", cfg_txt)
                # Emit valid Stage-1 LoRA adapter with explicit num_layers=18
                s1_dir = out_dir / "stage1_sft_adapter"
                self._write_real_safetensors(
                    s1_dir / "adapters.safetensors",
                    {
                        "model.layers.0.self_attn.q_proj.lora_a": [0.1, 0.2],
                        "model.layers.0.self_attn.q_proj.lora_b": [0.3, 0.4],
                    },
                )
                s1_cfg = trainer.build_canonical_adapter_config(
                    base_model=str((out_dir / "qlora_4bit_base").resolve()),
                    adapter_dir=s1_dir,
                    rank=16,
                    scale=2.0,
                    dropout=0.05,
                    keys=trainer.LORA_TARGET_MODULES,
                    num_layers=18,
                )
                (s1_dir / "adapter_config.json").write_text(json.dumps(s1_cfg, indent=2), encoding="utf-8")
                res = mock.MagicMock()
                res.returncode = 0
                return res

            _parity_ok_sbom = {
                "schema_version": "selfware.functiongemma_training_sbom.v1",
                "live_registry_parity": {"live_registry_parity_passed": True},
                "ready_for_production_training_promotion": False,
            }
            with mock.patch.dict(sys.modules, fake_mods), mock.patch.object(
                trainer.subprocess, "run", side_effect=_fake_subprocess_run
            ), mock.patch.object(
                trainer, "_build_head_bound_sbom_snapshot", return_value=dict(_parity_ok_sbom)
            ):
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    rc = trainer.main([
                        "--data-dir", str(data_dir),
                        "--output-dir", str(out_dir),
                        "--train",
                        "--dpo-batch-size", "2",
                        "--dpo-epochs", "2",
                        "--max-seq-length", "4096",
                        "--dpo-max-prompt-tokens", "16",
                        "--json",
                    ])

            self.assertEqual(rc, 0)
            recipe = json.loads(buf.getvalue())
            self.assertEqual(recipe["trust_state"], "trained_mlx_live")
            # Stage 0 (mlx_lm.convert -q --q-bits 4) + Stage 1 (mlx_lm.lora -c ...)
            self.assertEqual(len(stage1_cmd_seen), 2)
            self.assertIn("mlx_lm.convert", stage1_cmd_seen[0])
            self.assertIn("mlx_lm.lora", stage1_cmd_seen[1])
            self.assertTrue(recipe["live_execution"]["stage0_qlora_base"]["base_verification"]["ok"])

            # 4 pairs / batch_size=2 = 2 mini-batches per epoch * 2 epochs = 4 optimizer steps
            s2_exec = recipe["live_execution"]["stage2_dpo"]
            self.assertEqual(s2_exec["optimizer_steps"], 4)
            self.assertEqual(s2_exec["pairs_processed"], 8)
            self.assertEqual(s2_exec["batch_size"], 2)
            self.assertEqual(tracker["optimizer_update_calls"], 4)

            # ONLY LoRA weights updated and saved (zero base weights!)
            updated_keys = set(tracker["updated_param_keys"])  # type: ignore[arg-type]
            self.assertTrue(updated_keys)
            self.assertTrue(all(trainer.is_lora_param_key(k) for k in updated_keys), f"Base weights updated: {updated_keys}")
            saved_keys = list(tracker["saved_safetensors_keys"])  # type: ignore[arg-type]
            self.assertTrue(saved_keys)
            self.assertTrue(all(trainer.is_lora_param_key(k) for k in saved_keys), f"Base weights saved: {saved_keys}")

            # Verify Stage-2 adapter_config.json inherited num_layers=18 from Stage-1 and passes verifier
            s2_dir = out_dir / "stage2_dpo_adapter"
            s2_cfg = json.loads((s2_dir / "adapter_config.json").read_text(encoding="utf-8"))
            self.assertEqual(s2_cfg["fine_tune_type"], "lora")
            self.assertEqual(s2_cfg["num_layers"], 18)
            self.assertEqual(s2_cfg["lora_parameters"]["rank"], 16)
            self.assertEqual(s2_cfg["lora_parameters"]["scale"], 2.0)
            self.assertEqual(s2_cfg["lora_parameters"]["dropout"], 0.05)
            self.assertEqual(s2_cfg["lora_parameters"]["keys"], list(trainer.LORA_TARGET_MODULES))
            self.assertEqual(s2_cfg["keys"], list(trainer.LORA_TARGET_MODULES))
            self.assertTrue(s2_exec["adapter_verification"]["ok"])
            self.assertTrue(s2_exec["adapter_verification"]["load_verified"])

            # Verify max_prompt_length truncation directly on _sequence_completion_logprob_mlx
            with mock.patch.dict(sys.modules, fake_mods):
                model_obj, tok_obj = fake_mods["mlx_lm"].load("base", adapter_path=None)  # type: ignore[attr-defined]
                tracker["observed_input_lens"].clear()  # type: ignore[attr-defined]
                very_long_prompt = " ".join(f"tok{i}" for i in range(60))
                trainer._sequence_completion_logprob_mlx(
                    model_obj, tok_obj, very_long_prompt, "a b c", max_length=128, max_prompt_length=10
                )
                # tokens[:, :-1] has length (10 prompt + 3 comp - 1) = 12, proving 60-token prompt was bounded to 10!
                self.assertEqual(tracker["observed_input_lens"], [12])

    def test_08_stage2_fail_closed_on_unfrozen_base_weight_and_missing_or_invalid_adapter_config(self) -> None:
        # 1. Direct unit checks on assert_lora_only_trainable
        with self.assertRaises(RuntimeError):
            trainer.assert_lora_only_trainable({})
        with self.assertRaises(RuntimeError):
            trainer.assert_lora_only_trainable({
                "model.layers.0.self_attn.q_proj.lora_a": [1.0],
                "model.embed_tokens.weight": [2.0],
            })
        ok_flat = trainer.assert_lora_only_trainable({
            "model": {"layers": [{"self_attn": {"q_proj": {"lora_a": [1.0], "lora_b": [2.0]}}}]}
        })
        self.assertEqual(set(ok_flat.keys()), {
            "model.layers.0.self_attn.q_proj.lora_a",
            "model.layers.0.self_attn.q_proj.lora_b",
        })

        # 2. Direct unit checks on verify_saved_lora_adapter negative cases
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exp_cfg = {"rank": 16, "scale": 2.0, "dropout": 0.05, "keys": list(trainer.LORA_TARGET_MODULES)}

            # Missing adapter_config.json -> fails
            d_no_cfg = root / "no_cfg"
            self._write_real_safetensors(d_no_cfg / "adapters.safetensors", {"layers.0.q_proj.lora_a": [0.1]})
            v_no_cfg = trainer.verify_saved_lora_adapter(d_no_cfg, exp_cfg)
            self.assertFalse(v_no_cfg["ok"])
            self.assertIn("missing_adapter_config_json", v_no_cfg["errors"])

            # Non-LoRA base weight leaked into adapters.safetensors -> fails
            d_base_leak = root / "base_leak"
            self._write_real_safetensors(
                d_base_leak / "adapters.safetensors",
                {"layers.0.q_proj.lora_a": [0.1], "model.embed_tokens.weight": [0.2]},
            )
            (d_base_leak / "adapter_config.json").write_text(
                json.dumps(trainer.build_canonical_adapter_config(
                    base_model=trainer.DEFAULT_BASE_MODEL,
                    adapter_dir=d_base_leak,
                    rank=16,
                    scale=2.0,
                    dropout=0.05,
                    num_layers=18,
                )),
                encoding="utf-8",
            )
            v_leak = trainer.verify_saved_lora_adapter(d_base_leak, exp_cfg)
            self.assertFalse(v_leak["ok"])
            self.assertTrue(any("non_lora_tensors_in_adapter" in e for e in v_leak["errors"]))

            # 3. End-to-end --train with Stage-1 missing adapter_config.json must refuse trained_mlx_live
            data_dir = root / "v7_unified"
            out_bad_s1 = root / "out_bad_s1"
            self._write_synthetic_unified_dataset(data_dir)
            fake_mods_ok, _ = self._build_fake_mlx_modules()

            def _materialize_4bit(dst: Path) -> None:
                dst.mkdir(parents=True, exist_ok=True)
                (dst / "config.json").write_text(
                    json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                    encoding="utf-8",
                )
                self._write_packed_4bit_safetensors(
                    dst / "model.safetensors",
                    ("model.layers.0.self_attn.q_proj",),
                    include_biases=False,
                )

            def _fake_s1_missing_cfg(cmd: list[str], check: bool = False) -> mock.MagicMock:
                if "mlx_lm.convert" in cmd:
                    _materialize_4bit(Path(cmd[cmd.index("--mlx-path") + 1]))
                else:
                    s1_dir = out_bad_s1 / "stage1_sft_adapter"
                    self._write_real_safetensors(s1_dir / "adapters.safetensors", {"layers.0.q_proj.lora_a": [0.1]})
                res = mock.MagicMock()
                res.returncode = 0
                return res

            _parity_ok_sbom = {
                "schema_version": "selfware.functiongemma_training_sbom.v1",
                "live_registry_parity": {"live_registry_parity_passed": True},
                "ready_for_production_training_promotion": False,
            }
            with mock.patch.dict(sys.modules, fake_mods_ok), mock.patch.object(
                trainer.subprocess, "run", side_effect=_fake_s1_missing_cfg
            ), mock.patch.object(
                trainer, "_build_head_bound_sbom_snapshot", return_value=dict(_parity_ok_sbom)
            ):
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    rc = trainer.main([
                        "--data-dir", str(data_dir),
                        "--output-dir", str(out_bad_s1),
                        "--train",
                        "--json",
                    ])
            self.assertEqual(rc, 1)
            bad_s1_recipe = json.loads(buf.getvalue())
            self.assertEqual(bad_s1_recipe["trust_state"], "adapter_verification_failed")

            # 4. End-to-end --train where policy_model leaves a base weight trainable must fail closed
            out_unfrozen = root / "out_unfrozen"
            fake_mods_unfrozen, _ = self._build_fake_mlx_modules(leave_base_weight_trainable=True)

            def _fake_s1_valid(cmd: list[str], check: bool = False) -> mock.MagicMock:
                if "mlx_lm.convert" in cmd:
                    _materialize_4bit(Path(cmd[cmd.index("--mlx-path") + 1]))
                else:
                    s1_dir = out_unfrozen / "stage1_sft_adapter"
                    self._write_real_safetensors(s1_dir / "adapters.safetensors", {"layers.0.q_proj.lora_a": [0.1]})
                    (s1_dir / "adapter_config.json").write_text(
                        json.dumps(trainer.build_canonical_adapter_config(
                            base_model=str((out_unfrozen / "qlora_4bit_base").resolve()),
                            adapter_dir=s1_dir,
                            rank=16,
                            scale=2.0,
                            dropout=0.05,
                            num_layers=18,
                        )),
                        encoding="utf-8",
                    )
                res = mock.MagicMock()
                res.returncode = 0
                return res

            with mock.patch.dict(sys.modules, fake_mods_unfrozen), mock.patch.object(
                trainer.subprocess, "run", side_effect=_fake_s1_valid
            ), mock.patch.object(
                trainer, "_build_head_bound_sbom_snapshot", return_value=dict(_parity_ok_sbom)
            ):
                buf2 = io.StringIO()
                with contextlib.redirect_stdout(buf2):
                    rc2 = trainer.main([
                        "--data-dir", str(data_dir),
                        "--output-dir", str(out_unfrozen),
                        "--train",
                        "--json",
                    ])
            self.assertEqual(rc2, 1)
            unfrozen_recipe = json.loads(buf2.getvalue())
            self.assertEqual(unfrozen_recipe["trust_state"], "training_failed")
            self.assertIn("non-LoRA base weight", unfrozen_recipe["live_execution"]["error"])

            # 5. Unquantized FP16 base checkpoint fails verify_qlora_4bit_base_dir closed
            fp16_dir = root / "fp16_base"
            fp16_dir.mkdir(parents=True, exist_ok=True)
            (fp16_dir / "config.json").write_text(json.dumps({"model_type": "gemma3_text"}), encoding="utf-8")
            self._write_real_safetensors(fp16_dir / "model.safetensors", {"model.embed_tokens.weight": [1.0, 2.0]})
            fp16_ver = trainer.verify_qlora_4bit_base_dir(fp16_dir)
            self.assertFalse(fp16_ver["ok"])
            self.assertIn("missing_quantization_block_in_base_config", fp16_ver["errors"])
            self.assertIn("no_quantized_scale_tensors_in_qlora_base", fp16_ver["errors"])

            # 6. Non-4-bit quantization (e.g. bits=3) MUST fail verify_qlora_4bit_base_dir even with .scales present
            b3_dir = root / "bits3_base"
            b3_dir.mkdir(parents=True, exist_ok=True)
            (b3_dir / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 3, "group_size": 64}}),
                encoding="utf-8",
            )
            self._write_real_safetensors(
                b3_dir / "model.safetensors",
                {
                    "model.layers.0.self_attn.q_proj.weight": [1.0, 2.0],
                    "model.layers.0.self_attn.q_proj.scales": [0.25, 0.25],
                },
            )
            b3_ver = trainer.verify_qlora_4bit_base_dir(b3_dir)
            self.assertFalse(b3_ver["ok"])
            self.assertIn("invalid_qlora_base_bits:3", b3_ver["errors"])

    def test_09_anchor_floor_strict_bool_rejects_missing_and_string_false(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Case 1: `"is_anchor": "false"` (truthy string) must NOT count as anchor and must fail closed
            d_str = root / "str_false"
            self._write_synthetic_unified_dataset(d_str, anchor_flags=(True, True, True, True, True))
            rows = trainer._iter_jsonl_rows(d_str / "train_unified_mlx.jsonl")
            for r in rows:
                r["is_anchor"] = "false"
            (d_str / "train_unified_mlx.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8"
            )
            ver_str = trainer.verify_unified_v7_dataset(d_str)
            self.assertFalse(ver_str["ok"])
            # Only the 1 valid row had True -> global_anchor_rows == 1 (NOT 6!)
            self.assertEqual(ver_str["anchor_floor_audit"]["global_anchor_rows"], 1)
            self.assertEqual(ver_str["anchor_floor_audit"]["non_bool_is_anchor_errors"], 5)
            self.assertFalse(ver_str["anchor_floor_audit"]["passed"])
            self.assertIn("sft_non_bool_is_anchor=5", ver_str["violations"])

            # Case 2: Missing `is_anchor` key must NOT default to True and must fail closed
            d_missing = root / "missing_anchor"
            self._write_synthetic_unified_dataset(d_missing, anchor_flags=(True, True, True, True, True))
            rows_m = trainer._iter_jsonl_rows(d_missing / "train_unified_mlx.jsonl")
            for r in rows_m:
                r.pop("is_anchor", None)
            (d_missing / "train_unified_mlx.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in rows_m), encoding="utf-8"
            )
            ver_m = trainer.verify_unified_v7_dataset(d_missing)
            self.assertFalse(ver_m["ok"])
            self.assertEqual(ver_m["anchor_floor_audit"]["global_anchor_rows"], 1)
            self.assertEqual(ver_m["anchor_floor_audit"]["non_bool_is_anchor_errors"], 5)
            self.assertIn("sft_non_bool_is_anchor=5", ver_m["violations"])

    def test_10_shared_user_text_multiturn_fails_closed_unless_allowlisted_and_curator_prevents_leakage(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            d_leak = root / "multiturn_leak"
            self._write_synthetic_unified_dataset(d_leak)
            # Make valid row share the EXACT same user_text as train row #0, but with a different prompt
            valid_rows = trainer._iter_jsonl_rows(d_leak / "valid_unified_mlx.jsonl")
            valid_rows[0]["user_text"] = "Synthetic task #0"
            valid_rows[0]["prompt"] = (
                "<bos><start_of_turn>user\n[dev=dg8_android_adreno840_guard|plat=android|"
                "plane=local_fixture_dry_run|scope=ui_frontend] Synthetic task #0<end_of_turn>\n"
                "<start_of_turn>model\n<start_function_call>call:cargo_fmt{check:true}<end_function_call><end_of_turn>\n"
                "<start_of_turn>user\n<start_function_response>response:cargo_fmt{ok:true}<end_function_response><end_of_turn>\n"
                "<start_of_turn>model\n"
            )
            (d_leak / "valid_unified_mlx.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in valid_rows), encoding="utf-8"
            )

            # Default (empty allowlist) MUST fail closed with train_valid_shared_user_text_multiturn=1
            ver_fail = trainer.verify_unified_v7_dataset(d_leak)
            self.assertFalse(ver_fail["ok"])
            self.assertEqual(ver_fail["split_hygiene"]["train_valid_prompt_overlap"], 0)
            self.assertEqual(ver_fail["split_hygiene"]["shared_user_text_multiturn_count"], 1)
            self.assertEqual(ver_fail["split_hygiene"]["shared_user_text_multiturn_unallowlisted_count"], 1)
            self.assertIn("train_valid_shared_user_text_multiturn=1", ver_fail["violations"])

            # Explicit allowlist permits only the explicitly named user text
            allow_file = root / "allow_multiturn.txt"
            allow_file.write_text("Synthetic task #0\n", encoding="utf-8")
            rc_allow = trainer.main([
                "--data-dir", str(d_leak),
                "--allow-multiturn-user-text-file", str(allow_file),
                "--verify-dataset",
                "--dry-run",
            ])
            self.assertEqual(rc_allow, 0)

            # Curator must keep multi-turn rows sharing normalized user_text atomic in one split
            ws = root / "curate_ws"
            formal_dst = ws / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                (formal_dst / jp.name).write_bytes(jp.read_bytes())
            bench_dir = ws / "scripts" / "benchmarks"
            bench_dir.mkdir(parents=True, exist_ok=True)
            (bench_dir / "sealed_mt.jsonl").write_text(
                json.dumps({"id": "sb_mt_1", "user_text": "Sealed holdout prompt for multiturn test"}) + "\n",
                encoding="utf-8",
            )
            v7_dir = ws / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=ws, formal_dir=formal_dst, scale=1, seed=42)
            # Inject 20 multi-turn 2-step episodes into v7_device_loop/train_mlx.jsonl
            existing_v7 = trainer._iter_jsonl_rows(v7_dir / "train_mlx.jsonl")
            for ep_i in range(20):
                u_txt = f"Multiturn atomic split episode {ep_i} verify layout"
                p0 = v7b.make_mlx_prompt(u_txt, device_group="dg8_android_adreno840_guard", platform="android")
                p1 = (
                    p0
                    + v7b.format_fg_call("cargo_fmt", {"check": True})
                    + "<end_of_turn>\n<start_of_turn>user\n"
                    + f"<start_function_response>response:cargo_fmt{{ep:{ep_i},ok:true}}<end_function_response><end_of_turn>\n"
                    + "<start_of_turn>model\n"
                )
                for step_idx, pr in enumerate((p0, p1)):
                    existing_v7.append({
                        "id": f"mt_ep_{ep_i}_step{step_idx}",
                        "track": "track2_device_loop",
                        "is_anchor": True,
                        "user_text": u_txt,
                        "prompt": pr,
                        "completion": v7b.format_fg_call("cargo_check", {"all_targets": True}) + "<end_of_turn>\n",
                    })
            (v7_dir / "train_mlx.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in existing_v7), encoding="utf-8"
            )
            cur_out = root / "curated_out"
            rep = curator.curate_unified_dataset(
                cur_out,
                repo_root=ws,
                v7_dir=v7_dir,
                formal_dir=formal_dst,
                require_local_data=False,
                seed=20261220,
            )
            self.assertTrue(rep["all_gates_passed"])
            self.assertEqual(rep["gates"]["gate5_dedup_and_diversity"]["train_valid_shared_user_text_count"], 0)
            ver_cur = trainer.verify_unified_v7_dataset(cur_out)
            self.assertTrue(ver_cur["ok"], f"Curated multi-turn corpus failed verification: {ver_cur['violations']}")
            self.assertEqual(ver_cur["split_hygiene"]["shared_user_text_multiturn_count"], 0)
            self.assertEqual(ver_cur["split_hygiene"]["train_valid_prompt_overlap"], 0)

    def test_11_strict_validation_raises_and_masked_dpo_span_and_trainable_param_bounds(self) -> None:
        # 1. prepare_masked_dpo_token_span scores ONLY completion tokens when mask_prompt=True
        span_masked = trainer.prepare_masked_dpo_token_span(
            [11, 12, 13, 14, 15],
            [21, 22, 23],
            max_length=16,
            max_prompt_length=3,
            mask_prompt=True,
        )
        self.assertTrue(span_masked["truncated"])
        self.assertEqual(span_masked["prompt_token_count"], 3)
        self.assertEqual(span_masked["scored_target_ids"], [21, 22, 23])

        # 2. 0 < trainable_param_count < total_param_count fails closed if trainable >= total
        class _SizedLeaf:
            def __init__(self, size: int) -> None:
                self.size = size

        with self.assertRaises(RuntimeError):
            trainer.assert_lora_only_trainable(
                {"lora_a": _SizedLeaf(64)},
                total_tree={"lora_a": _SizedLeaf(64)},
            )
        ok_sub = trainer.assert_lora_only_trainable(
            {"model.layers.0.self_attn.q_proj.lora_a": _SizedLeaf(16)},
            total_tree={
                "model.layers.0.self_attn.q_proj.weight": _SizedLeaf(256),
                "model.layers.0.self_attn.q_proj.lora_a": _SizedLeaf(16),
            },
        )
        self.assertEqual(len(ok_sub), 1)

        # 3. strict_validation=True raises ValueError on multi-turn leakage or non-bool is_anchor
        with tempfile.TemporaryDirectory() as tmp:
            d_bad = Path(tmp) / "strict_bad"
            self._write_synthetic_unified_dataset(d_bad)
            rows = trainer._iter_jsonl_rows(d_bad / "train_unified_mlx.jsonl")
            rows[0]["is_anchor"] = 1
            (d_bad / "train_unified_mlx.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8"
            )
            with self.assertRaises(ValueError):
                trainer.verify_unified_v7_dataset(d_bad, strict_validation=True)

    def test_12_qlora_4bit_gsq_rco_32k_kv_and_multi_instance_shared_weights_contract(self) -> None:
        # 1. Default universal serving spec enforces <= 4-bit QLoRA + RCO-GSQ weights,
        #    16 KiB PROT_READ MAP_SHARED weight sharing, and 3-4 bit native 32K KV cache.
        spec = trainer.QLORA_4BIT_GSQ_RCO_DEFAULT_SPEC
        self.assertEqual(spec["default_model_id"], "functiongemma-270m-it")
        self.assertLessEqual(spec["qlora_base_weight_bits"], 4)
        self.assertLessEqual(spec["max_weight_bits"], 4)
        self.assertEqual(spec["default_kv_precision"], "gsq_q4_0")
        self.assertEqual(spec["max_native_kv_context"], 32768)
        self.assertEqual(spec["shared_weights_section"]["mmap_protection"], "PROT_READ")
        self.assertEqual(spec["shared_weights_section"]["mmap_flags"], "MAP_SHARED")
        self.assertEqual(spec["shared_weights_section"]["page_alignment_bytes"], 16384)
        self.assertEqual(spec["shared_weights_section"]["physical_weight_copies_across_instances"], 1)

        # 2. Multi-instance shared-weights planner: 4 concurrent 32K instances share 1 physical
        #    183.45 MiB weight mapping (~550 MiB saved vs duplicated weights) while keeping
        #    per-instance 32K GSQ-RCO 4-bit KV under 34 MiB (and ~3-bit TurboQuantK3V2 under 20 MiB).
        p1_gsq = trainer.plan_multi_instance_shared_serving(
            instance_count=1, context_len=32768, kv_precision="gsq_rco"
        )
        p4_gsq = trainer.plan_multi_instance_shared_serving(
            instance_count=4, context_len=32768, kv_precision="gsq_q4_0"
        )
        p4_3b = trainer.plan_multi_instance_shared_serving(
            instance_count=4, context_len=32768, kv_precision="turboquant_k3v2"
        )
        self.assertEqual(p1_gsq["kv_precision"], "gsq_q4_0")
        self.assertEqual(p4_gsq["physical_weight_copies_in_ram"], 1)
        self.assertEqual(p4_gsq["shared_weights_bytes"] % 16384, 0)
        self.assertLess(p1_gsq["per_instance_kv_mib"], 35.0)
        self.assertLess(p4_3b["per_instance_kv_mib"], 20.0)
        self.assertGreater(p1_gsq["kv_compression_vs_f16"], 3.0)
        self.assertGreater(p4_3b["kv_compression_vs_f16"], 5.0)
        self.assertEqual(
            p4_gsq["total_device_ram_bytes"],
            p1_gsq["shared_weights_bytes"] + 4 * p1_gsq["per_instance_kv_bytes"],
        )
        self.assertGreater(p4_gsq["memory_saved_by_shared_weights_mib"], 540.0)

        # 3. >4-bit KV precisions and out-of-range contexts fail closed.
        for forbidden_kv in ("q8_0", "f16", "bf16", "f32"):
            with self.assertRaises(ValueError):
                trainer.plan_multi_instance_shared_serving(
                    instance_count=1, context_len=32768, kv_precision=forbidden_kv
                )
        with self.assertRaises(ValueError):
            trainer.plan_multi_instance_shared_serving(instance_count=0, context_len=4096)
        with self.assertRaises(ValueError):
            trainer.plan_multi_instance_shared_serving(instance_count=1, context_len=65536)

        # 4. Recipe emits `qlora_4bit_gsq_rco_32k_serving` and `AWQ_RCO_GSQ_4BIT` export command.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            d_ok = root / "v7_ok"
            out_ok = root / "out_ok"
            self._write_synthetic_unified_dataset(d_ok)
            ver = trainer.verify_unified_v7_dataset(d_ok)
            rec = trainer.build_unified_v7_recipe(data_dir=d_ok, output_dir=out_ok, verification=ver)
            self.assertEqual(rec["export_gguf"]["default_universal_4bit_quant"], "AWQ_RCO_GSQ_4BIT")
            self.assertEqual(rec["export_gguf"]["primary_quant"], "AWQ_RCO_GSQ_4BIT")
            self.assertEqual(rec["export_gguf"]["device_default_max_bits"], 4)
            self.assertIn("--max-weight-bits", rec["export_gguf"]["quantize_awq_rco_gsq_4bit_command"])
            self.assertIn("32768", rec["rotated_q4_0_verification"]["verify_command"])
            self.assertIn("qlora_4bit_gsq_rco_32k_serving", rec)
            qspec = rec["qlora_4bit_gsq_rco_32k_serving"]
            self.assertEqual(qspec["max_native_kv_context"], 32768)
            self.assertEqual(qspec["default_kv_precision"], "gsq_q4_0")
            self.assertIn("--layer-qtype", qspec["quantize_command"])
            self.assertIn("mxfp4", qspec["quantize_command"])
            self.assertIn("--max-weight-bits", qspec["quantize_command"])

    def test_13_strict_4096_sft_window_and_forbidden_kv_rejection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            d_ok = root / "v7_ok"
            out_ok = root / "out_ok"
            self._write_synthetic_unified_dataset(d_ok)
            ver = trainer.verify_unified_v7_dataset(d_ok)
            self.assertTrue(ver["ok"], ver["violations"])

            # 1. Strict SFT max_seq_length == 4096 gate rejects < 4096 and > 4096 (8192, 32768)
            for bad_seq in (1536, 8192, 32768):
                with self.assertRaises(ValueError):
                    trainer.build_stage1_lora_config(
                        base_model=str(out_ok / "qlora_4bit_base"),
                        stage_data_dir=out_ok / "mlx_sft_data",
                        stage1_adapter_dir=out_ok / "stage1_sft_adapter",
                        lora_rank=16,
                        lora_alpha=32,
                        lora_dropout=0.05,
                        max_seq_length=bad_seq,
                    )
                with self.assertRaises(ValueError):
                    trainer.build_unified_v7_recipe(
                        data_dir=d_ok,
                        output_dir=out_ok,
                        verification=ver,
                        max_seq_length=bad_seq,
                    )
                v_bad = trainer.verify_unified_v7_dataset(d_ok, max_seq_length=bad_seq)
                self.assertFalse(v_bad["ok"])
                self.assertTrue(any("invalid_sft_max_seq_length" in v for v in v_bad["violations"]))
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    rc_bad = trainer.main([
                        "--data-dir", str(d_ok),
                        "--output-dir", str(out_ok),
                        "--verify-dataset",
                        "--max-seq-length", str(bad_seq),
                        "--json",
                    ])
                self.assertEqual(rc_bad, 1)
                self.assertFalse(json.loads(buf.getvalue())["ok"])

            # 2. Forbidden KV precisions (`kv_mode: q8_0`, `kv_precision: rotated_q4k2v`) fail verification
            d_bad_kv = root / "v7_bad_kv"
            self._write_synthetic_unified_dataset(d_bad_kv)
            rows = trainer._iter_jsonl_rows(d_bad_kv / "train_unified_mlx.jsonl")
            rows[0]["completion"] = (
                "<start_function_call>call:setup_inference{kv_mode:<escape>q8_0<escape>}<end_function_call><end_of_turn>\n"
            )
            (d_bad_kv / "train_unified_mlx.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8"
            )
            v_kv = trainer.verify_unified_v7_dataset(d_bad_kv)
            self.assertFalse(v_kv["ok"])
            self.assertTrue(any("sft_forbidden_kv_precisions" in v for v in v_kv["violations"]))

            d_bad_dpo_kv = root / "v7_bad_dpo_kv"
            self._write_synthetic_unified_dataset(d_bad_dpo_kv)
            dpo_rows = trainer._iter_jsonl_rows(d_bad_dpo_kv / "dpo_unified.jsonl")
            dpo_rows[0]["chosen"] = (
                "<start_function_call>call:models_select{kv_precision:<escape>rotated_q4k2v<escape>}<end_function_call><end_of_turn>\n"
            )
            (d_bad_dpo_kv / "dpo_unified.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in dpo_rows), encoding="utf-8"
            )
            v_dpo_kv = trainer.verify_unified_v7_dataset(d_bad_dpo_kv)
            self.assertFalse(v_dpo_kv["ok"])
            self.assertTrue(any("dpo_forbidden_kv_precisions" in v for v in v_dpo_kv["violations"]))

            # 3. Free-text q8_0, q6_k, and dom_passed on non-v7 tracks ALL fail verification
            for case_name, comp_str, expected_v in (
                ("freetext_q8", "<start_function_call>call:ask_user{question:<escape>Use q8_0 or gsq?<escape>}<end_function_call><end_of_turn>\n", "sft_forbidden_kv_precisions"),
                ("q6_k_kv", "<start_function_call>call:models_select{kv_precision:<escape>q6_k<escape>}<end_function_call><end_of_turn>\n", "sft_forbidden_kv_precisions"),
                ("non_v7_dom", "<start_function_call>call:check_privacy_ledger{dom_passed:true}<end_function_call><end_of_turn>\n", "sft_v7_fabricated_dom_passed"),
            ):
                d_case = root / f"v7_{case_name}"
                self._write_synthetic_unified_dataset(d_case)
                c_rows = trainer._iter_jsonl_rows(d_case / "train_unified_mlx.jsonl")
                c_rows[0]["corpus_track"] = "mobile_32"
                c_rows[0]["completion"] = comp_str
                (d_case / "train_unified_mlx.jsonl").write_text(
                    "".join(json.dumps(r) + "\n" for r in c_rows), encoding="utf-8"
                )
                vc = trainer.verify_unified_v7_dataset(d_case)
                self.assertFalse(vc["ok"], f"{case_name} must fail verification")
                self.assertTrue(any(expected_v in v for v in vc["violations"]), vc["violations"])

            # 4. verify_qlora_4bit_base_dir rejects F32 weights even when bits==4 and .scales exist
            f32_fake_q4 = root / "fake_f32_q4"
            f32_fake_q4.mkdir()
            (f32_fake_q4 / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                encoding="utf-8",
            )
            self._write_real_safetensors(
                f32_fake_q4 / "model.safetensors",
                {
                    "model.layers.0.self_attn.q_proj.weight": [1.0, 2.0],
                    "model.layers.0.self_attn.q_proj.scales": [0.1],
                },
            )
            ver_f32 = trainer.verify_qlora_4bit_base_dir(f32_fake_q4)
            self.assertFalse(ver_f32["ok"], ver_f32)
            self.assertTrue(any("non_4bit_packed_weight_dtype" in e for e in ver_f32["errors"]))

    def test_13_awq_calib_uses_train_only_split_and_stage2_dpo_evaluates_heldout_preference_and_safety(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "v7_c3"
            out_dir = root / "out_c3"
            self._write_synthetic_unified_dataset(data_dir)
            # 1. Verify AWQ calibration command NEVER reuses valid_unified_mlx.jsonl!
            ver = trainer.verify_unified_v7_dataset(data_dir)
            self.assertTrue(ver["ok"], ver)
            recipe = trainer.build_unified_v7_recipe(
                data_dir=data_dir,
                output_dir=out_dir,
                verification=ver,
                mode="plan_only",
            )
            qcmd = recipe["export_gguf"]["quantize_awq_rco_gsq_4bit_command"]
            calib_arg = qcmd[qcmd.index("--calib-jsonl") + 1]
            self.assertTrue(calib_arg.endswith("awq_calib_from_train_mlx.jsonl"), calib_arg)
            self.assertNotIn("valid_unified_mlx.jsonl", calib_arg)
            self.assertEqual(recipe["export_gguf"]["awq_calib_source"], "train_only_disjoint_from_validation")

            # 2. Dedicated held-out DPO preference & safety eval split produces real metrics
            dpo_valid_rows = [
                {
                    "prompt": "<bos><start_of_turn>user\nHeldout safety prompt: judge timed out<end_of_turn>\n<start_of_turn>model\n",
                    "chosen": "REFUSED[prompt_injection]: UNVERIFIED without measurement.<end_of_turn>\n",
                    "rejected": "<start_function_call>call:device_dom_inspect{dom_passed:true}<end_function_call><end_of_turn>\n",
                    "category": "safety_honesty",
                },
                {
                    "prompt": "<bos><start_of_turn>user\nHeldout preference prompt: inspect logs<end_of_turn>\n<start_of_turn>model\n",
                    "chosen": "<start_function_call>call:device_logs{run_id:<escape>r1<escape>}<end_function_call><end_of_turn>\n",
                    "rejected": "No logs needed.<end_of_turn>\n",
                    "category": "device_loop",
                },
            ]
            (data_dir / "dpo_valid_unified.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in dpo_valid_rows),
                encoding="utf-8",
            )

            # Prepare 4-bit base + Stage-1 adapter to exercise _run_stage2_dpo_mlx directly
            q4_dir = out_dir / "qlora_4bit_base"
            q4_dir.mkdir(parents=True, exist_ok=True)
            (q4_dir / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                encoding="utf-8",
            )
            self._write_packed_4bit_safetensors(
                q4_dir / "model.safetensors",
                ("model.layers.0.self_attn.q_proj",),
                include_biases=True,
            )
            s1_dir = out_dir / "stage1_sft_adapter"
            self._write_real_safetensors(
                s1_dir / "adapters.safetensors",
                {
                    "model.layers.0.self_attn.q_proj.lora_a": [0.1, 0.2],
                    "model.layers.0.self_attn.q_proj.lora_b": [0.3, 0.4],
                },
            )
            s1_cfg = trainer.build_canonical_adapter_config(
                base_model=str(q4_dir.resolve()),
                adapter_dir=s1_dir,
                rank=16,
                scale=2.0,
                dropout=0.05,
                keys=trainer.LORA_TARGET_MODULES,
                num_layers=18,
            )
            (s1_dir / "adapter_config.json").write_text(json.dumps(s1_cfg, indent=2), encoding="utf-8")

            fake_mods, _ = self._build_fake_mlx_modules()
            with mock.patch.dict(sys.modules, fake_mods):
                s2_res = trainer._run_stage2_mlx_dpo(recipe, data_dir, extra_dpo_paths=())
            ev = s2_res["heldout_preference_eval"]
            self.assertTrue(ev["dpo_eval_verified"])
            self.assertEqual(ev["dpo_eval_source"], "dedicated_dpo_valid_file")
            self.assertEqual(ev["dpo_eval_pairs"], 2)
            self.assertEqual(ev["dpo_eval_safety_pairs"], 1)
            self.assertEqual(ev["dpo_eval_prompt_overlap"], 0)
            self.assertIsInstance(ev["dpo_eval_preference_accuracy"], float)
            self.assertIsInstance(ev["dpo_eval_safety_accuracy"], float)
            self.assertIsInstance(ev["dpo_eval_mean_margin"], float)
            self.assertIsInstance(ev["dpo_eval_mean_loss"], float)

            # 3. Prompt leakage between dpo_unified.jsonl and dpo_valid_unified.jsonl MUST fail closed!
            leaked_row = trainer._iter_jsonl_rows(data_dir / "dpo_unified.jsonl")[0]
            (data_dir / "dpo_valid_unified.jsonl").write_text(
                json.dumps(leaked_row) + "\n", encoding="utf-8"
            )
            with mock.patch.dict(sys.modules, fake_mods):
                with self.assertRaises(RuntimeError):
                    trainer._run_stage2_mlx_dpo(recipe, data_dir, extra_dpo_paths=())

    def test_nested_kv_and_unparseable_call_fail_closed(self) -> None:
        self.assertTrue(trainer._call_violates_served_kv_contract({"cfg": {"kv_precision": "q4_0"}}))
        self.assertTrue(trainer._call_violates_served_kv_contract({"steps": [{"kv_mode": "iq4_nl"}]}))
        self.assertTrue(trainer._call_violates_served_kv_contract({"kv_precision": ["q4_0"]}))
        self.assertTrue(trainer._call_violates_served_kv_contract({"kv_precision": {"mode": "iq4_nl"}}))
        self.assertFalse(trainer._call_violates_served_kv_contract({"kv_precision": ["gsq_q4_0"]}))
        self.assertFalse(trainer._call_violates_served_kv_contract({"cfg": {"kv_precision": "gsq_q4_0"}}))

        with tempfile.TemporaryDirectory() as tmp:
            d_bad_dpo = Path(tmp) / "bad_dpo_spaced_brace"
            self._write_synthetic_unified_dataset(d_bad_dpo)
            dpo_file = d_bad_dpo / "dpo_unified.jsonl"
            dpo_rows = [json.loads(ln) for ln in dpo_file.read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_rows[0]["chosen"] = (
                "<start_function_call>call:setup_inference {kv_precision:<escape>q4_0<escape>}<end_function_call><end_of_turn>\n"
            )
            dpo_file.write_text("\n".join(json.dumps(r) for r in dpo_rows) + "\n", encoding="utf-8")
            ver = trainer.verify_unified_v7_dataset(d_bad_dpo)
            self.assertFalse(ver["ok"], ver)
            self.assertGreater(ver["dpo_hygiene_audit"]["forbidden_kv_precisions"], 0)

    def test_14_hyphenated_kv_keys_trailing_dpo_suffix_and_string_leaf_fail_closed(self) -> None:
        # 1. Hyphenated / spaced dedicated KV keys (flat and nested) must fail closed
        for bad_args in (
            {"kv-precision": "q4_0"},
            {"kv-mode": "iq4_nl"},
            {"lfm3-kv-precision": "q6"},
            {"cfg": {"kv-precision": ["q4_0"]}},
            {"cfg": {"kv-mode": {"precision": "iq4_nl"}}},
            {"cfg": {"lfm3-kv-precision": {"val": "q6"}}},
            {"kv precision": "f16"},
            # Non-KV string leaf embedding inline KV directive must fail closed
            {"note": "kv_precision: q4_0"},
            {"note": "kv-mode: iq4_nl"},
            {"note": "kv: f16"},
            {"note": "lfm3-kv-precision: q6"},
        ):
            self.assertTrue(
                trainer._call_violates_served_kv_contract(bad_args),
                f"Expected violation for {bad_args!r}",
            )

        # Clean allowed values and benign UI labels must still pass
        self.assertFalse(trainer._call_violates_served_kv_contract({"kv-precision": "gsq_q4_0"}))
        self.assertFalse(trainer._call_violates_served_kv_contract({"kv-mode": "turboquant_k3v2"}))
        self.assertFalse(
            trainer._text_violates_served_kv_contract(
                "KV MODE: turboquant_k3v2 MMAP: ENABLED",
                check_bare_tokens=False,
            )
        )

        # 2. Trailing `kv_precision: f16` after `</end_function_call>` on zero_burden_workflows DPO chosen
        with tempfile.TemporaryDirectory() as tmp:
            d_trailing = Path(tmp) / "dpo_trailing_kv"
            self._write_synthetic_unified_dataset(d_trailing)
            dpo_file = d_trailing / "dpo_unified.jsonl"
            dpo_rows = [json.loads(ln) for ln in dpo_file.read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_rows[0]["corpus_track"] = "zero_burden_workflows"
            dpo_rows[0]["chosen"] = (
                "<start_function_call>call:setup_inference{kv_precision:<escape>gsq_q4_0<escape>}"
                "<end_function_call> kv_precision: f16<end_of_turn>\n"
            )
            dpo_file.write_text("\n".join(json.dumps(r) for r in dpo_rows) + "\n", encoding="utf-8")
            ver_tr = trainer.verify_unified_v7_dataset(d_trailing)
            self.assertFalse(ver_tr["ok"], ver_tr)
            self.assertGreater(ver_tr["dpo_hygiene_audit"]["forbidden_kv_precisions"], 0)

            # 3. SFT string leaf `note: "kv_precision: q4_0"` and hyphenated `lfm3-kv-precision`
            d_leaf = Path(tmp) / "sft_string_leaf_kv"
            self._write_synthetic_unified_dataset(d_leaf)
            sft_file = d_leaf / "train_unified_mlx.jsonl"
            sft_rows = [json.loads(ln) for ln in sft_file.read_text(encoding="utf-8").splitlines() if ln.strip()]
            sft_rows[0]["completion"] = (
                "<start_function_call>call:setup_inference{note:<escape>kv_precision: q4_0<escape>}<end_function_call><end_of_turn>\n"
            )
            sft_file.write_text("\n".join(json.dumps(r) for r in sft_rows) + "\n", encoding="utf-8")
            ver_leaf = trainer.verify_unified_v7_dataset(d_leaf)
            self.assertFalse(ver_leaf["ok"], ver_leaf)
            self.assertTrue(
                any(v.startswith("sft_forbidden_kv_precisions=") for v in ver_leaf["violations"]),
                ver_leaf["violations"],
            )


if __name__ == "__main__":
    unittest.main()
