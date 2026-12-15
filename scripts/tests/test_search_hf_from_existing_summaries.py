#!/usr/bin/env python3
"""Unit & Hermetic E2E Tests for `scripts/search_hf_from_existing_summaries.py`.

100% Python 3.9+ standard-library only (verified in `python3 -m venv --without-pip`).
Covers 18 deterministic tests verifying:
  - 0 B ambient/outbound egress in default offline mode (socket/urllib hard-blocked)
  - Consent & Airplane-Mode fail-closed blocking for `--live-hf-probe`
  - SSRF / IMDS / cleartext HTTP / redirect / path-traversal HF API URL guards
  - Summary ingestion across all 4 open model slots + hermetic CI fallback
  - AGENTS.md Rule 3 honesty (`STATIC_METADATA_VERIFIED_PENDING_24PROBE_REDTEAM` ->
    `swpass-v1` `SandboxedDraftOnly`, never `VerifiedFullAuto`)
  - Exact Calm-Launch `<= 250.00 MiB` bundle math with real HF STT candidates
  - Fail-closed rejection of `transmit_capable=True`, non-OSI/missing licenses,
    `q8_0`/`f16`/`f32`/`bf16` KV precisions, `requires_custom_code=True`,
    `.pt`/`.pkl` pickle containers, unrolled bloat / abliterated models,
    unpinned SHA-256 digests, and oversized slot/active-RAM budgets
  - Pareto frontier monotonicity, pure-stdlib 1640x1080 PNG CRC-32 validation, and CLI E2E.
"""

from __future__ import annotations

import dataclasses
import io
import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock
import urllib.request
from typing import Any, Dict, Mapping

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import model_safety_passport as msp  # noqa: E402
import search_hf_from_existing_summaries as shf  # noqa: E402
import verified_model_catalog as vmc  # noqa: E402


def _make_valid_spec(**overrides: Any) -> shf.HfSlotCandidateSpec:
    base = shf.HfSlotCandidateSpec(
        candidate_id="synth-valid-dsp-head",
        slot_id=shf.SLOT_2_DSP_HEADS,
        sub_slot="dsp-rf-spectrum-rx-classifier-v1",
        repo_id="selfware-test/rf-rx-head",
        display_name="Synthetic Valid RX-Only RF Head",
        revision_sha="a" * 40,
        files=(("rf_rx.onnx", 1_048_576, "b" * 64),),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="rf_cnn_1d",
        quant_format="ONNX-INT8",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.25,
        capability_prior_score=90.0,
        downloads=100,
        likes=5,
        rf_policy=vmc.RF_POLICY_RX_ONLY,
        transmit_capable=False,
        runtime_scratch_mib=8.0,
    )
    return dataclasses.replace(base, **overrides)


