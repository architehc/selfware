#!/usr/bin/env python3
"""Unit tests for scripts/mobile_gym/receipts.py."""

from __future__ import annotations

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)
import scripts as _scripts_pkg  # noqa: E402
if hasattr(_scripts_pkg, "__path__") and str(SCRIPTS_DIR) not in _scripts_pkg.__path__:
    _scripts_pkg.__path__.insert(0, str(SCRIPTS_DIR))

from scripts.mobile_gym.receipts import render_markdown_summary, write_markdown, write_receipt  # noqa: E402


class MobileGymReceiptTests(unittest.TestCase):
    def test_append_only_symlink_rejection_and_summary(self) -> None:
        receipt = {
            "schema_version": "selfware.mobile_gym_eval_receipt.v1",
            "model_id": "mock-model",
            "runtime_verified": True,
            "verified_backend": "cpu",
            "loopback_transport_verified": True,
            "zero_egress_verified": False,
            "results": [{"task_id": "MG-ONBOARD-01", "split": "original", "passed": True}],
            "original_passed": 1,
            "heldout_passed": 0,
            "total": 1,
        }
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            path = root / "receipt.json"
            write_receipt(path, receipt)
            self.assertEqual(json.loads(path.read_text(encoding="utf-8"))["model_id"], "mock-model")
            with self.assertRaises(FileExistsError):
                write_receipt(path, {})
            write_receipt(path, {"overwrite_opt_in_used": True}, allow_overwrite=True)
            self.assertTrue(json.loads(path.read_text(encoding="utf-8"))["overwrite_opt_in_used"])

            # Symlink target is strictly rejected even with allow_overwrite=True
            sym = root / "sym_receipt.json"
            os.symlink(path, sym)
            with self.assertRaises(ValueError):
                write_receipt(sym, {"tampered": True}, allow_overwrite=True)

        markdown = render_markdown_summary(receipt)
        self.assertIn("runtime_verified=True", markdown)
        self.assertIn("zero_egress_verified=False", markdown)
        self.assertIn("1/1", markdown)
        with tempfile.TemporaryDirectory() as td:
            md_path = Path(td) / "receipt.md"
            write_markdown(md_path, markdown)
            self.assertEqual(md_path.read_text(encoding="utf-8"), markdown)
            with self.assertRaises(FileExistsError):
                write_markdown(md_path, "overwrite attempt")


if __name__ == "__main__":
    unittest.main()
