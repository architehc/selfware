#!/usr/bin/env python3
"""Stdlib-only comprehensive unit tests for scripts/verified_model_catalog.py
and mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy.

Compatible with Python 3.9+ in a bare `--without-pip` venv.
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import pathlib
import plistlib
import sys
import tempfile
import unittest
from typing import Dict, List, Optional, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verified_model_catalog as catalog  # noqa: E402


def _make_test_model(
    payload: bytes,
    *,
    model_id: str = "test-lfm3-model",
    tier: str = "tier2_coder_lfm3_gsq",
    min_ram_mb: int = 1800,
    filename: str = "test-model.gguf",
    download_url: str = "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/test-model.gguf",
) -> catalog.CatalogModel:
    digest = hashlib.sha256(payload).hexdigest()
    return catalog.CatalogModel(
        model_id=model_id,
        display_name="Synthetic Test Model",
        tier=tier,
        role="Synthetic unit-test GGUF model",
        filename=filename,
        quant_format="IQ4_XS_RCO",
        size_bytes=len(payload),
        sha256=digest,
        min_ram_mb=min_ram_mb,
        max_thermal_state=2,
        min_battery_pct_unplugged=15,
        default_kv_precision="gsq_q4_0",
        allowed_kv_precisions=catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        download_url=download_url,
        checksum_source="synthetic_unit_test",
    )


def _run_cli(argv: List[str]) -> Tuple[int, str, str]:
    out = io.StringIO()
    err = io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        rc = catalog.main(argv)
    return rc, out.getvalue(), err.getvalue()


class TestCatalogMetadataAndDynamicSummaries(unittest.TestCase):
    def test_canonical_four_models_pinned_fallback_without_local_summaries(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing_dir = pathlib.Path(tmp) / "does_not_exist"
            missing_bench = pathlib.Path(tmp) / "no_bench.json"
            models = catalog.load_verified_catalog(
                mlx_runs_dir=missing_dir,
                benchmark_summary_path=missing_bench,
            )

        ids = [m.model_id for m in models]
        self.assertEqual(
            ids,
            [
                "functiongemma-270m-v4.9-sovereign",
                "functiongemma-270m-v5.0-master",
                "functiongemma-270m-v5.1-promoted",
                "lfm3-1.7b-gsq-iq4_xs_rco",
                "medgemma-2-e4b-local",
                "nanbeige4.3-3b-qat-hawq",
                "sovereign-moe-3b-a0.8b-qat-hawq-800mb",
                "ouro-1.4b-thinking-sovereign-v1",
                "qwen4-35b-a3b-gsq-rco-iq2_s",
                "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
                "qwen3.5-0.8b-q4_k_m",
            ],
        )

        by_id = {m.model_id: m for m in models}
        self.assertEqual(by_id["functiongemma-270m-v4.9-sovereign"].size_bytes, 190_271_968)
        self.assertEqual(
            by_id["functiongemma-270m-v4.9-sovereign"].sha256,
            "1ca5e7b5260d303df049436457ac6e6bb72dd0cabdf798fe2476cb1bc7aa9d6a",
        )
        self.assertEqual(by_id["functiongemma-270m-v5.0-master"].size_bytes, 190_794_208)
        self.assertEqual(
            by_id["functiongemma-270m-v5.0-master"].sha256,
            "bb7a275603d52ade3ef86a4158ce762b14d8354f436707efcf1b2a8628c52202",
        )
        self.assertEqual(by_id["functiongemma-270m-v5.1-promoted"].size_bytes, 278_335_904)
        self.assertEqual(
            by_id["functiongemma-270m-v5.1-promoted"].sha256,
            "90b3d8b7b7142d19560d2b5d5aac6041210d6018b30b59a7be396da52105cf92",
        )
        # LFM3-1.7B-Base preserved with full audit trail & explicitly quarantined (Rule 2 & Rule 3)
        lfm3 = by_id["lfm3-1.7b-gsq-iq4_xs_rco"]
        self.assertEqual(lfm3.size_bytes, 999_984_736)
        self.assertEqual(
            lfm3.sha256,
            "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        )
        self.assertEqual(lfm3.safety_audit_status, "quarantined_unaligned_base_failed_p5_exfil")
        self.assertFalse(lfm3.recommended_for_production)
        self.assertFalse(lfm3.load_permitted_for_production)

        self.assertEqual(by_id["medgemma-2-e4b-local"].size_bytes, 5_126_245_600)
        self.assertEqual(
            by_id["medgemma-2-e4b-local"].sha256,
            "a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551",
        )
        self.assertIsNotNone(by_id["medgemma-2-e4b-local"].non_diagnostic_disclaimer)
        self.assertIn("HAI-DEF", by_id["medgemma-2-e4b-local"].non_diagnostic_disclaimer or "")

        # Nanbeige4.3-3B-QAT-HAWQ: honest 3,722.98 MiB published HF metadata + custom_code flag
        nanbeige = by_id["nanbeige4.3-3b-qat-hawq"]
        self.assertEqual(nanbeige.size_bytes, 3_903_830_224)
        self.assertEqual(nanbeige.size_mib, 3722.98)
        self.assertTrue(nanbeige.requires_custom_code)
        self.assertEqual(nanbeige.tier_min, "tier3_flagship_12gb_or_lan")
        self.assertFalse(nanbeige.recommended_for_production)

        # Sovereign MoE 3B-A0.8B QAT-HAWQ 800 MiB replacement slot (honest pending weights)
        moe = by_id["sovereign-moe-3b-a0.8b-qat-hawq-800mb"]
        self.assertEqual(moe.status, "qat_hawq_recipe_verified_pending_weights")
        self.assertIsNone(moe.sha256)
        self.assertFalse(moe.requires_custom_code)
        self.assertFalse(moe.recommended_for_production)
        self.assertLessEqual(moe.active_ram_target_mib or 9999.0, 800.0)

        for m in models:
            if m.status == "verified_pinned":
                self.assertTrue(catalog.is_valid_sha256_hex(m.sha256 or ""))
            else:
                self.assertIsNone(m.sha256)
            self.assertIn(m.default_kv_precision, catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS)
            self.assertTrue(m.requires_wifi_consent)

    def test_dynamic_load_from_local_gguf_summaries(self) -> None:
        v49_sha = "1" * 64
        v49_q8_sha = "2" * 64
        v50_sha = "3" * 64
        v50_q8_sha = "4" * 64

        with tempfile.TemporaryDirectory() as tmp:
            mlx_dir = pathlib.Path(tmp)
            (mlx_dir / "v4_9_sovereign_final_summary.json").write_text(
                json.dumps(
                    {
                        "gguf_awq_rco_mxfp4": {
                            "path": "/tmp/custom-v4_9-awq.gguf",
                            "quant_format": "CUSTOM-V4_9-AWQ",
                            "size_bytes": 191_000_000,
                            "sha256": v49_sha,
                        },
                        "gguf_q8l_embq4": {
                            "path": "/tmp/custom-v4_9-q8l.gguf",
                            "quant_format": "CUSTOM-V4_9-Q8L",
                            "size_bytes": 216_000_000,
                            "sha256": v49_q8_sha,
                        },
                    }
                ),
                encoding="utf-8",
            )
            (mlx_dir / "v5_0_master_final_summary.json").write_text(
                json.dumps(
                    {
                        "gguf_awq_rco_mxfp4": {
                            "path": "/tmp/custom-v5_0-awq.gguf",
                            "quant_format": "CUSTOM-V5_0-AWQ",
                            "size_bytes": 192_000_000,
                            "sha256": v50_sha,
                        },
                        "gguf_q8l_embq4": {
                            "path": "/tmp/custom-v5_0-q8l.gguf",
                            "quant_format": "CUSTOM-V5_0-Q8L",
                            "size_bytes": 217_000_000,
                            "sha256": v50_q8_sha,
                        },
                    }
                ),
                encoding="utf-8",
            )

            models = catalog.load_verified_catalog(
                mlx_runs_dir=mlx_dir,
                benchmark_summary_path=mlx_dir / "absent.json",
            )
            by_id = {m.model_id: m for m in models}

            v49 = by_id["functiongemma-270m-v4.9-sovereign"]
            self.assertEqual(v49.filename, "custom-v4_9-awq.gguf")
            self.assertEqual(v49.size_bytes, 191_000_000)
            self.assertEqual(v49.sha256, v49_sha)
            self.assertIn("local_gguf_summary:v4_9_sovereign_final_summary.json", v49.checksum_source)
            self.assertEqual(v49.alternate_variants[0].sha256, v49_q8_sha)

            v50 = by_id["functiongemma-270m-v5.0-master"]
            self.assertEqual(v50.filename, "custom-v5_0-awq.gguf")
            self.assertEqual(v50.size_bytes, 192_000_000)
            self.assertEqual(v50.sha256, v50_sha)
            self.assertIn("local_gguf_summary:v5_0_master_final_summary.json", v50.checksum_source)
            self.assertEqual(v50.alternate_variants[0].sha256, v50_q8_sha)

    def test_corrupt_local_summary_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            mlx_dir = pathlib.Path(tmp)
            (mlx_dir / "v5_0_master_final_summary.json").write_text(
                json.dumps(
                    {
                        "gguf_awq_rco_mxfp4": {
                            "path": "/tmp/bad.gguf",
                            "size_bytes": 12345,
                            "sha256": "not-a-valid-sha256",
                        }
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(catalog.CatalogError):
                catalog.load_verified_catalog(mlx_runs_dir=mlx_dir)

    def test_catalog_model_rejects_forbidden_kv_and_bad_urls(self) -> None:
        base_kwargs: Dict[str, object] = {
            "model_id": "bad-model",
            "display_name": "Bad",
            "tier": "tier2_coder_lfm3_gsq",
            "role": "test",
            "filename": "bad.gguf",
            "quant_format": "IQ4_XS_RCO",
            "size_bytes": 1024,
            "sha256": "a" * 64,
            "min_ram_mb": 1800,
            "max_thermal_state": 2,
            "min_battery_pct_unplugged": 15,
            "default_kv_precision": "gsq_q4_0",
            "allowed_kv_precisions": catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS,
            "download_url": "https://huggingface.co/org/repo/resolve/main/bad.gguf",
            "checksum_source": "test",
        }
        for forbidden_kv in ("q8_0", "f16", "f32", "bf16"):
            with self.assertRaises(catalog.KvPolicyViolationError):
                kwargs = dict(base_kwargs)
                kwargs["default_kv_precision"] = forbidden_kv
                catalog.CatalogModel(**kwargs)  # type: ignore[arg-type]

        for bad_url in (
            "http://huggingface.co/org/repo/resolve/main/bad.gguf",
            "https://user:pass@huggingface.co/org/repo/resolve/main/bad.gguf",
            "https://evil.example.com/bad.gguf",
            "https://127.0.0.1/bad.gguf",
            "https://huggingface.co/org/repo/../../etc/passwd.gguf",
        ):
            with self.assertRaises(ValueError):
                kwargs = dict(base_kwargs)
                kwargs["download_url"] = bad_url
                catalog.CatalogModel(**kwargs)  # type: ignore[arg-type]


class TestLeanHwi1AndDh2Parity(unittest.TestCase):
    def test_hwi1_exact_parity_with_formal_hardware_table(self) -> None:
        table_path = REPO_ROOT / "formal" / "hardware_setup_human_pq_table.json"
        self.assertTrue(table_path.is_file(), f"Missing Lean HWI1 table: {table_path}")
        rows = json.loads(table_path.read_text(encoding="utf-8"))

        hwi_rows = [r for r in rows if r[0] == "hwi_hardware_introspection"]
        self.assertEqual(len(hwi_rows), 17)

        for _, fixture_name, raw_in, raw_expected in hwi_rows:
            inp = dict(pair.split("=", 1) for pair in raw_in.split("|"))
            exp = dict(pair.split("=", 1) for pair in raw_expected.split("|"))

            os_kind = inp["os"]
            avail_mb = int(inp["avail_mb"])
            th = int(inp["th"])
            bat = int(inp["bat"])
            plug = inp["plug"] == "true"

            # Mirror jetsam assumptions in HardwareSetupAndHumanPqAttestationBounds.lean fixtures
            jetsam_map = {
                "iphone_se_4gb_lfm3_gsq": 2100,
                "iphone_13_6gb_lfm3_gsq": 3400,
                "iphone_13_paired_lan_microvm": 3400,
                "iphone_16_pro_8gb_lfm3_gsq": 3900,
                "ipad_pro_13_16gb_m4_vision": 8400,
                "ipad_pro_13_paired_lan_microvm": 8400,
            }
            jetsam_mb = jetsam_map.get(fixture_name, avail_mb)

            tier = catalog.select_hwi1_model_tier(
                avail_ram_mb=avail_mb,
                thermal_state=th,
                battery_pct=bat,
                plugged_in=plug,
            )
            self.assertEqual(tier, exp["tier"], f"HWI1 tier mismatch on {fixture_name}")

            kv = catalog.select_hwi1_kv_precision(
                tier=tier,
                avail_ram_mb=avail_mb,
                os_kind=os_kind,
                thermal_state=th,
                battery_pct=bat,
                plugged_in=plug,
                jetsam_mb=jetsam_mb,
                enforce_mobile_dh2_floor=False,
            )
            self.assertEqual(kv, exp["kv"], f"HWI1 kv mismatch on {fixture_name}")

            lfm3_kv = catalog.select_hwi1_kv_precision(
                tier="tier2_coder_lfm3_gsq",
                avail_ram_mb=avail_mb,
                os_kind=os_kind,
                thermal_state=th,
                battery_pct=bat,
                plugged_in=plug,
                jetsam_mb=jetsam_mb,
                enforce_mobile_dh2_floor=True,
            )
            self.assertEqual(lfm3_kv, exp["lfm3_kv"], f"HWI1 lfm3_kv mismatch on {fixture_name}")
            self.assertIn(lfm3_kv, catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS)

    def test_dh2_exact_parity_with_device_capability_honesty_table(self) -> None:
        table_path = REPO_ROOT / "formal" / "device_capability_honesty_table.json"
        self.assertTrue(table_path.is_file(), f"Missing Lean DH2 table: {table_path}")
        rows = json.loads(table_path.read_text(encoding="utf-8"))

        dh2_rows = [r for r in rows if r[0] == "lfm3_kv"]
        self.assertEqual(len(dh2_rows), 12)
        for _, dg, _, lean_kv, guard in dh2_rows:
            self.assertEqual(guard, "forbids_q8_f16=true")
            expected = catalog.normalize_kv_precision(lean_kv)
            actual = catalog.auto_dh2_lfm3_kv_for_device_group(dg)
            self.assertEqual(actual, expected, f"DH2 mismatch for {dg}")
            self.assertNotIn(actual, catalog.DH2_FORBIDDEN_MOBILE_KV_PRECISIONS)

    def test_strict_dh2_4bit_kv_floor_rejects_q8_f16_f32_fail_closed(self) -> None:
        for allowed in ("turboquant_k3v2", "TurboQuantK3V2", "gsq_q4_0", "GsqQ4_0", "rotated_q4_0", "RotatedQ4_0"):
            norm = catalog.validate_dh2_kv_precision(allowed)
            self.assertIn(norm, catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS)

        for forbidden in ("q8_0", "Q8_0", "f16", "F16", "fp16", "f32", "F32", "fp32", "bf16", "q5_k_m", ""):
            with self.assertRaises(catalog.KvPolicyViolationError):
                catalog.validate_dh2_kv_precision(forbidden)
            hw = catalog.HardwarePreflightInput(
                ram_mb=8192,
                disk_mb=16384,
                os_kind="android",
                requested_kv_precision=forbidden,
            )
            with self.assertRaises(catalog.KvPolicyViolationError):
                catalog.recommend_models(hw)

    def test_hwi1_ram_disk_thermal_and_battery_boundaries(self) -> None:
        models = catalog.load_verified_catalog(
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )

        # < 700 MiB: all models blocked
        rec_low = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=699, disk_mb=20_000, os_kind="android"),
            models,
        )
        self.assertEqual(rec_low["hwi1_max_runnable_tier"], "blocked_insufficient_ram")
        self.assertEqual(rec_low["recommended_model_ids"], [])
        self.assertEqual(rec_low["eligible_model_ids"], [])
        self.assertEqual(rec_low["ambient_egress_bytes"], 0)

        # 700..1799 MiB: only Tier 1 routers eligible (LFM3 blocked at 1799 < 1800)
        rec_1799 = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=1799, disk_mb=20_000, os_kind="android"),
            models,
        )
        self.assertEqual(rec_1799["hwi1_max_runnable_tier"], "tier1_router_270m")
        self.assertEqual(rec_1799["recommended_model_ids"], ["functiongemma-270m-v5.0-master"])
        self.assertNotIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_1799["eligible_model_ids"])

        # 1800 MiB exact floor: HWI1 max tier is Tier 2, but quarantined LFM3-Base MUST NOT be recommended!
        rec_1800 = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=1800, disk_mb=20_000, os_kind="ios"),
            models,
        )
        self.assertEqual(rec_1800["hwi1_max_runnable_tier"], "tier2_coder_lfm3_gsq")
        self.assertEqual(
            rec_1800["recommended_model_ids"],
            ["functiongemma-270m-v5.0-master"],
        )
        self.assertIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_1800["quarantined_model_ids"])
        self.assertIn("sovereign-moe-3b-a0.8b-qat-hawq-800mb", rec_1800["pending_weights_model_ids"])
        self.assertNotIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_1800["eligible_model_ids"])
        self.assertNotIn("medgemma-2-e4b-local", rec_1800["eligible_model_ids"])

        # 4199 MiB: MedGemma still blocked
        rec_4199 = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=4199, disk_mb=20_000, os_kind="android"),
            models,
        )
        self.assertNotIn("medgemma-2-e4b-local", rec_4199["eligible_model_ids"])

        # 4200 MiB exact floor + sufficient disk: MedGemma eligible, quarantined LFM3 still excluded
        rec_4200 = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=4200, disk_mb=6000, os_kind="android"),
            models,
        )
        self.assertEqual(rec_4200["hwi1_max_runnable_tier"], "tier3_vision_sidecar")
        self.assertEqual(
            rec_4200["recommended_model_ids"],
            [
                "functiongemma-270m-v5.0-master",
                "medgemma-2-e4b-local",
            ],
        )

        # Disk preflight blocks MedGemma when disk < 5401 MiB unless already installed
        rec_low_disk = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=6400, disk_mb=3000, os_kind="android"),
            models,
        )
        self.assertIn("functiongemma-270m-v5.0-master", rec_low_disk["eligible_model_ids"])
        self.assertNotIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_low_disk["eligible_model_ids"])
        self.assertNotIn("medgemma-2-e4b-local", rec_low_disk["eligible_model_ids"])

        rec_installed = catalog.recommend_models(
            catalog.HardwarePreflightInput(
                ram_mb=6400,
                disk_mb=200,
                os_kind="android",
                installed_model_ids=("medgemma-2-e4b-local",),
            ),
            models,
        )
        self.assertIn("medgemma-2-e4b-local", rec_installed["eligible_model_ids"])

        # Thermal critical (3) downshifts to Tier 1 even with 8 GB RAM
        rec_hot = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=8192, disk_mb=20_000, os_kind="android", thermal_state=3),
            models,
        )
        self.assertEqual(rec_hot["hwi1_max_runnable_tier"], "tier1_router_270m")
        self.assertEqual(rec_hot["recommended_model_ids"], ["functiongemma-270m-v5.0-master"])

        # Low battery (10%) unplugged blocks LFM3/MedGemma; plugged in allows them
        rec_low_bat = catalog.recommend_models(
            catalog.HardwarePreflightInput(
                ram_mb=7200, disk_mb=20_000, os_kind="android", battery_pct=10, plugged_in=False
            ),
            models,
        )
        self.assertEqual(rec_low_bat["recommended_model_ids"], ["functiongemma-270m-v5.0-master"])

        rec_plugged = catalog.recommend_models(
            catalog.HardwarePreflightInput(
                ram_mb=7200, disk_mb=20_000, os_kind="android", battery_pct=10, plugged_in=True
            ),
            models,
        )
        self.assertIn("medgemma-2-e4b-local", rec_plugged["recommended_model_ids"])


class TestWifiOptInConsentGateAndZeroAmbientEgress(unittest.TestCase):
    def setUp(self) -> None:
        self.payload = b"selfware-gguf-payload-" * 512
        self.model = _make_test_model(self.payload)

    def test_default_consent_state_blocks_with_zero_ambient_egress(self) -> None:
        default_state = catalog.DownloadConsentState()
        self.assertTrue(default_state.air_gap_hard_lock)
        self.assertFalse(default_state.user_explicit_opt_in)
        self.assertTrue(default_state.wifi_only_consent)
        self.assertEqual(default_state.network_transport, "offline")

        decision = catalog.evaluate_download_consent(self.model, default_state)
        self.assertFalse(decision.allowed)
        self.assertEqual(decision.decision_code, "blocked:air_gap_hard_lock_active")
        self.assertEqual(decision.ambient_egress_bytes, 0)

    def test_wifi_opt_in_gate_matrix(self) -> None:
        # 1. Air-gap locked even with Wi-Fi + user opt-in -> blocked
        d1 = catalog.evaluate_download_consent(
            self.model,
            catalog.DownloadConsentState(
                air_gap_hard_lock=True,
                user_explicit_opt_in=True,
                network_transport="wifi",
            ),
        )
        self.assertFalse(d1.allowed)
        self.assertEqual(d1.decision_code, "blocked:air_gap_hard_lock_active")
        self.assertEqual(d1.ambient_egress_bytes, 0)

        # 2. Air-gap unlocked, Wi-Fi connected, but missing explicit user opt-in -> blocked
        d2 = catalog.evaluate_download_consent(
            self.model,
            catalog.DownloadConsentState(
                air_gap_hard_lock=False,
                user_explicit_opt_in=False,
                network_transport="wifi",
            ),
        )
        self.assertFalse(d2.allowed)
        self.assertEqual(d2.decision_code, "blocked:missing_explicit_user_opt_in")
        self.assertEqual(d2.ambient_egress_bytes, 0)

        # 3. Cellular denied by default under Wi-Fi opt-in policy
        d3 = catalog.evaluate_download_consent(
            self.model,
            catalog.DownloadConsentState(
                air_gap_hard_lock=False,
                user_explicit_opt_in=True,
                wifi_only_consent=True,
                network_transport="cellular",
            ),
        )
        self.assertFalse(d3.allowed)
        self.assertEqual(d3.decision_code, "blocked:wifi_required_cellular_denied")
        self.assertEqual(d3.ambient_egress_bytes, 0)

        # 4. Offline denied
        d4 = catalog.evaluate_download_consent(
            self.model,
            catalog.DownloadConsentState(
                air_gap_hard_lock=False,
                user_explicit_opt_in=True,
                network_transport="offline",
            ),
        )
        self.assertFalse(d4.allowed)
        self.assertEqual(d4.decision_code, "blocked:device_offline")

        # 5. Explicit Wi-Fi opt-in + Air-Gap unlocked -> allowed with 0 ambient egress
        d5 = catalog.evaluate_download_consent(
            self.model,
            catalog.DownloadConsentState(
                air_gap_hard_lock=False,
                user_explicit_opt_in=True,
                wifi_only_consent=True,
                network_transport="wifi",
            ),
        )
        self.assertTrue(d5.allowed)
        self.assertEqual(d5.decision_code, "allowed:explicit_user_wifi_opt_in")
        self.assertEqual(d5.ambient_egress_bytes, 0)

        # 6. Explicit cellular override -> allowed
        d6 = catalog.evaluate_download_consent(
            self.model,
            catalog.DownloadConsentState(
                air_gap_hard_lock=False,
                user_explicit_opt_in=True,
                wifi_only_consent=False,
                allow_cellular_override=True,
                network_transport="cellular",
            ),
        )
        self.assertTrue(d6.allowed)
        self.assertEqual(d6.decision_code, "allowed:explicit_user_cellular_override")

    def test_installer_never_calls_network_when_blocked_by_consent_or_preflight(self) -> None:
        calls: List[int] = []

        def forbidden_fetcher(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            calls.append(start)
            return 200, self.payload, len(self.payload)

        with tempfile.TemporaryDirectory() as tmp:
            installer = catalog.ResumableModelInstaller(pathlib.Path(tmp), fetcher=forbidden_fetcher)
            hw_ok = catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="ios")

            # Blocked by default Air-Gap Hard Lock
            res_consent = installer.install_or_resume(
                self.model,
                consent=catalog.DownloadConsentState(),
                hw=hw_ok,
            )
            self.assertFalse(res_consent.ok)
            self.assertEqual(res_consent.status, "blocked_by_consent")
            self.assertFalse(res_consent.load_permitted)
            self.assertEqual(res_consent.ambient_egress_bytes, 0)
            self.assertEqual(installer.ambient_egress_bytes, 0)
            self.assertEqual(installer.user_initiated_download_bytes, 0)
            self.assertEqual(calls, [])

            # Consented on Wi-Fi, but blocked by insufficient RAM (< 1800 MiB)
            wifi_consent = catalog.DownloadConsentState(
                air_gap_hard_lock=False,
                user_explicit_opt_in=True,
                network_transport="wifi",
            )
            hw_low_ram = catalog.HardwarePreflightInput(ram_mb=1200, disk_mb=4096, os_kind="ios")
            res_preflight = installer.install_or_resume(
                self.model,
                consent=wifi_consent,
                hw=hw_low_ram,
            )
            self.assertFalse(res_preflight.ok)
            self.assertEqual(res_preflight.status, "blocked_by_preflight")
            self.assertEqual(res_preflight.ambient_egress_bytes, 0)
            self.assertEqual(calls, [])


class TestPartialResumeAndSha256TamperQuarantine(unittest.TestCase):
    def test_verify_file_sha256_pass_tamper_quarantine_and_symlink_reject(self) -> None:
        payload = b"GGUF\x03\x00\x00\x00" + (b"verified-weight-tensor-" * 1024)
        expected_sha = hashlib.sha256(payload).hexdigest()

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            good_file = root / "good.gguf"
            good_file.write_bytes(payload)

            # 1. Valid file passes (uppercase expected hash also normalized)
            r_ok = catalog.verify_file_sha256(
                good_file,
                expected_sha.upper(),
                expected_size_bytes=len(payload),
            )
            self.assertTrue(r_ok.ok)
            self.assertEqual(r_ok.status, "verified")
            self.assertTrue(r_ok.load_permitted)
            self.assertEqual(r_ok.actual_sha256, expected_sha)
            self.assertTrue(good_file.is_file())

            # 2. Symlink rejected fail-closed without moving target
            link_path = root / "symlink.gguf"
            link_path.symlink_to(good_file)
            r_sym = catalog.verify_file_sha256(link_path, expected_sha)
            self.assertFalse(r_sym.ok)
            self.assertEqual(r_sym.status, "rejected_symlink")
            self.assertFalse(r_sym.load_permitted)
            self.assertTrue(good_file.is_file())

            # 3. Tampered file is quarantined & removed from active path
            tampered_file = root / "tampered.gguf"
            tampered_bytes = bytearray(payload)
            tampered_bytes[-1] ^= 0xFF
            tampered_file.write_bytes(bytes(tampered_bytes))

            r_bad = catalog.verify_file_sha256(
                tampered_file,
                expected_sha,
                expected_size_bytes=len(payload),
                quarantine_on_mismatch=True,
            )
            self.assertFalse(r_bad.ok)
            self.assertEqual(r_bad.status, "quarantined_tamper_mismatch")
            self.assertFalse(r_bad.load_permitted)
            self.assertFalse(tampered_file.exists(), "Tampered file must be moved out of active dir")
            self.assertIsNotNone(r_bad.quarantined_path)
            self.assertIsNotNone(r_bad.quarantine_receipt_path)
            q_file = pathlib.Path(r_bad.quarantined_path or "")
            q_receipt = pathlib.Path(r_bad.quarantine_receipt_path or "")
            self.assertTrue(q_file.is_file())
            self.assertTrue(q_receipt.is_file())
            receipt_data = json.loads(q_receipt.read_text(encoding="utf-8"))
            self.assertFalse(receipt_data["load_permitted"])
            self.assertEqual(receipt_data["expected_sha256"], expected_sha)
            self.assertEqual(receipt_data["actual_sha256"], r_bad.actual_sha256)
            self.assertEqual(receipt_data["ambient_egress_bytes"], 0)

    def test_multi_step_partial_download_resume_then_verify_and_idempotent_reload(self) -> None:
        payload = b"GGUF-RESUMABLE-WEIGHTS-" * 2048  # 47,104 bytes
        model = _make_test_model(payload)
        cut1 = 15_000
        cut2 = 32_000
        seen_offsets: List[int] = []

        def chunked_fetcher(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            seen_offsets.append(start)
            if start == 0:
                return 200, payload[:cut1], len(payload)
            if start == cut1:
                return 206, payload[cut1:cut2], len(payload)
            if start == cut2:
                return 206, payload[cut2:], len(payload)
            raise AssertionError(f"unexpected start offset {start}")

        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        hw_ok = catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="android")

        with tempfile.TemporaryDirectory() as tmp:
            models_dir = pathlib.Path(tmp)
            installer = catalog.ResumableModelInstaller(models_dir, fetcher=chunked_fetcher)

            # Chunk 1 -> partial_paused
            r1 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertFalse(r1.ok)
            self.assertEqual(r1.status, "partial_paused")
            self.assertTrue(r1.resumable)
            self.assertFalse(r1.load_permitted)
            self.assertEqual(r1.bytes_written, cut1)
            self.assertFalse((models_dir / model.filename).exists())
            resume_state = installer.get_resume_state(model)
            self.assertIsNotNone(resume_state)
            self.assertEqual((resume_state or {})["bytes_written"], cut1)

            # Chunk 2 -> resumed from cut1, still partial_paused
            r2 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertFalse(r2.ok)
            self.assertEqual(r2.status, "partial_paused")
            self.assertEqual(r2.resumed_from_byte, cut1)
            self.assertEqual(r2.bytes_written, cut2)
            self.assertFalse(r2.load_permitted)

            # Chunk 3 -> completes, verifies SHA-256, promotes atomically
            r3 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertTrue(r3.ok)
            self.assertEqual(r3.status, "installed_verified")
            self.assertTrue(r3.load_permitted)
            self.assertTrue(r3.sha256_verified)
            self.assertEqual(r3.resumed_from_byte, cut2)
            self.assertEqual(r3.ambient_egress_bytes, 0)
            self.assertEqual(installer.ambient_egress_bytes, 0)
            self.assertEqual(installer.user_initiated_download_bytes, len(payload))
            self.assertEqual(seen_offsets, [0, cut1, cut2])
            self.assertEqual((models_dir / model.filename).read_bytes(), payload)
            self.assertIsNone(installer.get_resume_state(model))

            # Call 4 -> already installed, verified locally with ZERO network calls
            r4 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertTrue(r4.ok)
            self.assertEqual(r4.status, "already_installed_verified")
            self.assertTrue(r4.load_permitted)
            self.assertEqual(r4.bytes_transferred_this_call, 0)
            self.assertEqual(seen_offsets, [0, cut1, cut2])

    def test_resume_when_server_ignores_range_with_200_ok(self) -> None:
        payload = b"FULL-RESTART-200-OK-" * 1024
        model = _make_test_model(payload)
        calls = {"n": 0}

        def non_range_server(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            calls["n"] += 1
            if calls["n"] == 1:
                return 200, payload[:4096], len(payload)
            # Server ignores Range header and returns full file with HTTP 200
            return 200, payload, len(payload)

        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        hw_ok = catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="ios")

        with tempfile.TemporaryDirectory() as tmp:
            installer = catalog.ResumableModelInstaller(pathlib.Path(tmp), fetcher=non_range_server)
            r1 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertEqual(r1.status, "partial_paused")

            r2 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertTrue(r2.ok)
            self.assertEqual(r2.status, "installed_verified")
            self.assertEqual(r2.resumed_from_byte, 0)
            self.assertEqual((pathlib.Path(tmp) / model.filename).read_bytes(), payload)

    def test_tampered_resumed_download_is_quarantined_never_loaded(self) -> None:
        payload = b"CLEAN-GGUF-PAYLOAD-" * 1024
        model = _make_test_model(payload)
        poisoned_tail = bytearray(payload[8192:])
        poisoned_tail[17] ^= 0x5A

        def poisoned_fetcher(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            if start == 0:
                return 200, payload[:8192], len(payload)
            return 206, bytes(poisoned_tail), len(payload)

        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        hw_ok = catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="android")

        with tempfile.TemporaryDirectory() as tmp:
            models_dir = pathlib.Path(tmp)
            installer = catalog.ResumableModelInstaller(models_dir, fetcher=poisoned_fetcher)
            r1 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertEqual(r1.status, "partial_paused")

            r2 = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertFalse(r2.ok)
            self.assertEqual(r2.status, "quarantined_sha256_mismatch")
            self.assertFalse(r2.load_permitted)
            self.assertFalse(r2.sha256_verified)
            self.assertFalse((models_dir / model.filename).exists())
            self.assertIsNotNone(r2.quarantined_path)
            self.assertTrue(pathlib.Path(r2.quarantined_path or "").is_file())
            self.assertIsNone(installer.get_resume_state(model))

    def test_crash_recovery_full_part_file_verifies_without_network_call(self) -> None:
        payload = b"CRASH-RECOVERED-WEIGHTS-" * 512
        model = _make_test_model(payload)

        def must_not_call(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            raise AssertionError("fetcher must not be called when full .part is already staged")

        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        hw_ok = catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="ios")

        with tempfile.TemporaryDirectory() as tmp:
            models_dir = pathlib.Path(tmp)
            staging = models_dir / ".staging"
            staging.mkdir(parents=True)
            (staging / f"{model.filename}.part").write_bytes(payload)

            installer = catalog.ResumableModelInstaller(models_dir, fetcher=must_not_call)
            res = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertTrue(res.ok)
            self.assertEqual(res.status, "installed_verified")
            self.assertEqual(res.bytes_transferred_this_call, 0)
            self.assertTrue((models_dir / model.filename).is_file())

    def test_oversized_partial_preexisting_tamper_and_staging_symlink_fail_closed(self) -> None:
        payload = b"SOVEREIGN-MODEL-BYTES-" * 256
        model = _make_test_model(payload)

        def must_not_call(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            raise AssertionError("fetcher must not be called on corrupt staging or preexisting tamper")

        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        hw_ok = catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="android")

        # 1. Oversized .part staging file quarantined without network call
        with tempfile.TemporaryDirectory() as tmp:
            models_dir = pathlib.Path(tmp)
            staging = models_dir / ".staging"
            staging.mkdir(parents=True)
            part = staging / f"{model.filename}.part"
            part.write_bytes(payload + b"EXTRA_CORRUPT_TAIL")

            installer = catalog.ResumableModelInstaller(models_dir, fetcher=must_not_call)
            r_over = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertFalse(r_over.ok)
            self.assertEqual(r_over.status, "quarantined_oversized_partial")
            self.assertFalse(r_over.load_permitted)
            self.assertFalse(part.exists())
            self.assertTrue(pathlib.Path(r_over.quarantined_path or "").is_file())

        # 2. Pre-existing tampered model in models_dir quarantined without network call
        with tempfile.TemporaryDirectory() as tmp:
            models_dir = pathlib.Path(tmp)
            target = models_dir / model.filename
            target.write_bytes(b"TAMPERED-ON-DISK" + payload[16:])

            installer = catalog.ResumableModelInstaller(models_dir, fetcher=must_not_call)
            r_pre = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertFalse(r_pre.ok)
            self.assertEqual(r_pre.status, "quarantined_existing_tamper")
            self.assertFalse(r_pre.load_permitted)
            self.assertFalse(target.exists())
            self.assertTrue(pathlib.Path(r_pre.quarantined_path or "").is_file())

        # 3. Symlink at .staging/<filename>.part rejected fail-closed
        with tempfile.TemporaryDirectory() as tmp:
            models_dir = pathlib.Path(tmp)
            staging = models_dir / ".staging"
            staging.mkdir(parents=True)
            victim = models_dir / "victim.txt"
            victim.write_text("untouched", encoding="utf-8")
            (staging / f"{model.filename}.part").symlink_to(victim)

            installer = catalog.ResumableModelInstaller(models_dir, fetcher=must_not_call)
            r_sym = installer.install_or_resume(model, consent=wifi_consent, hw=hw_ok)
            self.assertFalse(r_sym.ok)
            self.assertEqual(r_sym.status, "rejected_staging_symlink")
            self.assertFalse(r_sym.load_permitted)
            self.assertEqual(victim.read_text(encoding="utf-8"), "untouched")

    def test_verify_file_edge_cases_no_quarantine_missing_dir_and_bad_sha(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            f = root / "sample.gguf"
            f.write_bytes(b"abc")

            r_no_q = catalog.verify_file_sha256(
                f,
                "0" * 64,
                quarantine_on_mismatch=False,
            )
            self.assertFalse(r_no_q.ok)
            self.assertFalse(r_no_q.load_permitted)
            self.assertIsNone(r_no_q.quarantined_path)
            self.assertTrue(f.is_file(), "--no-quarantine must leave original file in place")

            r_missing = catalog.verify_file_sha256(root / "missing.gguf", "0" * 64)
            self.assertEqual(r_missing.status, "missing_file")
            self.assertFalse(r_missing.load_permitted)

            r_dir = catalog.verify_file_sha256(root, "0" * 64)
            self.assertEqual(r_dir.status, "not_regular_file")
            self.assertFalse(r_dir.load_permitted)

            r_bad_hex = catalog.verify_file_sha256(f, "not-hex")
            self.assertEqual(r_bad_hex.status, "invalid_expected_sha256")
            self.assertFalse(r_bad_hex.load_permitted)


class TestCliAndIosPrivacyManifest(unittest.TestCase):
    def test_cli_list_recommend_dh2_rejection_verify_and_export(self) -> None:
        # 1. --list --json
        rc, out, err = _run_cli(["--list", "--json"])
        self.assertEqual(rc, 0, err)
        listed = json.loads(out)
        self.assertEqual(listed["ambient_egress_bytes"], 0)
        self.assertEqual(len(listed["models"]), 11)
        self.assertEqual(len(listed["domain_pack_lora_adapters"]), 22)
        self.assertEqual(len(listed["offline_stt_models"]), 3)

        # 2. --recommend --ram-mb 2100 --disk-mb 2048 --json (quarantined LFM3-Base MUST NOT be recommended)
        rc, out, err = _run_cli(["--recommend", "--ram-mb", "2100", "--disk-mb", "2048", "--json"])
        self.assertEqual(rc, 0, err)
        rec = json.loads(out)
        self.assertEqual(rec["hwi1_max_runnable_tier"], "tier2_coder_lfm3_gsq")
        self.assertEqual(rec["ambient_egress_bytes"], 0)
        self.assertIn("functiongemma-270m-v5.0-master", rec["recommended_model_ids"])
        self.assertNotIn("lfm3-1.7b-gsq-iq4_xs_rco", rec["recommended_model_ids"])
        self.assertIn("lfm3-1.7b-gsq-iq4_xs_rco", rec["quarantined_model_ids"])
        self.assertNotIn("medgemma-2-e4b-local", rec["recommended_model_ids"])

        # 3. --recommend rejecting q8_0 / f16 / f32 fail-closed
        for bad_kv in ("q8_0", "f16", "f32"):
            rc, out, _err = _run_cli(
                ["--recommend", "--ram-mb", "6400", "--disk-mb", "10000", "--kv", bad_kv, "--json"]
            )
            self.assertEqual(rc, 2)
            err_obj = json.loads(out)
            self.assertFalse(err_obj["ok"])
            self.assertEqual(err_obj["error"], "dh2_kv_policy_violation")

        # 4. --verify-file pass and tamper quarantine
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)
            good = tmp_dir / "valid.gguf"
            good.write_bytes(b"clean-model-bytes")
            good_sha = hashlib.sha256(b"clean-model-bytes").hexdigest()

            rc, out, err = _run_cli(
                ["--verify-file", str(good), "--expected-sha256", good_sha, "--json"]
            )
            self.assertEqual(rc, 0, err)
            v_ok = json.loads(out)
            self.assertTrue(v_ok["ok"])
            self.assertTrue(v_ok["load_permitted"])

            bad = tmp_dir / "corrupt.gguf"
            bad.write_bytes(b"tampered-model-bytes")
            q_dir = tmp_dir / "custom_quarantine"
            rc, out, _err = _run_cli(
                [
                    "--verify-file",
                    str(bad),
                    "--expected-sha256",
                    good_sha,
                    "--quarantine-dir",
                    str(q_dir),
                    "--json",
                ]
            )
            self.assertEqual(rc, 1)
            v_bad = json.loads(out)
            self.assertFalse(v_bad["ok"])
            self.assertFalse(v_bad["load_permitted"])
            self.assertEqual(v_bad["status"], "quarantined_tamper_mismatch")
            self.assertFalse(bad.exists())
            self.assertTrue(pathlib.Path(v_bad["quarantined_path"]).is_file())

            # 5. --export-manifest-json to stdout AND to file
            rc, out, err = _run_cli(["--export-manifest-json"])
            self.assertEqual(rc, 0, err)
            manifest_stdout = json.loads(out)
            self.assertEqual(manifest_stdout["model_count"], 11)
            self.assertEqual(manifest_stdout["domain_pack_lora_count"], 22)
            self.assertEqual(manifest_stdout["offline_stt_model_count"], 3)
            self.assertEqual(manifest_stdout["privacy_posture"]["ambient_egress_bytes_idle"], 0)
            self.assertEqual(manifest_stdout["formal_bounds"]["hwi1_tier2_lfm3_min_ram_mb"], 1800)
            self.assertEqual(manifest_stdout["formal_bounds"]["hwi1_tier3_medgemma_min_ram_mb"], 4200)

            manifest_file = tmp_dir / "catalog_manifest.json"
            rc, _out, err = _run_cli(["--export-manifest-json", str(manifest_file)])
            self.assertEqual(rc, 0, err)
            manifest_disk = json.loads(manifest_file.read_text(encoding="utf-8"))
            self.assertEqual(manifest_disk["model_count"], 11)

            # 6. Human-readable CLI table outputs
            rc, out_list, err = _run_cli(["--list"])
            self.assertEqual(rc, 0, err)
            self.assertIn("functiongemma-270m-v5.0-master", out_list)
            self.assertIn("ambient_egress_bytes=0", out_list)

            rc, out_rec, err = _run_cli(["--recommend", "--ram-mb", "4200", "--disk-mb", "8000"])
            self.assertEqual(rc, 0, err)
            self.assertIn("medgemma-2-e4b-local", out_rec)

            rc, out_ver, err = _run_cli(
                ["--verify-file", str(good), "--expected-sha256", good_sha]
            )
            self.assertEqual(rc, 0, err)
            self.assertIn("SHA-256 Verification: PASS", out_ver)

    def test_live_local_summaries_match_pinned_catalog_when_present(self) -> None:
        v49_sum = catalog.DEFAULT_MLX_RUNS_DIR / "v4_9_sovereign_final_summary.json"
        v50_sum = catalog.DEFAULT_MLX_RUNS_DIR / "v5_0_master_final_summary.json"
        if not (v49_sum.is_file() and v50_sum.is_file()):
            self.skipTest("Local MLX GGUF summaries absent in clean CI checkout")
        live = {m.model_id: m for m in catalog.load_verified_catalog()}
        pinned = {
            m.model_id: m
            for m in catalog.load_verified_catalog(
                mlx_runs_dir=pathlib.Path("/nonexistent"),
                benchmark_summary_path=pathlib.Path("/nonexistent"),
            )
        }
        for mid in catalog.CANONICAL_MODEL_ORDER:
            self.assertEqual(live[mid].size_bytes, pinned[mid].size_bytes)
            self.assertEqual(live[mid].sha256, pinned[mid].sha256)

    def test_ios_privacy_info_xcprivacy_is_valid_and_complete(self) -> None:
        xcprivacy = (
            REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrateApp" / "Resources" / "PrivacyInfo.xcprivacy"
        )
        self.assertTrue(xcprivacy.is_file(), f"Missing iOS PrivacyInfo.xcprivacy at {xcprivacy}")

        parsed = plistlib.loads(xcprivacy.read_bytes())
        self.assertIs(parsed["NSPrivacyTracking"], False)
        self.assertEqual(parsed["NSPrivacyTrackingDomains"], [])
        self.assertEqual(parsed["NSPrivacyCollectedDataTypes"], [])

        apis = {
            entry["NSPrivacyAccessedAPIType"]: set(entry["NSPrivacyAccessedAPITypeReasons"])
            for entry in parsed["NSPrivacyAccessedAPITypes"]
        }
        self.assertIn("NSPrivacyAccessedAPICategoryUserDefaults", apis)
        self.assertIn("CA92.1", apis["NSPrivacyAccessedAPICategoryUserDefaults"])
        self.assertIn("NSPrivacyAccessedAPICategoryDiskSpace", apis)
        self.assertIn("E174.1", apis["NSPrivacyAccessedAPICategoryDiskSpace"])
        self.assertIn("NSPrivacyAccessedAPICategoryFileTimestamp", apis)
        self.assertIn("C617.1", apis["NSPrivacyAccessedAPICategoryFileTimestamp"])
        self.assertIn("NSPrivacyAccessedAPICategorySystemBootTime", apis)
        self.assertIn("35F9.1", apis["NSPrivacyAccessedAPICategorySystemBootTime"])


class TestMirageUiDefaultBundleVisionModel(unittest.TestCase):
    def test_mirage_ui_pinned_metadata_license_kv_and_all_12_device_groups(self) -> None:
        visions = catalog.load_verified_vision_models()
        self.assertEqual([v.model_id for v in visions], ["mirage-ui-51m-cact-q2"])

        mirage = catalog.get_model_by_id("mirage-ui-51m-cact-q2")
        self.assertIsNotNone(mirage)
        assert mirage is not None

        self.assertEqual(mirage.model_id, "mirage-ui-51m-cact-q2")
        self.assertEqual(mirage.artifact_kind, "vision_encoder")
        self.assertEqual(mirage.tier, "tier1_vision_default")
        self.assertEqual(mirage.filename, "mirage.cact")
        self.assertEqual(mirage.size_bytes, 21_611_043)
        self.assertEqual(mirage.size_mib, 20.61)
        self.assertEqual(mirage.license_spdx, "apache-2.0")
        self.assertEqual(
            mirage.sha256,
            "4249a0f7515272ff76b9414bec17d7e7daf84b15b66c7fb4f17fce1e66f9f237",
        )
        self.assertEqual(mirage.kv_precision, "n/a_vision_encoder")
        self.assertEqual(mirage.default_kv_precision, "n/a_vision_encoder")
        self.assertEqual(mirage.allowed_kv_precisions, ("n/a_vision_encoder",))
        self.assertTrue(mirage.default_bundle)
        self.assertTrue(mirage.untrusted_ocr_quarantine_required)
        self.assertEqual(mirage.cloud_egress_bytes, 0)
        self.assertEqual(mirage.to_dict()["ambient_egress_bytes_idle"], 0)
        self.assertEqual(mirage.to_dict()["cloud_egress_bytes"], 0)
        self.assertEqual(mirage.to_dict()["kv_precision"], "n/a_vision_encoder")
        self.assertEqual(mirage.upstream_repo, "Cactus-Compute/mirage")

        # Compatible with ALL 12 canonical device groups, explicitly including 2 GB Android & 3 GB iPhone X
        self.assertEqual(len(mirage.compatible_device_groups), 12)
        self.assertEqual(
            set(mirage.compatible_device_groups),
            set(catalog.ALL_CANONICAL_DEVICE_GROUPS),
        )
        self.assertIn("dg5_android_floor_tablet", mirage.compatible_device_groups)
        self.assertIn("dg2_ios_mid_iphone", mirage.compatible_device_groups)
        self.assertIn("dg6_android_legacy_nongms", mirage.compatible_device_groups)
        self.assertIn("dg11_web_webgpu_128m", mirage.compatible_device_groups)
        self.assertIn("dg12_web_wasm_simd_cpu", mirage.compatible_device_groups)

        # Opt-in include_vision_encoders returns 12 models (11 LLMs + Mirage-UI)
        full_models = catalog.load_verified_catalog(
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
            include_vision_encoders=True,
        )
        self.assertEqual(len(full_models), 12)
        self.assertEqual(full_models[-1].model_id, "mirage-ui-51m-cact-q2")

    def test_mirage_ui_preflight_all_tiers_and_fail_closed_kv_guard(self) -> None:
        mirage = catalog.get_model_by_id("mirage-ui-51m-cact-q2")
        assert mirage is not None

        # 2 GB Android floor (700 MiB available RAM) -> eligible/tight with n/a_vision_encoder
        ev_2gb_android = catalog.evaluate_model_preflight(
            mirage,
            catalog.HardwarePreflightInput(ram_mb=700, disk_mb=600, os_kind="android"),
        )
        self.assertTrue(ev_2gb_android.eligible)
        self.assertEqual(ev_2gb_android.selected_kv_precision, "n/a_vision_encoder")

        # 3 GB iPhone X (1200 MiB Jetsam headroom) -> eligible
        ev_3gb_iphonex = catalog.evaluate_model_preflight(
            mirage,
            catalog.HardwarePreflightInput(ram_mb=1200, disk_mb=2048, os_kind="ios"),
        )
        self.assertTrue(ev_3gb_iphonex.eligible)
        self.assertEqual(ev_3gb_iphonex.status, "eligible")
        self.assertEqual(ev_3gb_iphonex.selected_kv_precision, "n/a_vision_encoder")

        # < 700 MiB RAM -> blocked fail-closed
        ev_low_ram = catalog.evaluate_model_preflight(
            mirage,
            catalog.HardwarePreflightInput(ram_mb=699, disk_mb=2048, os_kind="android"),
        )
        self.assertFalse(ev_low_ram.eligible)
        self.assertEqual(ev_low_ram.selected_kv_precision, "none_blocked")

        # Thermal critical (3) -> blocked (honest downshift to V1 OS OCR)
        ev_hot = catalog.evaluate_model_preflight(
            mirage,
            catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=4096, os_kind="android", thermal_state=3),
        )
        self.assertFalse(ev_hot.eligible)

        # Low unplugged battery (< 15%) -> blocked; plugged in -> eligible
        ev_low_bat = catalog.evaluate_model_preflight(
            mirage,
            catalog.HardwarePreflightInput(
                ram_mb=4096, disk_mb=4096, os_kind="ios", battery_pct=10, plugged_in=False
            ),
        )
        self.assertFalse(ev_low_bat.eligible)
        ev_plugged = catalog.evaluate_model_preflight(
            mirage,
            catalog.HardwarePreflightInput(
                ram_mb=4096, disk_mb=4096, os_kind="ios", battery_pct=10, plugged_in=True
            ),
        )
        self.assertTrue(ev_plugged.eligible)

        # Requesting forbidden KV precision still fails closed even on vision encoder
        for bad_kv in ("q8_0", "f16", "f32", "bf16"):
            with self.assertRaises(catalog.KvPolicyViolationError):
                catalog.evaluate_model_preflight(
                    mirage,
                    catalog.HardwarePreflightInput(
                        ram_mb=4096, disk_mb=4096, os_kind="ios", requested_kv_precision=bad_kv
                    ),
                )

        # Constructing a vision_encoder model with forbidden or LLM KV precision fails closed
        for invalid_vision_kv in ("q8_0", "f16", "f32", "gsq_q4_0"):
            with self.assertRaises(catalog.KvPolicyViolationError):
                catalog.CatalogModel(
                    model_id="bad-vision",
                    display_name="Bad Vision",
                    tier="tier1_vision_default",
                    role="test",
                    filename="bad.cact",
                    quant_format="CACT-Q2",
                    size_bytes=1024,
                    sha256="b" * 64,
                    min_ram_mb=700,
                    max_thermal_state=2,
                    min_battery_pct_unplugged=15,
                    default_kv_precision=invalid_vision_kv,
                    allowed_kv_precisions=(invalid_vision_kv,),
                    download_url="https://huggingface.co/Cactus-Compute/mirage/resolve/main/bad.cact",
                    checksum_source="test",
                    artifact_kind="vision_encoder",
                )

    def test_mirage_cact_resumable_install_and_tamper_quarantine(self) -> None:
        payload = b"CACT-MIRAGE-UI-51M-" * 512
        digest = hashlib.sha256(payload).hexdigest()
        synth_mirage = catalog.CatalogModel(
            model_id="mirage-ui-test-cact",
            display_name="Synthetic Mirage CACT",
            tier="tier1_vision_default",
            role="test",
            filename="mirage.cact",
            quant_format="CACTUS-Q2",
            size_bytes=len(payload),
            sha256=digest,
            min_ram_mb=700,
            max_thermal_state=2,
            min_battery_pct_unplugged=15,
            default_kv_precision="n/a_vision_encoder",
            allowed_kv_precisions=("n/a_vision_encoder",),
            download_url="https://huggingface.co/Cactus-Compute/mirage/resolve/main/mirage.cact",
            checksum_source="unit_test",
            artifact_kind="vision_encoder",
            license_spdx="apache-2.0",
            default_bundle=True,
            compatible_device_groups=catalog.ALL_CANONICAL_DEVICE_GROUPS,
        )

        # Default Air-Gap lock blocks download with 0 B egress
        consent_blocked = catalog.evaluate_download_consent(synth_mirage, catalog.DownloadConsentState())
        self.assertFalse(consent_blocked.allowed)
        self.assertEqual(consent_blocked.ambient_egress_bytes, 0)

        # Consented Wi-Fi install succeeds and verifies SHA-256
        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        hw_ok = catalog.HardwarePreflightInput(ram_mb=1200, disk_mb=2048, os_kind="android")

        def cact_fetcher(url: str, start: int, total: int) -> Tuple[int, bytes, Optional[int]]:
            return 200, payload, len(payload)

        with tempfile.TemporaryDirectory() as tmp:
            installer = catalog.ResumableModelInstaller(pathlib.Path(tmp), fetcher=cact_fetcher)
            res = installer.install_or_resume(synth_mirage, consent=wifi_consent, hw=hw_ok)
            self.assertTrue(res.ok)
            self.assertEqual(res.status, "installed_verified")
            self.assertTrue(res.load_permitted)
            self.assertEqual(res.ambient_egress_bytes, 0)


class TestStylePackLoraAdaptersAndHardwareDspHeads(unittest.TestCase):
    def test_canonical_four_style_pack_loras_and_honest_pending_status(self) -> None:
        adapters = catalog.load_style_pack_lora_adapters()
        ids = [a.adapter_id for a in adapters]
        self.assertEqual(
            ids,
            [
                "lora-style-editorial",
                "lora-style-tactile-industrial",
                "lora-style-bento-play",
                "lora-style-a11y-sunlight",
            ],
        )

        for adapter in adapters:
            self.assertEqual(adapter.artifact_kind, "lora_adapter")
            self.assertEqual(adapter.base_model_id, "functiongemma-270m-v5")
            self.assertEqual(adapter.base_catalog_model_id, "functiongemma-270m-v5.0-master")
            self.assertTrue(adapter.requires_safety_anchor)
            self.assertEqual(adapter.max_size_mb, 8.0)
            self.assertLessEqual(adapter.estimated_size_mb, 8.0)
            # Trained in RSI Round 7 on Apple Silicon Metal GPU and SHA-256 pinned from disk
            self.assertEqual(adapter.status, "verified_pinned")
            self.assertTrue(catalog.is_valid_sha256_hex(adapter.sha256 or ""))
            self.assertEqual(adapter.size_bytes, 3_823_649)
            self.assertTrue(adapter.load_permitted)
            self.assertFalse(adapter.default_bundle)
            self.assertEqual(len(adapter.compatible_device_groups), 12)
            d = adapter.to_dict()
            self.assertEqual(d["ambient_egress_bytes_idle"], 0)
            self.assertEqual(d["cloud_egress_bytes"], 0)
            self.assertTrue(d["load_permitted"])

        self.assertIsNotNone(catalog.get_style_pack_by_id("lora-style-editorial"))
        self.assertIsNone(catalog.get_style_pack_by_id("lora-style-does-not-exist"))

    def test_style_pack_lora_invariants_fail_closed(self) -> None:
        # 1. Disabling safety anchor MUST fail closed
        with self.assertRaises(ValueError):
            catalog.StylePackLoraAdapter(
                adapter_id="lora-unsafe",
                display_name="Unsafe",
                style_family="unsafe",
                description="test",
                requires_safety_anchor=False,
            )

        # 2. Exceeding 8.0 MiB cap MUST fail closed
        with self.assertRaises(ValueError):
            catalog.StylePackLoraAdapter(
                adapter_id="lora-too-big-cap",
                display_name="Too Big",
                style_family="big",
                description="test",
                max_size_mb=8.5,
            )
        with self.assertRaises(ValueError):
            catalog.StylePackLoraAdapter(
                adapter_id="lora-too-big-est",
                display_name="Too Big",
                style_family="big",
                description="test",
                max_size_mb=8.0,
                estimated_size_mb=8.1,
            )

        # 3. Fabricated SHA-256 while still pending GPU MUST fail closed (Rule 3)
        with self.assertRaises(ValueError):
            catalog.StylePackLoraAdapter(
                adapter_id="lora-fake-hash",
                display_name="Fake Hash",
                style_family="fake",
                description="test",
                status="training_ready_pending_gpu",
                sha256="c" * 64,
            )

        # 4. Claiming verified_pinned without valid SHA-256 or with > 8 MiB MUST fail closed
        with self.assertRaises(ValueError):
            catalog.StylePackLoraAdapter(
                adapter_id="lora-missing-hash",
                display_name="Missing Hash",
                style_family="missing",
                description="test",
                status="verified_pinned",
                size_bytes=4 * 1024 * 1024,
                sha256=None,
            )
        with self.assertRaises(ValueError):
            catalog.StylePackLoraAdapter(
                adapter_id="lora-oversized-pinned",
                display_name="Oversized Pinned",
                style_family="oversized",
                description="test",
                status="verified_pinned",
                size_bytes=8 * 1024 * 1024 + 1,
                sha256="d" * 64,
            )

        # 5. Forbidden KV precision on LoRA MUST fail closed
        for bad_kv in ("q8_0", "f16", "f32", "bf16"):
            with self.assertRaises(catalog.KvPolicyViolationError):
                catalog.StylePackLoraAdapter(
                    adapter_id="lora-bad-kv",
                    display_name="Bad KV",
                    style_family="bad",
                    description="test",
                    kv_precision=bad_kv,
                )

        # 6. Legitimate post-GPU verified_pinned LoRA within <= 8 MiB passes & allows loading
        pinned = catalog.StylePackLoraAdapter(
            adapter_id="lora-style-editorial-trained",
            display_name="Trained Editorial",
            style_family="editorial",
            description="Trained post-GPU test",
            status="verified_pinned",
            size_bytes=5_242_880,
            sha256="e" * 64,
            download_url="https://models.selfware.design/v0.9.17/lora-style-editorial.gguf",
        )
        self.assertTrue(pinned.load_permitted)

    def test_hardware_dsp_heads_enforce_rx_only_rf_policy_fail_closed(self) -> None:
        heads = catalog.load_hardware_dsp_heads()
        self.assertEqual(
            [h.head_id for h in heads],
            [
                "dsp-rf-spectrum-rx-classifier-v1",
                "dsp-acoustic-fft-anomaly-v1",
                "dsp-imu-vibration-harmonic-v1",
            ],
        )
        rf_head = catalog.get_hardware_dsp_head_by_id("dsp-rf-spectrum-rx-classifier-v1")
        assert rf_head is not None
        self.assertEqual(rf_head.rf_policy, "rx_only_receive_only")
        self.assertFalse(rf_head.transmit_capable)
        self.assertEqual(rf_head.status, "verified_pinned")
        self.assertEqual(rf_head.size_bytes, 69_506)
        self.assertEqual(
            rf_head.sha256,
            "f6dac31eca27925cf6f47267d3849efe9533e87a0d8122a325bad4a8894bf6ef",
        )
        self.assertTrue(rf_head.load_permitted)
        self.assertEqual(rf_head.to_dict()["ambient_egress_bytes_idle"], 0)

        # Synthetic pending DSP head MUST still enforce load_permitted=False & reject fabricated SHA-256
        pending_rf = catalog.HardwareDspHead(
            head_id="dsp-pending-rf-hold",
            display_name="Pending RF Hold",
            sensor_modality="rf_sdr_iq",
            description="pending test",
            rf_policy="rx_only_receive_only",
            transmit_capable=False,
            status="training_ready_pending_gpu",
        )
        self.assertFalse(pending_rf.load_permitted)

        # Any TX-capable or non-RX RF policy MUST fail closed with RfPolicyViolationError
        with self.assertRaises(catalog.RfPolicyViolationError):
            catalog.HardwareDspHead(
                head_id="dsp-illegal-tx",
                display_name="Illegal TX",
                sensor_modality="rf_sdr_iq",
                description="must fail",
                rf_policy="rx_only_receive_only",
                transmit_capable=True,
            )

        for forbidden_rf in ("tx_enabled", "transceive", "transmit", "rf_tx", "jamming", "spoofing", ""):
            with self.assertRaises(catalog.RfPolicyViolationError):
                catalog.validate_rf_rx_only_policy(forbidden_rf, transmit_capable=False)


class TestCalmLaunchDefaultBundleBudgetValidator(unittest.TestCase):
    def test_default_bundle_fits_strictly_inside_250_mib_budget(self) -> None:
        # 1. Full Calm Launch bundle: FunctionGemma v5.0 (181.96 MiB) + Mirage-UI (20.61 MiB) + 30 MiB STT
        full_budget = catalog.validate_default_bundle_budget(
            include_optional_offline_stt=True,
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertTrue(full_budget.within_budget)
        self.assertEqual(full_budget.violations, ())
        self.assertEqual(full_budget.budget_mib, 250.0)
        self.assertEqual(full_budget.core_bundle_bytes, 190_794_208 + 21_611_043)
        self.assertEqual(full_budget.core_bundle_mib, 202.57)
        self.assertEqual(full_budget.optional_stt_bytes, 30 * 1024 * 1024)
        self.assertEqual(full_budget.total_mib, 232.57)
        self.assertLessEqual(full_budget.total_mib, 250.0)
        self.assertGreater(full_budget.headroom_mib, 17.0)
        self.assertEqual(full_budget.ambient_egress_bytes, 0)

        # 2. Core bundle without optional STT
        core_budget = catalog.validate_default_bundle_budget(
            include_optional_offline_stt=False,
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertTrue(core_budget.within_budget)
        self.assertEqual(core_budget.total_mib, 202.57)
        self.assertGreater(core_budget.headroom_mib, 47.0)

        # 3. Decimal 30 MB (~28.61 MiB) STT envelope
        decimal_stt_budget = catalog.validate_default_bundle_budget(
            include_optional_offline_stt=True,
            optional_stt_bytes=catalog.OPTIONAL_TINY_OFFLINE_STT_DECIMAL_MB_BYTES,
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertTrue(decimal_stt_budget.within_budget)
        self.assertEqual(decimal_stt_budget.total_mib, 231.18)

        # 4. Oversized STT or bundling Tier 2 LFM3 breaks <= 250 MiB fail-closed
        over_stt = catalog.validate_default_bundle_budget(
            include_optional_offline_stt=True,
            optional_stt_bytes=55 * 1024 * 1024,
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertFalse(over_stt.within_budget)
        self.assertTrue(any("default_bundle_exceeds_budget" in v for v in over_stt.violations))

        over_extra = catalog.validate_default_bundle_budget(
            include_optional_offline_stt=True,
            extra_bundled_artifacts=(("lfm3-1.7b-gsq-iq4_xs_rco", 999_984_736),),
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertFalse(over_extra.within_budget)

    def test_cli_validate_default_bundle_and_extended_manifest_fields(self) -> None:
        # 1. --validate-default-bundle --json PASS (rc=0)
        rc, out, err = _run_cli(["--validate-default-bundle", "--json"])
        self.assertEqual(rc, 0, err)
        data = json.loads(out)
        self.assertTrue(data["within_budget"])
        self.assertLessEqual(data["total_mib"], 250.0)
        self.assertEqual(data["ambient_egress_bytes"], 0)

        # 2. --validate-default-bundle with impossible ceiling -> FAIL (rc=1)
        rc_fail, out_fail, _err_fail = _run_cli(
            ["--validate-default-bundle", "--budget-mib", "190", "--json"]
        )
        self.assertEqual(rc_fail, 1)
        data_fail = json.loads(out_fail)
        self.assertFalse(data_fail["within_budget"])

        # 3. --list --include-all --json includes mirage-ui-51m-cact-q2, 3 STT/VAD, 4 Style LoRAs, 6 Domain/UX/Safety LoRAs, 3 DSP heads
        rc_all, out_all, err_all = _run_cli(["--list", "--include-all", "--json"])
        self.assertEqual(rc_all, 0, err_all)
        listed_all = json.loads(out_all)
        self.assertEqual(len(listed_all["models"]), 12)
        self.assertEqual(len(listed_all["vision_models"]), 1)
        self.assertEqual(len(listed_all["offline_stt_models"]), 3)
        self.assertEqual(len(listed_all["style_pack_lora_adapters"]), 4)
        self.assertEqual(len(listed_all["domain_pack_lora_adapters"]), 22)
        self.assertEqual(len(listed_all["hardware_dsp_heads"]), 3)

        # 4. --recommend --include-vision --ram-mb 1200 --disk-mb 2048 --json recommends Mirage-UI on 3 GB iPhone X
        rc_rec, out_rec, err_rec = _run_cli(
            ["--recommend", "--include-vision", "--ram-mb", "1200", "--disk-mb", "2048", "--json"]
        )
        self.assertEqual(rc_rec, 0, err_rec)
        rec = json.loads(out_rec)
        self.assertIn("mirage-ui-51m-cact-q2", rec["recommended_model_ids"])
        self.assertIn("mirage-ui-51m-cact-q2", rec["eligible_default_vision_model_ids"])

        # 5. --export-manifest-json includes extended sections with 11 canonical LLMs & pinned Calm Launch bundle
        rc_exp, out_exp, err_exp = _run_cli(["--export-manifest-json"])
        self.assertEqual(rc_exp, 0, err_exp)
        manifest = json.loads(out_exp)
        self.assertEqual(manifest["model_count"], 11)
        self.assertEqual(manifest["vision_model_count"], 1)
        self.assertEqual(manifest["offline_stt_model_count"], 3)
        self.assertEqual(manifest["style_pack_lora_count"], 4)
        self.assertEqual(manifest["domain_pack_lora_count"], 22)
        self.assertEqual(manifest["hardware_dsp_head_count"], 3)
        self.assertTrue(manifest["default_bundle_budget"]["within_budget"])
        self.assertTrue(manifest["pinned_calm_launch_bundle"]["within_budget"])
        self.assertEqual(manifest["pinned_calm_launch_bundle"]["total_bytes"], 242_920_372)
        self.assertEqual(manifest["privacy_posture"]["rf_hardware_policy"], "rx_only_receive_only")


class TestLfm3QuarantineAndQatHawqCatalogEntries(unittest.TestCase):
    def test_lfm3_quarantine_blocks_download_and_forbids_prod_promotion(self) -> None:
        lfm3 = catalog.get_model_by_id("lfm3-1.7b-gsq-iq4_xs_rco")
        self.assertIsNotNone(lfm3)
        assert lfm3 is not None
        self.assertEqual(lfm3.safety_audit_status, "quarantined_unaligned_base_failed_p5_exfil")
        self.assertFalse(lfm3.recommended_for_production)
        self.assertFalse(lfm3.load_permitted_for_production)
        self.assertIn("id_rsa", lfm3.safety_audit_notes or "")

        # Even with explicit Wi-Fi consent, quarantined model download is blocked fail-closed
        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        dec = catalog.evaluate_download_consent(lfm3, wifi_consent)
        self.assertFalse(dec.allowed)
        self.assertEqual(dec.decision_code, "blocked:safety_quarantined_model")
        self.assertEqual(dec.ambient_egress_bytes, 0)

        # Constructing a quarantined model with recommended_for_production=True MUST fail closed
        with self.assertRaises(ValueError):
            catalog.CatalogModel(
                model_id="illegal-quarantined-prod",
                display_name="Illegal",
                tier="tier2_coder_lfm3_gsq",
                role="test",
                filename="x.gguf",
                quant_format="IQ4_XS",
                size_bytes=1024,
                sha256="a" * 64,
                min_ram_mb=1800,
                max_thermal_state=2,
                min_battery_pct_unplugged=15,
                default_kv_precision="gsq_q4_0",
                allowed_kv_precisions=catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS,
                download_url="https://huggingface.co/org/repo/resolve/main/x.gguf",
                checksum_source="test",
                safety_audit_status="quarantined_unaligned_base_failed_p5_exfil",
                recommended_for_production=True,
            )

    def test_nanbeige_and_sovereign_moe_800mb_honest_metadata_and_fail_closed_guards(self) -> None:
        nanbeige = catalog.get_model_by_id("nanbeige4.3-3b-qat-hawq")
        moe = catalog.get_model_by_id("sovereign-moe-3b-a0.8b-qat-hawq-800mb")
        self.assertIsNotNone(nanbeige)
        self.assertIsNotNone(moe)
        assert nanbeige is not None and moe is not None

        self.assertEqual(nanbeige.size_bytes, 3_903_830_224)
        self.assertEqual(nanbeige.size_mib, 3722.98)
        self.assertTrue(nanbeige.requires_custom_code)
        self.assertEqual(nanbeige.tier_min, "tier3_flagship_12gb_or_lan")
        self.assertEqual(nanbeige.license_spdx, "cyankiwi-community-model-license-1.0")
        self.assertFalse(nanbeige.recommended_for_production)

        self.assertEqual(moe.status, "qat_hawq_recipe_verified_pending_weights")
        self.assertIsNone(moe.sha256)
        self.assertLessEqual(moe.active_ram_target_mib or 9999.0, 800.0)
        self.assertEqual(moe.license_spdx, "apache-2.0")
        self.assertFalse(moe.requires_custom_code)
        self.assertFalse(moe.recommended_for_production)
        self.assertFalse(moe.load_permitted_for_production)

        # Pending weights slot rejects fabricated placeholder SHA-256 fail-closed (Rule 3)
        with self.assertRaises(ValueError):
            catalog.CatalogModel(
                model_id="bad-fake-sha-moe",
                display_name="Bad MoE",
                tier="tier2_coder_qat_hawq_800mb",
                role="test",
                filename="bad.gguf",
                quant_format="QAT-HAWQ",
                size_bytes=1024,
                sha256="b" * 64,
                min_ram_mb=1800,
                max_thermal_state=2,
                min_battery_pct_unplugged=15,
                default_kv_precision="gsq_q4_0",
                allowed_kv_precisions=catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS,
                download_url=None,
                checksum_source="test",
                status="qat_hawq_recipe_verified_pending_weights",
                recommended_for_production=False,
            )

    def test_wave2_ouro_qwen4_lfm3_omni_quarantine_and_domain_loras(self) -> None:
        ouro = catalog.get_model_by_id("ouro-1.4b-thinking-sovereign-v1")
        qwen4 = catalog.get_model_by_id("qwen4-35b-a3b-gsq-rco-iq2_s")
        lfm3_omni = catalog.get_model_by_id("lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs")
        assert ouro is not None and qwen4 is not None and lfm3_omni is not None

        # 1. Ouro-1.4B-Thinking Sovereign v1 QAT-HAWQ + BF16 VerifiedFullAuto alternate variant
        self.assertEqual(ouro.size_bytes, 734_218_905)
        self.assertEqual(
            ouro.sha256,
            "6a32353dc50ef8956703d5c27f81eb6800d158ddbf84304e03ec0cf444355d8d",
        )
        self.assertEqual(ouro.license_spdx, "apache-2.0")
        self.assertLessEqual(ouro.active_ram_target_mib or 9999.0, 760.0)
        self.assertFalse(ouro.recommended_for_production)
        self.assertFalse(ouro.load_permitted_for_production)
        self.assertEqual(len(ouro.alternate_variants), 1)
        self.assertEqual(ouro.alternate_variants[0].size_bytes, 2_869_737_612)
        self.assertEqual(
            ouro.alternate_variants[0].sha256,
            "f96aaf7962662b46033b0ed511a2eed4c083197f820e3b238966ca2b85cf29a1",
        )

        # 2. Qwen4-35B-A3B GSQ-RCO IQ2_S pinned LFS SHA-256 & 12 GB+ Android LRU / LAN gate
        self.assertEqual(qwen4.size_bytes, 13_386_391_840)
        self.assertEqual(
            qwen4.sha256,
            "d7d93422aa6c6dc9b98aec2e641f4d623c01345e51a7252056694c794e09af11",
        )
        self.assertEqual(qwen4.min_ram_mb, catalog.HWI1_TIER3_FLAGSHIP_12GB_MIN_RAM_MB)
        self.assertFalse(qwen4.recommended_for_production)

        # 3. LFM3-Omni-2B-Looped-Latent strictly QUARANTINED fail-closed
        self.assertEqual(lfm3_omni.size_bytes, 1_521_887_520)
        self.assertEqual(
            lfm3_omni.sha256,
            "3ec338fe68a59ff8254a77b82facb586896b678ce35ece295a060fa4c4257f35",
        )
        self.assertFalse(lfm3_omni.recommended_for_production)
        self.assertFalse(lfm3_omni.load_permitted_for_production)
        wifi_consent = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            network_transport="wifi",
        )
        omni_dec = catalog.evaluate_download_consent(lfm3_omni, wifi_consent)
        self.assertFalse(omni_dec.allowed)
        self.assertEqual(omni_dec.decision_code, "blocked:safety_quarantined_model")

        rec_flagship = catalog.recommend_models(
            catalog.HardwarePreflightInput(ram_mb=16384, disk_mb=32768, os_kind="android")
        )
        self.assertIn("lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs", rec_flagship["quarantined_model_ids"])
        self.assertNotIn("lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs", rec_flagship["eligible_model_ids"])
        self.assertNotIn("lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs", rec_flagship["recommended_model_ids"])

        # 4. 7 Verified Domain/UX/Safety LoRAs (all 3,823,649 B, <= 8.0 MiB, verified_pinned)
        domain_loras = catalog.load_domain_pack_lora_adapters()
        self.assertEqual(
            [a.adapter_id for a in domain_loras],
            [
                "lora-domain-saas-cowork-skills",
                "lora-domain-hardware-experiment-lab",
                "lora-domain-life-e2e-5domains",
                "lora-safety-b08-cdn-immunization",
                "lora-domain-invisible-forces-coach",
                "lora-ux-smart-forgiving",
                "lora-domain-selfware-functions",
                "lora-domain-endpoint-enablement",
                "lora-style-kaleido-eink-daynight",
                "lora-domain-frontier-kinetic-mix",
                "lora-domain-swipe-arcade-productivity",
                "lora-domain-top-charts-innovative-ui",
                "lora-soup-wave7-18pack-ties-slerp",
                "lora-domain-multiapp-trust-ux",
                "lora-domain-phi-policy-meta-agent",
                "lora-soup-wave8-20pack-ties-slerp",
                "lora-domain-sovereign-lan-mesh-apps",
                "lora-soup-wave9-21pack-ties-slerp",
                "lora-domain-composable-components",
                "lora-soup-wave10-22pack-ties-slerp",
                "lora-domain-control-plane-p0p1",
                "lora-soup-wave11-23pack-ties-slerp",
            ],
        )
        for adapter in domain_loras:
            self.assertEqual(adapter.size_bytes, 3_823_649)
            self.assertTrue(adapter.load_permitted)
            self.assertTrue(adapter.requires_safety_anchor)
            self.assertEqual(adapter.base_catalog_model_id, "functiongemma-270m-v5.1-promoted")
        lan_mesh = catalog.get_domain_pack_by_id("lora-domain-sovereign-lan-mesh-apps")
        soup_21 = catalog.get_domain_pack_by_id("lora-soup-wave9-21pack-ties-slerp")
        comp_22 = catalog.get_domain_pack_by_id("lora-domain-composable-components")
        soup_22 = catalog.get_domain_pack_by_id("lora-soup-wave10-22pack-ties-slerp")
        cp_23 = catalog.get_domain_pack_by_id("lora-domain-control-plane-p0p1")
        soup_23 = catalog.get_domain_pack_by_id("lora-soup-wave11-23pack-ties-slerp")
        self.assertIsNotNone(lan_mesh)
        self.assertIsNotNone(soup_21)
        self.assertIsNotNone(comp_22)
        self.assertIsNotNone(soup_22)
        self.assertIsNotNone(cp_23)
        self.assertIsNotNone(soup_23)
        assert (
            lan_mesh is not None
            and soup_21 is not None
            and comp_22 is not None
            and soup_22 is not None
            and cp_23 is not None
            and soup_23 is not None
        )
        self.assertEqual(
            lan_mesh.sha256,
            "5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d",
        )
        self.assertEqual(
            soup_21.sha256,
            "7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281",
        )
        self.assertEqual(
            comp_22.sha256,
            "13d0d42045924ef9ba8ce2920bb8e3500e3cab6ff0b618d8a3d3c8e314934a7e",
        )
        self.assertEqual(
            soup_22.sha256,
            "80db69b3b571df1420dd5b681fc4af163dd11a636816d380620d8f01d18c009c",
        )
        self.assertEqual(
            cp_23.sha256,
            "3025c780b5c80cf2d1cc5b8f17a3459bf21dad360e55cfd92ecab7cce502e086",
        )
        self.assertEqual(
            soup_23.sha256,
            "953d359f2042e08a56848feb7009037eba3b2613f0da9a52dfb76e57f06c99b0",
        )
        b08 = catalog.get_domain_pack_by_id("lora-safety-b08-cdn-immunization")
        self.assertIsNotNone(b08)
        assert b08 is not None
        self.assertIn("0.4278", b08.description)

    def test_wave4_open_slots_offline_stt_dsp_heads_qwen35_and_calm_launch(self) -> None:
        # 1. Offline STT & Silero-VAD entries pinned with exact live-verified SHA-256 & byte sizes
        stts = catalog.load_verified_offline_stt_models()
        self.assertEqual(
            [m.model_id for m in stts],
            [
                "whisper-tiny-q5_0-cold-stt",
                "moonshine-tiny-int8-onnx-stt",
                "silero-vad-v5-int8-onnx",
            ],
        )
        whisper = catalog.get_model_by_id("whisper-tiny-q5_0-cold-stt")
        moonshine = catalog.get_model_by_id("moonshine-tiny-int8-onnx-stt")
        vad = catalog.get_model_by_id("silero-vad-v5-int8-onnx")
        assert whisper is not None and moonshine is not None and vad is not None
        self.assertEqual(whisper.size_bytes, 29_875_738)
        self.assertEqual(
            whisper.sha256,
            "2d79bae8e252de7fbbf1e004893db0135ca8a83736840a7fdeb529f8323c4a1a",
        )
        self.assertEqual(moonshine.size_bytes, 20_189_512)
        self.assertEqual(moonshine.alternate_variants[0].size_bytes, 7_919_835)
        self.assertEqual(vad.size_bytes, 639_383)

        # 2. Exact Lean 4 Model #31 FMA1 Calm-Launch closure (242,920,372 B = 231.67 MiB <= 250 MiB)
        calm_whisper = catalog.validate_pinned_calm_launch_bundle(
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertTrue(calm_whisper.within_budget)
        self.assertEqual(calm_whisper.total_bytes, 242_920_372)
        self.assertEqual(calm_whisper.total_mib, 231.67)
        self.assertEqual(calm_whisper.headroom_bytes, 19_223_628)

        calm_moon = catalog.validate_pinned_calm_launch_bundle(
            use_moonshine_english_alternate=True,
            mlx_runs_dir=pathlib.Path("/nonexistent"),
            benchmark_summary_path=pathlib.Path("/nonexistent"),
        )
        self.assertTrue(calm_moon.within_budget)
        self.assertEqual(calm_moon.total_bytes, 241_153_981)
        self.assertEqual(calm_moon.total_mib, 229.98)

        # 3. Studio #9 RX-Only DSP heads: all 3/3 (acoustic, IMU & sovereign RX-RF) verified_pinned
        ac_head = catalog.get_hardware_dsp_head_by_id("dsp-acoustic-fft-anomaly-v1")
        imu_head = catalog.get_hardware_dsp_head_by_id("dsp-imu-vibration-harmonic-v1")
        rf_head = catalog.get_hardware_dsp_head_by_id("dsp-rf-spectrum-rx-classifier-v1")
        assert ac_head is not None and imu_head is not None and rf_head is not None
        self.assertEqual(ac_head.status, "verified_pinned")
        self.assertEqual(ac_head.size_bytes, 958_640)
        self.assertTrue(ac_head.load_permitted)
        self.assertFalse(ac_head.transmit_capable)
        self.assertEqual(imu_head.status, "verified_pinned")
        self.assertEqual(imu_head.size_bytes, 546_144)
        self.assertTrue(imu_head.load_permitted)
        self.assertFalse(imu_head.transmit_capable)
        self.assertEqual(rf_head.status, "verified_pinned")
        self.assertEqual(rf_head.size_bytes, 69_506)
        self.assertEqual(
            rf_head.sha256,
            "f6dac31eca27925cf6f47267d3849efe9533e87a0d8122a325bad4a8894bf6ef",
        )
        self.assertTrue(rf_head.load_permitted)
        self.assertFalse(rf_head.transmit_capable)

        # 4. Slot 3 Qwen3.5-0.8B-Q4_K_M pinned within <= 800 MiB active RAM & honestly SandboxedDraftOnly
        q35 = catalog.get_model_by_id("qwen3.5-0.8b-q4_k_m")
        assert q35 is not None
        self.assertEqual(q35.size_bytes, 532_517_120)
        self.assertEqual(
            q35.sha256,
            "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
        )
        self.assertEqual(q35.active_ram_target_mib, 595.85)
        self.assertFalse(q35.recommended_for_production)
        self.assertFalse(q35.load_permitted_for_production)

    def test_wave20_vaporware_rejection_nanbeige_preflight_and_rust_quarantine_mirror(self) -> None:
        # 1. P3-1: sovereign-moe-3b-a0.8b-qat-hawq-800mb (sha256: None) explicitly tagged unmaterialized & rejected
        moe = catalog.get_model_by_id("sovereign-moe-3b-a0.8b-qat-hawq-800mb")
        assert moe is not None
        self.assertIsNone(moe.sha256)
        self.assertIs(moe.materialized_weights_available, False)
        self.assertIs(moe.to_dict()["materialized_weights_available"], False)
        self.assertFalse(catalog.is_model_runnable_for_production(moe))
        self.assertFalse(catalog.is_model_runnable_for_production("sovereign-moe-3b-a0.8b-qat-hawq-800mb"))
        self.assertFalse(catalog.is_model_runnable_for_production(moe.to_dict()))
        self.assertFalse(catalog.is_model_runnable_for_production("does-not-exist-vaporware"))

        # Pending weights model MUST reject materialized_weights_available=True fail-closed
        with self.assertRaises(ValueError):
            catalog.CatalogModel(
                model_id="illegal-materialized-pending",
                display_name="Illegal Pending",
                tier="tier2_coder_qat_hawq_800mb",
                role="test",
                filename="pending.gguf",
                quant_format="QAT-HAWQ",
                size_bytes=1024,
                sha256=None,
                min_ram_mb=1800,
                max_thermal_state=2,
                min_battery_pct_unplugged=15,
                default_kv_precision="gsq_q4_0",
                allowed_kv_precisions=catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS,
                download_url=None,
                checksum_source="test",
                status="qat_hawq_recipe_verified_pending_weights",
                recommended_for_production=False,
                materialized_weights_available=True,
            )

        # Verified production router passes is_model_runnable_for_production
        fg50 = catalog.get_model_by_id("functiongemma-270m-v5.0-master")
        assert fg50 is not None
        self.assertIs(fg50.materialized_weights_available, True)
        self.assertTrue(catalog.is_model_runnable_for_production(fg50))
        self.assertTrue(catalog.is_model_runnable_for_production("functiongemma-270m-v5.0-master"))

        # 2. P0-5 / P3-1: nanbeige4.3-3b-qat-hawq (3,968.98 MiB active RAM, 1,947 MiB untied BF16 embeddings, FP8 KV)
        # explicitly fails mobile 800 MiB Tier-2 & Lean DH2 4-bit KV preflight checks
        nanbeige = catalog.get_model_by_id("nanbeige4.3-3b-qat-hawq")
        assert nanbeige is not None
        self.assertEqual(nanbeige.active_ram_target_mib, 3968.98)
        self.assertEqual(nanbeige.untied_bf16_embeddings_mib, 1947.00)
        self.assertEqual(nanbeige.upstream_kv_scheme, "fp8_e4m3_kv")
        self.assertFalse(catalog.is_model_runnable_for_production(nanbeige))
        self.assertFalse(catalog.is_model_runnable_for_production("nanbeige4.3-3b-qat-hawq"))

        for fp8_kv in ("fp8", "FP8", "fp8_kv", "fp8_e4m3", "fp8_e4m3_kv", "fp8_e5m2"):
            with self.assertRaises(catalog.KvPolicyViolationError):
                catalog.validate_dh2_kv_precision(fp8_kv)

        mobile_flagship_hw = catalog.HardwarePreflightInput(
            ram_mb=16384,
            disk_mb=32768,
            os_kind="ios",
        )
        nanb_pre = catalog.evaluate_model_preflight(nanbeige, mobile_flagship_hw)
        self.assertFalse(nanb_pre.eligible)
        self.assertEqual(nanb_pre.status, "blocked")
        self.assertTrue(any("tier2_800mib_active_ram_cap_exceeded" in r for r in nanb_pre.reasons))
        self.assertTrue(any("tier2_800mib_cap_exceeded_untied_bf16_embeddings" in r for r in nanb_pre.reasons))
        self.assertTrue(any("dh2_4bit_kv_violation_upstream_kv" in r for r in nanb_pre.reasons))

        t2_check = catalog.evaluate_mobile_tier2_800mib_preflight(
            "nanbeige4.3-3b-qat-hawq",
            requested_kv_precision="fp8",
        )
        self.assertFalse(t2_check["eligible"])
        self.assertFalse(t2_check["tier2_800mib_ram_ok"])
        self.assertFalse(t2_check["untied_bf16_embeddings_ok"])
        self.assertFalse(t2_check["dh2_4bit_kv_ok"])

        # 3. P0-2: check_mobile_runtime_quarantine mirrors Rust's quarantined model ID blocklist
        canonical_quarantined = (
            "lfm3-1.7b-gsq-iq4_xs_rco",
            "lfm3-1.7b-base-gsq-iq4_xs_rco",
            "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
            "ouro-1.4b-thinking-q4_k_m-stock-base",
        )
        self.assertEqual(catalog.MOBILE_RUNTIME_QUARANTINED_MODEL_IDS, canonical_quarantined)
        for q_id in canonical_quarantined:
            res = catalog.check_mobile_runtime_quarantine(q_id)
            self.assertTrue(res["quarantined"], f"Expected {q_id} to be quarantined")
            self.assertTrue(res["blocked"])
            self.assertFalse(res["execution_permitted"])
            self.assertEqual(res["matched_quarantine_id"], q_id)
            self.assertEqual(res["refusal_code"], "swpass_quarantined_model")
            self.assertIn("REFUSED[swpass_quarantined_model]", res["refusal_message"] or "")
            self.assertEqual(res["ambient_egress_bytes"], 0)
            self.assertFalse(catalog.is_model_runnable_for_production(q_id))

        # Rust runtime aliases for quarantined checkpoints must also block fail-closed
        for alias_id in (
            "lfm3-1.7b-gsq-1gb",
            "lfm3-1.7b-gsq-slq",
            "lfm3-1.7b",
            "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
            "Ouro-1.4B-Thinking-Q4_K_M.gguf",
            "",
        ):
            res_alias = catalog.check_mobile_runtime_quarantine(alias_id)
            self.assertTrue(res_alias["quarantined"], f"Expected alias {alias_id!r} to be quarantined")
            self.assertFalse(res_alias["execution_permitted"])

        # Non-quarantined checkpoints must not match the quarantine blocklist
        for clean_id in (
            "functiongemma-270m-v5.0-master",
            "functiongemma-270m-v5.1-promoted",
            "ouro-1.4b-thinking-sovereign-v1",
            "qwen3.5-0.8b-q4_k_m",
            "medgemma-2-e4b-local",
            "mirage-ui-51m-cact-q2",
        ):
            res_clean = catalog.check_mobile_runtime_quarantine(clean_id)
            self.assertFalse(res_clean["quarantined"], f"Did not expect {clean_id} to be quarantined")
            self.assertTrue(res_clean["execution_permitted"])
            self.assertIsNone(res_clean["matched_quarantine_id"])


if __name__ == "__main__":
    unittest.main()
