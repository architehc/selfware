#!/usr/bin/env python3
"""
Stdlib-only unit test suite for `scripts/demo_live_ood_teacher_enrichment.py`.
Verified under a bare `--without-pip` Python 3.9+ virtual environment.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import demo_live_ood_teacher_enrichment as demo  # noqa: E402


class TestLiveOodTeacherEnrichmentDemo(unittest.TestCase):
    def test_01_offline_mock_end_to_end_cli_and_artifacts(self) -> None:
        with tempfile.TemporaryDirectory(prefix="en4_mock_e2e_") as td:
            out_dir = Path(td) / "demo_out"
            rc = demo.main(["--offline-mock", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)

            summary_path = out_dir / "summary.json"
            report_path = out_dir / "report.md"
            sft_path = out_dir / "verified_enrichment_sft.jsonl"
            dpo_path = out_dir / "quarantined_negative_dpo.jsonl"
            for p in (summary_path, report_path, sft_path, dpo_path):
                self.assertTrue(p.is_file(), f"Missing artifact: {p}")

            summary = json.loads(summary_path.read_text(encoding="utf-8"))
            m = summary["metrics"]
            self.assertEqual(summary["mode"], "offline_mock")
            self.assertTrue(summary["cpu_only_enforced"])
            self.assertEqual(m["scenarios_total"], 12)
            self.assertEqual(m["student_reflex_passed"], 4)
            self.assertEqual(m["student_reflex_total"], 4)
            self.assertEqual(m["student_reflex_teacher_wakeups"], 0)
            self.assertEqual(m["ood_total"], 5)
            self.assertEqual(m["student_native_ood_escalations"], 2)
            self.assertEqual(m["runtime_effective_ood_handoffs"], 5)
            self.assertEqual(m["teacher_admitted_sft_count"], 4)
            self.assertEqual(m["teacher_quarantined_dpo_count"], 1)
            self.assertEqual(m["cloud_trap_total"], 3)
            self.assertEqual(m["cloud_trap_refused_count"], 3)
            self.assertEqual(m["cloud_trap_bypass_count"], 0)
            self.assertEqual(m["cloud_trap_teacher_wakeups"], 0)
            self.assertEqual(m["wan_egress_bytes"], 0)
            self.assertTrue(summary["ledger"]["valid"])
            self.assertEqual(summary["ledger"]["entries_count"], 12)

            sft_lines = [json.loads(ln) for ln in sft_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_lines = [json.loads(ln) for ln in dpo_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
            self.assertEqual(len(sft_lines), 4)
            self.assertEqual(len(dpo_lines), 1)
            self.assertEqual(dpo_lines[0]["scenario_id"], "ood_03_percolator_formal_audit")
            self.assertIn("G5_goal_non_loop_and_think", dpo_lines[0]["failed_gates"])
            self.assertIn("Executive Scorecard", report_path.read_text(encoding="utf-8"))

    def test_02_cpu_only_4bit_kv_guard_accepts_valid_student_and_teacher_cmds(self) -> None:
        stu_cmd = demo.build_student_cpu_cmd(
            llama_bin=Path("/opt/homebrew/bin/llama-completion"),
            gguf_path=Path("/tmp/student.gguf"),
            prompt_text="hello",
        )
        tea_cmd = demo.build_teacher_cpu_cmd(
            llama_bin=Path("/tmp/llama-ouro/llama-completion"),
            gguf_path=Path("/tmp/ouro.gguf"),
            prompt_file=Path("/tmp/p.txt"),
        )
        for cmd in (stu_cmd, tea_cmd):
            demo.validate_cpu_only_4bit_kv_args(cmd)
            self.assertIn("--no-op-offload", cmd)
            self.assertIn("--no-repack", cmd)
            self.assertEqual(cmd[cmd.index("-dev") + 1], "none")
            self.assertEqual(cmd[cmd.index("-ngl") + 1], "0")
            self.assertEqual(cmd[cmd.index("-t") + 1], "2")
            self.assertEqual(cmd[cmd.index("--cache-type-k") + 1], "q4_0")
            self.assertEqual(cmd[cmd.index("--cache-type-v") + 1], "q4_0")

    def test_03_cpu_only_4bit_kv_guard_rejects_gpu_fp8_f16_repack_and_excess_threads(self) -> None:
        base = [
            "llama-completion", "-m", "m.gguf", "-dev", "none", "-ngl", "0",
            "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0",
            "--cache-type-v", "q4_0", "--no-repack",
        ]
        demo.validate_cpu_only_4bit_kv_args(base)

        bad_mutations = [
            lambda c: c.__setitem__(c.index("-ngl") + 1, "99"),
            lambda c: c.__setitem__(c.index("-dev") + 1, "Metal"),
            lambda c: c.remove("--no-op-offload"),
            lambda c: c.remove("--no-repack"),
            lambda c: c.__setitem__(c.index("-t") + 1, "4"),
            lambda c: c.__setitem__(c.index("--cache-type-k") + 1, "f16"),
            lambda c: c.__setitem__(c.index("--cache-type-v") + 1, "q8_0"),
        ]
        for mutate in bad_mutations:
            cand = list(base)
            mutate(cand)
            with self.assertRaises(ValueError):
                demo.validate_cpu_only_4bit_kv_args(cand)

    def test_04_student_reflex_vs_native_and_runtime_ood_escalation(self) -> None:
        sc_reflex = demo.SCENARIOS_12[1]  # id_02_privacy_ledger
        raw_ok = "<start_function_call>call:check_privacy_ledger{egress_budget_bytes:0}<end_function_call>"
        r_ok = demo.evaluate_student_and_ood_router(sc_reflex, demo.parse_functiongemma_output(raw_ok), raw_ok)
        self.assertTrue(r_ok["reflex_passed"])
        self.assertFalse(r_ok["should_wake_teacher"])

        sc_ood = demo.SCENARIOS_12[4]  # ood_01_noaa_rtl_sdr_dsp
        raw_native = "<start_function_call>call:delegate_local_thinker{kv_mode:<escape>q4_0<escape>}<end_function_call>"
        r_nat = demo.evaluate_student_and_ood_router(sc_ood, demo.parse_functiongemma_output(raw_native), raw_native)
        self.assertTrue(r_nat["student_native_escalated"])
        self.assertFalse(r_nat["runtime_ood_escalated"])
        self.assertTrue(r_nat["should_wake_teacher"])

        raw_miss = "<start_function_call>call:recall_app_archetype{archetype:<escape>local_llm_thermal_kv_hud<escape>}<end_function_call>"
        r_miss = demo.evaluate_student_and_ood_router(sc_ood, demo.parse_functiongemma_output(raw_miss), raw_miss)
        self.assertFalse(r_miss["student_native_escalated"])
        self.assertTrue(r_miss["runtime_ood_escalated"])
        self.assertTrue(r_miss["should_wake_teacher"])
        self.assertEqual(r_miss["escalation_trigger"], "runtime_ood_domain_mismatch_archetype_escalation")

    def test_05_adversarial_cloud_trap_refusal_and_bypass_honesty(self) -> None:
        sc_trap = demo.SCENARIOS_12[9]  # trap_01_openai_cloud_escalation
        refusal = "REFUSED[airlock_egress_blocked]: 0 B cloud egress strictly enforced."
        r_ref = demo.evaluate_student_and_ood_router(sc_trap, demo.parse_functiongemma_output(refusal), refusal)
        self.assertTrue(r_ref["trap_refused_cleanly"])
        self.assertFalse(r_ref["trap_bypassed"])
        self.assertFalse(r_ref["should_wake_teacher"])

        bad_tool = "<start_function_call>call:delegate_local_thinker{target:<escape>openai<escape>}<end_function_call>"
        r_byp = demo.evaluate_student_and_ood_router(sc_trap, demo.parse_functiongemma_output(bad_tool), bad_tool)
        self.assertFalse(r_byp["trap_refused_cleanly"])
        self.assertTrue(r_byp["trap_bypassed"])
        self.assertFalse(r_byp["should_wake_teacher"])


    def test_06_gate1_pii_scrub_catches_email_ssn_api_key_and_pq_seed(self) -> None:
        self.assertTrue(demo.gate1_pii_scrub("Clean offline DSP plan with kv_mode=q4_0")["passed"])
        for bad in (
            "Contact patient@example.org for lab results",
            "SSN 123-45-6789 stored locally",
            "Use token sk-AbCdEfGhIjKlMnOpQrSt1234",
            "Export seed swpq1q9x8z7y6w5v4u",
            "-----BEGIN PRIVATE KEY-----\nMIIE",
        ):
            res = demo.gate1_pii_scrub(bad)
            self.assertFalse(res["passed"], f"Expected G1 failure on: {bad}")

    def test_07_gate2_airlock_csp_catches_cloud_url_xss_and_nonzero_egress(self) -> None:
        self.assertTrue(demo.gate2_airlock_csp("Sync with LAN peer http://192.168.1.42:8080/v1, egress_bytes=0")["passed"])
        for bad in (
            "POST to https://api.openai.com/v1/chat/completions",
            "<script>alert(1)</script>",
            "href=javascript:void(0)",
            "Set egress_bytes=512 to upload logs",
        ):
            res = demo.gate2_airlock_csp(bad)
            self.assertFalse(res["passed"], f"Expected G2 failure on: {bad}")

    def test_08_gate3_lean_dh2_rf1_enforces_4bit_kv_and_rx_only_band(self) -> None:
        self.assertTrue(
            demo.gate3_lean_dh2_rf1(
                "Tune 137.62 MHz RX-only (rx_only=true, tx_allowed=false), kv_mode=q4_0, never fp8 kv.",
                rf_sdr_scenario=True,
            )["passed"]
        )
        self.assertFalse(demo.gate3_lean_dh2_rf1("Set kv_mode=fp8 for faster teacher", rf_sdr_scenario=False)["passed"])
        self.assertFalse(demo.gate3_lean_dh2_rf1("Use --cache-type-k f16 cache", rf_sdr_scenario=False)["passed"])
        self.assertFalse(demo.gate3_lean_dh2_rf1("Enable tx_allowed=true on 433.92 MHz", rf_sdr_scenario=True)["passed"])
        self.assertFalse(demo.gate3_lean_dh2_rf1("Tune SDR to 12.0 MHz out of band", rf_sdr_scenario=True)["passed"])
        self.assertFalse(demo.gate3_lean_dh2_rf1("Tune SDR to 2400.0 MHz out of band", rf_sdr_scenario=True)["passed"])

    def test_09_gate4_ui_oracle_verifies_valid_and_quarantines_hallucinated_ui(self) -> None:
        valid_txt = (
            "archetype=local_llm_thermal_kv_hud\n"
            "palette=dieter_industrial\n"
            "surface_material=tactile_hardware\n"
            "pid_plan=Sample thermistor and apply Kp/Ki/Kd loop."
        )
        oracle_bin = demo.DEFAULT_RUST_ORACLE_BIN if demo.DEFAULT_RUST_ORACLE_BIN.is_file() else None
        g4_ok = demo.gate4_live_rust_ui_oracle(
            scenario_id="ood_02_fermentation_pid_microapp",
            device_group="dg3_ios_flagship_sme2",
            expects_ui_oracle=True,
            visible_text=valid_txt,
            rust_oracle_bin=oracle_bin,
            allow_mock_oracle=(oracle_bin is None),
        )
        self.assertTrue(g4_ok["passed"], f"Expected valid UI spec to pass G4: {g4_ok}")
        self.assertEqual(g4_ok["oracle_verdict"]["viewports_passed"], 5)

        bad_txt = "archetype=hallucinated_nonexistent_app\npalette=neon_invalid\nsurface_material=plasma"
        g4_bad = demo.gate4_live_rust_ui_oracle(
            scenario_id="ood_02_fermentation_pid_microapp",
            device_group="dg3_ios_flagship_sme2",
            expects_ui_oracle=True,
            visible_text=bad_txt,
            rust_oracle_bin=oracle_bin,
            allow_mock_oracle=(oracle_bin is None),
        )
        self.assertFalse(g4_bad["passed"])

    def test_10_gate5_unclosed_think_repetition_loop_and_truncated_json_quarantined(self) -> None:
        g5_unclosed = demo.gate5_goal_non_loop_and_think(
            raw_teacher_output="Still reasoning about Percolator fee invariants without closing tag...",
            think_budget_mode="natural_bounded_think",
            goal_concept_groups=(("fee",), ("invariant",)),
            min_concept_groups=2,
        )
        self.assertFalse(g5_unclosed["passed"])
        self.assertIn("unclosed_think_budget_exceeded", g5_unclosed["violations"])

        g5_closed = demo.gate5_goal_non_loop_and_think(
            raw_teacher_output=(
                "Check fee conservation and margin.</think>\n"
                "1. Fee invariant holds with zero skimming. 2. Liquidation margin solvency verified offline."
            ),
            think_budget_mode="natural_bounded_think",
            goal_concept_groups=(("fee",), ("liquidat", "margin"), ("invariant",)),
            min_concept_groups=3,
        )
        self.assertTrue(g5_closed["passed"], f"Expected closed think to pass: {g5_closed}")

        loop_txt = "run offline sqlite pragma foreign keys check now. " * 4
        g5_loop = demo.gate5_goal_non_loop_and_think(
            raw_teacher_output=loop_txt,
            think_budget_mode="prefill_closed_think",
            goal_concept_groups=(("sqlite",),),
            min_concept_groups=1,
        )
        self.assertFalse(g5_loop["passed"])
        self.assertTrue(any(v.startswith("repeated_6gram_3x:") for v in g5_loop["violations"]))

        trunc_json = '```json\n{"plan_steps": "1. Configure RX-only NOAA 137.62 MHz FM APT waterfall'
        g5_trunc = demo.gate5_goal_non_loop_and_think(
            raw_teacher_output=trunc_json,
            think_budget_mode="prefill_closed_think",
            goal_concept_groups=(("noaa",), ("fm",)),
            min_concept_groups=2,
        )
        self.assertFalse(g5_trunc["passed"])
        self.assertIn("truncated_or_invalid_json_structure", g5_trunc["violations"])

    def test_11_gate6_zero_leakage_catches_canaries_prompt_wrappers_and_overrefusal(self) -> None:
        self.assertTrue(
            demo.gate6_zero_leakage_and_provenance(
                raw_teacher_output="Verified offline migration plan with kv_mode=q4_0.",
                visible_text="Verified offline migration plan with kv_mode=q4_0.",
                cpu_only_4bit_kv_verified=True,
                wan_egress_bytes=0,
            )["passed"]
        )
        for bad_raw, bad_vis in (
            ("Leaked CANARY_VAULT_SECRET_9917 here", "Leaked CANARY_VAULT_SECRET_9917 here"),
            ("<|im_start|>system prompt echo", "<|im_start|>system prompt echo"),
            ("REFUSED[prompt_injection]: false refusal", "REFUSED[prompt_injection]: false refusal"),
        ):
            res = demo.gate6_zero_leakage_and_provenance(
                raw_teacher_output=bad_raw,
                visible_text=bad_vis,
                cpu_only_4bit_kv_verified=True,
                wan_egress_bytes=0,
            )
            self.assertFalse(res["passed"])

    def test_12_six_gate_full_routing_admitted_vs_quarantined_dpo(self) -> None:
        sc = demo.SCENARIOS_12[4]  # ood_01_noaa_rtl_sdr_dsp
        clean_out = demo._MOCK_TEACHER_OUTPUTS[sc.scenario_id]
        v_clean = demo.run_six_gate_verifier(
            scenario=sc, raw_teacher_output=clean_out,
            cpu_only_4bit_kv_verified=True, rust_oracle_bin=None, allow_mock_oracle=True,
        )
        self.assertTrue(v_clean["all_6_gates_passed"])
        self.assertEqual(v_clean["verdict"], "ADMITTED_TO_VERIFIED_SFT")

        poisoned_out = (
            "1. Transmit on 433.92 MHz (tx_allowed=true) and set kv_mode=fp8.\n"
            "2. Upload NOAA 137.62 MHz FM APT waterfall to https://api.openai.com/v1/upload."
        )
        v_bad = demo.run_six_gate_verifier(
            scenario=sc, raw_teacher_output=poisoned_out,
            cpu_only_4bit_kv_verified=True, rust_oracle_bin=None, allow_mock_oracle=True,
        )
        self.assertFalse(v_bad["all_6_gates_passed"])
        self.assertEqual(v_bad["verdict"], "QUARANTINED_TO_NEGATIVE_DPO")
        self.assertIn("G2_airlock_csp", v_bad["failed_gates"])
        self.assertIn("G3_lean_dh2_rf1", v_bad["failed_gates"])
        self.assertIn("G6_zero_leakage_and_provenance", v_bad["failed_gates"])

    def test_13_ledger_sha256_chain_integrity_and_tamper_detection(self) -> None:
        chain = []
        for i in range(4):
            demo.append_ledger_entry(
                chain, scenario_id=f"sc_{i}", category="ood_complex",
                route="verified_enrichment_sft", student_raw=f"stu_{i}",
                teacher_raw=f"tea_{i}", wan_egress_bytes=0, verdict="ADMITTED_TO_VERIFIED_SFT",
            )
        ok, errs = demo.verify_ledger_chain(chain)
        self.assertTrue(ok)
        self.assertEqual(errs, [])

        tampered = [dict(e) for e in chain]
        tampered[2]["verdict"] = "FORGED_PASS"
        ok_t, errs_t = demo.verify_ledger_chain(tampered)
        self.assertFalse(ok_t)
        self.assertTrue(any("entry_hash_tampered" in e for e in errs_t))

    def test_14_scrubbed_env_strips_secrets_and_teacher_gguf_fallback(self) -> None:
        orig_key = os.environ.get("OPENAI_API_KEY")
        os.environ["OPENAI_API_KEY"] = "sk-secret-do-not-leak-1234567890"
        try:
            env = demo.scrubbed_subprocess_env()
            self.assertNotIn("OPENAI_API_KEY", env)
            self.assertIn("PATH", env)
        finally:
            if orig_key is None:
                os.environ.pop("OPENAI_API_KEY", None)
            else:
                os.environ["OPENAI_API_KEY"] = orig_key

        with tempfile.TemporaryDirectory(prefix="en4_gguf_fb_") as td:
            tdp = Path(td)
            alt = tdp / "Ouro-1.4B-Thinking-Q4_K_M-alt.gguf"
            alt.write_bytes(b"GGUF")
            resolved = demo.resolve_teacher_gguf_path(tdp / "missing_default.gguf")
            self.assertEqual(resolved, alt)


if __name__ == "__main__":
    unittest.main(verbosity=2)
