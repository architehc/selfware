#!/usr/bin/env python3
"""Unit tests for scripts/export_live_tool_registries.py and scripts/build_desktop_live_registry_dataset.py (pure stdlib)."""

from __future__ import annotations

import json
from pathlib import Path
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_desktop_live_registry_dataset as desktop_builder  # noqa: E402
import curate_unified_v7_dataset as curator  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
import export_live_tool_registries as exporter  # noqa: E402


class TestLiveRegistryExportAndDesktopDataset(unittest.TestCase):
    def test_01_live_registry_exporter_extracts_exact_surfaces_and_check_detects_tamper(self) -> None:
        snap = exporter.build_live_tool_registry_snapshot(REPO_ROOT)
        self.assertEqual(snap["schema_version"], exporter.SCHEMA_VERSION)
        self.assertEqual(snap["surfaces"]["boot"]["count"], 33)
        self.assertEqual(snap["surfaces"]["boot"]["schemas_exported_count"], 33)
        self.assertIn("select_endpoint", snap["surfaces"]["boot"]["tools"])
        self.assertEqual(
            snap["surfaces"]["boot"]["tool_schemas"]["select_endpoint"]["required"],
            ["candidate_index"],
        )
        self.assertIn("endpoint_url", snap["surfaces"]["boot"]["tool_schemas"]["diagnose_endpoint"]["properties"])
        self.assertNotIn("ping_probe", snap["surfaces"]["boot"]["tools"])
        self.assertNotIn("unrelated_tool", snap["surfaces"]["boot"]["tools"])

        self.assertEqual(snap["surfaces"]["mobile_strict_grammar"]["count"], 32)
        self.assertEqual(snap["surfaces"]["mobile_strict_grammar"]["schemas_exported_count"], 32)
        self.assertEqual(
            snap["surfaces"]["mobile_strict_grammar"]["tool_schemas"]["create_micro_app"]["required"],
            ["prompt"],
        )
        self.assertFalse(
            snap["surfaces"]["mobile_strict_grammar"]["tool_schemas"]["sculpt_ui_surface"]["additional_properties"]
        )
        self.assertIn(
            "palette",
            snap["surfaces"]["mobile_strict_grammar"]["tool_schemas"]["sculpt_ui_surface"]["properties"],
        )
        self.assertEqual(
            snap["surfaces"]["mobile_strict_grammar"]["tool_schemas"]["recall_app_archetype"]["required_one_of"],
            ["archetype", "archetype_id"],
        )

        self.assertEqual(snap["surfaces"]["desktop_cli"]["count"], 120)
        self.assertEqual(snap["surfaces"]["desktop_cli"]["schemas_exported_count"], 120)
        self.assertEqual(snap["live_union_count"], 171)

        schemas = exporter.extract_live_desktop_tool_schemas(REPO_ROOT)
        self.assertEqual(set(schemas.keys()), set(snap["surfaces"]["desktop_cli"]["tools"]))
        self.assertEqual(schemas, snap["surfaces"]["desktop_cli"]["tool_schemas"])
        self.assertIn("action", schemas["computer_screen"]["properties"])
        self.assertIn("file", schemas["lsp_diagnostics"]["required"])

        # Committed snapshot must pass --check cleanly, and advancing git_head_sha
        # across a subsequent git commit must not invalidate source-bound snapshot_sha256.
        rc_ok = exporter.main(["--repo-root", str(REPO_ROOT), "--check"])
        self.assertEqual(rc_ok, 0)

        with tempfile.TemporaryDirectory() as td:
            post_commit = Path(td) / "post_commit_registries.json"
            advanced = dict(snap)
            advanced["git_head_sha"] = "f" * 40
            post_commit.write_text(json.dumps(advanced), encoding="utf-8")
            rc_advanced = exporter.main(["--repo-root", str(REPO_ROOT), "--out", str(post_commit), "--check"])
            self.assertEqual(rc_advanced, 0)

            tampered = Path(td) / "tampered_registries.json"
            bad = dict(snap)
            bad["snapshot_sha256"] = "0" * 64
            tampered.write_text(json.dumps(bad), encoding="utf-8")
            rc_bad = exporter.main(["--repo-root", str(REPO_ROOT), "--out", str(tampered), "--check"])
            self.assertEqual(rc_bad, 1)

    def test_02_desktop_live_120_builder_covers_all_live_tools_with_zero_leaks_and_strict_schemas(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "v7_desktop_live"
            manifest = desktop_builder.build_desktop_live_registry_dataset(
                out_dir=out_dir,
                repo_root=REPO_ROOT,
                seed=desktop_builder.DEFAULT_SEED,
            )
            self.assertEqual(manifest["live_desktop_tool_count"], 120)
            self.assertEqual(manifest["covered_train_tool_count"], 120)
            self.assertEqual(manifest["covered_valid_tool_count"], 120)
            self.assertGreaterEqual(manifest["counts"]["train_anchor_ratio"], 0.60)
            self.assertEqual(manifest["leakage_audit"]["exact_leaks"], 0)
            self.assertEqual(manifest["leakage_audit"]["fuzzy_leaks"], 0)
            self.assertGreater(manifest["leakage_audit"]["sealed_prompts_scanned"], 100)

            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl"):
                rows = [json.loads(ln) for ln in (out_dir / fname).read_text(encoding="utf-8").splitlines() if ln.strip()]
                self.assertGreater(len(rows), 100)
                for row in rows:
                    self.assertIsInstance(row["is_anchor"], bool)
                    self.assertEqual(row["surface"], "desktop_cli")
                    comp = row["completion"].replace("<end_of_turn>", "").strip()
                    kind, calls, ref_code, errs = gk.parse_functiongemma_completion(comp)
                    self.assertEqual(errs, [], f"AST error on {row['id']}: {errs}")
                    if kind == "call":
                        self.assertEqual(
                            curator._call_violates_kv_or_dom_contract(calls),
                            [],
                            f"KV/DOM violation on {row['id']}",
                        )
                    else:
                        self.assertEqual(kind, "refusal")
                        self.assertIn(ref_code, curator.CANONICAL_REFUSAL_CODES_SET)


if __name__ == "__main__":
    unittest.main()
