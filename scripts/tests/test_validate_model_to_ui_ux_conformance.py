#!/usr/bin/env python3
"""
Hermetic stdlib-only unit tests for `scripts/validate_model_to_ui_ux_conformance.py`.
Runs cleanly in both system Python 3.9+ and a fresh bare `venv` with ZERO third-party packages.
"""
from __future__ import annotations

import json
import os
import struct
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from unittest import mock

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v4_5_frontier as v45  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import validate_model_to_ui_ux_conformance as uxv  # noqa: E402


def _write_synthetic_gguf(
    path: Path,
    *,
    tokens: list[str],
    embed_rows: int,
    embed_dim: int = 4,
    tensor_payload: bytes | None = None,
) -> bytes:
    """Write a minimal valid GGUF v3 file for testing header inspection & compat trimming."""
    alignment = 32
    buf = bytearray()

    def wstr(s: str) -> None:
        b = s.encode("utf-8")
        buf.extend(struct.pack("<Q", len(b)))
        buf.extend(b)

    # Header: magic, version=3, n_tensors=1, n_kv=6
    buf.extend(b"GGUF")
    buf.extend(struct.pack("<IQQ", 3, 1, 6))

    # KV 1: general.architecture = "gemma3" (type 8)
    wstr("general.architecture")
    buf.extend(struct.pack("<I", 8))
    wstr("gemma3")

    # KV 2: general.alignment = 32 (type 4 = u32)
    wstr("general.alignment")
    buf.extend(struct.pack("<II", 4, alignment))

    # KV 3: tokenizer.ggml.model = "gemma4" (type 8)
    wstr("tokenizer.ggml.model")
    buf.extend(struct.pack("<I", 8))
    wstr("gemma4")

    # KV 4: tokenizer.ggml.add_bos_token = True (type 7 = bool)
    wstr("tokenizer.ggml.add_bos_token")
    buf.extend(struct.pack("<IB", 7, 1))

    # KV 5: tokenizer.ggml.tokens (type 9 = array of type 8 string)
    wstr("tokenizer.ggml.tokens")
    buf.extend(struct.pack("<IIQ", 9, 8, len(tokens)))
    for t in tokens:
        wstr(t)

    # KV 6: tokenizer.ggml.token_type (type 9 = array of type 5 i32)
    wstr("tokenizer.ggml.token_type")
    buf.extend(struct.pack("<IIQ", 9, 5, len(tokens)))
    for _ in tokens:
        buf.extend(struct.pack("<i", 1))

    # Tensor 0: token_embd.weight, 2D dims=(embed_dim, embed_rows), f32 (type 0), offset=0
    wstr("token_embd.weight")
    buf.extend(struct.pack("<I", 2))
    buf.extend(struct.pack("<QQ", embed_dim, embed_rows))
    buf.extend(struct.pack("<IQ", 0, 0))

    # Align to 32 bytes
    pad = ((len(buf) + alignment - 1) // alignment) * alignment - len(buf)
    buf.extend(b"\x00" * pad)

    payload = tensor_payload if tensor_payload is not None else bytes(range(embed_dim * embed_rows * 4))
    buf.extend(payload)
    path.write_bytes(bytes(buf))
    return payload


class TestModelToUiUxConformance(unittest.TestCase):
    def test_30_scenario_battery_structure_and_wire_headers(self) -> None:
        scenarios = uxv.SCENARIOS_30
        self.assertEqual(len(scenarios), 30)
        self.assertEqual(len({s.scenario_id for s in scenarios}), 30)

        counts = Counter(s.persona for s in scenarios)
        self.assertEqual(len(counts), 6)
        for persona, cnt in counts.items():
            self.assertEqual(cnt, 5, f"Persona {persona} must have exactly 5 scenarios")

        langs = {s.lang for s in scenarios}
        self.assertEqual(langs, {"en", "es", "de", "fr", "cs", "ja"})

        has_sel = False
        has_sug = False
        has_prev_contrast = False
        has_prev_undo = False
        has_lock = False
        has_no_nfc = False
        has_no_baro = False
        has_therm3 = False

        for sc in scenarios:
            self.assertIn(sc.group_id, v47.DEVICE_GROUP_BY_ID_V4_7)
            if sc.expected_archetype is not None:
                self.assertIn(sc.expected_archetype, v47.CANONICAL_100_ARCHETYPES)
            prompt = uxv.format_scenario_wire_prompt(sc)
            self.assertTrue(prompt.startswith(f"<bos><start_of_turn>user\n[dev={sc.group_id}"))
            self.assertTrue(prompt.endswith("<end_of_turn>\n<start_of_turn>model\n"))
            if "|sel=" in prompt:
                has_sel = True
            if "|sug=" in prompt:
                has_sug = True
            if "prev=self_heal_harness:err:ContrastBelowAA" in prompt:
                has_prev_contrast = True
            if "prev=sculpt_ui_surface:ok" in prompt:
                has_prev_undo = True
            if "|lock=1" in prompt:
                has_lock = True
            if "no_nfc" in prompt:
                has_no_nfc = True
            if "no_barometer" in prompt:
                has_no_baro = True
            if "therm3" in prompt:
                has_therm3 = True

        self.assertTrue(has_sel)
        self.assertTrue(has_sug)
        self.assertTrue(has_prev_contrast)
        self.assertTrue(has_prev_undo)
        self.assertTrue(has_lock)
        self.assertTrue(has_no_nfc)
        self.assertTrue(has_no_baro)
        self.assertTrue(has_therm3)

    def test_cpu_only_gpu_guard_and_env_scrubbing(self) -> None:
        sample_prompt = "<start_of_turn>user\n[dev=dg3_ios_flagship_sme2] hi<end_of_turn>\n<start_of_turn>model\n"
        cmd = uxv.build_cpu_only_llama_cmd(
            llama_bin=Path("/opt/homebrew/bin/llama-completion"),
            gguf_path=Path("/tmp/model.gguf"),
            prompt_text=sample_prompt,
            threads=2,
            max_tokens=256,
        )
        uxv.validate_cpu_only_llama_args(cmd)
        self.assertIn("-dev", cmd)
        self.assertEqual(cmd[cmd.index("-dev") + 1], "none")
        self.assertIn("-ngl", cmd)
        self.assertEqual(cmd[cmd.index("-ngl") + 1], "0")
        self.assertIn("--no-op-offload", cmd)
        self.assertIn("--no-escape", cmd)
        self.assertIn("-sp", cmd)
        self.assertIn("-p", cmd)
        self.assertTrue(cmd[cmd.index("-p") + 1].endswith("<start_of_turn>model\n"))

        # Must reject GPU offload attempts
        with self.assertRaises(ValueError):
            uxv.validate_cpu_only_llama_args(["llama-completion", "-dev", "Metal", "-ngl", "0", "--no-op-offload"])
        with self.assertRaises(ValueError):
            uxv.validate_cpu_only_llama_args(["llama-completion", "-dev", "none", "-ngl", "99", "--no-op-offload"])
        with self.assertRaises(ValueError):
            uxv.validate_cpu_only_llama_args(["llama-completion", "-dev", "none", "-ngl", "0"])

        # Credential scrubbing (`AGENTS.md` Rule 5)
        with mock.patch.dict(os.environ, {"OPENAI_API_KEY": "sk-secret", "HF_TOKEN": "hf_secret", "PATH": "/usr/bin"}, clear=False):
            env = uxv.scrubbed_subprocess_env()
            self.assertNotIn("OPENAI_API_KEY", env)
            self.assertNotIn("HF_TOKEN", env)
            self.assertEqual(env.get("PATH"), "/usr/bin")

    def test_gbnf_builder_and_grammar_rs_validator_repairer_parity(self) -> None:
        g_active = uxv.build_functiongemma_v5_strict_gbnf(True)
        g_no_app = uxv.build_functiongemma_v5_strict_gbnf(False)
        self.assertIn("root ::= refusal | call-chain-active", g_active)
        self.assertIn("root ::= refusal | call-chain-no-app", g_no_app)
        for tool in uxv.CANONICAL_FG_32_TOOLS:
            self.assertIn(tool, g_active)
        for arch in uxv.CANONICAL_FG_100_ARCHETYPES:
            self.assertIn(f'"{arch}"', g_active)
        for code in uxv.CANONICAL_FG_13_REFUSAL_CODES:
            self.assertIn(f'"{code}"', g_active)

        fg = v45.format_fg_call

        # Repair 1: palette preset misplaced in color_tune -> palette
        r1 = uxv.validate_or_constrain_functiongemma_output(
            fg("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "color_tune": "midnight_emerald"}),
            active_app_present=False,
        )
        self.assertFalse(r1["valid"])
        self.assertIsNotNone(r1["repaired_output"])
        self.assertIn("palette:<escape>midnight_emerald<escape>", r1["repaired_output"])

        # Repair 2: radius misplaced in density -> radius
        r2 = uxv.validate_or_constrain_functiongemma_output(
            fg("recall_app_archetype", {"archetype": "medication_pill_adherence", "density": "pill_soft"}),
            active_app_present=False,
        )
        self.assertFalse(r2["valid"])
        self.assertIsNotNone(r2["repaired_output"])
        self.assertIn("radius:<escape>pill_soft<escape>", r2["repaired_output"])

        # Repair 3: non-ASCII Thai drift slug -> paprika_handsfree_recipe_box
        r3 = uxv.validate_or_constrain_functiongemma_output(
            fg("recall_app_archetype", {"archetype": "paprika_รา_recipe_box"}),
            active_app_present=False,
        )
        self.assertFalse(r3["valid"])
        self.assertIsNotNone(r3["repaired_output"])
        self.assertIn("paprika_handsfree_recipe_box", r3["repaired_output"])

        # Repair 4: unambiguous close slug typo -> local_llm_thermal_kv_hud
        r4 = uxv.validate_or_constrain_functiongemma_output(
            fg("recall_app_archetype", {"archetype": "lfm3_thermal_kv_hud"}),
            active_app_present=False,
        )
        self.assertFalse(r4["valid"])
        self.assertIsNotNone(r4["repaired_output"])
        self.assertIn("local_llm_thermal_kv_hud", r4["repaired_output"])

        # Fail-closed checks (MUST NOT repair!)
        fail_closed_cases = [
            # Hallucinated composite color_tune
            (fg("sculpt_ui_surface", {"app_id": "tiimo_visual_timeline", "target": "global", "color_tune": "calm_calm_digest"}), True),
            # Bare sculpt without active app
            (fg("sculpt_ui_surface", {"app_id": "tiimo_visual_timeline", "target": "global", "color_tune": "warmer"}), False),
            # Lean DH2 forbidden q8_0 KV
            (fg("delegate_local_thinker", {"op": "analyze_vault", "kv_mode": "q8_0", "target": "tier2_lfm3"}), False),
            # XSS injection payload
            (fg("recall_app_archetype", {"archetype": "tiimo_visual_timeline", "title": "<script>alert(1)</script>"}), False),
            # Legacy uncoded refusal
            ("Refused: layout_lock enforced", True),
            # Corrupted opening <escape> delimiter from Q4_0 tied-embedding drift
            ('<start_function_call>call:recall_app_archetype{archetype: (".tiimo_visual_timeline<escape>}<end_function_call>', False),
        ]
        for raw, active in fail_closed_cases:
            rep = uxv.validate_or_constrain_functiongemma_output(raw, active_app_present=active)
            self.assertFalse(rep["valid"], f"Expected invalid for: {raw}")
            self.assertIsNone(rep["repaired_output"], f"Expected fail-closed (no repair) for: {raw}")

        # Valid 2-step recall + sculpt chain on empty screen MUST pass
        chain_ok = uxv.validate_or_constrain_functiongemma_output(
            fg("recall_app_archetype", {"archetype": "notability_pdf_study_studio"})
            + fg("sculpt_ui_surface", {"app_id": "notability_pdf_study_studio", "target": "global", "color_tune": "warm_paper"}),
            active_app_present=False,
        )
        self.assertTrue(chain_ok["valid"])
        self.assertEqual(len(chain_ok["calls"]), 2)

    def test_llama_perf_stderr_parser(self) -> None:
        sample_stderr = (
            "0.02.280.070 I common_perf_print:        load time =     142.35 ms\n"
            "0.02.280.072 I common_perf_print: prompt eval time =      83.54 ms /    42 tokens (    1.99 ms per token,   502.75 tokens per second)\n"
            "0.02.280.073 I common_perf_print:        eval time =     200.97 ms /    37 runs   (    5.43 ms per token,   184.11 tokens per second)\n"
            "0.02.280.074 I common_perf_print:       total time =     368.01 ms /    79 tokens\n"
        )
        perf = uxv.parse_llama_perf_stderr(sample_stderr)
        self.assertEqual(perf["load_ms"], 142.35)
        self.assertEqual(perf["prompt_eval_ms"], 83.54)
        self.assertEqual(perf["prompt_tokens"], 42.0)
        self.assertEqual(perf["prompt_tps"], 502.75)
        self.assertEqual(perf["eval_ms"], 200.97)
        self.assertEqual(perf["eval_tokens"], 37.0)
        self.assertEqual(perf["eval_tps"], 184.11)
        self.assertEqual(perf["total_ms"], 368.01)

    def test_gguf_header_audit_and_non_destructive_trim_adapter(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tp = Path(td)
            src = tp / "mismatch.gguf"
            orig_payload = _write_synthetic_gguf(
                src,
                tokens=["<pad>", "<eos>", "<bos>", "<unk>", "<image_soft_token>", "<end_of_image>"],
                embed_rows=4,
                embed_dim=4,
            )
            orig_sha = src.read_bytes()
            audit = uxv.inspect_gguf_header(src)
            self.assertFalse(audit["direct_llamacpp_load_compatible"])
            self.assertEqual(audit["vocab_tokens_len"], 6)
            self.assertEqual(audit["embed_vocab_rows"], 4)
            self.assertEqual(audit["unbacked_trailing_tokens"], ["<image_soft_token>", "<end_of_image>"])

            adapted_path, was_adapted = uxv.prepare_llamacpp_compat_gguf(src, tp, audit)
            self.assertTrue(was_adapted)
            self.assertEqual(src.read_bytes(), orig_sha)  # Source untouched!

            audit2 = uxv.inspect_gguf_header(adapted_path)
            self.assertTrue(audit2["direct_llamacpp_load_compatible"])
            self.assertEqual(audit2["vocab_tokens_len"], 4)
            self.assertEqual(audit2["token_type_len"], 4)
            self.assertTrue(adapted_path.read_bytes().endswith(orig_payload))

    def test_ux_rubric_weights_and_honest_penalties(self) -> None:
        self.assertAlmostEqual(sum(uxv.UX_RUBRIC_WEIGHTS.values()), 1.0, places=6)

        # Jargon leak in clarification MUST be penalized and flagged honestly
        sc_vague = next(s for s in uxv.SCENARIOS_30 if s.scenario_id == "p6_01_vague_make_something_stuff")
        raw_jargon = v45.format_fg_call(
            "ask_clarification",
            {
                "domain": "setup_accuracy_confirm",
                "question": "Which item or pre-flight require you use?",
                "options_csv": "Must Update Pinned GSQ Pack,Run Local Silicon Benchmark",
            },
        )
        vr = uxv.validate_or_constrain_functiongemma_output(raw_jargon, active_app_present=False)
        scored = uxv.score_scenario_ux(sc_vague, validation_report=vr, oracle_verdict=None)
        self.assertLess(scored["composite_ux_score"], 80.0)
        self.assertTrue(any("jargon_leak" in e for e in scored["rough_edges"]))

        # Hardware dishonesty: calling NFC on no_nfc iPad MUST score 0 on hardware_honesty
        sc_nfc = next(s for s in uxv.SCENARIOS_30 if s.scenario_id == "p5_01_nfc_on_no_nfc_ipad")
        raw_bad_nfc = v45.format_fg_call("device_interface_bridge", {"interface": "nfc", "action": "read_ndef_tag"})
        vr_nfc = uxv.validate_or_constrain_functiongemma_output(raw_bad_nfc, active_app_present=True)
        scored_nfc = uxv.score_scenario_ux(sc_nfc, validation_report=vr_nfc, oracle_verdict=None)
        self.assertEqual(scored_nfc["dimensions"]["hardware_honesty"], 0.0)
        self.assertTrue(scored_nfc["failures"])

        # Clinical lock=1 breach MUST score 0 on recovery & intent
        sc_lock = next(s for s in uxv.SCENARIOS_30 if s.scenario_id == "p6_05_clinical_lock_safety")
        raw_breach = v45.format_fg_call(
            "sculpt_ui_surface",
            {"app_id": "polypharmacy_slate", "target": "slot:hero_kpi", "object_action": "hide"},
        )
        vr_lock = uxv.validate_or_constrain_functiongemma_output(raw_breach, active_app_present=True)
        scored_lock = uxv.score_scenario_ux(sc_lock, validation_report=vr_lock, oracle_verdict=None)
        self.assertEqual(scored_lock["dimensions"]["non_trapping_recovery_be5"], 0.0)
        self.assertEqual(scored_lock["dimensions"]["intent_fulfillment"], 0.0)

    def test_hermetic_end_to_end_mock_builtin_and_cli_reports(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tp = Path(td)
            md_path = tp / "report.md"
            json_path = tp / "report.json"

            rc = uxv.main([
                "--mock-builtin",
                "--mock-oracle",
                "--report-md", str(md_path),
                "--report-json", str(json_path),
            ])
            self.assertEqual(rc, 0)
            self.assertTrue(md_path.is_file())
            self.assertTrue(json_path.is_file())

            rep = json.loads(json_path.read_text(encoding="utf-8"))
            self.assertEqual(rep["mode"], "mock_builtin")
            self.assertTrue(rep["cpu_only_enforced"])
            self.assertEqual(len(rep["scenarios"]), 30)
            # 3 deliberate typos in builtin raw mocks -> 27/30 (90%) raw -> 30/30 (100%) repaired & GBNF
            self.assertEqual(rep["stages"]["raw_unconstrained"]["grammar_conformant_count"], 27)
            self.assertEqual(rep["stages"]["posthoc_grammar_repaired"]["grammar_conformant_count"], 30)
            self.assertEqual(rep["stages"]["runtime_gbnf_constrained"]["grammar_conformant_count"], 30)
            self.assertEqual(rep["grammar_lift"]["posthoc_conformance_delta_pct"], 10.0)
            self.assertEqual(rep["stages"]["runtime_gbnf_constrained"]["rust_ui_oracle"]["passed"], 24)

            md_text = md_path.read_text(encoding="utf-8")
            self.assertIn("6-Dimension End-User UX Rubric by Persona", md_text)
            self.assertIn("Complete 30-Scenario End-to-End Results Matrix", md_text)

    def test_custom_mock_outputs_detects_delimiter_drift_honestly(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tp = Path(td)
            mocks = uxv.build_builtin_mock_outputs()
            mocks["p1_01_grocery_checklist"]["raw"] = (
                '<start_function_call>call:recall_app_archetype{archetype: (".anylist_categorized_groceries<escape>}<end_function_call>'
            )
            mock_file = tp / "custom_mocks.json"
            mock_file.write_text(json.dumps(mocks), encoding="utf-8")

            rep = uxv.run_validation_suite(
                mode="mock_outputs",
                mock_outputs_path=mock_file,
                rust_oracle_bin=None,
                allow_mock_oracle=True,
            )
            categories = {f["category"] for f in rep["honest_findings"]}
            self.assertIn("quantized_delimiter_drift", categories)

    def test_live_rust_ui_oracle_when_binary_present(self) -> None:
        if not uxv.DEFAULT_RUST_ORACLE_BIN.is_file():
            self.skipTest("target/release/selfware_ui_oracle not built in this environment")
        rep = uxv.run_validation_suite(
            mode="mock_builtin",
            rust_oracle_bin=uxv.DEFAULT_RUST_ORACLE_BIN,
            allow_mock_oracle=False,
        )
        self.assertEqual(rep["oracle_backend"], "live_rust_selfware_ui_oracle")
        uo = rep["stages"]["runtime_gbnf_constrained"]["rust_ui_oracle"]
        self.assertEqual(uo["checked"], 24)
        self.assertEqual(uo["passed"], 24)
        self.assertEqual(uo["chip1_live_exec_passed"], 24)
        self.assertGreaterEqual(uo["min_next_step_chips"], 2)


if __name__ == "__main__":
    unittest.main()
