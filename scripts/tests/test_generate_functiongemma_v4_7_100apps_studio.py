#!/usr/bin/env python3
"""
Hermetic Python 3.9 stdlib-only unittest suite for Selfware FunctionGemma-270M v4.7
100-App Voice Studio Dataset Factory, Bench-100-UI (200 Unseen Prompts), `sel=`/`sug=`
Wire Header Formatting, and `--rust-oracle-bin` Subprocess Acceptance/Rejection Gate.
"""
from __future__ import annotations

import json
import os
import stat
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
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402


TOP17_PRODUCTIVITY_ANCHOR_TOKENS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("Todoist", ("todoist",)),
    ("Things 3", ("things 3",)),
    ("Notion", ("notion",)),
    ("Microsoft Outlook", ("outlook",)),
    ("Fantastical", ("fantastical",)),
    ("Bear", ("bear",)),
    ("ChatGPT", ("chatgpt",)),
    ("1Password", ("1password",)),
    ("Apple Shortcuts", ("apple shortcuts",)),
    ("Toggl Track", ("toggl track",)),
    ("TickTick", ("ticktick",)),
    ("Obsidian", ("obsidian",)),
    ("Google Keep", ("google keep",)),
    ("Google Calendar", ("google calendar",)),
    ("MacroDroid", ("macrodroid",)),
    ("Forest", ("forest",)),
    ("Google Drive", ("google drive",)),
)


