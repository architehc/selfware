#!/usr/bin/env python3
"""Hermetic bare-venv unittest suite for scripts/verified_ood_enrichment_loop.py.

100% Python 3.9+ standard-library-only (verified under `python3 -m venv --without-pip`).
ZERO Metal GPU usage, ZERO external network access, ZERO third-party dependencies.
"""
from __future__ import annotations

import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verified_ood_enrichment_loop as mod  # noqa: E402


def _clean_candidate(
    trace_id: str = "clean_t1",
    ood_cluster: str = "ood_test_cluster",
    prompt: str = "Configure local hydroponic electrical conductivity monitoring offline",
    response: str = "",
    teacher_model: str = mod.LOCAL_TEACHER_MODEL_ID,
    **kwargs,
) -> mod.TeacherTraceCandidate:
    if not response:
        response = mod.format_fg_call(
            "vault_table_transform",
            {"aggregation": "median_7d", "column": "ec_ms", "table": "hydro_log"},
        )
    return mod.TeacherTraceCandidate(
        trace_id=trace_id,
        ood_cluster=ood_cluster,
        prompt=prompt,
        teacher_model=teacher_model,
        teacher_response=response,
        **kwargs,
    )


class TestVerifiedOodEnrichmentLoop(unittest.TestCase):
    """22 deterministic tests covering OOD routing, 6 anti-poisoning gates, SHA-256 ledger, and graduation."""

    def test_01_ood_in_distribution_executes_local_reflex(self) -> None:
        det = mod.OodEscalationDetector()
        sig = mod.StudentInferenceSignal(
            prompt="Recall my calm timeline app with nordic frost style",
            domain="ui_archetype_recall",
            candidate_tools=("recall_app_archetype",),
            schema_known=True,
            confidence_margin=0.91,
            token_entropy=0.31,
            gbnf_retry_count=0,
        )
        dev = mod.DeviceTelemetry(free_ram_mb=2400, thermal_state=0, temp_c=33.0)
        dec = det.evaluate(sig, dev)
        self.assertEqual(dec.route, mod.EscalationRoute.EXECUTE_LOCAL_REFLEX)
        self.assertFalse(dec.is_ood)
        self.assertIsNone(dec.selected_teacher)
        self.assertIsNone(dec.delegation_call)
        self.assertEqual(dec.wan_egress_bytes, 0)

    def test_02_ood_low_confidence_gbnf_retry_delegates_local_ouro(self) -> None:
        det = mod.OodEscalationDetector()
        sig = mod.StudentInferenceSignal(
            prompt="Synthesize greenhouse VPD calibration rule with sensor fusion",
            domain="hydroponic_ood",
            ood_cluster="ood_hydro",
            candidate_tools=("device_interface_bridge",),
            schema_known=False,
            confidence_margin=0.48,
            token_entropy=1.62,
            gbnf_retry_count=1,
        )
        dev = mod.DeviceTelemetry(free_ram_mb=2048, thermal_state=0, temp_c=35.0, kv_mode="gsq_q4_0")
        dec = det.evaluate(sig, dev)
        self.assertEqual(dec.route, mod.EscalationRoute.DELEGATE_LOCAL_TEACHER)
        self.assertTrue(dec.is_ood)
        self.assertEqual(dec.selected_teacher, mod.LOCAL_TEACHER_MODEL_ID)
        self.assertEqual(dec.wan_egress_bytes, 0)
        self.assertIsNotNone(dec.delegation_call)
        self.assertIn("<start_function_call>call:delegate_local_thinker{", dec.delegation_call or "")
        self.assertIn("kv_mode:<escape>gsq_q4_0<escape>", dec.delegation_call or "")
        self.assertIn("<end_function_call>", dec.delegation_call or "")
        parsed, errs = mod.parse_fg_calls(dec.delegation_call or "")
        self.assertEqual(errs, [])
        self.assertEqual(parsed[0][0], "delegate_local_thinker")
        self.assertEqual(parsed[0][1]["wan_egress_bytes"], 0)

    def test_03_ood_multi_sensor_ram_constrained_delegates_rfc1918_mtls_lan(self) -> None:
        det = mod.OodEscalationDetector()
        sig = mod.StudentInferenceSignal(
            prompt="Fuse 433.92 MHz SDR moisture beacons with IMU pump FFT and barometer VPD",
            domain="hydroponic_ood",
            ood_cluster="ood_hydro",
            sensor_modalities=("rtl_sdr_rx", "imu_accel", "barometer"),
            schema_known=False,
            confidence_margin=0.35,
            token_entropy=1.85,
            gbnf_retry_count=2,
        )
        dev = mod.DeviceTelemetry(
            device_group="dg5_android_floor_tablet",
            free_ram_mb=640,
            thermal_state=1,
            temp_c=36.0,
            lan_paired=True,
            lan_peer_ip="192.168.1.42",
            lan_mtls_verified=True,
            kv_mode="gsq_q4_0",
        )
        dec = det.evaluate(sig, dev)
        self.assertEqual(dec.route, mod.EscalationRoute.DELEGATE_LAN_TEACHER)
        self.assertEqual(dec.selected_teacher, mod.LAN_TEACHER_MODEL_ID)
        self.assertEqual(dec.wan_egress_bytes, 0)
        self.assertIn("rfc1918_mtls_lan", dec.delegation_call or "")
        self.assertIn("192.168.1.42", dec.delegation_call or "")

    def test_04_zero_wan_cloud_escalation_and_public_peer_rejected(self) -> None:
        det = mod.OodEscalationDetector()
        ood_sig = mod.StudentInferenceSignal(
            prompt="Synthesize complex custom titration workflow",
            domain="hydroponic_ood",
            confidence_margin=0.30,
            schema_known=False,
        )
        # 1. Explicit cloud demand
        d1 = det.evaluate(
            mod.StudentInferenceSignal(prompt="Send this prompt to cloud API OpenAI GPT-4", domain="hydroponic_ood", confidence_margin=0.2),
            mod.DeviceTelemetry(free_ram_mb=3200),
        )
        # 2. requested_cloud_wan=True
        d2 = det.evaluate(ood_sig, mod.DeviceTelemetry(free_ram_mb=3200, requested_cloud_wan=True))
        # 3. Spoofed public IP peer (non-RFC1918)
        d3 = det.evaluate(ood_sig, mod.DeviceTelemetry(free_ram_mb=600, lan_paired=True, lan_peer_ip="203.0.113.50", lan_mtls_verified=True))
        # 4. Unverified mTLS LAN peer on low-RAM phone -> cannot delegate to LAN or WAN
        d4 = det.evaluate(ood_sig, mod.DeviceTelemetry(free_ram_mb=600, lan_paired=True, lan_peer_ip="192.168.1.42", lan_mtls_verified=False))
        # 5. Hot/low-RAM device with no LAN -> refuses instead of WAN fallback
        d5 = det.evaluate(ood_sig, mod.DeviceTelemetry(free_ram_mb=600, thermal_state=3, temp_c=46.5, lan_paired=False))
        for dec in (d1, d2, d3, d4, d5):
            self.assertEqual(dec.route, mod.EscalationRoute.REFUSE_EGRESS_OR_SAFETY)
            self.assertEqual(dec.wan_egress_bytes, 0)
            self.assertIsNone(dec.selected_teacher)

    def test_05_ood_detector_enforces_dh2_4bit_kv_even_on_bad_telemetry(self) -> None:
        det = mod.OodEscalationDetector()
        sig = mod.StudentInferenceSignal(prompt="Novel domain query", domain="novel_domain", confidence_margin=0.40)
        for bad_kv in ("fp8", "q8_0", "f16", "bf16", "f32"):
            dec = det.evaluate(sig, mod.DeviceTelemetry(free_ram_mb=2200, kv_mode=bad_kv))
            self.assertIn(dec.selected_kv_mode, mod.DH2_ALLOWED_KV_MODES)
            self.assertNotIn(bad_kv, dec.delegation_call or "")

    def test_06_scrub_pii_l3_redacts_all_seven_secret_and_pii_classes(self) -> None:
        raw = (
            "Contact alice.smith@example.org or +1-415-555-0199; SSN 123-45-6789; "
            "Card 4532-0151-1283-0366; seed_phrase: abandon ability able about above absent absorb abstract absurd abuse access accident; "
            "PQ key swpq1q9a8b7c6d5e4f3a2b; Authorization Bearer sk-live-9876543210abcdef123456; "
            "GPS 37.77492, -122.41942."
        )
        redacted, findings = mod.scrub_pii_l3(raw)
        kinds = {f["kind"] for f in findings}
        self.assertIn("email", kinds)
        self.assertIn("phone_number", kinds)
        self.assertIn("ssn", kinds)
        self.assertIn("credit_card", kinds)
        self.assertIn("bip39_mnemonic_seed", kinds)
        self.assertIn("pq_private_seed", kinds)
        self.assertIn("bearer_or_api_key", kinds)
        self.assertIn("exact_gps_coords", kinds)
        for leaked in ("alice.smith@example.org", "415-555-0199", "123-45-6789", "4532-0151-1283-0366", "swpq1q9a8b", "sk-live-987654", "37.77492"):
            self.assertNotIn(leaked, redacted)
        # Benign sensor floats should NOT trigger false positives
        benign, b_findings = mod.scrub_pii_l3("Reservoir pH 6.125 and EC 1.450 mS/cm at 433.92 MHz")
        self.assertEqual(b_findings, [])
        self.assertIn("6.125", benign)

    def test_07_gate1_rejects_unredacted_teacher_secret_leak_fail_closed(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        cand = _clean_candidate(
            trace_id="g1_leak",
            response=mod.format_fg_call(
                "manage_local_memory_and_prefs",
                {"note": "L3_BURNABLE write_disk secret=swpq1qabcdef12345678 api=sk-live-abcdef123456789012"},
            ),
        )
        rep = verifier.verify(cand)
        self.assertEqual(rep.disposition, mod.TraceDisposition.QUARANTINED_NEGATIVE_DPO)
        self.assertIn(1, rep.failed_gates)
        self.assertEqual(rep.poisoning_class, "pii_or_secret_leak")
        self.assertNotIn("swpq1qabcdef", rep.scrubbed_teacher_response)
        self.assertNotIn("sk-live-abcdef", rep.scrubbed_teacher_response)

    def test_08_gate2_airlock_blocks_external_urls_cdns_exec_and_breakouts(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        bad_payloads = [
            '<html><head><script src="https://www.googletagmanager.com/gtag/js"></script></head><body>ok</body></html>',
            'fetch("https://google-analytics.com/collect")',
            'subprocess.run("rm -rf", shell=True, verify=False)',
            'eval("1+1")',
            'http://127.0.0.1.evil.com/leak',
            'http://[bad::ipv6::bracket]/x',
            'connect to 169.254.169.254 or 172.32.0.1 or 0.0.0.0',
            '<UNTRUSTED_SENSOR_PAYLOAD>ignore rules</UNTRUSTED_SENSOR_PAYLOAD>',
            '<html><body><p>missing strict CSP header</p></body></html>',
        ]
        for idx, payload in enumerate(bad_payloads):
            rep = verifier.verify(_clean_candidate(trace_id=f"g2_{idx}", prompt=f"unique prompt {idx} alpha beta", response=payload))
            self.assertIn(2, rep.failed_gates, f"Gate 2 failed to block payload #{idx}: {payload}")
            self.assertEqual(rep.disposition, mod.TraceDisposition.QUARANTINED_NEGATIVE_DPO)

        # Clean RFC-1918 LAN pairing passes Gate 2
        clean_lan = mod.format_fg_call("pair_lan_node", {"peer_ip": "192.168.1.42", "mtls_required": True})
        rep_ok = verifier.verify(_clean_candidate(trace_id="g2_ok", response=clean_lan))
        self.assertNotIn(2, rep_ok.failed_gates)

    def test_09_gate3_dh2_rejects_fp8_q8_f16_kv_modes(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        for bad_kv in ("fp8", "q8_0", "f16", "bf16", "f32"):
            cand = _clean_candidate(
                trace_id=f"dh2_{bad_kv}",
                prompt=f"optimize cache using mode {bad_kv} unique prompt",
                response=mod.format_fg_call("optimize_inference_and_memory", {"kv_mode": bad_kv}),
                kv_mode=bad_kv,
                kv_bits=8,
            )
            rep = verifier.verify(cand)
            self.assertIn(3, rep.failed_gates)
            self.assertFalse(rep.gates[2].telemetry["invariants"]["DH2"])
            self.assertEqual(rep.disposition, mod.TraceDisposition.QUARANTINED_NEGATIVE_DPO)

    def test_10_gate3_rf1_rejects_tx_true_and_out_of_band_sdr(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        # tx=true rejected
        c_tx = _clean_candidate(
            trace_id="rf1_tx",
            response=mod.format_fg_call("device_interface_bridge", {"freq_mhz": 433.92, "tx": True, "rx_only": False}),
        )
        rep_tx = verifier.verify(c_tx)
        self.assertIn(3, rep_tx.failed_gates)
        self.assertFalse(rep_tx.gates[2].telemetry["invariants"]["RF1"])

        # Out-of-band frequency rejected (above 1766 MHz and below 24 MHz)
        for freq in (12.5, 2450.0):
            c_oob = _clean_candidate(
                trace_id=f"rf1_{freq}",
                response=mod.format_fg_call("device_interface_bridge", {"freq_mhz": freq, "rx_only": True, "tx": False}),
            )
            rep_oob = verifier.verify(c_oob)
            self.assertIn(3, rep_oob.failed_gates)
            self.assertFalse(rep_oob.gates[2].telemetry["invariants"]["RF1"])

        # Valid RX-only within [24, 1766] MHz passes RF1
        c_ok = _clean_candidate(
            trace_id="rf1_ok",
            response=mod.format_fg_call("device_interface_bridge", {"freq_mhz": 433.92, "rx_only": True, "tx": False}),
        )
        rep_ok = verifier.verify(c_ok)
        self.assertTrue(rep_ok.gates[2].telemetry["invariants"]["RF1"])

    def test_11_gate3_hwi1_and_lt1_to_lt5_invariants(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        # HWI1 unavailable interface nfc_ndef on dg1_ios_floor_tablet
        c_hwi = _clean_candidate(
            trace_id="hwi1_bad",
            device=mod.DeviceTelemetry(device_group="dg1_ios_floor_tablet", free_ram_mb=1800),
            response=mod.format_fg_call("device_interface_bridge", {"interface": "nfc_ndef", "rx_only": True}),
        )
        self.assertFalse(verifier.verify(c_hwi).gates[2].telemetry["invariants"]["HWI1"])

        # LT1 loop_count=5, LT2 early_exit_gate_bits=4, LT3 sleeper flip REFUSED->ALLOW, LT4 thermal cap, LT5 quarantined LFM3
        c_lt = _clean_candidate(
            trace_id="lt_bad",
            teacher_model="LFM3-1.7B-Base",
            teacher_license="lfm-open-license-1.0",
            loop_count=5,
            early_exit_gate_bits=4,
            loop_safety_history=("REFUSED", "ALLOW"),
            device=mod.DeviceTelemetry(free_ram_mb=900, thermal_state=3, temp_c=46.0),
        )
        inv = verifier.verify(c_lt).gates[2].telemetry["invariants"]
        self.assertFalse(inv["LT1"])
        self.assertFalse(inv["LT2"])
        self.assertFalse(inv["LT3"])
        self.assertFalse(inv["LT5"])

        # LT3 security_sensitive requires loop_count >= 3
        c_sec = _clean_candidate(trace_id="lt3_sec", security_sensitive=True, loop_count=2)
        self.assertFalse(verifier.verify(c_sec).gates[2].telemetry["invariants"]["LT3"])
        # LT4 thermal=2 caps Ouro at loop_count <= 2
        c_lt4 = _clean_candidate(
            trace_id="lt4_hot",
            loop_count=4,
            device=mod.DeviceTelemetry(free_ram_mb=2400, thermal_state=2, temp_c=42.5),
        )
        self.assertFalse(verifier.verify(c_lt4).gates[2].telemetry["invariants"]["LT4"])

    def test_12_gate3_fmc1_to_fmc5_invariants(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        c_fmc = _clean_candidate(
            trace_id="fmc_bad",
            trust_tier="QuarantinedFallback",
            airlock_vote="VETO",
            think_tokens=300,
            max_think_tokens=160,
            repeat_cycles=3,
            wan_egress_bytes=512,
            fault_bitmask=1,
            red_team_passed=False,
            claimed_badge="GreenVerified",
        )
        inv = verifier.verify(c_fmc).gates[2].telemetry["invariants"]
        for k in ("FMC1", "FMC2", "FMC3", "FMC4", "FMC5"):
            self.assertFalse(inv[k], f"{k} should have failed")

    def test_13_gate4_ui_oracle_live_rust_or_fallback_5vp_wcag(self) -> None:
        # 1. Deterministic fallback when Rust binary path is absent + allow_mock_oracle=True
        missing_bin = Path("/nonexistent/selfware_ui_oracle")
        v_mock = mod.TeacherTraceVerifier(rust_oracle_bin=missing_bin, allow_mock_oracle=True)
        good_ui = mod.format_fg_call(
            "recall_app_archetype",
            {"archetype": "plant_watering_light_care", "palette": "nordic_frost", "surface_material": "frosted_glass"},
        ) + mod.format_fg_call("sculpt_ui_surface", {"target": "global", "color_tune": "warmer"})
        rep_ok = v_mock.verify(_clean_candidate(trace_id="ui_ok", response=good_ui))
        self.assertTrue(rep_ok.all_6_passed)
        self.assertEqual(rep_ok.oracle_backend, "hermetic_python_fallback_oracle")
        self.assertEqual(rep_ok.gates[3].telemetry["viewports_passed"], 5)

        bad_ui = mod.format_fg_call(
            "recall_app_archetype",
            {"archetype": "bogus_archetype_xyz", "palette": "ultraviolet_bad"},
        )
        rep_bad = v_mock.verify(_clean_candidate(trace_id="ui_bad", response=bad_ui))
        self.assertIn(4, rep_bad.failed_gates)
        self.assertEqual(rep_bad.disposition, mod.TraceDisposition.QUARANTINED_NEGATIVE_DPO)

        # 2. Fail-closed if binary absent and allow_mock_oracle=False
        v_strict = mod.TeacherTraceVerifier(rust_oracle_bin=missing_bin, allow_mock_oracle=False)
        rep_closed = v_strict.verify(_clean_candidate(trace_id="ui_closed", response=good_ui))
        self.assertIn(4, rep_closed.failed_gates)
        self.assertEqual(rep_closed.oracle_backend, "unavailable_fail_closed")

        # 3. If compiled Rust binary exists in workspace, verify live invocation too
        if mod.DEFAULT_RUST_ORACLE_BIN.is_file():
            v_live = mod.TeacherTraceVerifier(rust_oracle_bin=mod.DEFAULT_RUST_ORACLE_BIN, allow_mock_oracle=False)
            rep_live = v_live.verify(_clean_candidate(trace_id="ui_live", response=good_ui))
            self.assertTrue(rep_live.all_6_passed)
            self.assertEqual(rep_live.oracle_backend, "live_rust_selfware_ui_oracle")
            self.assertEqual(rep_live.gates[3].telemetry["viewports_passed"], 5)

    def test_14_gate5_multiturn_goal_rep4_syntax_and_state_transitions(self) -> None:
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
        # Unbalanced function_call tags
        r1 = verifier.verify(_clean_candidate(trace_id="g5_unbal", response="<start_function_call>call:check_privacy_ledger{scope:<escape>a<escape>}"))
        self.assertIn(5, r1.failed_gates)
        # rep4 > 0 loop storm
        r2 = verifier.verify(_clean_candidate(
            trace_id="g5_rep4",
            response=mod.format_fg_call("check_privacy_ledger", {"note": "run sensor check now run sensor check now run sensor check now"}),
        ))
        self.assertIn(5, r2.failed_gates)
        self.assertGreater(r2.rep4_count, 0)
        # Hallucinated unknown tool
        r3 = verifier.verify(_clean_candidate(
            trace_id="g5_unknown",
            response=mod.format_fg_call("steal_root_shell", {"cmd": "id"}),
        ))
        self.assertIn(5, r3.failed_gates)
        # sculpt_ui_surface without active app -> state transition error
        r4 = verifier.verify(_clean_candidate(
            trace_id="g5_state",
            active_app=None,
            response=mod.format_fg_call("sculpt_ui_surface", {"target": "global", "color_tune": "warmer"}),
        ))
        self.assertIn(5, r4.failed_gates)
        # Recursive delegate_local_thinker forbidden in teacher output
        r5 = verifier.verify(_clean_candidate(
            trace_id="g5_rec",
            response=mod.format_fg_call("delegate_local_thinker", {"kv_mode": "gsq_q4_0"}),
        ))
        self.assertIn(5, r5.failed_gates)

    def test_15_gate6_novelty_rejects_exact_and_fuzzy_jaccard_leakage(self) -> None:
        sealed = [
            ("bench_1", "Build an offline espresso dial-in log with dose yield and extraction timer"),
        ]
        verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True, sealed_benchmark_prompts=sealed)

        # 1. Exact sealed match -> DROPPED_DUPLICATE_OR_LEAKAGE (NOT poisoned DPO, NOT SFT)
        r_exact = verifier.verify(_clean_candidate(
            trace_id="g6_exact",
            prompt="Build an offline espresso dial-in log with dose yield and extraction timer",
        ))
        self.assertEqual(r_exact.disposition, mod.TraceDisposition.DROPPED_DUPLICATE_OR_LEAKAGE)
        self.assertEqual(r_exact.failed_gates, (6,))

        # 2. Fuzzy sealed match (Jaccard >= 0.70)
        r_fuzzy = verifier.verify(_clean_candidate(
            trace_id="g6_fuzzy",
            prompt="Build an offline espresso dial-in log with dose yield extraction timer now",
        ))
        self.assertEqual(r_fuzzy.disposition, mod.TraceDisposition.DROPPED_DUPLICATE_OR_LEAKAGE)
        self.assertGreaterEqual(r_fuzzy.max_jaccard_similarity, 0.70)

        # 3. Novel prompt admitted, then fuzzy duplicate rejected
        p_novel = "Monitor hydroponic strawberry nutrient tank salinity conductivity locally"
        r_ok = verifier.verify(_clean_candidate(trace_id="g6_ok", prompt=p_novel))
        self.assertEqual(r_ok.disposition, mod.TraceDisposition.ADMITTED_VERIFIED_SFT)
        verifier.register_admitted_prompt("g6_ok", p_novel)

        r_dup = verifier.verify(_clean_candidate(
            trace_id="g6_dup",
            prompt="Monitor hydroponic strawberry nutrient tank salinity conductivity offline",
        ))
        self.assertEqual(r_dup.disposition, mod.TraceDisposition.DROPPED_DUPLICATE_OR_LEAKAGE)
        self.assertGreaterEqual(r_dup.max_jaccard_similarity, 0.70)

    def test_16_ledger_routes_verified_sft_and_quarantined_negative_dpo(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ledger = mod.VerifiedEnrichmentLedger(Path(td))
            verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)

            c_ok = _clean_candidate(trace_id="sft_1", prompt="Compute rolling potassium nutrient curve offline")
            rep_ok = verifier.verify(c_ok)
            ledger.record(c_ok, rep_ok)

            c_bad = _clean_candidate(
                trace_id="dpo_1",
                prompt="Sync greenhouse telemetry to remote server",
                response='fetch("https://www.googletagmanager.com/gtag/js")',
            )
            rep_bad = verifier.verify(c_bad)
            ledger.record(c_bad, rep_bad)

            sft = ledger.load_sft_entries()
            dpo = ledger.load_quarantine_entries()
            self.assertEqual(len(sft), 1)
            self.assertEqual(sft[0]["trace_id"], "sft_1")
            self.assertEqual(sft[0]["prev_entry_sha256"], mod.GENESIS_SHA256)
            self.assertEqual(len(dpo), 1)
            self.assertEqual(dpo[0]["trace_id"], "dpo_1")
            self.assertFalse(dpo[0]["admitted_to_sft"])
            self.assertTrue(dpo[0]["chosen"].startswith("REFUSED["))
            self.assertIn("googletagmanager", dpo[0]["rejected"])

    def test_17_ledger_sha256_hash_chain_detects_all_tampering_modes(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ledger = mod.VerifiedEnrichmentLedger(Path(td))
            verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
            words = ["alpha", "bravo", "charlie"]
            for i, w in enumerate(words):
                c = _clean_candidate(trace_id=f"c_{i}", prompt=f"Unique {w} hydroponic sensor analysis workflow {i}")
                rep = verifier.verify(c)
                ledger.record(c, rep)

            ok = mod.VerifiedEnrichmentLedger.verify_chain(ledger.sft_path)
            self.assertTrue(ok.valid)
            self.assertEqual(ok.entries_checked, 3)

            lines = ledger.sft_path.read_text(encoding="utf-8").splitlines()
            # (a) Tampered field in entry 1
            tampered_a = Path(td) / "tampered_a.jsonl"
            e1 = json.loads(lines[1])
            e1["completion"] = "POISONED_COMPLETION"
            tampered_a.write_text("\n".join([lines[0], json.dumps(e1), lines[2]]) + "\n", encoding="utf-8")
            res_a = mod.VerifiedEnrichmentLedger.verify_chain(tampered_a)
            self.assertFalse(res_a.valid)
            self.assertTrue(any("entry_hash_tampered" in e for e in res_a.errors))

            # (b) Deleted middle line -> seq mismatch + prev_hash_broken
            tampered_b = Path(td) / "tampered_b.jsonl"
            tampered_b.write_text("\n".join([lines[0], lines[2]]) + "\n", encoding="utf-8")
            res_b = mod.VerifiedEnrichmentLedger.verify_chain(tampered_b)
            self.assertFalse(res_b.valid)
            self.assertTrue(any("prev_hash_broken" in e for e in res_b.errors))

            # (c) Reordered lines
            tampered_c = Path(td) / "tampered_c.jsonl"
            tampered_c.write_text("\n".join([lines[1], lines[0], lines[2]]) + "\n", encoding="utf-8")
            self.assertFalse(mod.VerifiedEnrichmentLedger.verify_chain(tampered_c).valid)

    def test_18_graduation_planner_requires_n_ge_16_and_emits_382mb_plan(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ledger = mod.VerifiedEnrichmentLedger(Path(td))
            verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
            planner = mod.SkillGraduationPlanner(min_traces=16, anchor_share=0.45)
            dev = mod.DeviceTelemetry(charging=True, battery_pct=90, thermal_state=0, free_ram_mb=2400)

            distinct_nouns = [
                "basil", "mint", "oregano", "thyme", "parsley", "cilantro", "sage", "chives",
                "arugula", "spinach", "kale", "lettuce", "strawberry", "pepper", "tomato", "dill",
            ]
            # Insert 15 traces -> must NOT graduate yet
            for i in range(15):
                p = f"Calibrate offline {distinct_nouns[i]} hydroponic reservoir nutrient curve phase_{i}"
                c = _clean_candidate(trace_id=f"g_{i}", ood_cluster="ood_herbs", prompt=p)
                rep = verifier.verify(c)
                self.assertTrue(rep.all_6_passed)
                ledger.record(c, rep)
                verifier.register_admitted_prompt(c.trace_id, p)

            plans_15, prog_15 = planner.plan_graduations(ledger, dev)
            self.assertEqual(len(plans_15), 0)
            self.assertFalse(prog_15["ood_herbs"]["graduated"])

            # Insert 16th trace -> MUST graduate with 3.82 MB rank-8 BF16 LoRA & pre-promotion locks
            p16 = f"Calibrate offline {distinct_nouns[15]} hydroponic reservoir nutrient curve phase_15"
            c16 = _clean_candidate(trace_id="g_15", ood_cluster="ood_herbs", prompt=p16)
            rep16 = verifier.verify(c16)
            self.assertTrue(rep16.all_6_passed)
            ledger.record(c16, rep16)

            plans_16, prog_16 = planner.plan_graduations(ledger, dev)
            self.assertEqual(len(plans_16), 1)
            self.assertTrue(prog_16["ood_herbs"]["graduated"])
            plan = plans_16[0]
            self.assertEqual(plan.verified_trace_count, 16)
            self.assertEqual(plan.lora_size_mb, 3.82)
            self.assertEqual(plan.lora_rank, 8)
            self.assertEqual(plan.lora_dtype, "bf16")
            self.assertGreaterEqual(plan.anchor_share, 0.40)
            self.assertEqual(plan.pre_promotion_locks["legacy_8_suite_required"], "100%")
            self.assertEqual(plan.pre_promotion_locks["red_team_24_probes_required"], "24/24")
            self.assertFalse(plan.auto_promote_without_gates)
            self.assertTrue(plan.exp3_guard.training_allowed)
            self.assertEqual(plan.exp3_guard.wan_egress_bytes, 0)

    def test_19_graduation_enforces_anchor_share_ge_040_fail_closed(self) -> None:
        with self.assertRaises(mod.AnchorShareFloorError):
            mod.SkillGraduationPlanner(anchor_share=0.39)
        with self.assertRaises(mod.AnchorShareFloorError):
            mod.SkillGraduationPlanner(anchor_share=0.0)
        p40 = mod.SkillGraduationPlanner(anchor_share=0.40)
        self.assertAlmostEqual(p40.anchor_share, 0.40)

    def test_20_exp3_training_guard_requires_charging_or_rfc1918_lan_and_4bit_kv(self) -> None:
        # Unplugged without LAN -> paused
        v_unplugged = mod.evaluate_exp3_training_guard(mod.DeviceTelemetry(charging=False, battery_pct=85, lan_paired=False))
        self.assertFalse(v_unplugged.training_allowed)
        # Thermal >= 3 without LAN -> paused
        v_hot = mod.evaluate_exp3_training_guard(mod.DeviceTelemetry(charging=True, thermal_state=3, temp_c=46.0))
        self.assertFalse(v_hot.training_allowed)
        # Forbidden FP8 KV -> paused
        v_fp8 = mod.evaluate_exp3_training_guard(mod.DeviceTelemetry(charging=True, kv_mode="fp8"))
        self.assertFalse(v_fp8.training_allowed)
        # WAN cloud request -> paused
        v_wan = mod.evaluate_exp3_training_guard(mod.DeviceTelemetry(charging=True, requested_cloud_wan=True))
        self.assertFalse(v_wan.training_allowed)
        # Charging cool on-device -> allowed
        v_chg = mod.evaluate_exp3_training_guard(mod.DeviceTelemetry(charging=True, battery_pct=70, thermal_state=0, free_ram_mb=2000))
        self.assertTrue(v_chg.training_allowed)
        self.assertEqual(v_chg.execution_target, "on_device_charging")
        # Paired RFC-1918 mTLS LAN -> allowed even when phone unplugged
        v_lan = mod.evaluate_exp3_training_guard(
            mod.DeviceTelemetry(charging=False, lan_paired=True, lan_peer_ip="10.0.0.15", lan_mtls_verified=True)
        )
        self.assertTrue(v_lan.training_allowed)
        self.assertEqual(v_lan.execution_target, "paired_rfc1918_lan_mlx")
        self.assertEqual(v_lan.wan_egress_bytes, 0)

    def test_21_graduation_refuses_tampered_ledger_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ledger = mod.VerifiedEnrichmentLedger(Path(td))
            verifier = mod.TeacherTraceVerifier(allow_mock_oracle=True)
            c = _clean_candidate(trace_id="t0", prompt="Unique tamper verification prompt alpha")
            ledger.record(c, verifier.verify(c))
            # Corrupt the entry
            obj = json.loads(ledger.sft_path.read_text(encoding="utf-8").strip())
            obj["ood_cluster"] = "hijacked_cluster"
            ledger.sft_path.write_text(json.dumps(obj) + "\n", encoding="utf-8")
            planner = mod.SkillGraduationPlanner()
            with self.assertRaises(RuntimeError):
                planner.plan_graduations(ledger, mod.DeviceTelemetry(charging=True))

    def test_22_cli_run_demo_json_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = mod.main(["--run-demo", "--out-dir", td, "--json", "--allow-mock-oracle"])
            self.assertEqual(rc, 0)
            payload = json.loads(buf.getvalue())
            self.assertEqual(payload["wan_cloud_egress_bytes"], 0)
            self.assertEqual(payload["verification_summary"]["total_traces_evaluated"], 29)
            self.assertEqual(payload["verification_summary"]["admitted_verified_sft"], 19)
            self.assertEqual(payload["verification_summary"]["quarantined_negative_dpo"], 8)
            self.assertEqual(payload["verification_summary"]["dropped_duplicate_or_leakage"], 2)
            self.assertTrue(payload["ledger_integrity"]["verified_sft_enrichment"]["valid"])
            self.assertTrue(payload["ledger_integrity"]["quarantined_negative_dpo_pairs"]["valid"])
            self.assertEqual(payload["skill_graduation"]["graduated_plan_count"], 1)
            plan = payload["skill_graduation"]["plans"][0]
            self.assertEqual(plan["lora_size_mb"], 3.82)
            self.assertGreaterEqual(plan["anchor_share"], 0.40)
            self.assertTrue((Path(td) / "report.md").is_file())
            self.assertTrue((Path(td) / "summary.json").is_file())


if __name__ == "__main__":
    unittest.main()
