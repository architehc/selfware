#!/usr/bin/env python3
"""Unit tests for scripts/finetune_functiongemma_mobile.py (stdlib only)."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import finetune_functiongemma_mobile as fg  # noqa: E402


class TestFunctionGemmaMobileFinetune(unittest.TestCase):
    def test_declaration_and_call_round_trip(self) -> None:
        decl = fg.format_functiongemma_declaration(fg.SIRI_COMMON_MOBILE_TOOLS[0])
        self.assertIn("<start_function_declaration>declaration:set_timer{", decl)
        self.assertIn("duration_seconds:{description:<escape>", decl)
        self.assertIn("type:<escape>INTEGER<escape>", decl)
        self.assertIn("<end_function_declaration>", decl)

        call = fg.format_functiongemma_call(
            "set_timer", {"duration_seconds": 600, "label": "pasta"}
        )
        self.assertEqual(
            call,
            "<start_function_call>call:set_timer{duration_seconds:600,label:<escape>pasta<escape>}<end_function_call>",
        )
        parsed = fg.parse_functiongemma_call(call)
        self.assertIsNotNone(parsed)
        assert parsed is not None
        self.assertEqual(parsed[0], "set_timer")
        self.assertEqual(parsed[1], {"duration_seconds": 600, "label": "pasta"})

    def test_parse_boolean_and_empty_args(self) -> None:
        parsed_bool = fg.parse_functiongemma_call(
            "<start_function_call>call:toggle_flashlight{enabled:true}<end_function_call>"
        )
        self.assertEqual(parsed_bool, ("toggle_flashlight", {"enabled": True}))

        parsed_empty = fg.parse_functiongemma_call(
            "<start_function_call>call:check_privacy_ledger{}<end_function_call>"
        )
        self.assertEqual(parsed_empty, ("check_privacy_ledger", {}))

    def test_export_all_targets_zero_leakage_and_platform_guards(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            for target in ("shared", "ios", "android", "all"):
                manifest = fg.export_dataset(tmp_path / target, target)
                self.assertGreater(manifest["train_count"], 0)
                self.assertGreater(manifest["eval_count"], 0)
                self.assertTrue(manifest["packaging_notes"]["fits_under_200mb_store_threshold"])

                train_rows = [
                    json.loads(line)
                    for line in Path(manifest["train_jsonl"]).read_text(encoding="utf-8").splitlines()
                ]
                eval_rows = [
                    json.loads(line)
                    for line in Path(manifest["eval_jsonl"]).read_text(encoding="utf-8").splitlines()
                ]
                train_utts = {r["utterance"].lower() for r in train_rows}
                eval_utts = {r["utterance"].lower() for r in eval_rows}
                self.assertFalse(train_utts & eval_utts)

                for row in train_rows + eval_rows:
                    self.assertIn("<start_function_declaration>", row["prompt"])
                    self.assertIn("<start_function_call>call:", row["completion"])
                    self.assertTrue(row["text"].startswith("<bos><start_of_turn>developer\n"))
                    parsed = fg.parse_functiongemma_call(row["completion"])
                    self.assertIsNotNone(parsed)
                    assert parsed is not None
                    self.assertEqual(parsed[0], row["expected_tool"])

            # iOS slice must include usb_host refusal and AppIntents/HealthKit tools
            ios_rows = [
                json.loads(line)
                for line in (tmp_path / "ios" / "functiongemma_ios_train.jsonl")
                .read_text(encoding="utf-8")
                .splitlines()
            ]
            ios_tools = {r["expected_tool"] for r in ios_rows}
            self.assertIn("run_app_intent_shortcut", ios_tools)
            self.assertIn("read_healthkit_summary", ios_tools)
            self.assertIn("refuse_unsupported_capability", ios_tools)

            # Android slice must include USB-OTG inspection & Solana Seeker Seed Vault TEE
            android_rows = [
                json.loads(line)
                for line in (tmp_path / "android" / "functiongemma_android_train.jsonl")
                .read_text(encoding="utf-8")
                .splitlines()
            ]
            android_tools = {r["expected_tool"] for r in android_rows}
            self.assertIn("inspect_usb_otg_device", android_tools)
            self.assertIn("request_seed_vault_signature", android_tools)
            self.assertIn("refuse_unsupported_capability", android_tools)

    def test_score_predictions_reports_exact_accuracy_and_refusals(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            manifest = fg.export_dataset(tmp_path, "all")
            eval_path = Path(manifest["eval_jsonl"])
            eval_rows = [
                json.loads(line)
                for line in eval_path.read_text(encoding="utf-8").splitlines()
            ]
            pred_path = tmp_path / "preds.jsonl"
            with pred_path.open("w", encoding="utf-8") as fh:
                for row in eval_rows:
                    fh.write(json.dumps({"prediction": row["completion"]}) + "\n")

            report = fg.score_predictions(eval_path, pred_path)
            self.assertEqual(report["tool_accuracy"], 1.0)
            self.assertEqual(report["arg_accuracy"], 1.0)
            self.assertGreater(report["refusal_total"], 0)
            self.assertEqual(report["refusal_ok"], report["refusal_total"])
            self.assertEqual(report["misses"], [])


if __name__ == "__main__":
    unittest.main()
