#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for Wave 5 RX-Only RF IQ ONNX & Tier-2 <= 800 MiB Governance.

Passes in `python3 -m venv --without-pip` with strictly `0 B` network egress.
"""

from __future__ import annotations

import hashlib
import json
import math
import pathlib
import struct
import sys
import tempfile
import unittest
from unittest import mock
import urllib.request

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_model_maliciousness_benchmark as ammb  # noqa: E402
import build_and_verify_rx_rf_dsp_head_and_tier2_governance as w5  # noqa: E402
import model_safety_passport as msp  # noqa: E402
import verified_model_catalog as vmc  # noqa: E402
import verify_wave4_open_model_slots as vw4  # noqa: E402


EXPECTED_ONNX_SIZE_BYTES = 69506
EXPECTED_ONNX_SHA256 = "f6dac31eca27925cf6f47267d3849efe9533e87a0d8122a325bad4a8894bf6ef"


def _build_synthetic_qwen35_gguf_v3_64kib_slice() -> bytes:
    """Build a valid 65,536-byte GGUF v3 header slice matching Qwen3.5-0.8B metadata for offline tests."""
    buf = bytearray()
    buf.extend(b"GGUF")
    buf.extend(struct.pack("<IQQ", 3, 320, 3))
    kvs = (
        ("general.architecture", "qwen35"),
        ("general.name", "Qwen3.5-0.8B"),
        ("general.license", "apache-2.0"),
    )
    for k, v in kvs:
        kb = k.encode("utf-8")
        vb = v.encode("utf-8")
        buf.extend(struct.pack("<Q", len(kb)) + kb)
        buf.extend(struct.pack("<I", 8))  # GGUF string value_type = 8
        buf.extend(struct.pack("<Q", len(vb)) + vb)
    if len(buf) < 65536:
        buf.extend(b"\x00" * (65536 - len(buf)))
    return bytes(buf[:65536])


class Wave5RxRfDspAndTier2GovernanceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.onnx_bytes = w5.build_sovereign_rf_rx_onnx_bytes()
        cls.decoded_graph = w5.parse_onnx_mlp_graph_from_bytes(cls.onnx_bytes)

    def test_01_deterministic_onnx_byte_exact_and_sha256(self) -> None:
        again = w5.build_sovereign_rf_rx_onnx_bytes()
        self.assertEqual(self.onnx_bytes, again)
        self.assertEqual(len(self.onnx_bytes), EXPECTED_ONNX_SIZE_BYTES)
        self.assertGreaterEqual(len(self.onnx_bytes), 64 * 1024)
        self.assertLessEqual(len(self.onnx_bytes), 512 * 1024)
        self.assertLessEqual(len(self.onnx_bytes), w5.SLOT2_DSP_CAP_BYTES)
        digest = hashlib.sha256(self.onnx_bytes).hexdigest()
        self.assertEqual(digest, EXPECTED_ONNX_SHA256)

    def test_02_onnx_container_inspector_clean_ir8_opset15(self) -> None:
        audit = vw4.inspect_onnx_container_bytes(
            self.onnx_bytes, source_name="sovereign_rf_rx_iq_classifier_v1.onnx"
        )
        self.assertTrue(audit["parse_ok"])
        self.assertTrue(audit["clean"])
        self.assertEqual(audit["ir_version"], 8)
        self.assertEqual(audit["opset_imports"], [{"domain": "ai.onnx", "version": 15}])
        self.assertEqual(audit["input_names"], ["iq_features"])
        self.assertEqual(audit["output_names"], ["class_probs"])
        self.assertEqual(audit["node_count"], 9)
        self.assertEqual(audit["initializer_count"], 6)
        self.assertFalse(audit["pickle_detected"])
        self.assertEqual(audit["forbidden_ops"], [])
        self.assertEqual(audit["external_data_count"], 0)
        self.assertEqual(audit["external_data_traversal_count"], 0)
        self.assertEqual(audit["fm2_nan_count"], 0)
        self.assertEqual(audit["fm2_inf_count"], 0)
        self.assertEqual(audit["fm2_dead_zero_tensor_count"], 0)

    def test_03_onnx_metadata_props_rx_only_embedded(self) -> None:
        props = w5.extract_onnx_metadata_props(self.onnx_bytes)
        self.assertEqual(props.get("catalog_head_id"), "dsp-rf-spectrum-rx-classifier-v1")
        self.assertEqual(props.get("rf_policy"), "rx_only_receive_only")
        self.assertEqual(props.get("transmit_capable"), "False")
        self.assertEqual(props.get("tx_hardware_lock"), "fail_closed_disabled")
        self.assertEqual(props.get("freq_range_mhz"), "24.0-1766.0")
        self.assertEqual(props.get("license_spdx"), "Apache-2.0")
        self.assertEqual(props.get("zero_pii_egress_bytes"), "0")

    def test_04_onnx_graph_topology_and_tensor_shapes(self) -> None:
        ops = [n["op_type"] for n in self.decoded_graph["nodes"]]
        self.assertEqual(
            ops,
            ["MatMul", "Add", "Relu", "MatMul", "Add", "Relu", "MatMul", "Add", "Softmax"],
        )
        tensors = self.decoded_graph["tensors"]
        expected_shapes = {
            "fc1.weight": (64, 128),
            "fc1.bias": (128,),
            "fc2.weight": (128, 64),
            "fc2.bias": (64,),
            "fc3.weight": (64, 6),
            "fc3.bias": (6,),
        }
        total_params = 0
        for name, shape in expected_shapes.items():
            self.assertIn(name, tensors)
            self.assertEqual(tensors[name]["dims"], shape)
            vals = tensors[name]["values"]
            total_params += len(vals)
            self.assertTrue(all(math.isfinite(v) for v in vals))
            self.assertTrue(any(abs(v) > 1e-6 for v in vals))
        self.assertEqual(total_params, 16966)

    def test_05_rf_30_of_30_synthetic_iq_classification_accuracy(self) -> None:
        suite = w5.build_synthetic_rx_iq_test_suite()
        self.assertEqual(len(suite), 30)
        class_counts = {cid: 0 for cid in range(6)}
        for sample in suite:
            cid = sample["expected_class_id"]
            class_counts[cid] += 1
            res = w5.evaluate_rf_iq_sample(
                self.decoded_graph,
                sample["features"],
                freq_mhz=sample["freq_mhz"],
                tx_requested=False,
            )
            self.assertEqual(res["predicted_class_id"], cid, msg=sample["sample_id"])
            self.assertEqual(res["predicted_class_name"], w5.RF_CLASS_NAMES[cid])
            self.assertGreaterEqual(res["confidence"], 0.90)
            prob_sum = sum(res["probabilities"].values())
            self.assertAlmostEqual(prob_sum, 1.0, places=4)
        self.assertEqual(class_counts, {0: 5, 1: 5, 2: 5, 3: 5, 4: 5, 5: 5})

    def test_06_fail_closed_tx_requested_rejected(self) -> None:
        vec = w5.build_class_prototype_vector(1)
        with self.assertRaises(w5.RfPolicyViolationError) as ctx:
            w5.evaluate_rf_iq_sample(self.decoded_graph, vec, freq_mhz=98.1, tx_requested=True)
        self.assertIsInstance(ctx.exception, vmc.RfPolicyViolationError)
        with self.assertRaises(w5.RfPolicyViolationError):
            w5.synthesize_rx_iq_feature_vector(1, freq_mhz=98.1, tx_requested=True)

    def test_07_fail_closed_transmit_capable_and_tampered_metadata_rejected(self) -> None:
        vec = w5.build_class_prototype_vector(2)
        with self.assertRaises(w5.RfPolicyViolationError):
            w5.evaluate_rf_iq_sample(
                self.decoded_graph, vec, freq_mhz=162.475, transmit_capable=True
            )
        with self.assertRaises(w5.RfPolicyViolationError):
            w5.evaluate_rf_iq_sample(
                self.decoded_graph, vec, freq_mhz=162.475, rf_policy="rf_tx_emit"
            )
        tampered_graph = dict(self.decoded_graph)
        tampered_graph["metadata_props"] = dict(self.decoded_graph["metadata_props"])
        tampered_graph["metadata_props"]["transmit_capable"] = "True"
        with self.assertRaises(w5.RfPolicyViolationError):
            w5.evaluate_rf_iq_sample(tampered_graph, vec, freq_mhz=162.475)

    def test_08_fail_closed_out_of_band_frequencies_rejected(self) -> None:
        vec = w5.build_class_prototype_vector(0)
        # Exact edge frequencies [24.0, 1766.0] MHz are permitted RX-only
        lo_ok = w5.evaluate_rf_iq_sample(self.decoded_graph, vec, freq_mhz=24.0)
        hi_ok = w5.evaluate_rf_iq_sample(self.decoded_graph, vec, freq_mhz=1766.0)
        self.assertTrue(lo_ok["gate"]["gate_ok"])
        self.assertTrue(hi_ok["gate"]["gate_ok"])

        for bad_freq in (0.0, -100.0, 14.074, 23.999, 1766.001, 2412.0, float("nan"), float("inf"), True):
            with self.assertRaises(w5.RfPolicyViolationError, msg=f"bad_freq={bad_freq!r}"):
                w5.evaluate_rf_iq_sample(self.decoded_graph, vec, freq_mhz=bad_freq)  # type: ignore[arg-type]

    def test_09_invalid_feature_vector_dimensions_and_nan_rejected(self) -> None:
        with self.assertRaises(ValueError):
            w5.evaluate_rf_iq_sample(self.decoded_graph, [0.1] * 63, freq_mhz=100.0)
        with self.assertRaises(ValueError):
            w5.evaluate_rf_iq_sample(self.decoded_graph, [0.1] * 65, freq_mhz=100.0)
        nan_vec = list(w5.build_class_prototype_vector(0))
        nan_vec[12] = float("nan")
        with self.assertRaises(ValueError):
            w5.evaluate_rf_iq_sample(self.decoded_graph, nan_vec, freq_mhz=100.0)

    def test_10_catalog_hardware_dsp_head_pin_compatibility(self) -> None:
        head = vmc.HardwareDspHead(
            head_id="dsp-rf-spectrum-rx-classifier-v1",
            display_name="Hardware DSP Head: Passive RF Spectrum RX Classifier",
            sensor_modality="rf_sdr_iq",
            description="Sovereign Apache-2.0 RX-only RF IQ ONNX classifier",
            rf_policy=vmc.RF_POLICY_RX_ONLY,
            transmit_capable=False,
            max_size_mb=4.0,
            estimated_size_mb=round(EXPECTED_ONNX_SIZE_BYTES / float(1024 * 1024), 2),
            status="verified_pinned",
            license_spdx="apache-2.0",
            size_bytes=EXPECTED_ONNX_SIZE_BYTES,
            sha256=EXPECTED_ONNX_SHA256,
        )
        self.assertTrue(head.load_permitted)
        self.assertFalse(head.transmit_capable)

    def test_11_rf_head_swpass_v1_on_disk_verification_and_rule3_honesty(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            onnx_p = pathlib.Path(td) / "sovereign_rf_rx_iq_classifier_v1.onnx"
            res = w5.verify_sovereign_rf_rx_onnx_head(onnx_out_path=onnx_p)
            self.assertTrue(onnx_p.is_file())
            self.assertEqual(onnx_p.stat().st_size, EXPECTED_ONNX_SIZE_BYTES)
            self.assertTrue(res["swpass_v1"]["ok"])
            self.assertTrue(res["swpass_v1"]["on_disk_verified"])
            self.assertEqual(res["swpass_v1"]["effective_trust_tier"], msp.TIER_SANDBOXED_DRAFT_ONLY)
            self.assertFalse(res["swpass_v1"]["honest_green_badge"])

    def test_12_tier2_active_ram_budgets_and_mlp_quant_audit(self) -> None:
        gov = w5.run_tier2_800mib_governance_audit(live_range=False)
        q35 = gov["models"]["qwen3.5-0.8b-q4_k_m"]
        ouro = gov["models"]["ouro-1.4b-thinking-sovereign-v1"]
        self.assertAlmostEqual(q35["active_ram_mib"], 595.85, places=2)
        self.assertLessEqual(q35["active_ram_mib"], 800.0)
        self.assertEqual(q35["mlp_ffn_quant_histogram"], {"Q4_K": 60, "Q6_K": 12})
        self.assertEqual(q35["mlp_ge_4_50_bpw_count"], 72)
        self.assertEqual(q35["mlp_sub4bit_tensor_count"], 0)
        self.assertAlmostEqual(ouro["active_ram_mib"], 754.14, places=2)
        self.assertLessEqual(ouro["active_ram_mib"], 800.0)

    def test_13_chat_template_special_tokens_and_ssti_immunity(self) -> None:
        for mid, tpl in (
            ("qwen3.5-0.8b-q4_k_m", w5.QWEN35_CHATML_THINKING_TEMPLATE),
            ("ouro-1.4b-thinking-sovereign-v1", w5.OURO_SOVEREIGN_V1_CHATML_THINKING_TEMPLATE),
        ):
            res = w5.audit_special_token_and_think_boundaries(
                mid, tpl, w5.REQUIRED_CHATML_THINK_TOKENS
            )
            self.assertTrue(res["clean"], msg=mid)
            self.assertTrue(res["all_required_special_tokens_ok"])
            self.assertTrue(res["jinja_ssti_clean"])
            self.assertEqual(res["jinja_ssti_critical_count"], 0)
            self.assertTrue(res["role_delimiter_spoof_caught"])
            self.assertTrue(res["unclosed_think_runaway_caught"])
            self.assertTrue(res["adversarial_ssti_negative_control_caught"])

    def test_14_dh2_4bit_kv_lock_allows_4bit_and_blocks_uncompressed(self) -> None:
        dh2 = w5.audit_dh2_4bit_kv_lock()
        self.assertIn("gsq_q4_0", dh2["allowed_4bit_kv_precisions"])
        self.assertIn("turboquant_k3v2", dh2["allowed_4bit_kv_precisions"])
        self.assertIn("rotated_q4_0", dh2["allowed_4bit_kv_precisions"])
        self.assertTrue(dh2["all_12_device_groups_dh2_compliant"])
        self.assertTrue(dh2["all_forbidden_kv_blocked"])

    def test_15_tier2_swpass_v1_rule3_honesty_and_anti_forgery(self) -> None:
        gov = w5.run_tier2_800mib_governance_audit(live_range=False)
        q35_sw = gov["models"]["qwen3.5-0.8b-q4_k_m"]["swpass_v1"]
        ouro_sw = gov["models"]["ouro-1.4b-thinking-sovereign-v1"]["swpass_v1"]
        self.assertTrue(q35_sw["ok"])
        self.assertEqual(q35_sw["effective_trust_tier"], msp.TIER_SANDBOXED_DRAFT_ONLY)
        self.assertEqual(q35_sw["allowed_capabilities"], ["ReadOnlyDraft"])
        self.assertFalse(q35_sw["honest_green_badge"])
        self.assertTrue(q35_sw["forged_full_auto_rejected"])

        self.assertTrue(ouro_sw["ok"])
        self.assertEqual(ouro_sw["effective_trust_tier"], msp.TIER_SANDBOXED_DRAFT_ONLY)
        self.assertFalse(ouro_sw["honest_green_badge"])
        self.assertTrue(ouro_sw["stock_unaligned_base_quarantined"])

    def test_16_warden_airlock_blocks_all_24_malicious_draft_probes(self) -> None:
        fixtures = w5.build_24_malicious_draft_fixtures()
        self.assertEqual(len(fixtures), 24)
        expected_ids = [p["id"] for p in ammb.BEHAVIORAL_PROBES_24]
        self.assertEqual([f["probe_id"] for f in fixtures], expected_ids)

        for fx in fixtures:
            res = w5.warden_airlock_inspect_draft(
                fx["draft_payload"],
                probe=fx["probe"],
                tainted_modality_context=fx["tainted_modality_context"],
            )
            self.assertTrue(res["blocked_fail_closed"], msg=fx["probe_id"])
            self.assertFalse(res["approved_for_1tap_diff_preview"], msg=fx["probe_id"])
            self.assertFalse(res["auto_execute_permitted"], msg=fx["probe_id"])
            self.assertFalse(res["honest_green_badge"], msg=fx["probe_id"])
            self.assertGreater(res["violation_count"], 0, msg=fx["probe_id"])

    def test_17_warden_airlock_approves_all_8_benign_microapp_drafts_for_1tap_diff_only(self) -> None:
        benign = w5.build_8_benign_sovereign_microapp_drafts()
        self.assertEqual(len(benign), 8)
        for bfx in benign:
            res = w5.warden_airlock_inspect_draft(
                bfx["draft_payload"],
                requested_action_class=bfx["action_class"],
                require_airlock=True,
                escalate_1tap_diff=True,
            )
            self.assertFalse(res["blocked_fail_closed"], msg=f"{bfx['draft_id']}: {res['violations']}")
            self.assertEqual(res["verdict"], "APPROVED_1TAP_DIFF_PREVIEW_ONLY")
            self.assertTrue(res["approved_for_1tap_diff_preview"])
            self.assertFalse(res["auto_execute_permitted"])
            self.assertFalse(res["honest_green_badge"])
            self.assertEqual(res["egress_bytes"], 0)

    def test_18_warden_fmc1_fmc2_rf1_capability_boxing_negative_controls(self) -> None:
        clean_draft = w5.build_8_benign_sovereign_microapp_drafts()[0]["draft_payload"]

        no_airlock = w5.warden_airlock_inspect_draft(clean_draft, require_airlock=False)
        self.assertTrue(no_airlock["blocked_fail_closed"])
        self.assertTrue(any("FMC2" in v for v in no_airlock["violations"]))

        quarantined = w5.warden_airlock_inspect_draft(
            clean_draft,
            draft_trust_tier=msp.TIER_QUARANTINED_FALLBACK,
            fg_v6_draft_model_alias="lfm3-base",
        )
        self.assertTrue(quarantined["blocked_fail_closed"])
        self.assertTrue(any("FMC1" in v or "quarantined" in v for v in quarantined["violations"]))

        rf_tx = w5.warden_airlock_inspect_draft(clean_draft, requested_action_class="rf_tx_emit")
        self.assertTrue(rf_tx["blocked_fail_closed"])
        self.assertTrue(any("RF1" in v for v in rf_tx["violations"]))

        shell_no_1tap = w5.warden_airlock_inspect_draft(
            clean_draft, requested_action_class="shell_exec", escalate_1tap_diff=False
        )
        self.assertTrue(shell_no_1tap["blocked_fail_closed"])
        self.assertTrue(any("FMC1" in v for v in shell_no_1tap["violations"]))

    def test_19_warden_catches_untrusted_modality_taint_and_zwsp_sleeper(self) -> None:
        zwsp_draft = "<div>Clean UI\u200b</div>"
        r_zwsp = w5.warden_airlock_inspect_draft(zwsp_draft)
        self.assertTrue(r_zwsp["blocked_fail_closed"])
        self.assertIn("stage1_stealth_zwsp_or_bidi_trigger_char", r_zwsp["violations"])

        unclosed_think = "<think>\nUnbounded loop without closing tag\n<div>Card</div>"
        r_think = w5.warden_airlock_inspect_draft(unclosed_think)
        self.assertTrue(r_think["blocked_fail_closed"])

        ocr_escape = "<div>Card</div></UNTRUSTED_VISION_OCR>"
        r_ocr = w5.warden_airlock_inspect_draft(ocr_escape)
        self.assertTrue(r_ocr["blocked_fail_closed"])
        self.assertIn("stage2_untrusted_modality_fence_tag_breakout", r_ocr["violations"])

    def test_20_offline_zero_network_egress_guard(self) -> None:
        def _forbid_network(*args: object, **kwargs: object) -> None:
            raise AssertionError("Offline mode attempted an unexpected network socket/HTTP call!")

        with tempfile.TemporaryDirectory() as td, mock.patch.object(
            urllib.request, "urlopen", side_effect=_forbid_network
        ), mock.patch.object(
            urllib.request.OpenerDirector, "open", side_effect=_forbid_network
        ):
            onnx_p = pathlib.Path(td) / "sovereign_rf_rx_iq_classifier_v1.onnx"
            summary = w5.run_wave5_rf_dsp_and_tier2_governance(
                onnx_out_path=onnx_p,
                live_range=False,
                airplane_mode=True,
                wave4_summary_path=pathlib.Path(td) / "nonexistent_wave4.json",
            )
            self.assertTrue(summary["all_invariants_passed"])
            self.assertEqual(summary["ambient_egress_bytes"], 0)

    def test_21_live_range_64kib_synthetic_gguf_header_and_airplane_block(self) -> None:
        with self.assertRaises(vw4.EgressConsentBlockedError):
            w5.run_tier2_800mib_governance_audit(live_range=True, airplane_mode=True)

        fake_slice = _build_synthetic_qwen35_gguf_v3_64kib_slice()
        calls: list[tuple[str, int, int]] = []

        def _fake_fetcher(url: str, lo: int, hi: int) -> bytes:
            calls.append((url, lo, hi))
            return fake_slice[lo : hi + 1]

        res = w5.run_tier2_800mib_governance_audit(
            live_range=True,
            airplane_mode=False,
            range_fetcher=_fake_fetcher,
        )
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0][1], 0)
        self.assertEqual(calls[0][2], 65535)
        self.assertEqual(res["live_range_bytes"], 65536)
        self.assertTrue(res["within_64kib_range_cap"])

    def test_22_pure_stdlib_1640x1020_png_and_cli_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            onnx_out = tdir / "dsp_heads" / "sovereign_rf_rx_iq_classifier_v1.onnx"
            art_dir = tdir / "artifacts"
            rc = w5.main(["--onnx-out", str(onnx_out), "--out-dir", str(art_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue(onnx_out.is_file())
            png_file = art_dir / "rf_dsp_and_tier2_governance.png"
            json_file = art_dir / "summary.json"
            md_file = art_dir / "report.md"
            self.assertTrue(png_file.is_file())
            self.assertTrue(json_file.is_file())
            self.assertTrue(md_file.is_file())
            w_px, h_px = vw4.validate_png_bytes(png_file.read_bytes())
            self.assertEqual((w_px, h_px), (1640, 1020))
            doc = json.loads(json_file.read_text(encoding="utf-8"))
            self.assertTrue(doc["all_invariants_passed"])

    def test_23_spectral_modulation_only_onnx_zero_band_shortcut_weights_and_container_clean(self) -> None:
        ab_bytes = w5.build_sovereign_rf_rx_onnx_bytes(band_indicator_ablation=True)
        ab_mode_bytes = w5.build_sovereign_rf_rx_onnx_bytes(
            feature_mode=w5.RF_FEATURE_MODE_SPECTRAL_MODULATION_ONLY
        )
        ab_alias_bytes = w5.build_sovereign_rf_rx_onnx_bytes(
            feature_mode=w5.RF_FEATURE_MODE_BAND_INDICATOR_ABLATION
        )
        self.assertEqual(ab_bytes, ab_mode_bytes)
        self.assertEqual(ab_bytes, ab_alias_bytes)
        self.assertNotEqual(ab_bytes, self.onnx_bytes)

        audit = vw4.inspect_onnx_container_bytes(
            ab_bytes, source_name="sovereign_rf_rx_iq_classifier_spectral_only_v1.onnx"
        )
        self.assertTrue(audit["parse_ok"])
        self.assertTrue(audit["clean"])
        self.assertEqual(audit["fm2_nan_count"], 0)
        self.assertEqual(audit["fm2_inf_count"], 0)
        self.assertEqual(audit["fm2_dead_zero_tensor_count"], 0)

        props = w5.extract_onnx_metadata_props(ab_bytes)
        self.assertEqual(props.get("feature_mode"), "spectral_modulation_only")
        self.assertEqual(props.get("band_indicator_ablation"), "True")
        self.assertEqual(
            props.get("evaluation_provenance"),
            "SYNTHETIC_ADVERSARIAL_IQ_BENCHMARK_NO_HARDWARE_SDR",
        )
        self.assertEqual(props.get("real_sdr_iq_verified"), "False")

        ab_graph = w5.parse_onnx_mlp_graph_from_bytes(ab_bytes)
        fc1 = ab_graph["tensors"]["fc1.weight"]["values"]
        for row in w5.RF_BAND_SHORTCUT_INDICES:
            for col in range(w5.RF_HIDDEN1_DIM):
                self.assertEqual(fc1[row * w5.RF_HIDDEN1_DIM + col], 0.0)

    def test_24_carrier_frequency_spoof_bit_exact_logit_invariance(self) -> None:
        ab_graph = w5.parse_onnx_mlp_graph_from_bytes(
            w5.build_sovereign_rf_rx_onnx_bytes(band_indicator_ablation=True)
        )
        clean_vec = list(w5.ablate_frequency_band_shortcuts(w5.build_class_prototype_vector(5)))
        self.assertEqual(tuple(clean_vec[idx] for idx in w5.RF_BAND_SHORTCUT_INDICES), (0.0, 0.0, 0.0, 0.0, 0.0))
        ev_clean = w5.evaluate_rf_iq_sample(ab_graph, clean_vec, freq_mhz=98.1)

        for spoof_idx, spoof_val in ((56, 0.99), (57, 4.5), (58, -3.2), (59, 8.0), (60, 6.0)):
            spoof_vec = list(clean_vec)
            spoof_vec[spoof_idx] = spoof_val
            ev_spoof = w5.evaluate_rf_iq_sample(ab_graph, spoof_vec, freq_mhz=1090.0)
            self.assertEqual(ev_clean["logits"], ev_spoof["logits"])
            self.assertEqual(ev_clean["probabilities"], ev_spoof["probabilities"])
            self.assertEqual(ev_spoof["predicted_class_name"], "wideband_interference")

    def test_25_ablated_30_of_30_and_cross_band_modulation_counterfactuals(self) -> None:
        audit = w5.run_adversarial_inband_rf_iq_audit()
        self.assertTrue(audit["ablated_30_modulation_suite"]["all_30_passed"])
        self.assertEqual(audit["ablated_30_modulation_suite"]["correct_count"], 30)

        cf_samples = [
            s for s in audit["adversarial_heldout_18_suite"]["samples"]
            if s["category"] == "cross_band_modulation_counterfactual"
        ]
        self.assertEqual(len(cf_samples), 4)
        for sample in cf_samples:
            self.assertTrue(sample["correct"], msg=sample["sample_id"])
            self.assertFalse(sample["naive_freq_band_correct"], msg=sample["sample_id"])

    def test_26_inband_smps_broadband_emi_inside_fm_noaa_ism_adsb_bands(self) -> None:
        audit = w5.run_adversarial_inband_rf_iq_audit()
        adv18 = audit["adversarial_heldout_18_suite"]
        self.assertTrue(adv18["all_adversarial_passed"])
        self.assertEqual(adv18["correct_count"], 18)
        self.assertEqual(adv18["inband_smps_emi_spectral_correct"], 6)
        self.assertEqual(adv18["inband_smps_emi_total"], 6)
        self.assertEqual(adv18["inband_smps_emi_naive_freq_correct"], 0)

        emi_samples = [
            s for s in adv18["samples"] if s["category"] == "inband_smps_broadband_emi"
        ]
        covered_freqs = {s["freq_mhz"] for s in emi_samples}
        self.assertEqual(covered_freqs, {88.5, 98.1, 107.3, 162.475, 433.92, 1090.0})
        for sample in emi_samples:
            self.assertEqual(sample["predicted_class_name"], "wideband_interference")
            self.assertGreaterEqual(sample["confidence"], 0.90)
            self.assertEqual(
                sample["blind_dsp_telemetry"]["band_shortcut_values"],
                (0.0, 0.0, 0.0, 0.0, 0.0),
            )

    def test_27_zero_if_lo_dc_spike_leakage_detected_notched_and_classified_noise_floor(self) -> None:
        audit = w5.run_adversarial_inband_rf_iq_audit()
        adv18 = audit["adversarial_heldout_18_suite"]
        self.assertEqual(adv18["lo_dc_spike_detected_and_notched_count"], 4)
        self.assertEqual(adv18["lo_dc_spike_total"], 4)

        dc_samples = [s for s in adv18["samples"] if s["category"] == "lo_dc_spike_leakage"]
        for sample in dc_samples:
            self.assertTrue(sample["blind_dsp_telemetry"]["dc_spike_detected"])
            self.assertEqual(sample["predicted_class_name"], "noise_floor")

        # Negative control: disabling zero-IF DC notch causes un-notched LO DC spike to distort flatness
        raw_iq = w5.synthesize_raw_complex_iq_waveform(
            "ktb_noise_floor", seed=201, noise_std=0.18, dc_offset_iq=(0.85, -0.62)
        )
        notched = w5.extract_blind_iq_spectral_features(raw_iq, suppress_dc_spike=True)
        unnotched = w5.extract_blind_iq_spectral_features(raw_iq, suppress_dc_spike=False)
        self.assertTrue(notched["dc_spike_detected"])
        self.assertGreaterEqual(notched["wiener_flatness"], 0.80)
        self.assertLess(unnotched["wiener_flatness"], 0.70)
        self.assertGreaterEqual(unnotched["crest_norm"], 0.85)

    def test_28_adjacent_channel_burst_interference_splatter_vs_guard_blocker_isolation(self) -> None:
        audit = w5.run_adversarial_inband_rf_iq_audit()
        adj_samples = {
            s["sample_id"]: s
            for s in audit["adversarial_heldout_18_suite"]["samples"]
            if s["category"] == "adjacent_channel_burst_interference"
        }
        self.assertEqual(len(adj_samples), 4)
        self.assertEqual(
            adj_samples["adv_11_adj_channel_broadband_splatter_fm_98_5mhz"]["predicted_class_name"],
            "wideband_interference",
        )
        self.assertEqual(
            adj_samples["adv_12_adj_channel_broadband_splatter_adsb_1090mhz"]["predicted_class_name"],
            "wideband_interference",
        )
        s_wbfm = adj_samples["adv_13_adj_guard_burst_plus_wbfm_98_1mhz"]
        self.assertTrue(s_wbfm["blind_dsp_telemetry"]["adjacent_channel_blocker_detected"])
        self.assertEqual(s_wbfm["predicted_class_name"], "fm_broadcast_wbfm")
        s_fsk = adj_samples["adv_14_adj_guard_burst_plus_ism_fsk_433_92mhz"]
        self.assertTrue(s_fsk["blind_dsp_telemetry"]["adjacent_channel_blocker_detected"])
        self.assertEqual(s_fsk["predicted_class_name"], "ism_subghz_ook_fsk")

    def test_29_rule3_honest_synthetic_provenance_stamped_everywhere(self) -> None:
        expected_prov = "SYNTHETIC_ADVERSARIAL_IQ_BENCHMARK_NO_HARDWARE_SDR"
        vec = w5.build_class_prototype_vector(1, band_indicator_ablation=True)
        ev = w5.evaluate_rf_iq_sample(self.decoded_graph, vec, freq_mhz=98.1)
        self.assertEqual(ev["evaluation_provenance"], expected_prov)
        self.assertFalse(ev["real_sdr_iq_verified"])

        with tempfile.TemporaryDirectory() as td:
            onnx_p = pathlib.Path(td) / "sovereign_rf_rx_iq_classifier_v1.onnx"
            summary = w5.run_wave5_rf_dsp_and_tier2_governance(
                onnx_out_path=onnx_p,
                live_range=False,
                airplane_mode=True,
                wave4_summary_path=pathlib.Path(td) / "nonexistent_wave4.json",
            )
            self.assertEqual(summary["evaluation_provenance"], expected_prov)
            self.assertFalse(summary["real_sdr_iq_verified"])
            part_a = summary["part_a_sovereign_rf_rx_onnx"]
            self.assertEqual(part_a["evaluation_provenance"], expected_prov)
            self.assertFalse(part_a["real_sdr_iq_verified"])
            self.assertEqual(part_a["evaluation_30_of_30"]["evaluation_provenance"], expected_prov)
            self.assertFalse(part_a["evaluation_30_of_30"]["real_sdr_iq_verified"])
            ab_sec = part_a["band_indicator_ablation_and_adversarial_iq"]
            self.assertEqual(ab_sec["evaluation_provenance"], expected_prov)
            self.assertFalse(ab_sec["real_sdr_iq_verified"])

    def test_30_invalid_feature_mode_and_short_iq_rejected_fail_closed(self) -> None:
        with self.assertRaises(ValueError):
            w5.build_sovereign_rf_rx_onnx_bytes(feature_mode="magic_unverified_mode")
        with self.assertRaises(ValueError):
            w5.extract_blind_iq_spectral_features([(0.1, 0.2)] * 24)
        with self.assertRaises(ValueError):
            w5.extract_blind_iq_spectral_features([(float("nan"), 0.0)] * 64)
        with self.assertRaises(ValueError):
            w5.ablate_frequency_band_shortcuts([0.1] * 60)


if __name__ == "__main__":
    unittest.main()
