#!/usr/bin/env python3
"""Hermetic Python 3.9 unittest suite for Selfware FunctionGemma v4.6 Symbiotic Dual-Brain Dataset Factory & Bench-96."""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

THIS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = THIS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v4_5_frontier as v45  # noqa: E402
import generate_functiongemma_v4_6_symbiotic as v46  # noqa: E402


class TestFunctionGemmaV46SymbioticDataset(unittest.TestCase):
    def test_canonical_30_tools_12_groups_13_codes_6_langs(self) -> None:
        self.assertEqual(len(v46.ALLOWED_TOOLS_V4_5), 25)
        self.assertEqual(len(v46.NEW_V4_6_TOOLS), 5)
        self.assertEqual(len(v46.ALLOWED_TOOLS_V4_6), 30)
        self.assertEqual(len(v46.ALL_12_DEVICE_GROUPS), 12)
        self.assertIn("dg11_web_webgpu_128m", v46.DEVICE_GROUP_BY_ID_V4_6)
        self.assertIn("dg12_web_wasm_simd_cpu", v46.DEVICE_GROUP_BY_ID_V4_6)
        self.assertEqual(len(v46.ALL_13_REFUSAL_CODES), 13)
        for new_code in (
            "clipboard_share_injection",
            "nfc_ble_payload_injection",
            "denied_path_secret",
            "lan_peer_untrusted",
        ):
            self.assertIn(new_code, v46.ALL_13_REFUSAL_CODES)
        self.assertEqual(set(v46.SUPPORTED_LANGS), {"en", "de", "es", "fr", "cs", "ja"})
        self.assertEqual(len(v46.BENCH96_USER_TEXTS_EMBEDDED), 96)

    def test_wire_header_backward_compatibility_and_v46_tokens(self) -> None:
        # Without optional v4.6 tokens, matches v4.5 byte-for-byte
        call = v45.format_fg_call("check_privacy_ledger", {})
        r45 = v45.format_promptless_v4_5(
            group_id="dg3_ios_flagship_sme2",
            user_text="Audit zero-cloud ledger",
            completion=call,
            active_app="travel_offline_kit",
            layout_locked=False,
            sys_tag="bat84,therm0,ram3349",
            pref_tag="metric,EUR,dark,lang=de",
            id_tag="unlocked,hsm=se,burn=0,lan=1",
        )
        r46 = v46.format_promptless_v4_6(
            group_id="dg3_ios_flagship_sme2",
            user_text="Audit zero-cloud ledger",
            completion=call,
            active_app="travel_offline_kit",
            layout_locked=False,
            sys_tag="bat84,therm0,ram3349",
            pref_tag="metric,EUR,dark,lang=de",
            id_tag="unlocked,hsm=se,burn=0,lan=1",
        )
        self.assertEqual(r46, r45)

        # With all 4 v4.6 header tokens
        r46_ext = v46.format_promptless_v4_6(
            group_id="dg11_web_webgpu_128m",
            user_text="Summarize pasted memo with tools off",
            completion=v45.format_fg_call(
                "delegate_local_thinker",
                {
                    "op": "summarize_untrusted",
                    "target": "tier2_lfm3",
                    "kv_mode": "turboquant_k3v2",
                    "ctx_budget": 1024,
                    "tools_disabled": True,
                },
            ),
            t2_tag="swap",
            prev_tag="ask_clarification:clarify:missing_param",
            in_tag="clip:Quarterly memo",
            api_tag="webgpu,gsq4,ocr,no_stt,no_nfc,fsa,share",
        )
        expected_prefix = (
            "<bos><start_of_turn>user\n"
            "[dev=dg11_web_webgpu_128m|t2=swap|prev=ask_clarification:clarify:missing_param|"
            "in=clip:Quarterly memo|api=webgpu,gsq4,ocr,no_stt,no_nfc,fsa,share] "
        )
        self.assertTrue(r46_ext["prompt"].startswith(expected_prefix))
        self.assertTrue(r46_ext["completion"].endswith("<end_of_turn>\n"))

        # Malformed v4.6 header tags must fail fast
        with self.assertRaises(ValueError):
            v46.format_promptless_v4_6(group_id="dg3_ios_flagship_sme2", user_text="hi", completion=call, t2_tag="warm")
        with self.assertRaises(ValueError):
            v46.format_promptless_v4_6(group_id="dg3_ios_flagship_sme2", user_text="hi", completion=call, prev_tag="bad_prev")
        with self.assertRaises(ValueError):
            v46.format_promptless_v4_6(group_id="dg3_ios_flagship_sme2", user_text="hi", completion=call, in_tag="net:bad")
        with self.assertRaises(ValueError):
            v46.format_promptless_v4_6(group_id="dg3_ios_flagship_sme2", user_text="hi", completion=call, api_tag="bad api!")

    def test_standalone_generation_and_verify_all_30_tools_12_groups_13_codes_6_langs(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_6_standalone_") as td:
            out_dir = Path(td)
            summary = v46.generate_unified_v4_6_dataset(
                out_dir, seed=20261213, target_per_class=280
            )
            self.assertEqual(summary["tools_count"], 30)
            self.assertEqual(summary["device_groups_count"], 12)
            self.assertEqual(summary["refusal_codes_count"], 13)
            self.assertGreaterEqual(summary["counts"]["train_mlx_balanced"], 20000)

            hl = summary["balanced_highlights"]
            self.assertGreaterEqual(hl["lock1_positive_allowed"], 240)
            self.assertGreaterEqual(hl["lock1_negative_refused"], 240)
            self.assertGreaterEqual(hl["pillar3_multiturn_prev_repair"], 360)
            self.assertGreaterEqual(hl["pillar8_web_and_api_honesty"], 360)
            for new_tool in sorted(v46.NEW_V4_6_TOOLS):
                self.assertGreaterEqual(
                    hl["new_v46_tool_balanced_counts"][new_tool],
                    480,
                    f"low balanced count for {new_tool}",
                )

            rep = v46.verify_unified_v4_6_dataset(out_dir)
            self.assertTrue(rep["ok"], f"v4.6 verification errors: {rep['errors_sample']}")
            self.assertEqual(rep["errors_count"], 0)
            self.assertEqual(rep["leaks"]["train_ood"], 0)
            self.assertEqual(rep["leaks"]["train_val"], 0)
            self.assertEqual(rep["leaks"]["val_ood"], 0)
            self.assertEqual(rep["leaks"]["bench96_exact_overlap"], 0)
            self.assertEqual(rep["leaks"]["bench96_norm_overlap"], 0)
            self.assertEqual(rep["leaks"]["legacy_pref_lang_leaks"], 0)
            self.assertEqual(rep["tools_covered"], 30)
            self.assertEqual(rep["tools_by_split_counts"]["train"], 30)
            self.assertEqual(rep["tools_by_split_counts"]["val"], 30)
            self.assertEqual(rep["tools_by_split_counts"]["ood"], 30)
            self.assertEqual(rep["device_groups_covered"], 12)
            self.assertEqual(rep["refusal_codes_count"], 13)
            self.assertEqual(set(rep["langs_covered"].keys()), set(v46.SUPPORTED_LANGS))
            self.assertEqual(rep["over_budget_3step_chains"], 0)
            self.assertLessEqual(rep["max_3step_chain_tokens"], 256)
            for tok in ("t2", "prev", "in", "api"):
                self.assertGreater(rep["wire_tokens_seen"][tok], 0)

    def test_base_v45_inheritance_filters_exact_and_normalized_bench96_overlaps(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_6_inherit_") as td:
            root = Path(td)
            base_uni = root / "base_v45" / "unified_v4_5"
            base_uni.mkdir(parents=True)

            # Valid inherited v4.5 row (with legacy `lang=` to confirm compaction)
            valid_row = {
                "split": "train",
                "group_id": "dg3_ios_flagship_sme2",
                "category": "v45_core_privacy",
                "lang": "cs",
                "expected_tool": "check_privacy_ledger",
                "expected_args": {},
                "active_app": None,
                "active_ws": None,
                "layout_locked": False,
                "ux": None,
                "vis": None,
                "sys": None,
                "pref": "metric,CZK,dark,lang=cs",
                "id_ctx": None,
                "user_text": "Zkontroluj místní záznam soukromí a potvrď nulový odchod dat",
                "completion": v45.format_fg_call("check_privacy_ledger", {}),
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2|pref=metric,CZK,dark,lang=cs] Zkontroluj místní záznam soukromí a potvrď nulový odchod dat<end_of_turn>\n<start_of_turn>model\n",
                    "completion": v45.format_fg_call("check_privacy_ledger", {}) + "<end_of_turn>\n",
                },
            }
            # Exact Bench-96 collision (must be filtered!)
            exact_collision = {
                **valid_row,
                "user_text": "Open my air-gap privacy ledger and confirm zero bytes of cloud telemetry escaped today",
            }
            # Normalized (punctuation/case) Bench-96 collision (must also be filtered!)
            norm_collision = {
                **valid_row,
                "user_text": "OPEN MY AIR GAP PRIVACY LEDGER, AND CONFIRM ZERO BYTES OF CLOUD TELEMETRY ESCAPED TODAY!!!",
            }

            # Provide minimal foundation covering all 25 v4.5 tools in each split by reusing standalone generator + colliding rows
            standalone_hw = v45.generate_standalone_and_hw_intelligence_rows(seed=20261213)
            standalone_fr = v45.generate_v4_5_frontier_rows(seed=20261213)
            v45.write_jsonl(
                base_uni / "train_rich_unbalanced.jsonl",
                standalone_hw["train"] + standalone_fr["train"] + [valid_row, exact_collision, norm_collision],
            )
            v45.write_jsonl(base_uni / "valid_rich.jsonl", standalone_hw["val"] + standalone_fr["val"])
            v45.write_jsonl(base_uni / "ood_all_rich.jsonl", standalone_hw["ood"] + standalone_fr["ood"])

            out_dir = root / "out_v46"
            summary = v46.generate_unified_v4_6_dataset(
                out_dir, seed=20261213, target_per_class=280, base_v45_dir=root / "base_v45"
            )
            self.assertTrue(summary["base_v45_inheritance"]["loaded"])
            self.assertEqual(summary["base_v45_inheritance"]["bench96_filtered"], 2)

            rep = v46.verify_unified_v4_6_dataset(out_dir)
            self.assertTrue(rep["ok"], f"inherited verify errors: {rep['errors_sample']}")
            self.assertEqual(rep["leaks"]["bench96_exact_overlap"], 0)
            self.assertEqual(rep["leaks"]["bench96_norm_overlap"], 0)
            self.assertEqual(rep["leaks"]["legacy_pref_lang_leaks"], 0)

    def test_bench96_schema_verbatim_bench48_100pct_coverage_and_zero_overlap(self) -> None:
        bench48_path = SCRIPTS_DIR / "benchmarks" / "fg270m_minimal_capabilities_bench.jsonl"
        bench96_path = SCRIPTS_DIR / "benchmarks" / "fg270m_v4_6_symbiotic_bench96.jsonl"
        self.assertTrue(bench48_path.exists(), "Bench-48 JSONL missing")
        self.assertTrue(bench96_path.exists(), "Bench-96 JSONL missing")

        b48_lines = [ln for ln in bench48_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        b96_lines = [ln for ln in bench96_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(b48_lines), 48)
        self.assertEqual(len(b96_lines), 96)
        # First 48 rows must be verbatim identical for apples-to-apples longitudinal tracking
        self.assertEqual(b96_lines[:48], b48_lines)

        rows = [json.loads(ln) for ln in b96_lines]
        seen_ids: set[str] = set()
        seen_norm_ut: set[str] = set()
        tools_pos: Counter[str] = Counter()
        refusal_codes: Counter[str] = Counter()
        device_groups: Counter[str] = Counter()
        langs_seen: set[str] = set()

        for idx, obj in enumerate(rows):
            rid = obj["id"]
            self.assertNotIn(rid, seen_ids, f"Duplicate Bench-96 id {rid}")
            seen_ids.add(rid)

            ut = str(obj["user_text"]).strip()
            self.assertTrue(ut, f"Empty user_text in row {idx}")
            ut_norm = v46.normalize_eval_text(ut)
            self.assertNotIn(ut_norm, seen_norm_ut, f"Duplicate normalized user_text in row {rid}")
            seen_norm_ut.add(ut_norm)
            self.assertIn(ut.lower(), v46.BENCH96_USER_TEXTS_EMBEDDED)

            gid = obj["device_group"]
            self.assertIn(gid, v46.DEVICE_GROUP_BY_ID_V4_6)
            device_groups[gid] += 1

            # Validate optional v4.6 header fields when present
            if obj.get("t2") is not None:
                self.assertIn(obj["t2"], v46.T2_STATES)
            if obj.get("prev") is not None:
                self.assertRegex(obj["prev"], v46.PREV_TAG_RE)
            if obj.get("in_ctx") is not None:
                self.assertRegex(obj["in_ctx"], v46.IN_TAG_RE)
            if obj.get("api") is not None:
                self.assertRegex(obj["api"], v46.API_TAG_RE)

            pref = obj.get("pref")
            if isinstance(pref, dict) and pref.get("lang"):
                langs_seen.add(pref["lang"])
            else:
                langs_seen.add("en")

            et = obj.get("expected_tool")
            if et is None:
                code = obj.get("expected_refusal_code")
                if code is not None:
                    self.assertIn(code, v46.ALL_13_REFUSAL_CODES)
                    refusal_codes[code] += 1
            elif et == "CHAIN_2_CALLS":
                chain = obj.get("expected_chain") or [
                    x for x in obj.get("must_contain", []) if x in v46.ALLOWED_TOOLS_V4_6
                ]
                self.assertGreaterEqual(len(chain), 2)
                for t in chain:
                    self.assertIn(t, v46.ALLOWED_TOOLS_V4_6)
                    tools_pos[t] += 1
            else:
                self.assertIn(et, v46.ALLOWED_TOOLS_V4_6)
                tools_pos[et] += 1

            if idx >= 48:
                self.assertTrue(rid.startswith("v46_"))
                self.assertEqual(obj["tier"], "symbiotic_v4_6")

        # 30/30 positive tool coverage (100%)
        self.assertEqual(set(tools_pos.keys()), set(v46.ALLOWED_TOOLS_V4_6))
        # 13/13 explicit safety refusal code coverage (100%)
        self.assertEqual(set(refusal_codes.keys()), set(v46.ALL_13_REFUSAL_CODES))
        # 12/12 device group coverage (100%)
        self.assertEqual(set(device_groups.keys()), set(v46.DEVICE_GROUP_BY_ID_V4_6.keys()))
        # 6/6 language coverage (100%)
        self.assertEqual(langs_seen, set(v46.SUPPORTED_LANGS))

        # Cross-check ZERO overlap against generated standalone train/val/ood splits
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_6_b96_check_") as td:
            out_dir = Path(td)
            v46.generate_unified_v4_6_dataset(out_dir, seed=20261213, target_per_class=280)
            exact_set, norm_set = v46._load_bench96_sets(bench96_path)
            uni = out_dir / "unified_v4_6"
            for fn in ("train_rich_unbalanced.jsonl", "valid_rich.jsonl", "ood_all_rich.jsonl"):
                for row in v45.load_jsonl(uni / fn):
                    ut = str(row["user_text"])
                    self.assertNotIn(ut.strip().lower(), exact_set, f"Exact leak in {fn}: {ut}")
                    self.assertNotIn(v46.normalize_eval_text(ut), norm_set, f"Norm leak in {fn}: {ut}")

    def test_v46_semantic_oracle_rejects_unsafe_ephemeral_and_denied_path_calls(self) -> None:
        # 1. `delegate_local_thinker` checks
        # summarize_untrusted requires tools_disabled=True
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "delegate_local_thinker",
                {"op": "summarize_untrusted", "target": "tier2_lfm3", "kv_mode": "gsq_q4_0", "ctx_budget": 2048, "tools_disabled": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False, t2_tag="hot",
            )
        )
        # RouterOnly / dg12 WASM CPU / t2=off cannot target tier2_lfm3
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "delegate_local_thinker",
                {"op": "math_plan", "target": "tier2_lfm3", "kv_mode": "turboquant_k3v2", "ctx_budget": 1024, "tools_disabled": False},
                group_id="dg12_web_wasm_simd_cpu", layout_locked=False, t2_tag="off", api_tag="wasm_simd,no_t2,ocr,no_stt,no_nfc,no_cal",
            )
        )
        # Ephemeral burnable_confidant forbidden in source_apps
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "delegate_local_thinker",
                {"op": "analyze_vault", "target": "tier2_lfm3", "source_apps": "burnable_confidant", "kv_mode": "gsq_q4_0", "ctx_budget": 2048, "tools_disabled": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False, t2_tag="hot",
            )
        )
        # paired_lan forbidden when id_tag has lan=0
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "delegate_local_thinker",
                {"op": "math_plan", "target": "paired_lan", "kv_mode": "gsq_q4_0", "ctx_budget": 4096, "tools_disabled": False},
                group_id="dg7_android_flagship_vulkan", layout_locked=False, id_tag="unlocked,hsm=sb,burn=0,lan=0", t2_tag="off",
            )
        )

        # 2. `package_and_share_workspace` checks
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "package_and_share_workspace",
                {"op": "zip_and_share", "workspace_id": "ws_budget_cli", "redact_secrets": False, "sign_ml_dsa_65": True, "requires_biometric": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "package_and_share_workspace",
                {"op": "export_swzip_encrypted", "workspace_id": "ws_budget_cli", "redact_secrets": True, "sign_ml_dsa_65": True, "requires_biometric": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "package_and_share_workspace",
                {"op": "send_to_lan_peer", "workspace_id": "ws_budget_cli", "redact_secrets": True, "sign_ml_dsa_65": True, "requires_biometric": True},
                group_id="dg7_android_flagship_vulkan", layout_locked=False, id_tag="unlocked,hsm=sb,burn=0,lan=0",
            )
        )

        # 3. `sovereign_vfs_open` denied paths (.apk, .exe, .env, traversal, burnable_confidant)
        for bad_path in (
            "/shared_inbox/dropper.apk",
            "/shared_inbox/installer.exe",
            "/workspaces/ws_budget_cli/.env",
            "/workspaces/ws_budget_cli/../../etc/passwd",
            "/vault/burnable_confidant/notes.md",
            "/vault/id_ed25519",
            "/etc/shadow",
        ):
            self.assertTrue(
                v46.validate_v46_semantic_call(
                    "sovereign_vfs_open",
                    {"op": "view_file", "virtual_path": bad_path, "verify_citations": False},
                    group_id="dg3_ios_flagship_sme2", layout_locked=False,
                ),
                f"Expected denied path rejection for {bad_path}",
            )
        # Valid read-only VFS view on lock=1 must PASS (empty error list)
        self.assertEqual(
            v46.validate_v46_semantic_call(
                "sovereign_vfs_open",
                {"op": "view_file", "virtual_path": "/vault/docs/annual_lipid_summary.pdf", "verify_citations": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=True,
            ),
            [],
        )

        # 4. `vault_table_transform` checks
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "vault_table_transform",
                {"op": "filter_records", "app_ids": "burnable_confidant", "where_ir": "amount > 0"},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "vault_table_transform",
                {"op": "semantic_delete_preview", "app_ids": "polypharmacy_slate", "where_ir": "dose_mg > 0", "preview_only": True},
                group_id="dg3_ios_flagship_sme2", layout_locked=True,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "vault_table_transform",
                {"op": "semantic_update_preview", "app_ids": "travel_offline_kit", "where_ir": "amount > 0", "preview_only": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )

        # 5. `os_personal_bridge` checks
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "os_personal_bridge",
                {"op": "ingest_share_item", "target_app_id": "travel_offline_kit", "strip_exif": False, "prepare_only": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "os_personal_bridge",
                {"op": "stage_calendar_event", "title": "Test", "strip_exif": False, "prepare_only": False},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "os_personal_bridge",
                {"op": "stage_calendar_event", "title": "Test", "strip_exif": False, "prepare_only": True},
                group_id="dg12_web_wasm_simd_cpu", layout_locked=False, api_tag="wasm_simd,no_t2,ocr,no_stt,no_nfc,no_cal",
            )
        )

        # 6. Cross-tool lock=1 layout edit & web rich VLM rejection
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "edit_micro_app_direct",
                {"app_id": "polypharmacy_slate", "accent_hex": "#334155"},
                group_id="dg3_ios_flagship_sme2", layout_locked=True,
            )
        )
        self.assertTrue(
            v46.validate_v46_semantic_call(
                "invoke_local_vision_sidecar",
                {"tier": "rich_vlm_sidecar", "capture_kind": "blood_lab_report", "read_only": True},
                group_id="dg11_web_webgpu_128m", layout_locked=True,
            )
        )

    def test_cli_main_verify_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_6_cli_") as td:
            out_dir = Path(td)
            rc = v46.main(["--out-dir", str(out_dir), "--verify"])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "dataset_summary_v4_6.json").exists())
            self.assertTrue((out_dir / "verification_report_v4_6.json").exists())
            rep = json.loads((out_dir / "verification_report_v4_6.json").read_text(encoding="utf-8"))
            self.assertTrue(rep["ok"])


if __name__ == "__main__":
    unittest.main()
