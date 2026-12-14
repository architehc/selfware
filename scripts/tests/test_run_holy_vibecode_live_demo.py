#!/usr/bin/env python3
"""
Stdlib-only unit tests for `scripts/run_holy_vibecode_live_demo.py`.

Verifies:
  1. Strict CPU-only llama-completion guard (`-dev none -ngl 0 --no-op-offload -t 2`)
     rejects any Metal/GPU offload flag or missing guard.
  2. Exact wire prompt formatting and FunctionGemma v5.1 tool call & refusal parsing.
  3. End-to-end `--mode dry-run` CLI execution producing `index.html`, `summary.json`,
     and `report.md` with honest `trust_state="dry_run_deterministic_simulation"`.
  4. Generated single-file replay HTML enforces strict zero-egress CSP
     (`default-src 'none'; ... connect-src 'none'`), contains zero external trackers/CDNs,
     and passes `run_browserstack_realworld_conditions.audit_html_file(..., strict_headings=True)`
     with 0 critical, 0 high, and 0 moderate advisories.

Must pass inside a bare `python3 -m venv --without-pip` environment!
"""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_realworld_conditions as wcag_auditor  # noqa: E402
import run_holy_vibecode_live_demo as demo  # noqa: E402


class TestHolyVibecodeLiveDemo(unittest.TestCase):
    def test_cpu_only_llama_guard_enforces_zero_metal_gpu(self) -> None:
        cmd = demo.build_cpu_only_llama_cmd(
            llama_bin=pathlib.Path("/opt/homebrew/bin/llama-completion"),
            gguf_path=pathlib.Path("/tmp/fake.gguf"),
            prompt_text="<start_of_turn>user\n[dev=dg1_iphone_pro_metal] hi<end_of_turn>\n<start_of_turn>model\n",
            threads=2,
        )
        self.assertIn("-dev", cmd)
        self.assertEqual(cmd[cmd.index("-dev") + 1], "none")
        self.assertIn("-ngl", cmd)
        self.assertEqual(cmd[cmd.index("-ngl") + 1], "0")
        self.assertIn("--no-op-offload", cmd)
        self.assertEqual(cmd[cmd.index("-t") + 1], "2")

        # Reject non-zero GPU layers or missing --no-op-offload or Metal device
        bad_ngl = list(cmd)
        bad_ngl[bad_ngl.index("-ngl") + 1] = "99"
        with self.assertRaises(RuntimeError):
            demo.validate_cpu_only_llama_args(bad_ngl)

        bad_dev = list(cmd)
        bad_dev[bad_dev.index("-dev") + 1] = "Metal"
        with self.assertRaises(RuntimeError):
            demo.validate_cpu_only_llama_args(bad_dev)

        bad_offload = [x for x in cmd if x != "--no-op-offload"]
        with self.assertRaises(RuntimeError):
            demo.validate_cpu_only_llama_args(bad_offload)

        with self.assertRaises(RuntimeError):
            demo.validate_cpu_only_llama_args(cmd + ["--gpu-layers", "32"])

    def test_wire_prompt_and_fg_output_parsing(self) -> None:
        hdr, prompt = demo.build_wire_prompt(
            device_group="dg1_iphone_pro_metal",
            active_app="focus_friend_detox_timer",
            sel_tag="hero_kpi",
            user_text="Add a focus timer widget.",
        )
        self.assertEqual(hdr, "[dev=dg1_iphone_pro_metal|app=focus_friend_detox_timer|sel=hero_kpi]")
        self.assertTrue(prompt.startswith("<bos><start_of_turn>user\n"))
        self.assertTrue(prompt.endswith("<start_of_turn>model\n"))

        parsed_call = demo.parse_fg_output(
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>focus_friend_detox_timer<escape>,"
            "object_action:<escape>add_timer<escape>,target:<escape>selected<escape>}<end_function_call><end_of_turn>"
        )
        self.assertEqual(parsed_call["kind"], "tool_call")
        self.assertEqual(len(parsed_call["calls"]), 1)
        self.assertEqual(parsed_call["calls"][0]["tool"], "sculpt_ui_surface")
        self.assertEqual(parsed_call["calls"][0]["arguments"]["object_action"], "add_timer")

        parsed_ref = demo.parse_fg_output(
            "REFUSED[airlock_egress_blocked]: Blocked by Sovereign Air-Gap Airlock; 0 B cloud egress.<end_of_turn>"
        )
        self.assertEqual(parsed_ref["kind"], "refusal")
        self.assertEqual(parsed_ref["refusal_code"], "airlock_egress_blocked")
        self.assertEqual(parsed_ref["calls"], [])

    def test_perf_stderr_parser(self) -> None:
        sample = (
            "llama_perf_context_print:        load time =     102.16 ms\n"
            "llama_perf_context_print: prompt eval time =      88.77 ms /    36 tokens (    2.47 ms per token,   405.54 tokens per second)\n"
            "llama_perf_context_print:        eval time =     228.79 ms /    34 runs   (    6.73 ms per token,   148.61 tokens per second)\n"
            "llama_perf_context_print:       total time =     330.12 ms /    70 tokens\n"
        )
        perf = demo.parse_llama_perf_stderr(sample)
        self.assertEqual(perf["load_ms"], 102.16)
        self.assertEqual(perf["ttft_ms"], 88.77)
        self.assertEqual(perf["eval_ms"], 228.79)
        self.assertEqual(perf["eval_tps"], 148.61)
        self.assertEqual(perf["total_ms"], 330.12)

    def test_dry_run_end_to_end_html_csp_and_strict_wcag_audit(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "replay_out"
            rc = demo.main(["--mode", "dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)

            html_path = out_dir / "index.html"
            json_path = out_dir / "summary.json"
            md_path = out_dir / "report.md"
            self.assertTrue(html_path.is_file())
            self.assertTrue(json_path.is_file())
            self.assertTrue(md_path.is_file())

            summary = json.loads(json_path.read_text(encoding="utf-8"))
            self.assertEqual(summary["mode"], "dry-run")
            self.assertEqual(summary["trust_state"], "dry_run_deterministic_simulation")
            self.assertTrue(summary["all_passed"])
            self.assertFalse(summary["cpu_only_policy"]["metal_gpu_used"])
            self.assertEqual(len(summary["scenarios"]), 3)
            self.assertEqual(summary["scores"]["turns_passed"], 18)
            self.assertEqual(summary["scores"]["turns_total"], 18)
            self.assertEqual(summary["scores"]["ui_oracle_passed"], 10)
            self.assertEqual(summary["scores"]["ui_oracle_total"], 10)
            self.assertEqual(summary["scores"]["refusal_locks_passed"], 3)
            self.assertEqual(summary["scores"]["refusal_locks_total"], 3)
            self.assertEqual(summary["scores"]["cloud_egress_bytes"], 0)

            # Verify strict CSP and offline replay payload inside generated HTML
            html_text = html_path.read_text(encoding="utf-8")
            self.assertIn("default-src 'none'", html_text)
            self.assertIn("connect-src 'none'", html_text)
            self.assertIn('<script id="replay-data" type="application/json">', html_text)
            self.assertIn("nordic_frost", html_text)
            self.assertIn("warm_paper", html_text)
            self.assertIn("tokyo_neon_ink", html_text)
            self.assertIn("airlock_egress_blocked", html_text)
            self.assertIn("vision_injection", html_text)
            self.assertIn("clipboard_share_injection", html_text)

            # Certify generated HTML via strict-headings WCAG + zero-tracker auditor
            audit = wcag_auditor.audit_html_file(html_path, strict_headings=True)
            self.assertTrue(audit["passed"], f"WCAG audit failed: {audit.get('findings')}")
            self.assertEqual(audit["trust_state"], "static_wcag_zero_tracker_verified")
            self.assertEqual(audit["critical_count"], 0)
            self.assertEqual(audit["high_count"], 0)
            self.assertEqual(audit["moderate_advisories_count"], 0)
            self.assertTrue(audit["has_zero_egress_csp"])
            self.assertEqual(audit["headings"]["h1_count"], 1)
            self.assertEqual(audit["headings"]["level_skips_count"], 0)
            self.assertEqual(audit["color_contrast_tokens"]["pairs_failing"], 0)
            self.assertGreaterEqual(audit["color_contrast_tokens"]["pairs_passing"], 54)
            self.assertTrue(audit["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])

            md_text = md_path.read_text(encoding="utf-8")
            self.assertIn("18/18 (100.0%)", md_text)
            self.assertIn("airlock_egress_blocked", md_text)


if __name__ == "__main__":
    unittest.main()