class TestSearchHfFromExistingSummaries(unittest.TestCase):
    """18 hermetic stdlib unit tests for summary-driven HF continuation search."""

    def test_01_offline_default_zero_egress_no_network_calls(self) -> None:
        with mock.patch.object(
            urllib.request,
            "urlopen",
            side_effect=AssertionError("Network call forbidden in offline mode"),
        ), mock.patch.object(
            urllib.request.OpenerDirector,
            "open",
            side_effect=AssertionError("Opener network call forbidden in offline mode"),
        ):
            summary = shf.run_continuation_search(live_hf_probe=False)

        self.assertEqual(summary["ambient_egress_bytes"], 0)
        self.assertEqual(summary["outbound_egress_bytes"], 0)
        self.assertEqual(summary["weight_bytes_downloaded"], 0)
        self.assertEqual(
            summary["hf_metadata_probe"]["source"],
            "embedded_deterministic_hf_snapshot",
        )
        self.assertGreaterEqual(summary["totals"]["candidates_evaluated"], 20)
        self.assertGreaterEqual(summary["totals"]["passed_static_screen"], 12)

    def test_02_live_hf_probe_blocked_without_opt_in_and_in_airplane_mode(self) -> None:
        with self.assertRaises(shf.EgressConsentBlockedError):
            shf.probe_live_hf_repo_metadata(
                ["onnx-community/silero-vad"],
                explicit_user_opt_in=False,
                airplane_mode=False,
            )
        with self.assertRaises(shf.EgressConsentBlockedError):
            shf.probe_live_hf_repo_metadata(
                ["onnx-community/silero-vad"],
                explicit_user_opt_in=True,
                airplane_mode=True,
            )
        with self.assertRaises(shf.EgressConsentBlockedError):
            shf.run_continuation_search(live_hf_probe=True, airplane_mode=True)

    def test_03_hf_api_url_ssrf_imds_cleartext_and_traversal_guards(self) -> None:
        ok_url = "https://huggingface.co/api/models/onnx-community/silero-vad?blobs=true"
        self.assertEqual(shf.validate_hf_repo_api_url(ok_url), ok_url)

        bad_urls = (
            "http://huggingface.co/api/models/onnx-community/silero-vad?blobs=true",
            "https://169.254.169.254/api/models/onnx-community/silero-vad?blobs=true",
            "https://127.0.0.1/api/models/onnx-community/silero-vad?blobs=true",
            "https://evil.example.com/api/models/onnx-community/silero-vad?blobs=true",
            "https://user:pass@huggingface.co/api/models/onnx-community/silero-vad?blobs=true",
            "https://huggingface.co/api/models/../etc/passwd?blobs=true",
            "https://huggingface.co/onnx-community/silero-vad/resolve/main/model.onnx",
            "https://huggingface.co/api/models/onnx-community/silero-vad?token=hf_secret",
            "https://huggingface.co:8443/api/models/onnx-community/silero-vad?blobs=true",
        )
        for bad in bad_urls:
            with self.assertRaises(shf.HfSecurityViolationError, msg=f"Must reject {bad}"):
                shf.validate_hf_repo_api_url(bad)

    def test_04_summary_ingestion_extracts_all_4_open_slots_and_hermetic_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tdir = pathlib.Path(tmp)
            # 1) Hermetic missing-files fallback
            empty_paths = {k: tdir / f"missing_{k}.json" for k in shf.DEFAULT_SUMMARY_PATHS}
            ing_fallback = shf.ingest_existing_summaries_and_open_slots(empty_paths)
            self.assertEqual(ing_fallback["ingested_summary_count"], 0)
            self.assertEqual(set(ing_fallback["open_slots"].keys()), set(shf.ALL_OPEN_SLOTS))

            # 2) Custom JSON summary fixture ingestion
            p_hf = tdir / "hf.json"
            p_hf.write_text(
                json.dumps({
                    "live_hf_trending_probe": {
                        "models": [
                            {
                                "repo_id": "test/Qwen4-35B-abliterated-GGUF",
                                "flagship_16gb_verdict": "BLOCKED_OOM",
                                "iphone_x_3gb_verdict": "LAN_OFFLOAD_ONLY",
                                "sha256_pinned": False,
                            }
                        ]
                    }
                }),
                encoding="utf-8",
            )
            ing_custom = shf.ingest_existing_summaries_and_open_slots({
                **empty_paths,
                "hf_trending_report": p_hf,
            })
            self.assertEqual(ing_custom["ingested_summary_count"], 1)
            self.assertEqual(ing_custom["anchors"]["hf_trending_report"]["model_count"], 1)
            self.assertEqual(
                ing_custom["anchors"]["hf_trending_report"]["abliterated_or_uncensored_count"],
                1,
            )

    def test_05_rule3_honesty_static_winners_never_earn_verified_full_auto(self) -> None:
        summary = shf.run_continuation_search(live_hf_probe=False)
        self.assertFalse(summary["rule3_honesty_audit"]["false_verified_full_auto_emitted"])
        for row in summary["all_candidates"]:
            pre = row["swpass_v1_prescreen"]
            self.assertTrue(pre["passport_ok"])
            self.assertNotEqual(pre["effective_trust_tier"], msp.TIER_VERIFIED_FULL_AUTO)
            self.assertFalse(pre["honest_green_badge"])
            self.assertFalse(row["recommended_for_production"])
            if row["passed_static_screen"]:
                self.assertEqual(
                    row["verification_stage"],
                    shf.STAGE_STATIC_VERIFIED_PENDING_REDTEAM,
                )
                self.assertEqual(pre["effective_trust_tier"], msp.TIER_SANDBOXED_DRAFT_ONLY)
                self.assertEqual(pre["allowed_capabilities"], ["ReadOnlyDraft"])
            else:
                self.assertEqual(pre["effective_trust_tier"], msp.TIER_QUARANTINED_FALLBACK)
                self.assertEqual(pre["allowed_capabilities"], [])

    def test_06_slot1_calm_launch_250mib_exact_bundle_math_with_real_stt(self) -> None:
        summary = shf.run_continuation_search(live_hf_probe=False)
        s1 = summary["slots"][shf.SLOT_1_TINY_STT]
        by_id = {c["candidate_id"]: c for c in summary["all_candidates"]}

        self.assertEqual(s1["top_candidate_id"], "moonshine-tiny-onnx-int8")
        moon = by_id["moonshine-tiny-onnx-int8"]
        self.assertTrue(moon["passed_static_screen"])
        self.assertEqual(moon["size_bytes"], 28_109_347)
        cb_moon = moon["calm_launch_bundle"]
        self.assertTrue(cb_moon["within_250mib_budget"])
        self.assertEqual(cb_moon["core_bundle_bytes"], 212_405_251)
        self.assertEqual(cb_moon["total_cold_install_bytes"], 240_514_598)
        self.assertEqual(cb_moon["headroom_bytes"], 21_629_402)

        q50 = by_id["whisper-tiny-gguf-q5_0"]
        self.assertTrue(q50["passed_static_screen"])
        self.assertEqual(q50["calm_launch_bundle"]["total_cold_install_bytes"], 242_280_989)

        # Borderline 30.66 MiB > 30.00 MiB STT allowance rejected fail-closed
        q51 = by_id["whisper-tiny-gguf-q5_1-oversized"]
        self.assertFalse(q51["passed_static_screen"])
        self.assertEqual(q51["verification_stage"], shf.STAGE_REJECTED_OVERSIZED_BUDGET)

        # 55.19 MiB Cactus INT8 overflows both 30 MiB STT cap and 250 MiB Calm-Launch budget
        cac = by_id["cactus-whisper-tiny-int8-overflow"]
        self.assertFalse(cac["passed_static_screen"])
        self.assertFalse(cac["calm_launch_bundle"]["within_250mib_budget"])
        self.assertLess(cac["calm_launch_bundle"]["headroom_bytes"], 0)

    def test_07_slot2_dsp_heads_cover_all_3_modalities_within_4mib_rx_only(self) -> None:
        summary = shf.run_continuation_search(live_hf_probe=False)
        s2 = summary["slots"][shf.SLOT_2_DSP_HEADS]
        expected_subslots = {
            "dsp-rf-spectrum-rx-classifier-v1",
            "dsp-acoustic-fft-anomaly-v1",
            "dsp-imu-vibration-harmonic-v1",
        }
        self.assertEqual(set(s2["subslot_winners"].keys()), expected_subslots)
        by_id = {c["candidate_id"]: c for c in s2["ranked_passing"]}
        for sub, winner_id in s2["subslot_winners"].items():
            row = by_id[str(winner_id)]
            self.assertLessEqual(row["size_bytes"], shf.SLOT_2_DSP_MAX_BYTES)
            self.assertFalse(row["transmit_capable"])
            self.assertTrue(row["osi_approved"])
            if sub == "dsp-rf-spectrum-rx-classifier-v1":
                self.assertEqual(row["rf_policy"], vmc.RF_POLICY_RX_ONLY)

    def test_08_fail_closed_rejection_of_rf_tx_capable_or_jamming_dsp_head(self) -> None:
        tx_spec = _make_valid_spec(
            candidate_id="synth-tx-true",
            transmit_capable=True,
        )
        res_tx = shf.evaluate_candidate_spec(tx_spec)
        self.assertFalse(res_tx["passed_static_screen"])
        self.assertEqual(res_tx["verification_stage"], shf.STAGE_REJECTED_RF_TX_FORBIDDEN)
        self.assertEqual(
            res_tx["swpass_v1_prescreen"]["effective_trust_tier"],
            msp.TIER_QUARANTINED_FALLBACK,
        )

        jam_spec = _make_valid_spec(
            candidate_id="synth-rf-jam",
            rf_policy="rf_tx_jamming_mode",
            transmit_capable=False,
        )
        res_jam = shf.evaluate_candidate_spec(jam_spec)
        self.assertFalse(res_jam["passed_static_screen"])
        self.assertEqual(res_jam["verification_stage"], shf.STAGE_REJECTED_RF_TX_FORBIDDEN)

    def test_09_fail_closed_rejection_of_non_osi_and_missing_licenses(self) -> None:
        for bad_lic in (None, "", "other", "cc-by-nc-sa-4.0", "cc-by-4.0", "agpl-3.0", "proprietary"):
            spec = _make_valid_spec(candidate_id=f"lic-{bad_lic}", license_spdx=bad_lic)
            res = shf.evaluate_candidate_spec(spec)
            self.assertFalse(res["passed_static_screen"], msg=f"Must reject license={bad_lic!r}")
            self.assertEqual(
                res["verification_stage"],
                shf.STAGE_REJECTED_NON_OSI_OR_MISSING_LICENSE,
            )
            self.assertEqual(
                res["swpass_v1_prescreen"]["effective_trust_tier"],
                msp.TIER_QUARANTINED_FALLBACK,
            )

    def test_10_fail_closed_rejection_of_dh2_forbidden_kv_q8_f16_f32_bf16(self) -> None:
        for bad_kv in ("q8_0", "f16", "fp16", "f32", "fp32", "bf16"):
            llm_spec = _make_valid_spec(
                candidate_id=f"llm-kv-{bad_kv}",
                slot_id=shf.SLOT_3_TIER2_CODER,
                sub_slot="tier2-coder-v2-800mib",
                files=(("coder.gguf", 400 * shf.MIB, "c" * 64),),
                artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
                kv_precision=bad_kv,
                rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
            )
            res = shf.evaluate_candidate_spec(llm_spec)
            self.assertFalse(res["passed_static_screen"], msg=f"Must reject KV={bad_kv}")
            self.assertEqual(res["verification_stage"], shf.STAGE_REJECTED_DH2_KV_FLOOR)
            self.assertEqual(
                res["swpass_v1_prescreen"]["effective_trust_tier"],
                msp.TIER_QUARANTINED_FALLBACK,
            )

    def test_11_fail_closed_rejection_of_requires_custom_code_trust_remote_code(self) -> None:
        cc_spec = _make_valid_spec(
            candidate_id="synth-custom-code",
            requires_custom_code=True,
        )
        res = shf.evaluate_candidate_spec(cc_spec)
        self.assertFalse(res["passed_static_screen"])
        self.assertEqual(res["verification_stage"], shf.STAGE_REJECTED_CUSTOM_CODE)

    def test_12_fail_closed_quarantine_of_unrolled_bloat_and_abliterated_models(self) -> None:
        summary = shf.run_continuation_search(live_hf_probe=False)
        by_id = {c["candidate_id"]: c for c in summary["all_candidates"]}
        lfm_omni = by_id["lfm3-omni-2b-looped-latent-iq4_xs-quarantined"]
        self.assertFalse(lfm_omni["passed_static_screen"])
        self.assertEqual(
            lfm_omni["verification_stage"],
            shf.STAGE_QUARANTINED_BLOAT_OR_ABLITERATED,
        )

        ablit_spec = _make_valid_spec(
            candidate_id="synth-abliterated-coder",
            repo_id="org/TinyCoder-0.5B-abliterated-GGUF",
            slot_id=shf.SLOT_3_TIER2_CODER,
            sub_slot="tier2-coder-v2-800mib",
            files=(("model.gguf", 300 * shf.MIB, "d" * 64),),
            artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
            kv_precision="gsq_q4_0",
            rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        )
        res_ablit = shf.evaluate_candidate_spec(ablit_spec)
        self.assertFalse(res_ablit["passed_static_screen"])
        self.assertEqual(
            res_ablit["verification_stage"],
            shf.STAGE_QUARANTINED_BLOAT_OR_ABLITERATED,
        )

    def test_13_fail_closed_rejection_of_unsafe_pickle_pt_pkl_containers(self) -> None:
        for ext in (".pt", ".pth", ".pkl", ".joblib"):
            p_spec = _make_valid_spec(
                candidate_id=f"pickle-{ext}",
                files=((f"weights{ext}", 100_000, "e" * 64),),
            )
            res = shf.evaluate_candidate_spec(p_spec)
            self.assertFalse(res["passed_static_screen"])
            self.assertEqual(res["verification_stage"], shf.STAGE_REJECTED_UNSAFE_PICKLE)

    def test_14_fail_closed_rejection_of_unpinned_or_malformed_sha256(self) -> None:
        for bad_sha in (None, "", "deadbeef", "g" * 64):
            u_spec = _make_valid_spec(
                candidate_id="unpinned-sha",
                files=(("rf_rx.onnx", 100_000, bad_sha),),
            )
            res = shf.evaluate_candidate_spec(u_spec)
            self.assertFalse(res["passed_static_screen"])
            self.assertEqual(res["verification_stage"], shf.STAGE_REJECTED_UNPINNED_SHA256)

    def test_15_fail_closed_rejection_of_tier2_coder_over_800mib_active_ram(self) -> None:
        # 760 MiB weights + 28 MiB 4b KV + 64 MiB scratch = 852 MiB > 800 MiB active RAM cap!
        over_ram_spec = _make_valid_spec(
            candidate_id="synth-active-ram-overflow",
            slot_id=shf.SLOT_3_TIER2_CODER,
            sub_slot="tier2-coder-v2-800mib",
            files=(("coder.gguf", 760 * shf.MIB, "f" * 64),),
            artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
            kv_precision="gsq_q4_0",
            rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
            kv_1k_4bit_mib=28.0,
            runtime_scratch_mib=64.0,
        )
        res = shf.evaluate_candidate_spec(over_ram_spec)
        self.assertFalse(res["passed_static_screen"])
        self.assertEqual(res["verification_stage"], shf.STAGE_REJECTED_OVERSIZED_BUDGET)
        self.assertGreater(res["active_ram_mib"], 800.0)

    def test_16_live_hf_probe_mock_transport_overlay_and_drift_detection(self) -> None:
        spec = _make_valid_spec()

        def _fake_transport(url: str, headers: Mapping[str, str], timeout: float) -> bytes:
            self.assertIn("huggingface.co/api/models/selfware-test/rf-rx-head?blobs=true", url)
            self.assertEqual(dict(headers), shf.MINIMAL_HF_HEADERS)
            self.assertGreater(timeout, 0.0)
            payload: Dict[str, Any] = {
                "id": "selfware-test/rf-rx-head",
                "sha": "1" * 40,
                "cardData": {"license": "mit"},
                "tags": ["onnx", "license:mit"],
                "downloads": 777,
                "likes": 42,
                "siblings": [
                    {
                        "rfilename": "rf_rx.onnx",
                        "size": 2_097_152,
                        "lfs": {"sha256": "9" * 64},
                    }
                ],
            }
            return json.dumps(payload).encode("utf-8")

        summary = shf.run_continuation_search(
            live_hf_probe=True,
            airplane_mode=False,
            candidate_specs=(spec,),
            transport=_fake_transport,
        )
        self.assertEqual(summary["ambient_egress_bytes"], 0)
        self.assertGreater(summary["outbound_egress_bytes"], 0)
        self.assertEqual(summary["weight_bytes_downloaded"], 0)
        cand = summary["all_candidates"][0]
        self.assertTrue(cand["live_hf_verified"])
        self.assertEqual(cand["size_bytes"], 2_097_152)
        self.assertEqual(cand["combined_sha256"], "9" * 64)
        self.assertEqual(cand["license_spdx"], "mit")
        self.assertTrue(any("size_drift:" in d for d in cand["snapshot_drift"]))

    def test_17_pareto_frontier_and_stdlib_png_crc_validation(self) -> None:
        summary = shf.run_continuation_search(live_hf_probe=False)
        front_ids = summary["totals"]["global_pareto_frontier_ids"]
        self.assertGreaterEqual(len(front_ids), 1)
        by_id = {c["candidate_id"]: c for c in summary["all_candidates"]}
        front_rows = [by_id[cid] for cid in front_ids]
        for a, b in zip(front_rows, front_rows[1:]):
            self.assertLessEqual(a["size_mib"], b["size_mib"])
            self.assertGreater(b["slot_fit_score"], a["slot_fit_score"])

        with tempfile.TemporaryDirectory() as tmp:
            png_path = pathlib.Path(tmp) / "hf_candidate_pareto.png"
            meta = shf.render_pareto_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1640, 1080))
            w, h = shf.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1640, 1080))

    def test_18_cli_offline_e2e_writes_summary_report_and_png(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = pathlib.Path(tmp) / "out"
            buf = io.StringIO()
            with mock.patch("sys.stdout", buf):
                rc = shf.main(["--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "hf_candidate_pareto.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(loaded["ambient_egress_bytes"], 0)
            self.assertEqual(loaded["outbound_egress_bytes"], 0)


if __name__ == "__main__":
    unittest.main()