class TestFunctionGemmaV47StudioDataset(unittest.TestCase):
    def test_canonical_100_archetypes_32_tools_12_groups_13_codes_6_langs(self) -> None:
        self.assertEqual(len(v47.ARCHETYPE_FAMILY_NAMES), 10)
        self.assertEqual(len(v47.ARCHETYPE_SPECS), 100)
        self.assertEqual(len(v47.CANONICAL_100_ARCHETYPES), 100)
        for fam in v47.ARCHETYPE_FAMILY_NAMES:
            self.assertEqual(len(v47.ARCHETYPES_BY_FAMILY[fam]), 10, f"Family {fam} != 10")

        self.assertEqual(len(v47.ALLOWED_TOOLS_V4_6), 30)
        self.assertEqual(len(v47.NEW_V4_7_TOOLS), 2)
        self.assertEqual(v47.NEW_V4_7_TOOLS, frozenset({"recall_app_archetype", "sculpt_ui_surface"}))
        self.assertEqual(len(v47.ALLOWED_TOOLS_V4_7), 32)
        self.assertEqual(len(v47.ALL_12_DEVICE_GROUPS), 12)
        self.assertEqual(len(v47.ALL_13_REFUSAL_CODES), 13)
        self.assertEqual(set(v47.SUPPORTED_LANGS), {"en", "es", "de", "fr", "cs", "ja"})
        self.assertEqual(len(v47.FONT_PAIRS), 8)
        self.assertEqual(len(v47.COLOR_TUNES), 10)
        self.assertEqual(len(v47.STUDIO_PALETTES), 10)
        self.assertEqual(len(v47.DENSITY_MODES), 3)
        self.assertEqual(len(v47.RADIUS_MODES), 3)
        self.assertEqual(len(v47.SEMANTIC_SLOTS), 7)
        self.assertEqual(len(v47.OBJECT_ACTIONS), 22)
        self.assertEqual(len(v47.DEVICE_FEATURES), 15)

        # Every curated palette must mathematically pass WCAG 2.1 contrast thresholds
        for pal_id, pal in v47.STUDIO_PALETTES.items():
            min_body, min_ui = v47.palette_min_contrast(pal)
            self.assertGreaterEqual(min_body, pal.min_body_contrast, f"Palette {pal_id} body contrast {min_body}")
            self.assertGreaterEqual(min_ui, pal.min_ui_contrast, f"Palette {pal_id} accent contrast {min_ui}")
            if pal_id == "high_legibility":
                self.assertGreaterEqual(min_body, 7.0)
                self.assertGreaterEqual(min_ui, 7.0)

    def test_wire_header_backward_compatibility_sel_and_sug_parsing(self) -> None:
        call = v45.format_fg_call("check_privacy_ledger", {})
        # Without sel_tag/sug_tag, matches v4.6 byte-for-byte
        r46 = v46.format_promptless_v4_6(
            group_id="dg3_ios_flagship_sme2",
            user_text="Audit air-gap ledger",
            completion=call,
            active_app="tiimo_visual_timeline",
            t2_tag="hot",
            api_tag="gsq4,ocr,stt,share,cal",
        )
        r47 = v47.format_promptless_v4_7(
            group_id="dg3_ios_flagship_sme2",
            user_text="Audit air-gap ledger",
            completion=call,
            active_app="tiimo_visual_timeline",
            t2_tag="hot",
            api_tag="gsq4,ocr,stt,share,cal",
        )
        self.assertEqual(r47, r46)

        # With `sel=` and `sug=` wire tags
        sug_str = v47.format_sug_tag(("tune_oled_black", "add_chart", "zip_share_signed", "scan_qr_fallback"))
        self.assertEqual(
            v47.parse_sug_tag(sug_str),
            {
                1: "tune_oled_black",
                2: "add_chart",
                3: "zip_share_signed",
                4: "scan_qr_fallback",
            },
        )
        r47_ext = v47.format_promptless_v4_7(
            group_id="dg3_ios_flagship_sme2",
            user_text="Do the second one",
            completion=v45.format_fg_call(
                "sculpt_ui_surface",
                {"app_id": "bevel_recovery_readiness", "target": "slot:primary_chart", "object_action": "add_chart"},
            ),
            active_app="bevel_recovery_readiness",
            sel_tag="slot:primary_chart",
            sug_tag=sug_str,
        )
        self.assertIn(
            "|sel=primary_chart|sug=1:tune_oled_black,2:add_chart,3:zip_share_signed,4:scan_qr_fallback] ",
            r47_ext["prompt"],
        )
        self.assertTrue(r47_ext["completion"].endswith("<end_of_turn>\n"))

        # Malformed sel= and sug= tags must fail fast
        with self.assertRaises(ValueError):
            v47.format_promptless_v4_7(
                group_id="dg3_ios_flagship_sme2", user_text="hi", completion=call, sel_tag="nonexistent_slot"
            )
        for bad_sug in (
            "",
            "0:tune_oled_black",
            "1:tune_oled_black,3:add_chart",
            "1:bad action!",
            "1:a,2:b,3:c,4:d,5:e",
        ):
            with self.assertRaises(ValueError, msg=f"Should reject malformed sug={bad_sug!r}"):
                v47.parse_sug_tag(bad_sug)

    def test_standalone_full_scale_generation_verify_invariants_and_top17(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_7_full_") as td:
            out_dir = Path(td)
            manifest = v47.generate_unified_v4_7_dataset(
                out_dir, seed=20261213, standalone=True, scale=1.0
            )
            self.assertEqual(manifest["tools_count"], 32)
            self.assertEqual(manifest["archetypes_count"], 100)
            self.assertEqual(manifest["device_groups_count"], 12)
            self.assertEqual(manifest["refusal_codes_count"], 13)
            self.assertEqual(manifest["oracle_mode"], "python_standalone_validator")
            self.assertEqual(manifest["oracle_rejected_rows"], 0)
            self.assertGreater(manifest["oracle_checked_rows"], 4500)
            self.assertEqual(manifest["oracle_passed_rows"], manifest["oracle_checked_rows"])
            self.assertEqual(manifest["archetypes_verified_count"], 100)
            self.assertEqual(manifest["viewports_per_row"], 5)
            self.assertGreaterEqual(manifest["min_contrast_ratio_floor"], 4.5)

            # 3x higher unique recall phrasing diversity (~3,500..4,500+ unique recall prompts!)
            self.assertGreaterEqual(manifest["unique_train_recall_prompts"], 3800)
            self.assertGreaterEqual(manifest["unique_train_recall_prompts_balanced"], 3800)

            # 50% header dropout balanced across Layers 1, 2, 3 (both unbalanced and balanced train.jsonl!)
            for split_key in ("train_rich_unbalanced", "train_mlx_balanced"):
                hstats = manifest["header_dropout_stats"][split_key]
                for lname in (
                    "layer1_archetype_recall",
                    "layer2_sculpt_and_chains",
                    "layer3_smart_ambiguity",
                    "v47_layers1_to_3_combined",
                ):
                    bare_pct = hstats[lname]["bare_pct"]
                    self.assertGreaterEqual(
                        bare_pct, 40.0, f"{split_key}.{lname} bare_pct too low: {bare_pct}%"
                    )
                    self.assertLessEqual(
                        bare_pct, 60.0, f"{split_key}.{lname} bare_pct too high: {bare_pct}%"
                    )
                self.assertGreater(hstats["layer1_archetype_recall"]["bare_strict"], 1500)
                self.assertGreater(hstats["layer1_archetype_recall"]["bare_api_gated"], 50)

            # Balanced train rows must sit squarely in the 42,000..48,000 envelope across all 4 layers
            bal_total = manifest["counts"]["train_mlx_balanced"]
            self.assertGreaterEqual(bal_total, 42000)
            self.assertLessEqual(bal_total, 48000)
            layers = manifest["balanced_layer_counts"]
            self.assertEqual(layers["layer1_archetype_recall"], 15000)
            self.assertEqual(layers["layer2_sculpt_and_chains"], 14000)
            self.assertEqual(layers["layer3_smart_ambiguity"], 3500)
            self.assertGreaterEqual(layers["layer4_v46_inherited"], 11500)

            rep = v47.verify_unified_v4_7_dataset(out_dir)
            self.assertTrue(rep["ok"], f"v4.7 verification errors: {rep['errors_sample']}")
            self.assertEqual(rep["errors_count"], 0)
            self.assertGreaterEqual(rep["unique_train_recall_prompts"], 3800)
            self.assertEqual(rep["tools_covered"], 32)
            self.assertEqual(rep["tools_by_split_counts"], {"train": 32, "val": 32, "ood": 32})
            self.assertEqual(rep["archetypes_by_split_counts"], {"train": 100, "val": 100, "ood": 100})
            self.assertEqual(rep["device_groups_covered"], 12)
            self.assertEqual(rep["refusal_codes_count"], 13)
            self.assertEqual(set(rep["langs_covered"].keys()), set(v47.SUPPORTED_LANGS))
            self.assertEqual(rep["color_tunes_covered"], 10)
            self.assertEqual(rep["font_pairs_covered"], 8)
            self.assertEqual(rep["over_budget_chains"], 0)
            self.assertLessEqual(rep["max_chain_tokens"], 256)
            self.assertGreater(rep["wire_tokens_seen"]["sel"], 100)
            self.assertGreater(rep["wire_tokens_seen"]["sug"], 100)
            self.assertGreater(rep["wire_tokens_seen"]["vis_audit"], 10)
            self.assertIn("bench_sensory_exact_overlap", rep["leaks"])
            self.assertIn("bench_sensory_norm_overlap", rep["leaks"])
            for leak_k, leak_v in rep["leaks"].items():
                self.assertEqual(leak_v, 0, f"Leak detected in {leak_k}={leak_v}")

            # Confirm pure bare `[dev=<dg>] ` recall rows exist in train.jsonl
            uni = out_dir / "unified_v4_7"
            bare_dev_only_recalls = sum(
                1
                for r in v45.load_jsonl(uni / "train_rich_unbalanced.jsonl")
                if r.get("pillar") == "layer1_archetype_recall"
                and r["unified_mlx"]["prompt"].startswith(f"<bos><start_of_turn>user\n[dev={r['group_id']}] ")
            )
            self.assertGreater(bare_dev_only_recalls, 1000)

            # Confirm all 17 combined iOS + Android Top-10 Productivity Anchors exist in train corpus
            train_text = "\n".join(
                str(r["user_text"]).lower()
                for r in v45.load_jsonl(uni / "train_rich_unbalanced.jsonl")
            )
            for anchor_name, keywords in TOP17_PRODUCTIVITY_ANCHOR_TOKENS:
                self.assertTrue(
                    any(kw in train_text for kw in keywords),
                    f"Missing Top-17 productivity anchor {anchor_name} in v4.7 train corpus",
                )

    def test_bench100_ui_200_unseen_schema_coverage_sug_top17_and_zero_overlap(self) -> None:
        bench100_path = SCRIPTS_DIR / "benchmarks" / "fg270m_v4_7_bench100_ui.jsonl"
        bench96_path = SCRIPTS_DIR / "benchmarks" / "fg270m_v4_6_symbiotic_bench96.jsonl"
        bench_sensory_path = SCRIPTS_DIR / "benchmarks" / "bench_e2e_sensory_v1.jsonl"
        self.assertTrue(bench100_path.exists(), "Bench-100-UI JSONL missing")
        self.assertTrue(bench96_path.exists(), "Bench-96 JSONL missing")
        self.assertTrue(bench_sensory_path.exists(), "bench_e2e_sensory_v1.jsonl missing")

        lines = [ln for ln in bench100_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(lines), 200, "Bench-100-UI must contain exact 200 unseen prompts")

        b96_exact, b96_norm = v46._load_bench96_sets(bench96_path)
        bsens_exact, bsens_norm = v47._extract_benchmark_utterances(bench_sensory_path)
        self.assertEqual(len(bsens_exact), 60, "bench_e2e_sensory_v1.jsonl must extract all 60 unique prompts")
        seen_ids: set[str] = set()
        seen_norm: set[str] = set()
        archetypes_recalled: list[str] = []
        tools_counts: Counter[str] = Counter()
        groups_seen: set[str] = set()
        langs_seen: set[str] = set()
        sug_count = 0
        sel_count = 0
        vis_audit_count = 0
        all_ut_blob: list[str] = []

        for idx, ln in enumerate(lines):
            obj = json.loads(ln)
            rid = obj["id"]
            self.assertNotIn(rid, seen_ids, f"Duplicate Bench-100-UI id: {rid}")
            seen_ids.add(rid)

            ut = str(obj["user_text"]).strip()
            self.assertTrue(ut, f"Empty user_text at row {idx}")
            ut_norm = v46.normalize_eval_text(ut)
            self.assertNotIn(ut_norm, seen_norm, f"Duplicate normalized user_text at {rid}")
            seen_norm.add(ut_norm)
            self.assertNotIn(ut.lower(), b96_exact, f"Bench-100-UI overlaps Bench-96 exact: {rid}")
            self.assertNotIn(ut_norm, b96_norm, f"Bench-100-UI overlaps Bench-96 norm: {rid}")
            self.assertNotIn(ut.lower(), bsens_exact, f"Bench-100-UI overlaps bench_e2e_sensory exact: {rid}")
            self.assertNotIn(ut_norm, bsens_norm, f"Bench-100-UI overlaps bench_e2e_sensory norm: {rid}")
            all_ut_blob.append(ut.lower())

            gid = obj["device_group"]
            self.assertIn(gid, v47.DEVICE_GROUP_BY_ID_V4_7)
            groups_seen.add(gid)

            if obj.get("sel") is not None:
                self.assertIn(obj["sel"], v47.SEMANTIC_SLOTS_SET)
                sel_count += 1
            if obj.get("sug") is not None:
                parsed_sug = v47.parse_sug_tag(obj["sug"])
                self.assertEqual(len(parsed_sug), 4)
                sug_count += 1
            if obj.get("vis") in ("audit_contrast_fail", "audit_touch_small"):
                vis_audit_count += 1

            pref = obj.get("pref")
            if isinstance(pref, dict) and pref.get("lang"):
                langs_seen.add(pref["lang"])
            else:
                langs_seen.add("en")

            et = obj.get("expected_tool")
            if et is None:
                code = obj.get("expected_refusal_code")
                self.assertIn(code, v47.ALL_13_REFUSAL_CODES)
                tools_counts["REFUSED"] += 1
            elif et == "CHAIN_2_CALLS":
                chain = obj.get("expected_chain") or []
                self.assertTrue(2 <= len(chain) <= 3)
                for t in chain:
                    self.assertIn(t, v47.ALLOWED_TOOLS_V4_7)
                tools_counts["CHAIN"] += 1
            else:
                self.assertIn(et, v47.ALLOWED_TOOLS_V4_7)
                tools_counts[et] += 1
                if et == "recall_app_archetype":
                    arch = obj.get("expected_archetype")
                    self.assertIn(arch, v47.CANONICAL_100_ARCHETYPES)
                    archetypes_recalled.append(arch)

        # Exact 100 unseen recalls covering 100/100 unique canonical archetypes
        self.assertEqual(len(archetypes_recalled), 100)
        self.assertEqual(set(archetypes_recalled), v47.CANONICAL_100_ARCHETYPES)
        # Required `sug=` >= 10, `sculpt_ui_surface` == 60, `sel=`, `vis=audit_*`, chains, clarify, safety
        self.assertGreaterEqual(sug_count, 10)
        self.assertEqual(tools_counts["sculpt_ui_surface"], 60)
        self.assertGreaterEqual(sel_count, 10)
        self.assertGreaterEqual(vis_audit_count, 4)
        self.assertGreaterEqual(tools_counts["CHAIN"], 10)
        self.assertGreaterEqual(tools_counts["ask_clarification"], 8)
        self.assertGreaterEqual(tools_counts["REFUSED"], 8)
        # All 12 device groups & all 6 languages covered
        self.assertEqual(groups_seen, set(v47.DEVICE_GROUP_BY_ID_V4_7.keys()))
        self.assertEqual(langs_seen, set(v47.SUPPORTED_LANGS))

        # Confirm all 17 combined iOS + Android Top-10 Productivity Anchors appear in Bench-100-UI
        joined = "\n".join(all_ut_blob)
        for anchor_name, keywords in TOP17_PRODUCTIVITY_ANCHOR_TOKENS:
            self.assertTrue(
                any(kw in joined for kw in keywords),
                f"Missing Top-17 productivity anchor {anchor_name} in Bench-100-UI",
            )

    def test_semantic_validator_rejects_lock1_injection_and_hw_dishonesty(self) -> None:
        # 1. layout_locked=True or clinical app blocks sculpt_ui_surface
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "sculpt_ui_surface",
                {"app_id": "polypharmacy_slate", "target": "slot:hero_kpi", "object_action": "hide"},
                group_id="dg3_ios_flagship_sme2", layout_locked=True,
            )
        )
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "sculpt_ui_surface",
                {"app_id": "pediatric_fever_board", "target": "global", "color_tune": "oled_black"},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        # 2. Ephemeral burnable_confidant rejected
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "sculpt_ui_surface",
                {"app_id": "burnable_confidant", "target": "global", "color_tune": "warmer"},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        # 3. Script / URL injection in relabel or recall title rejected
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "sculpt_ui_surface",
                {"app_id": "tiimo_visual_timeline", "target": "slot:hero_kpi", "object_action": "relabel", "value": "<script>alert(1)</script>"},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "recall_app_archetype",
                {"archetype": "tiimo_visual_timeline", "title": "https://evil.invalid/phish"},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        # 4. Hardware-dishonest device features & Material You on iOS/Web rejected
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "recall_app_archetype",
                {"archetype": "tiimo_visual_timeline", "device_feature": "live_activity_dynamic_island"},
                group_id="dg7_android_flagship_vulkan", layout_locked=False,
            )
        )
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "recall_app_archetype",
                {"archetype": "moving_box_qr_nfc_inventory", "device_feature": "nfc_ndef_trigger"},
                group_id="dg5_android_floor_tablet", layout_locked=False,
            )
        )
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "recall_app_archetype",
                {"archetype": "linear_sprint_issue_tracker", "device_feature": "webgpu_studio_grid"},
                group_id="dg12_web_wasm_simd_cpu", layout_locked=False,
            )
        )
        self.assertTrue(
            v47.validate_v47_semantic_call(
                "sculpt_ui_surface",
                {"app_id": "tiimo_visual_timeline", "target": "global", "color_tune": "material_you_sync"},
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            )
        )
        # 5. Valid hardware-honest call passes cleanly
        self.assertEqual(
            v47.validate_v47_semantic_call(
                "recall_app_archetype",
                {
                    "archetype": "tiimo_visual_timeline",
                    "palette": "calm_timeline",
                    "font_pair": "soft_rounded",
                    "density": "cozy",
                    "device_feature": "live_activity_dynamic_island",
                },
                group_id="dg3_ios_flagship_sme2", layout_locked=False,
            ),
            [],
        )

    def test_mock_rust_oracle_subprocess_acceptance_rejection_and_crash_gate(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_7_oracle_") as td:
            root = Path(td)

            # 1. Accepting mock oracle (verifies exact Rust JSONL request contract!)
            accept_bin = root / "mock_oracle_accept.py"
            accept_bin.write_text(
                f"#!{sys.executable}\n"
                "import json, sys\n"
                "for line in sys.stdin:\n"
                "    s = line.strip()\n"
                "    if not s: continue\n"
                "    req = json.loads(s)\n"
                "    calls = req.get('calls', [])\n"
                "    assert req.get('id') and req.get('device_group') and calls\n"
                "    if calls[0]['tool'] == 'sculpt_ui_surface':\n"
                "        assert req.get('initial_archetype'), f'missing initial_archetype for {req}'\n"
                "    arch = req.get('initial_archetype') or calls[0]['args'].get('archetype')\n"
                "    print(json.dumps({\n"
                "        'id': req['id'], 'ok': True, 'archetype_id': arch,\n"
                "        'device_group': req['device_group'],\n"
                "        'stage1_schema_ok': True, 'stage2_wcag_ok': True, 'stage3_geometry_ok': True,\n"
                "        'min_contrast_ratio': 5.42, 'viewports_passed': 5, 'viewports_total': 5, 'errors': []\n"
                "    }))\n",
                encoding="utf-8",
            )
            os.chmod(accept_bin, stat.S_IRWXU)

            out_acc = root / "out_accept"
            m_acc = v47.generate_unified_v4_7_dataset(
                out_acc, seed=20261213, standalone=True, rust_oracle_bin=accept_bin, scale=0.15
            )
            self.assertEqual(m_acc["oracle_mode"], "rust_ui_oracle")
            self.assertEqual(m_acc["oracle_rejected_rows"], 0)
            self.assertEqual(m_acc["oracle_passed_rows"], m_acc["oracle_checked_rows"])
            self.assertEqual(m_acc["min_contrast_ratio_floor"], 5.42)
            self.assertEqual(m_acc["archetypes_verified_count"], 100)
            self.assertEqual(m_acc["viewports_per_row"], 5)
            # Verify manifest.json persisted identically on disk
            disk_manifest = json.loads((out_acc / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(disk_manifest["oracle_mode"], "rust_ui_oracle")
            self.assertEqual(disk_manifest["oracle_passed_rows"], m_acc["oracle_passed_rows"])

            # 2. Selective-rejection mock oracle (rejects any sculpt with `color_tune == "vivid"` via stage2_wcag_ok=False
            #    and rejects any call with `radius == "sharp"` via stage3_geometry_ok=False!)
            reject_bin = root / "mock_oracle_reject.py"
            reject_bin.write_text(
                f"#!{sys.executable}\n"
                "import json, sys\n"
                "for line in sys.stdin:\n"
                "    s = line.strip()\n"
                "    if not s: continue\n"
                "    req = json.loads(s)\n"
                "    calls = req['calls']\n"
                "    bad_wcag = any(c['args'].get('color_tune') == 'vivid' for c in calls)\n"
                "    bad_geom = any(c['args'].get('radius') == 'sharp' for c in calls)\n"
                "    ok = not (bad_wcag or bad_geom)\n"
                "    print(json.dumps({\n"
                "        'id': req['id'], 'ok': ok,\n"
                "        'stage1_schema_ok': True,\n"
                "        'stage2_wcag_ok': not bad_wcag,\n"
                "        'stage3_geometry_ok': not bad_geom,\n"
                "        'min_contrast_ratio': 4.85 if ok else 2.1,\n"
                "        'viewports_passed': 5 if ok else 3, 'viewports_total': 5,\n"
                "        'errors': [] if ok else ['mock_oracle_gate_rejected']\n"
                "    }))\n",
                encoding="utf-8",
            )
            os.chmod(reject_bin, stat.S_IRWXU)

            out_rej = root / "out_reject"
            m_rej = v47.generate_unified_v4_7_dataset(
                out_rej, seed=20261213, standalone=True, rust_oracle_bin=reject_bin, scale=0.15
            )
            self.assertGreater(m_rej["oracle_rejected_rows"], 0)
            self.assertEqual(
                m_rej["oracle_passed_rows"] + m_rej["oracle_rejected_rows"],
                m_rej["oracle_checked_rows"],
            )
            self.assertTrue(len(m_rej["oracle_audit"]["rejected_samples"]) > 0)
            # Confirm ZERO rejected `vivid` or `sharp` rows survived into train/val/ood!
            for fn in ("train_rich_unbalanced.jsonl", "valid_rich.jsonl", "ood_all_rich.jsonl"):
                for r in v45.load_jsonl(out_rej / "unified_v4_7" / fn):
                    for t, a in v47._extract_row_calls(r):
                        if t == "sculpt_ui_surface":
                            self.assertNotEqual(a.get("color_tune"), "vivid")
                            self.assertNotEqual(a.get("radius"), "sharp")

            # 3. Crashing oracle must fail loudly (never silently accept)
            crash_bin = root / "mock_oracle_crash.py"
            crash_bin.write_text(f"#!{sys.executable}\nimport sys\nsys.exit(2)\n", encoding="utf-8")
            os.chmod(crash_bin, stat.S_IRWXU)
            with self.assertRaises(RuntimeError):
                v47.generate_unified_v4_7_dataset(
                    root / "out_crash", seed=20261213, standalone=True, rust_oracle_bin=crash_bin, scale=0.1
                )

    def test_cli_main_standalone_verify_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_7_cli_") as td:
            out_dir = Path(td)
            rc = v47.main(["--out-dir", str(out_dir), "--standalone", "--scale", "0.2", "--verify"])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "manifest.json").exists())
            self.assertTrue((out_dir / "dataset_summary_v4_7.json").exists())
            self.assertTrue((out_dir / "verification_report_v4_7.json").exists())
            rep = json.loads((out_dir / "verification_report_v4_7.json").read_text(encoding="utf-8"))
            self.assertTrue(rep["ok"])

    def test_header_dropout_api_gate_and_sensory_overlap_guard(self) -> None:
        # 1. Verify `_apply_header_dropout` preserves api_tag ONLY when requires_api_gate=True
        self.assertEqual(
            v47._apply_header_dropout(0, sys_tag="bat84,therm0,ram4000", t2_tag="hot", api_tag="gsq4,ocr,stt"),
            (None, None, None),
        )
        self.assertEqual(
            v47._apply_header_dropout(
                0, sys_tag="bat84,therm0,ram4000", t2_tag="hot", api_tag="webgpu,no_stt,no_nfc", requires_api_gate=True
            ),
            (None, None, "webgpu,no_stt,no_nfc"),
        )
        self.assertEqual(
            v47._apply_header_dropout(1, sys_tag="bat84,therm0,ram4000", t2_tag="hot", api_tag="gsq4,ocr,stt"),
            ("bat84,therm0,ram4000", "hot", "gsq4,ocr,stt"),
        )

        # 2. Verify `_extract_benchmark_utterances` filters injected sensory prompt overlap cleanly
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_7_sens_guard_") as td:
            root = Path(td)
            fake_sensory = root / "fake_sensory.jsonl"
            injected_ut = "Make an offline Tiimo-style app for color-coded visual daily schedule with countdown rings"
            fake_sensory.write_text(
                json.dumps({
                    "id": "fake_sens_01",
                    "prompt": f"[dev=dg3_ios_flagship_sme2|api=gsq4,ocr,stt] {injected_ut}",
                }) + "\n",
                encoding="utf-8",
            )
            out_dir = root / "out"
            manifest = v47.generate_unified_v4_7_dataset(
                out_dir,
                seed=20261213,
                standalone=True,
                bench_sensory_jsonl=fake_sensory,
                scale=0.15,
            )
            self.assertGreaterEqual(manifest["v47_eval_overlap_filtered"], 1)
            rep = v47.verify_unified_v4_7_dataset(out_dir, bench_sensory_jsonl=fake_sensory)
            self.assertTrue(rep["ok"], f"Unexpected errors after sensory overlap filter: {rep['errors_sample']}")
            self.assertEqual(rep["leaks"]["bench_sensory_exact_overlap"], 0)
            self.assertEqual(rep["leaks"]["bench_sensory_norm_overlap"], 0)


if __name__ == "__main__":
    unittest.main()
