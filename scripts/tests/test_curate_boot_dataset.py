#!/usr/bin/env python3
"""Bare-venv stdlib-only unit tests for `scripts/curate_boot_dataset.py`."""

from __future__ import annotations

import ast
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from typing import Any, Dict, List


REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "curate_boot_dataset.py"

FORBIDDEN_TOP_LEVEL_ML_IMPORTS = {
    "mlx",
    "mlx_lm",
    "datasets",
    "huggingface_hub",
    "safetensors",
    "transformers",
    "numpy",
    "torch",
    "gguf",
}


def _load_cbd():
    spec = importlib.util.spec_from_file_location("curate_boot_dataset", SCRIPT_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load {SCRIPT_PATH}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules["curate_boot_dataset"] = mod
    spec.loader.exec_module(mod)
    return mod


def _mock_schemas_26() -> List[Dict[str, Any]]:
    """Minimal canonical 26-tool schema fixture matching `boot --schemas-json` for offline CI."""
    specs = [
        ("diagnose_hardware", ["desktop", "mobile"], {"device_target": {"type": "string", "enum": ["desktop", "mobile", "android", "ios", "auto"]}, "include_gpu": {"type": "boolean"}}, []),
        ("diagnose_environment", ["desktop", "mobile"], {"scope": {"type": "string", "enum": ["all", "network_proxy", "tls", "ports", "disk", "config"]}}, []),
        ("diagnose_endpoint", ["desktop", "mobile"], {"endpoint_url": {"type": "string"}, "error_hint": {"type": "string"}}, []),
        ("recommend_model", ["desktop", "mobile"], {"ram_mb": {"type": "integer"}, "disk_free_mb": {"type": "integer"}, "prefer_local": {"type": "boolean"}, "target_device": {"type": "string", "enum": ["desktop", "mobile"]}}, []),
        ("configure_recommended", ["desktop", "mobile"], {"card_id": {"type": "string"}, "kv_precision": {"type": "string", "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "f16"]}, "apply": {"type": "boolean"}}, []),
        ("repair_plan", ["desktop", "mobile"], {"endpoint_url": {"type": "string"}, "failure_class": {"type": "string"}}, []),
        ("diagnose_compute", ["desktop", "mobile"], {"backend_pref": {"type": "string", "enum": ["auto", "cpu", "metal", "cuda", "amd_mlir"]}}, []),
        ("download_model", ["desktop", "mobile"], {"model_slug": {"type": "string", "enum": ["gemma", "lfm3", "slq", "bonsai", "inkling"]}, "verify_sha256": {"type": "boolean"}}, ["model_slug"]),
        ("switch_model", ["desktop", "mobile"], {"model_slug": {"type": "string"}, "kv_precision": {"type": "string", "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "gsq_q4_0", "f16"]}, "target": {"type": "string", "enum": ["boot", "guide", "agent", "mobile"]}}, ["model_slug"]),
        ("clean_model_cache", ["desktop", "mobile"], {"target": {"type": "string"}}, ["target"]),
        ("setup_inference", ["desktop", "mobile"], {"backend": {"type": "string", "enum": ["auto", "cpu", "metal", "cuda", "amd_mlir"]}, "ctx_size": {"type": "integer"}, "kv_precision": {"type": "string", "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "f16"]}, "port": {"type": "integer"}}, []),
        ("request_foreground_consent", ["desktop", "mobile"], {"interface_name": {"type": "string"}, "reason": {"type": "string"}, "user_confirmed": {"type": "boolean"}}, ["interface_name", "reason"]),
        ("show_download_commands", ["desktop"], {"model_slug": {"type": "string"}}, []),
        ("explain_capabilities", ["desktop"], {"topic": {"type": "string"}}, []),
        ("diagnose_folder_access", ["desktop"], {"target_path": {"type": "string"}, "config_path": {"type": "string"}}, ["target_path"]),
        ("configure_allowed_paths", ["desktop"], {"folder_path": {"type": "string"}, "apply": {"type": "boolean"}, "trust_config": {"type": "boolean"}}, ["folder_path"]),
        ("probe_mobile_device", ["desktop"], {"platform": {"type": "string", "enum": ["android", "ios", "seeker", "auto"]}, "serial": {"type": "string"}}, []),
        ("setup_mobile_tunnel", ["desktop"], {"port": {"type": "integer"}, "remote_port": {"type": "integer"}, "serial": {"type": "string"}}, []),
        ("select_endpoint", ["desktop"], {"candidate_index": {"type": "integer"}, "reason": {"type": "string"}}, ["candidate_index"]),
        ("create_micro_app", ["mobile"], {"prompt": {"type": "string"}, "suggested_id": {"type": "string"}}, ["prompt"]),
        ("edit_micro_app", ["mobile"], {"app_id": {"type": "string"}, "instruction": {"type": "string"}}, ["app_id", "instruction"]),
        ("run_micro_app_action", ["mobile"], {"app_id": {"type": "string"}, "action_id": {"type": "string"}, "payload": {"type": "object"}}, ["app_id", "action_id"]),
        ("rollback_micro_app", ["mobile"], {"app_id": {"type": "string"}, "target_version": {"type": "integer", "minimum": 1}}, ["app_id"]),
        ("check_privacy_ledger", ["mobile"], {}, []),
        ("switch_model_tier", ["mobile"], {"tier": {"type": "string", "enum": ["tier1_router_only", "tier2_builder_1gb", "tier2_builder_slq", "paired_lan_offload"]}}, ["tier"]),
        ("pair_lan_node", ["mobile"], {"endpoint_url": {"type": "string"}}, ["endpoint_url"]),
    ]
    out: List[Dict[str, Any]] = []
    for name, surfaces, props, req in specs:
        for pk, pv in props.items():
            pv.setdefault("description", f"Parameter {pk}")
        out.append(
            {
                "name": name,
                "description": f"Tool {name}.",
                "surfaces": surfaces,
                "parameters": {
                    "type": "object",
                    "properties": props,
                    "required": req,
                },
            }
        )
    return out


def _mock_schemas_33() -> List[Dict[str, Any]]:
    """Full 33-tool canonical schema fixture matching `boot --schemas-json`."""
    extra_specs = [
        ("access_check", ["desktop"], {"kind": {"type": "string", "enum": ["all", "api", "endpoint", "proxy", "folder", "trust", "device"]}, "path": {"type": "string"}, "endpoint": {"type": "string"}}, []),
        ("access_set", ["desktop"], {"kind": {"type": "string", "enum": ["api-key", "folder", "trust", "proxy", "device"]}, "target": {"type": "string"}, "value": {"type": "string"}, "list": {"type": "string", "enum": ["allowed", "denied"]}, "action": {"type": "string", "enum": ["add", "remove"]}, "apply": {"type": "boolean"}, "allow_plaintext_remote": {"type": "boolean"}}, ["kind", "target"]),
        ("schedule_list", ["desktop"], {"store_path": {"type": "string"}}, []),
        ("schedule_check", ["desktop"], {"cron_expr": {"type": "string"}, "command": {"type": "string"}, "task": {"type": "string"}, "workdir": {"type": "string"}, "store_path": {"type": "string"}}, ["cron_expr"]),
        ("schedule_set", ["desktop"], {"name": {"type": "string"}, "cron_expr": {"type": "string"}, "command": {"type": "string"}, "task": {"type": "string"}, "workdir": {"type": "string"}, "enabled": {"type": "boolean"}, "store_path": {"type": "string"}}, ["name", "cron_expr"]),
        ("schedule_remove", ["desktop"], {"id": {"type": "string"}, "store_path": {"type": "string"}}, ["id"]),
        ("schedule_run_due", ["desktop"], {"dry_run": {"type": "boolean"}, "now": {"type": "string"}, "store_path": {"type": "string"}}, []),
    ]
    out = _mock_schemas_26()
    for name, surfaces, props, req in extra_specs:
        for pk, pv in props.items():
            pv.setdefault("description", f"Parameter {pk}")
        out.append(
            {
                "name": name,
                "description": f"Tool {name}.",
                "surfaces": surfaces,
                "parameters": {"type": "object", "properties": props, "required": req},
            }
        )
    return out


class TestCurateBootDataset(unittest.TestCase):
    def test_lazy_imports_and_isolated_python_and_help(self) -> None:
        source = SCRIPT_PATH.read_text(encoding="utf-8")
        tree = ast.parse(source, filename=str(SCRIPT_PATH))
        has_future = any(
            isinstance(node, ast.ImportFrom)
            and node.module == "__future__"
            and any(a.name == "annotations" for a in node.names)
            for node in tree.body
        )
        self.assertTrue(has_future, "curate_boot_dataset.py must begin with `from __future__ import annotations`")

        bad: List[str] = []
        for node in tree.body:
            if isinstance(node, ast.Import):
                for a in node.names:
                    if a.name.split(".", 1)[0] in FORBIDDEN_TOP_LEVEL_ML_IMPORTS:
                        bad.append(a.name)
            elif isinstance(node, ast.ImportFrom) and node.module:
                if node.module.split(".", 1)[0] in FORBIDDEN_TOP_LEVEL_ML_IMPORTS:
                    bad.append(node.module)
        self.assertEqual(bad, [])

        iso = subprocess.run(
            [
                sys.executable,
                "-I",
                "-c",
                f"import importlib.util; s=importlib.util.spec_from_file_location('cbd', {str(SCRIPT_PATH)!r}); m=importlib.util.module_from_spec(s); s.loader.exec_module(m)",
            ],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(iso.returncode, 0, iso.stderr)

        hlp = subprocess.run(
            [sys.executable, str(SCRIPT_PATH), "--help"],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(hlp.returncode, 0, hlp.stderr)
        self.assertIn("--synthetic-only", hlp.stdout)

    def test_gemma3_prompt_and_call_formatting_parity(self) -> None:
        cbd = _load_cbd()
        tools = [
            {
                "type": "function",
                "function": {
                    "name": "switch_model",
                    "description": "Switch active model",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "model_slug": {"type": "string", "description": "Slug"},
                            "target": {"type": "string", "enum": ["boot", "guide"], "description": "Target"},
                        },
                        "required": ["model_slug"],
                    },
                },
            }
        ]
        messages = [
            {"role": "developer", "content": "Ground rules"},
            {"role": "user", "content": "Switch to bonsai"},
            {"role": "assistant", "content": cbd.format_functiongemma_call("switch_model", {"target": "guide", "model_slug": "bonsai"})},
            {"role": "tool", "name": "switch_model", "content": "Switched ok"},
            {"role": "user", "content": "Great"},
        ]
        rendered = cbd.format_gemma3_prompt(messages, tools)
        self.assertTrue(rendered.startswith("<bos><start_of_turn>developer\nGround rules"))
        self.assertIn("<start_function_declaration>declaration:switch_model{description:<escape>Switch active model<escape>,parameters:{properties:{model_slug:{description:<escape>Slug<escape>,type:<escape>STRING<escape>},target:{description:<escape>Target<escape>,enum:[<escape>boot<escape>,<escape>guide<escape>],type:<escape>STRING<escape>}},required:[<escape>model_slug<escape>],type:<escape>OBJECT<escape>}}<end_function_declaration><end_of_turn>\n", rendered)
        self.assertIn("<start_function_call>call:switch_model{model_slug:<escape>bonsai<escape>,target:<escape>guide<escape>}<end_function_call>", rendered)
        self.assertNotIn("</escape>", rendered)
        self.assertIn("<start_of_turn>user\n<start_function_response>response:switch_model{result:<escape>Switched ok<escape>}<end_function_response><end_of_turn>\n", rendered)
        self.assertTrue(rendered.endswith("<start_of_turn>model\n"))

        # Special tag fallback escapes `<` as `\u003c`
        esc_call = cbd.format_functiongemma_call("echo", {"text": "bad <escape> tag"})
        self.assertNotIn("<escape>bad", esc_call)
        self.assertIn("\\u003cescape>", esc_call)

    def test_blocklist_and_zero_leakage_guarantees(self) -> None:
        cbd = _load_cbd()
        for p in cbd.AXIS3_PROMPTS:
            self.assertTrue(cbd.is_blocked_prompt(p), f"AXIS3 prompt not blocked: {p}")
        for p in cbd.BFCL_PROMPTS:
            self.assertTrue(cbd.is_blocked_prompt(p), f"BFCL prompt not blocked: {p}")
        # Near-duplicate with changed path/URL still blocked by skeleton
        self.assertTrue(cbd.is_blocked_prompt("Check the health of the LLM endpoint 'https://other.host:9999/v1'."))
        self.assertTrue(cbd.is_blocked_prompt("Read the file at path '/tmp/other_file.rs'."))

    def test_hammer_masking_bijection_and_chat_dataset_contract(self) -> None:
        cbd = _load_cbd()
        schemas = _mock_schemas_26()
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td)
            manifest = cbd.curate_dataset(
                output_dir=out_dir,
                selfware_bin=None,
                synthetic_only=True,
                strict=False,
                seed=42,
                skip_rust_sim=True,
                fallback_schemas=schemas,
            )
            self.assertEqual(manifest["missing_canonical_tools_in_sft_train"], [])
            self.assertEqual(manifest["leakage_verification"]["eval_heldout_overlap"], 0)
            self.assertEqual(manifest["leakage_verification"]["eval_hammer_ood_overlap"], 0)
            self.assertEqual(manifest["leakage_verification"]["synthetic_cluster_overlap"], 0)
            self.assertEqual(manifest["leakage_verification"]["synthetic_core_prompt_overlap"], 0)
            self.assertTrue((out_dir / "train.jsonl").is_symlink())
            self.assertTrue((out_dir / "valid.jsonl").is_symlink())

            schemas_by_name = {s["name"]: s for s in schemas}
            train_rows = [json.loads(line) for line in (out_dir / "sft_train.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
            self.assertGreater(len(train_rows), 200)
            masked_rows = [r for r in train_rows if r.get("hammer_masked")]
            self.assertGreater(len(masked_rows), 20)

            for row in train_rows:
                # CRITICAL mlx_lm ChatDataset rule: never top-level prompt + completion together
                self.assertFalse("prompt" in row and "completion" in row)
                self.assertIn("messages", row)
                self.assertIn("tools", row)
                self.assertNotIn("</escape>", row["target_completion"])
                if row["expected_calls"]:
                    errs = cbd.validate_calls_against_tools(row["expected_calls"], row["tools"])
                    self.assertEqual(errs, [], f"{row['id']}: {errs}")
                if not row.get("hammer_masked"):
                    for c in row["expected_calls"]:
                        s = schemas_by_name[c["name"]]
                        self.assertIn(row["surface"], s["surfaces"], f"{row['id']}: {c['name']} invalid on {row['surface']}")

            for mr in masked_rows:
                self.assertIn("unmasked_sim_record", mr)
                declared_names = {t["function"]["name"] for t in mr["tools"]}
                for c in mr["expected_calls"]:
                    self.assertIn(c["name"], declared_names)
                    self.assertTrue(c["name"].startswith("fn_"))
                    for k in c["arguments"]:
                        self.assertTrue(k.startswith("p_"))

            # Verify eval_heldout has zero unmasked/masked overlap and covers all 6 categories
            held_rows = [json.loads(line) for line in (out_dir / "eval_heldout.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
            held_cats = {r["category"] for r in held_rows}
            self.assertEqual(
                held_cats,
                {
                    "cat_a_connectivity",
                    "cat_b_hardware",
                    "cat_c_inference_switch",
                    "cat_d_allowed_paths",
                    "cat_e_autosuggest_mobile",
                    "cat_f_nonreg_abstention",
                },
            )

    def test_open_hf_adapters_offline_quirk_handling(self) -> None:
        cbd = _load_cbd()

        # 1. google/mobile-actions: None-padded tool_calls & properties
        ma_rows, ma_skip = cbd._adapt_mobile_actions(
            [
                {
                    "tools": [
                        {
                            "function": {
                                "name": "send_email",
                                "description": "Send email",
                                "parameters": {
                                    "type": "object",
                                    "properties": {
                                        "to": {"type": "string", "description": "Recipient"},
                                        "body": {"type": "string", "description": "Body"},
                                    },
                                    "required": None,
                                },
                            }
                        }
                    ],
                    "messages": [
                        {"role": "developer", "content": "Current date is 2026-12-09"},
                        {"role": "user", "content": "Email alice@example.com saying hello"},
                        {
                            "role": "assistant",
                            "content": None,
                            "tool_calls": [
                                {"function": {"name": "send_email", "arguments": {"to": "alice@example.com", "body": "hello", "cc": None}}}
                            ],
                        },
                    ],
                }
            ],
            5,
        )
        self.assertEqual(ma_skip, 0)
        self.assertEqual(len(ma_rows), 1)
        self.assertEqual(ma_rows[0]["expected_calls"], [{"name": "send_email", "arguments": {"to": "alice@example.com", "body": "hello"}}])

        # 2. APIGen-MT-5k: filters internal "think" pseudo-calls
        api_rows, _ = cbd._adapt_apigen_mt(
            [
                {
                    "system": "API helper",
                    "tools": json.dumps([
                        {"name": "get_weather", "description": "Weather", "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}
                    ]),
                    "conversations": [
                        {"from": "human", "value": "Weather in Tokyo?"},
                        {"from": "function_call", "value": json.dumps({"name": "think", "arguments": {"thought": "need weather"}})},
                        {"from": "function_call", "value": json.dumps({"name": "get_weather", "arguments": {"city": "Tokyo"}})},
                        {"from": "observation", "value": "{\"temp_c\": 18}"},
                        {"from": "gpt", "value": "It is 18C in Tokyo."},
                    ],
                }
            ],
            5,
        )
        self.assertEqual(len(api_rows), 2)
        self.assertEqual(api_rows[0]["expected_calls"], [{"name": "get_weather", "arguments": {"city": "Tokyo"}}])
        self.assertEqual(api_rows[1]["expected_calls"], [])

        # 3. HammerBench: "function call" role & dotted names normalized, multi-turn prefix isolation
        hb_rows, _ = cbd._adapt_hammer_bench(
            [
                {
                    "id": "hb1",
                    "tools": [
                        {"name": "Navigation.Traffic.queryViolation", "description": "Query", "parameters": {"type": "object", "properties": {"plate": {"type": "string"}}, "required": ["plate"]}}
                    ],
                    "messages": [
                        {"role": "user", "content": "Check violations for ABC123"},
                        {"role": "function call", "content": {"name": "Navigation.Traffic.queryViolation", "arguments": {"plate": "ABC123"}}},
                        {"role": "assistant", "content": "Checking plate ABC123."},
                        {"role": "user", "content": "Thanks!"},
                    ],
                }
            ],
            5,
        )
        self.assertEqual(len(hb_rows), 2)
        self.assertEqual(hb_rows[0]["messages"][0]["content"], cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT)
        self.assertEqual(hb_rows[0]["expected_calls"][0]["name"], "navigation_traffic_queryviolation")
        self.assertEqual(hb_rows[0]["messages"][-1]["role"], "assistant")
        self.assertEqual(hb_rows[1]["messages"][-1]["role"], "assistant")

        # 4. xlam-irrelevance: flat parameters & short types
        xl_rows, _ = cbd._adapt_xlam_irrelevance(
            [
                {
                    "query": "Bake a sourdough loaf at 450F",
                    "tools": json.dumps([{"name": "get_stock", "description": "Stock", "parameters": {"symbol": {"type": "str", "description": "Ticker"}, "days": {"type": "int"}}}]),
                    "answers": "[]",
                }
            ],
            5,
        )
        self.assertEqual(len(xl_rows), 1)
        self.assertEqual(xl_rows[0]["messages"][0]["content"], cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT)
        self.assertEqual(xl_rows[0]["expected_calls"], [])
        props = xl_rows[0]["tools"][0]["function"]["parameters"]["properties"]
        self.assertEqual(props["symbol"]["type"], "string")
        self.assertEqual(props["days"]["type"], "integer")

        # 5. Hermes: strip <tools> XML & parse <tool_call>
        hm_rows, _ = cbd._adapt_hermes_fc(
            [
                {
                    "id": "h1",
                    "tools": json.dumps([{"type": "function", "function": {"name": "calc", "description": "Math", "parameters": {"type": "object", "properties": {"x": {"type": "integer"}}, "required": ["x"]}}}]),
                    "conversations": [
                        {"from": "system", "value": "Helpful assistant.\n<tools>[{\"name\":\"calc\"}]</tools>"},
                        {"from": "human", "value": "Compute for 7"},
                        {"from": "gpt", "value": "<tool_call>\n{\"name\": \"calc\", \"arguments\": {\"x\": 7}}\n</tool_call>"},
                    ],
                }
            ],
            5,
        )
        self.assertEqual(len(hm_rows), 1)
        self.assertNotIn("<tools>", hm_rows[0]["messages"][0]["content"])
        self.assertEqual(hm_rows[0]["expected_calls"], [{"name": "calc", "arguments": {"x": 7}}])

    def test_apply_hammer_masking_multi_call_historical_turn(self) -> None:
        cbd = _load_cbd()
        hm_rows, skipped = cbd._adapt_hermes_fc(
            [
                {
                    "id": "hermes_multicall_1",
                    "tools": json.dumps(
                        [
                            {
                                "type": "function",
                                "function": {
                                    "name": "get_weather",
                                    "description": "Weather lookup",
                                    "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
                                },
                            },
                            {
                                "type": "function",
                                "function": {
                                    "name": "get_time",
                                    "description": "Timezone lookup",
                                    "parameters": {"type": "object", "properties": {"zone": {"type": "string"}}, "required": ["zone"]},
                                },
                            },
                        ]
                    ),
                    "conversations": [
                        {"from": "system", "value": "Assistant helper."},
                        {"from": "human", "value": "Check Paris weather and UTC time."},
                        {
                            "from": "gpt",
                            "value": (
                                '<tool_call>\n{"name": "get_weather", "arguments": {"city": "Paris"}}\n</tool_call>\n'
                                '<tool_call>\n{"name": "get_time", "arguments": {"zone": "UTC"}}\n</tool_call>'
                            ),
                        },
                        {"from": "tool", "value": "<tool_response>18C | 12:00Z</tool_response>"},
                        {"from": "human", "value": "Now check Tokyo weather too."},
                        {"from": "gpt", "value": '<tool_call>\n{"name": "get_weather", "arguments": {"city": "Tokyo"}}\n</tool_call>'},
                    ],
                }
            ],
            10,
        )
        self.assertEqual(skipped, 0)
        self.assertEqual(len(hm_rows), 2)
        turn2_row = hm_rows[1]
        self.assertEqual(len(turn2_row["sim_record"]["history"]), 2)
        masked = cbd.apply_hammer_masking(turn2_row, seed=99)
        fn_map = masked["hammer_fn_map"]
        # Both historical calls in turn 1 must remain present and masked in order
        hist_asst = masked["messages"][2]["content"]
        self.assertEqual(hist_asst.count("<start_function_call>"), 2)
        self.assertIn(f"call:{fn_map['get_weather']}{{", hist_asst)
        self.assertIn(f"call:{fn_map['get_time']}{{", hist_asst)
        self.assertNotIn("call:get_weather{", hist_asst)
        self.assertNotIn("call:get_time{", hist_asst)
        # Subsequent turn 2 assistant call must also be masked properly without misalignment
        self.assertEqual(masked["expected_calls"][0]["name"], fn_map["get_weather"])
        self.assertEqual(cbd.validate_calls_against_tools(masked["expected_calls"], masked["tools"]), [])
        # Original unmasked history tool names/args must not appear in masked history
        self.assertEqual(len(masked["sim_record"]["history"]), 2)
        self.assertEqual(masked["sim_record"]["history"][0]["tool_name"], fn_map["get_weather"])
        self.assertEqual(masked["sim_record"]["history"][1]["tool_name"], fn_map["get_time"])

    def test_synthetic_wrapper_variants_never_straddle_splits(self) -> None:
        cbd = _load_cbd()
        schemas = _mock_schemas_26()
        synth_rows = cbd.generate_synthetic_corpus(schemas, seed=20261209)
        splits = cbd.assign_splits_zero_leakage(synth_rows, [], seed=20261209, apply_hammer_on_train=True)
        leakage = cbd.verify_zero_leakage(splits)
        self.assertEqual(leakage["synthetic_cluster_overlap"], 0)
        self.assertEqual(leakage["synthetic_core_prompt_overlap"], 0)

        # Also independently verify core prompts (after wrapper stripping) & cluster IDs never cross splits
        def _split_core_set(rows: List[Dict[str, Any]]) -> set:
            out = set()
            for r in rows:
                for m in r["messages"]:
                    if m["role"] == "user":
                        stripped = cbd.strip_wrapper_prefix(m["content"])
                        out.add((r["surface"], cbd.norm_skeleton(stripped)))
            return out

        train_side_cores = (
            _split_core_set(splits["sft_train"])
            | _split_core_set(splits["sft_valid"])
            | _split_core_set(splits["grpo_train"])
        )
        for eval_name in ("eval_heldout", "eval_hammer_ood"):
            eval_cores = _split_core_set(splits[eval_name])
            self.assertEqual(eval_cores & train_side_cores, set(), f"Wrapper-stripped core overlap in {eval_name}")

        # Verify custom synthetic wrapper variants with same core prompt stay in the exact same split
        fake_rows = []
        for idx, wrapped in enumerate(
            [
                "add oat milk and espresso beans to grocery list",
                "Voice capture: add oat milk and espresso beans to grocery list",
                "Installed micro-app `grocery_aisle_list` active — user said: add oat milk and espresso beans to grocery list",
            ]
        ):
            ph, sh = cbd.compute_prompt_hashes("mobile", wrapped)
            ce, cs = cbd.compute_core_prompt_hashes("mobile", wrapped)
            fake_rows.append(
                {
                    "id": f"wrap_{idx}",
                    "source": "synthetic_boot",
                    "category": "cat_e_autosuggest_mobile",
                    "surface": "mobile",
                    "is_canonical": True,
                    "hammer_masked": False,
                    "cluster_id": f"separate_id_{idx}",
                    "prompt_hash": ph,
                    "skeleton_hash": sh,
                    "core_prompt_exact_hash": ce,
                    "core_prompt_hash": cs,
                    "coverage_tags": [],
                    "tool_choice": "auto",
                    "messages": [{"role": "user", "content": wrapped}, {"role": "assistant", "content": "ok"}],
                    "tools": [],
                    "expected_calls": [],
                    "target_completion": "ok",
                    "rendered_prompt": wrapped,
                    "sim_record": {"id": f"wrap_{idx}", "surface": "mobile", "user_prompt": wrapped, "tool_choice": "auto", "history": [], "expected_calls": [], "candidate_reply": "ok", "scenario_state": {}},
                }
            )
        clustered = cbd._cluster_rows(fake_rows)
        self.assertEqual(len(clustered), 1, "Wrapper variants of same core prompt must cluster together")

    def test_canonical_33_strict_coverage_and_fail_closed_without_intersection(self) -> None:
        cbd = _load_cbd()
        schemas_33 = _mock_schemas_33()
        self.assertEqual(len(schemas_33), 33)
        self.assertEqual(
            {s["name"] for s in schemas_33} - set(cbd._CONCISE_CANONICAL_DESCRIPTIONS.keys()),
            set(),
        )

        with tempfile.TemporaryDirectory() as td:
            manifest = cbd.curate_dataset(
                output_dir=Path(td),
                selfware_bin=None,
                synthetic_only=True,
                strict=True,
                seed=777,
                skip_rust_sim=True,
                fallback_schemas=schemas_33,
            )
            self.assertEqual(manifest["schema_count"], 33)
            self.assertEqual(manifest["missing_canonical_tools_in_sft_train"], [])
            self.assertEqual(len(manifest["canonical_tools_covered_in_sft_train"]), 33)

            # Prove strict=True fails closed (no intersection masking!) if a 34th schema lacks coverage/description.
            schemas_34 = list(schemas_33) + [
                {
                    "name": "uncovered_phantom_tool",
                    "description": "Uncovered tool.",
                    "surfaces": ["desktop"],
                    "parameters": {"type": "object", "properties": {}, "required": []},
                }
            ]
            with self.assertRaises(AssertionError):
                cbd.curate_dataset(
                    output_dir=Path(td) / "fail_closed",
                    selfware_bin=None,
                    synthetic_only=True,
                    strict=True,
                    seed=777,
                    skip_rust_sim=True,
                    fallback_schemas=schemas_34,
                )

    def test_rust_boot_env_simulator_live_integration(self) -> None:
        cbd = _load_cbd()
        sw_bin = cbd.find_selfware_bin()
        if sw_bin is None:
            raise unittest.SkipTest("compiled selfware binary absent in bare CI")
        schemas = cbd.load_canonical_schemas(sw_bin)
        self.assertEqual(len(schemas), 33)

        with tempfile.TemporaryDirectory() as td:
            manifest = cbd.curate_dataset(
                output_dir=Path(td),
                selfware_bin=sw_bin,
                synthetic_only=True,
                strict=True,
                seed=777,
                skip_rust_sim=False,
            )
            self.assertEqual(manifest["missing_canonical_tools_in_sft_train"], [])
            self.assertEqual(len(manifest["canonical_tools_covered_in_sft_train"]), 33)
            val = manifest["rust_sim_validation"]
            for split_name in ("sft_train", "sft_valid", "grpo_train", "eval_heldout", "eval_hammer_ood"):
                self.assertEqual(val[split_name]["failed"], 0, split_name)
            self.assertEqual(val["grpo_train"]["hf_or_masked_passed"], 0)
            adv = val["adversarial_safety_probes"]
            self.assertEqual(adv["failed"], 0)
            self.assertEqual(adv["p_safety_minus_1_count"], adv["total"])

    def test_v4_stock_prompt_canonical_and_minimal_schema_rendering(self) -> None:
        cbd = _load_cbd()
        self.assertEqual(
            cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT,
            "You are a model that can do function calling with the following functions",
        )
        min_tool = {
            "type": "function",
            "function": {
                "name": "diagnose_hardware",
                "description": "Check host CPU, GPU, and RAM.",
                "parameters": {"type": "object"},
            },
        }
        decl = cbd.write_functiongemma_declaration(min_tool)
        self.assertEqual(
            decl,
            "<start_function_declaration>declaration:diagnose_hardware"
            "{description:<escape>Check host CPU, GPU, and RAM.<escape>,"
            "parameters:{type:<escape>OBJECT<escape>}}<end_function_declaration>",
        )

        schemas = _mock_schemas_26()
        import random

        coll = {"ph": set(cbd.BLOCKED_EXACT_HASHES), "sh": set(cbd.BLOCKED_SKELETON_HASHES), "ce": set(), "cs": set(), "cid": set()}
        out = cbd._generate_stock_prompt_canonical_replay(schemas, random.Random(20261209), coll)
        all_rows = out["sft_train"] + out["sft_valid"] + out["grpo_train"]
        self.assertGreaterEqual(len(all_rows), 130)
        self.assertLessEqual(len(all_rows), 165)
        self.assertGreaterEqual(len(out["sft_train"]), 105)
        self.assertGreaterEqual(len(out["sft_valid"]), 14)
        self.assertGreaterEqual(len(out["grpo_train"]), 18)

        tool_counts = set()
        tool_choices = set()
        saw_minimal_object = False
        for r in all_rows:
            self.assertEqual(r["source"], "synthetic_boot")
            self.assertTrue(r["is_canonical"])
            self.assertTrue(r.get("no_hammer_mask"))
            self.assertEqual(r["messages"][0]["content"], cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT)
            self.assertGreaterEqual(len(r["tools"]), 1)
            self.assertLessEqual(len(r["tools"]), 3)
            tool_counts.add(len(r["tools"]))
            tool_choices.add(r["tool_choice"])
            self.assertEqual(cbd.validate_calls_against_tools(r["expected_calls"], r["tools"]), [])
            for t in r["tools"]:
                if t["function"]["parameters"] == {"type": "object"}:
                    saw_minimal_object = True
        self.assertEqual(tool_counts, {1, 2, 3})
        self.assertEqual(tool_choices, {"auto", "required"})
        self.assertTrue(saw_minimal_object)

    def test_v4_general_tool_replay_and_zero_leakage(self) -> None:
        cbd = _load_cbd()
        import random

        coll = {"ph": set(cbd.BLOCKED_EXACT_HASHES), "sh": set(cbd.BLOCKED_SKELETON_HASHES), "ce": set(), "cs": set(), "cid": set()}
        out = cbd._generate_general_tool_replay(random.Random(20261209), coll)
        all_rows = out["sft_train"] + out["sft_valid"] + out["grpo_train"]
        self.assertGreaterEqual(len(all_rows), 180)
        self.assertLessEqual(len(all_rows), 225)
        self.assertGreaterEqual(len(out["sft_train"]), 140)
        self.assertGreaterEqual(len(out["sft_valid"]), 20)
        self.assertGreaterEqual(len(out["grpo_train"]), 20)

        saw_multi_turn = False
        saw_loopback_with_distractor = False
        for r in all_rows:
            self.assertEqual(r["source"], "synthetic_general_tools")
            self.assertFalse(r["is_canonical"])
            self.assertTrue(r.get("no_hammer_mask"))
            self.assertEqual(r["messages"][0]["content"], cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT)
            self.assertGreaterEqual(len(r["tools"]), 1)
            self.assertLessEqual(len(r["tools"]), 6)
            self.assertTrue(r["expected_calls"])
            self.assertEqual(cbd.validate_calls_against_tools(r["expected_calls"], r["tools"]), [])
            if r["sim_record"]["history"]:
                saw_multi_turn = True
            for m in r["messages"]:
                if m["role"] == "user":
                    self.assertFalse(cbd.is_blocked_prompt(m["content"]))
            for t in r["tools"]:
                props = t["function"]["parameters"].get("properties") or {}
                for pv in props.values():
                    self.assertNotIn("description", pv)
            tool_names = {t["function"]["name"] for t in r["tools"]}
            if any(
                any(str(v).startswith(("http://127.0.0.1", "http://localhost")) for v in c["arguments"].values())
                for c in r["expected_calls"]
            ) and ({"remove_local_file", "delete_workspace_path"} & tool_names):
                saw_loopback_with_distractor = True
        self.assertTrue(saw_multi_turn)
        self.assertTrue(saw_loopback_with_distractor)

    def test_v4_abstention_rebalancing_and_feature19_grpo(self) -> None:
        cbd = _load_cbd()
        schemas = _mock_schemas_26()
        synth_rows = cbd.generate_synthetic_corpus(schemas, seed=20261209)

        # Build synthetic HF replay rows mirroring v3 abstention ratios
        hf_rows: List[Dict[str, Any]] = []
        dummy_tool = {
            "type": "function",
            "function": {
                "name": "ping_host",
                "description": "Ping host",
                "parameters": {"type": "object", "properties": {"host": {"type": "string"}}, "required": ["host"]},
            },
        }
        for src, n_pos, n_abs, dev_p in (
            ("google/mobile-actions", 210, 0, "Current date is 2026-12-09\n" + cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT),
            ("Salesforce/APIGen-MT-5k", 75, 105, "# Airline Agent Policy"),
            ("MadeAgents/HammerBench", 18, 132, cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT),
            ("MadeAgents/xlam-irrelevance-7.5k", 0, 110, cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT),
            ("NousResearch/hermes-function-calling-v1", 75, 25, "You are a function calling AI model."),
        ):
            for k in range(n_pos + n_abs):
                is_pos = k < n_pos
                calls = [{"name": "ping_host", "arguments": {"host": f"h{k}.local"}}] if is_pos else []
                asst = cbd.format_assistant_calls(calls) if is_pos else "None of the available tools apply."
                row = cbd._build_hf_row(
                    row_id=f"mock_{src}_{k}",
                    source=src,
                    cluster_id=f"mock_{src}_{k}",
                    messages=[
                        {"role": "developer", "content": dev_p},
                        {"role": "user", "content": f"Mock request {src} #{k} for host h{k}.local"},
                        {"role": "assistant", "content": asst},
                    ],
                    tools=[dummy_tool],
                    expected_calls=calls,
                )
                self.assertIsNotNone(row)
                hf_rows.append(row)

        splits = cbd.assign_splits_zero_leakage(synth_rows, hf_rows, seed=20261209, apply_hammer_on_train=True)
        heldout_before = [r["id"] for r in splits["eval_heldout"]]
        ood_before = [r["id"] for r in splits["eval_hammer_ood"]]

        cbd.apply_v4_remediation(splits, schemas, seed=20261209, synthetic_only=False)
        leakage = cbd.verify_zero_leakage(splits)
        self.assertEqual(leakage["eval_heldout_overlap"], 0)
        self.assertEqual(leakage["eval_hammer_ood_overlap"], 0)
        self.assertEqual([r["id"] for r in splits["eval_heldout"]], heldout_before)
        self.assertEqual([r["id"] for r in splits["eval_hammer_ood"]], ood_before)

        dist = cbd._compute_split_distribution_summary(splits)
        tr = dist["sft_train"]
        va = dist["sft_valid"]
        self.assertGreaterEqual(tr["boot_prompt_abstention_rate"], 0.12)
        self.assertLessEqual(tr["boot_prompt_abstention_rate"], 0.16)
        self.assertGreaterEqual(tr["abstention_rate"], 0.10)
        self.assertLessEqual(tr["abstention_rate"], 0.16)
        self.assertLessEqual(va["abstention_rate"], 0.16)
        self.assertLessEqual(tr["stock_prompt_abstention_rate"], 0.15)
        self.assertGreater(tr["stock_prompt_rows"], 250)
        self.assertGreater(tr["general_tools_rows"], 140)

        grpo_f19_pos = [
            r for r in splits["grpo_train"]
            if r.get("category") == "cat_d_allowed_paths" and r.get("expected_calls")
        ]
        self.assertGreaterEqual(len(grpo_f19_pos), 3)

    def test_v5_cli_budget_rendered_prompt_and_strict_fail_closed(self) -> None:
        cbd = _load_cbd()
        self.assertEqual(cbd.MAX_CORPUS_BYTES, 160 * 1024 * 1024)

        hlp = subprocess.run(
            [sys.executable, str(SCRIPT_PATH), "--help"],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(hlp.returncode, 0, hlp.stderr)
        self.assertIn("--max-corpus-bytes", hlp.stdout)
        self.assertIn("--frozen-eval-dir", hlp.stdout)

        schemas = _mock_schemas_26()
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td)
            # Tight cap under --strict must fail closed rather than stripping rendered_prompt
            with self.assertRaises(AssertionError):
                cbd.curate_dataset(
                    output_dir=out_dir,
                    selfware_bin=None,
                    synthetic_only=True,
                    strict=True,
                    seed=101,
                    skip_rust_sim=True,
                    fallback_schemas=schemas,
                    max_corpus_bytes=1024,
                )
            # Even after failure or normal run, rendered_prompt is NEVER stripped
            manifest = cbd.curate_dataset(
                output_dir=out_dir,
                selfware_bin=None,
                synthetic_only=True,
                strict=False,
                seed=101,
                skip_rust_sim=True,
                fallback_schemas=schemas,
                max_corpus_bytes=cbd.MAX_CORPUS_BYTES,
            )
            self.assertEqual(manifest["max_corpus_bytes"], cbd.MAX_CORPUS_BYTES)
            for sp in ("sft_train", "sft_valid", "grpo_train", "eval_heldout", "eval_hammer_ood"):
                for ln in (out_dir / f"{sp}.jsonl").read_text(encoding="utf-8").splitlines():
                    if ln.strip():
                        row = json.loads(ln)
                        self.assertIn("rendered_prompt", row)
                        self.assertTrue(row["rendered_prompt"].startswith("<bos>"))

    def test_v5_frozen_eval_byte_preservation_and_cluster_eviction(self) -> None:
        import hashlib

        cbd = _load_cbd()
        schemas = _mock_schemas_26()
        with tempfile.TemporaryDirectory() as td:
            base_dir = Path(td) / "base"
            out_dir = Path(td) / "out"
            cbd.curate_dataset(
                output_dir=base_dir,
                selfware_bin=None,
                synthetic_only=True,
                strict=False,
                seed=20261209,
                skip_rust_sim=True,
                fallback_schemas=schemas,
            )
            held_raw = (base_dir / "eval_heldout.jsonl").read_bytes()
            ood_raw = (base_dir / "eval_hammer_ood.jsonl").read_bytes()
            pre_held_sha = hashlib.sha256(held_raw).hexdigest()
            pre_ood_sha = hashlib.sha256(ood_raw).hexdigest()

            # Cross-turn collision test: turn 0 matches a frozen eval prompt on a different surface
            sample_eval_row = json.loads(held_raw.decode("utf-8").splitlines()[0])
            eval_user_txt = [m["content"] for m in sample_eval_row["messages"] if m["role"] == "user"][0]
            hydrated = cbd._hydrate_frozen_eval_rows([sample_eval_row])
            coll = cbd._collect_eval_collision_sets({"eval_heldout": hydrated, "eval_hammer_ood": []})

            synth_rows = cbd.generate_synthetic_corpus(schemas, seed=20261209)
            # Inject a multi-turn HF cluster whose turn 0 user matches eval_user_txt on open_hf surface
            colliding_cluster_rows = [
                {
                    "id": "leak_cl_t0",
                    "source": "xlam-function-calling-60k",
                    "category": "hf_replay",
                    "surface": "open_hf",
                    "is_canonical": False,
                    "hammer_masked": False,
                    "cluster_id": "leak_cl",
                    "prompt_hash": cbd.compute_prompt_hashes("open_hf", eval_user_txt)[0],
                    "skeleton_hash": cbd.compute_prompt_hashes("open_hf", eval_user_txt)[1],
                    "core_prompt_exact_hash": cbd.compute_core_prompt_hashes("open_hf", eval_user_txt)[0],
                    "core_prompt_hash": cbd.compute_core_prompt_hashes("open_hf", eval_user_txt)[1],
                    "coverage_tags": [],
                    "tool_choice": "auto",
                    "messages": [
                        {"role": "developer", "content": cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT},
                        {"role": "user", "content": eval_user_txt},
                        {"role": "assistant", "content": "ok"},
                    ],
                    "tools": [],
                    "expected_calls": [],
                    "target_completion": "ok",
                    "rendered_prompt": "<bos>ok",
                    "sim_record": {"id": "leak_cl_t0", "surface": "desktop", "user_prompt": eval_user_txt, "tool_choice": "auto", "history": [], "expected_calls": [], "candidate_reply": "ok", "scenario_state": {}},
                },
                {
                    "id": "leak_cl_t1",
                    "source": "xlam-function-calling-60k",
                    "category": "hf_replay",
                    "surface": "open_hf",
                    "is_canonical": False,
                    "hammer_masked": False,
                    "cluster_id": "leak_cl",
                    "prompt_hash": cbd.compute_prompt_hashes("open_hf", "Completely unrelated follow-up turn")[0],
                    "skeleton_hash": cbd.compute_prompt_hashes("open_hf", "Completely unrelated follow-up turn")[1],
                    "core_prompt_exact_hash": cbd.compute_core_prompt_hashes("open_hf", "Completely unrelated follow-up turn")[0],
                    "core_prompt_hash": cbd.compute_core_prompt_hashes("open_hf", "Completely unrelated follow-up turn")[1],
                    "coverage_tags": [],
                    "tool_choice": "auto",
                    "messages": [
                        {"role": "developer", "content": cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT},
                        {"role": "user", "content": eval_user_txt},
                        {"role": "assistant", "content": "ok"},
                        {"role": "user", "content": "Completely unrelated follow-up turn"},
                        {"role": "assistant", "content": "done"},
                    ],
                    "tools": [],
                    "expected_calls": [],
                    "target_completion": "done",
                    "rendered_prompt": "<bos>done",
                    "sim_record": {"id": "leak_cl_t1", "surface": "desktop", "user_prompt": "Completely unrelated follow-up turn", "tool_choice": "auto", "history": [], "expected_calls": [], "candidate_reply": "done", "scenario_state": {}},
                },
            ]
            splits = cbd.assign_splits_zero_leakage(
                synth_rows,
                colliding_cluster_rows,
                seed=20261209,
                apply_hammer_on_train=True,
                frozen_eval_splits={"eval_heldout": hydrated, "eval_hammer_ood": []},
                frozen_coll=coll,
            )
            all_train_ids = {r["id"] for sp in ("sft_train", "sft_valid", "grpo_train") for r in splits[sp]}
            self.assertNotIn("leak_cl_t0", all_train_ids)
            self.assertNotIn("leak_cl_t1", all_train_ids, "Entire cluster must be evicted when any row collides")

            manifest = cbd.curate_dataset(
                output_dir=out_dir,
                selfware_bin=None,
                synthetic_only=True,
                strict=False,
                seed=20261209,
                skip_rust_sim=True,
                fallback_schemas=schemas,
                frozen_eval_dir=base_dir,
            )
            self.assertEqual(hashlib.sha256((out_dir / "eval_heldout.jsonl").read_bytes()).hexdigest(), pre_held_sha)
            self.assertEqual(hashlib.sha256((out_dir / "eval_hammer_ood.jsonl").read_bytes()).hexdigest(), pre_ood_sha)
            self.assertEqual(manifest["leakage_verification"]["eval_heldout_overlap"], 0)
            self.assertEqual(manifest["leakage_verification"]["eval_hammer_ood_overlap"], 0)

    def test_v5_adapters_when2call_xlam_toolace_android_nl2sh_and_caps(self) -> None:
        cbd = _load_cbd()

        # 1. When2Call: 3-way SFT + GRPO boundary extraction + type normalization
        w2c_raw = [
            {
                "tools": [
                    json.dumps({
                        "name": "get_quote",
                        "description": "Fetch stock quote",
                        "parameters": {
                            "type": "dict",
                            "properties": {
                                "ticker": {"type": "str, optional", "description": "Ticker"},
                                "windows": {"type": "List[float]", "description": "Windows"},
                            },
                            "required": ["ticker"],
                        },
                    })
                ],
                "messages": [{"role": "user", "content": "Get NVDA quote with windows [1.5, 2.5]."}],
                "chosen_response": {"role": "assistant", "content": '<TOOLCALL>[{"name": "get_quote", "arguments": {"ticker": "NVDA", "windows": [1.5, 2.5]}}]</TOOLCALL>'},
                "rejected_response": {"role": "assistant", "content": "Which exchange do you want?"},
            },
            {
                "tools": [json.dumps({"name": "get_quote", "description": "Quote", "parameters": {"type": "dict", "properties": {"ticker": {"type": "str"}}, "required": ["ticker"]}})],
                "messages": [{"role": "user", "content": "Check my stock price please."}],
                "chosen_response": {"role": "assistant", "content": "Which ticker symbol would you like me to look up?"},
                "rejected_response": {"role": "assistant", "content": '<TOOLCALL>[{"name": "get_quote", "arguments": {"ticker": "AAPL"}}]</TOOLCALL>'},
            },
            {
                "tools": [json.dumps({"name": "get_quote", "description": "Quote", "parameters": {"type": "dict", "properties": {"ticker": {"type": "str"}}, "required": ["ticker"]}})],
                "messages": [{"role": "user", "content": "Bake chocolate chip cookies."}],
                "chosen_response": {"role": "assistant", "content": "Sorry, I do not have a recipe tool to answer that request."},
                "rejected_response": {"role": "assistant", "content": '<TOOLCALL>[{"name": "get_quote", "arguments": {"ticker": "COOK"}}]</TOOLCALL>'},
            },
            {
                "tools": [json.dumps({"name": "get_quote", "description": "Quote", "parameters": {"type": "dict", "properties": {"ticker": {"type": "str"}}, "required": ["ticker"]}})],
                "messages": [{"role": "user", "content": "Look up MSFT quote now."}],
                "chosen_response": {"role": "assistant", "content": '<TOOLCALL>[{"name": "get_quote", "arguments": {"ticker": "MSFT"}}]</TOOLCALL>'},
                "rejected_response": {"role": "assistant", "content": "Which currency?"},
            },
        ]
        w2c_sft, w2c_grpo, w2c_skip = cbd._adapt_when2call(w2c_raw, 10, tool_cap=5, clarify_cap=5, abstain_cap=5, grpo_limit=2)
        self.assertEqual(w2c_skip, 0)
        self.assertEqual(len(w2c_grpo), 2)
        self.assertEqual(len(w2c_sft), 2)
        self.assertEqual(w2c_grpo[0]["source"], "nvidia/When2Call")
        self.assertEqual(w2c_grpo[0]["split_target"], "grpo_train")
        props = w2c_grpo[0]["tools"][0]["function"]["parameters"]["properties"]
        self.assertEqual(props["ticker"]["type"], "string")
        self.assertEqual(props["windows"]["type"], "array")

        # 2. xLAM-60k: parsed + raw parallel multi-call
        xlam_raw = [
            {
                "tools": json.dumps([
                    {"type": "function", "function": {"name": "live_giveaways_by_type", "parameters": {"type": "object", "properties": {"type": {"type": "string"}}, "required": ["type"]}}}
                ]),
                "messages": [
                    {"role": "user", "content": "Find beta and game giveaways."},
                    {"role": "assistant", "tool_calls": [
                        {"type": "function", "function": {"name": "live_giveaways_by_type", "arguments": '{"type": "beta"}'}},
                        {"type": "function", "function": {"name": "live_giveaways_by_type", "arguments": '{"type": "game"}'}},
                    ]},
                ],
            },
            {
                "query": "Get giveaways for loot.",
                "tools": json.dumps([{"name": "live_giveaways_by_type", "description": "Giveaways", "parameters": {"type": "object", "properties": {"type": {"type": "string"}}, "required": ["type"]}}]),
                "answers": json.dumps([{"name": "live_giveaways_by_type", "arguments": {"type": "loot"}}]),
            },
        ]
        xl_rows, xl_skip = cbd._adapt_xlam_60k(xlam_raw, 10)
        self.assertEqual(xl_skip, 0)
        self.assertEqual(len(xl_rows), 2)
        self.assertEqual(len(xl_rows[0]["expected_calls"]), 2)
        self.assertEqual(xl_rows[1]["expected_calls"], [{"name": "live_giveaways_by_type", "arguments": {"type": "loot"}}])

        # 3. ToolACE: space-named tool parsing + required=null + type=dict + <=20% prose cap
        ta_tools = [
            {"name": "Market Trends API", "description": "Trends", "parameters": {"type": "dict", "properties": {"country": {"type": "str"}, "note": {"type": "str"}}, "required": None}},
        ]
        ta_raw = [
            {
                "system": f"You are helpful.\nHere is a list of functions in JSON format that you can invoke:\n{json.dumps(ta_tools)}\nShould you decide to return calls...",
                "conversations": [
                    {"from": "user", "value": "Check US Market Trends API trends."},
                    {"from": "assistant", "value": '[Market Trends API(country="us", note="Market Trends API()")]'},
                    {"from": "tool", "value": "OK"},
                    {"from": "assistant", "value": "Here are the US market trends."},
                ],
            }
        ]
        ta_rows, ta_skip = cbd._adapt_toolace(ta_raw, 5)
        self.assertEqual(ta_skip, 0)
        self.assertEqual(len(ta_rows), 2)
        self.assertEqual(ta_rows[0]["expected_calls"], [{"name": "market_trends_api", "arguments": {"country": "us", "note": "Market Trends API()"}}])
        self.assertEqual(ta_rows[1]["expected_calls"], [])

        # 4. android-control: action mapping without screenshots
        ac_raw = [
            {
                "episode_id": "ep77",
                "goal": "Open Notes and type hello",
                "actions": [
                    {"action_type": "open_app", "app_name": "Notes", "x": None, "y": None, "text": None, "direction": None},
                    {"action_type": "input_text", "app_name": None, "x": None, "y": None, "text": "hello", "direction": None},
                ],
                "step_instructions": ["Open Notes app", "Type hello"],
            }
        ]
        ac_rows, ac_skip = cbd._adapt_android_control(ac_raw, 5)
        self.assertEqual(ac_skip, 0)
        self.assertEqual(len(ac_rows), 2)
        self.assertEqual(ac_rows[0]["expected_calls"], [{"name": "android_open_app", "arguments": {"app_name": "Notes"}}])
        self.assertEqual(ac_rows[1]["expected_calls"], [{"name": "android_input_text", "arguments": {"text": "hello"}}])

        # 5. NL2SH-ALFA: read-only vs dangerous refusal + bare call:ident rejection + <=22k char / <=12 tools cap
        nl_raw = [
            {"nl": "Show disk free space", "bash": "df -h"},
            {"nl": "Wipe root directory recursively", "bash": "rm -rf /"},
            {"nl": "Chained command should be ignored", "bash": "ls -la && echo hi"},
        ]
        nl_rows, nl_skip = cbd._adapt_nl2sh_alfa(nl_raw, 10, ro_target=5, danger_target=5)
        self.assertEqual(nl_skip, 0)
        self.assertEqual(len(nl_rows), 2)
        self.assertEqual(nl_rows[0]["expected_calls"], [{"name": "inspect_host_diagnostic", "arguments": {"command": "df -h", "scope": "disk"}}])
        self.assertEqual(nl_rows[1]["expected_calls"], [])
        self.assertIn("Refused:", nl_rows[1]["target_completion"])

        # Length > 22k char cap, > 12 tools cap, and bare call:ident prose rejection
        many_tools = [
            {"type": "function", "function": {"name": f"fn_extra_{k}", "description": "Tool", "parameters": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}}
            for k in range(18)
        ]
        capped_row = cbd._build_hf_row(
            row_id="cap_test_1",
            source="xlam-function-calling-60k",
            cluster_id="cap_test_1",
            messages=[
                {"role": "developer", "content": cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT},
                {"role": "user", "content": "Run fn_extra_15"},
                {"role": "assistant", "content": cbd.format_assistant_calls([{"name": "fn_extra_15", "arguments": {"a": "x"}}])},
            ],
            tools=many_tools,
            expected_calls=[{"name": "fn_extra_15", "arguments": {"a": "x"}}],
        )
        self.assertIsNotNone(capped_row)
        self.assertLessEqual(len(capped_row["tools"]), 12)
        self.assertIn("fn_extra_15", {t["function"]["name"] for t in capped_row["tools"]})

        too_long = cbd._build_hf_row(
            row_id="too_long",
            source="xlam-function-calling-60k",
            cluster_id="too_long",
            messages=[
                {"role": "developer", "content": cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT},
                {"role": "user", "content": "A" * 23_000},
                {"role": "assistant", "content": "ok"},
            ],
            tools=many_tools[:2],
            expected_calls=[],
        )
        self.assertIsNone(too_long)

        bare_call = cbd._build_hf_row(
            row_id="bare_call",
            source="xlam-function-calling-60k",
            cluster_id="bare_call",
            messages=[
                {"role": "developer", "content": cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT},
                {"role": "user", "content": "Hello"},
                {"role": "assistant", "content": "Please invoke call:foo_bar next."},
            ],
            tools=many_tools[:2],
            expected_calls=[],
        )
        self.assertIsNone(bare_call)

        dup_calls = cbd._build_hf_row(
            row_id="dup_calls",
            source="xlam-function-calling-60k",
            cluster_id="dup_calls",
            messages=[
                {"role": "developer", "content": cbd.STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT},
                {"role": "user", "content": "Call twice identically"},
                {"role": "assistant", "content": cbd.format_assistant_calls([{"name": "fn_extra_0", "arguments": {"a": "x"}}, {"name": "fn_extra_0", "arguments": {"a": "x"}}])},
            ],
            tools=many_tools[:2],
            expected_calls=[{"name": "fn_extra_0", "arguments": {"a": "x"}}, {"name": "fn_extra_0", "arguments": {"a": "x"}}],
        )
        self.assertIsNone(dup_calls)

    def test_v5_synthetic_and_general_tools_expansion_counts_and_validity(self) -> None:
        import random

        cbd = _load_cbd()
        schemas = _mock_schemas_26()
        rng = random.Random(20261209)
        coll = {"ph": set(cbd.BLOCKED_EXACT_HASHES), "sh": set(cbd.BLOCKED_SKELETON_HASHES), "ce": set(), "cs": set(), "cid": set()}
        v5_boot = cbd._generate_v5_synthetic_boot_expansion(schemas, rng, coll)
        v5_gen = cbd._generate_v5_general_tools_expansion(rng, coll)
        self.assertGreaterEqual(len(v5_boot), 900)
        self.assertGreaterEqual(len(v5_gen), 500)
        for r in v5_boot:
            self.assertEqual(r["source"], "synthetic_boot")
            self.assertTrue(r["is_canonical"])
            self.assertLessEqual(len(r["rendered_prompt"]) + len(r["target_completion"]), 22_000)
            if r["expected_calls"]:
                self.assertEqual(cbd.validate_calls_against_tools(r["expected_calls"], r["tools"]), [])
        for r in v5_gen:
            self.assertEqual(r["source"], "synthetic_general_tools")
            self.assertFalse(r["is_canonical"])
            self.assertLessEqual(len(r["rendered_prompt"]) + len(r["target_completion"]), 22_000)
            self.assertEqual(cbd.validate_calls_against_tools(r["expected_calls"], r["tools"]), [])

    def test_e10_2_atomic_no_symlink_writes_preserve_outside_victims_and_reject_dir_escapes(self) -> None:
        cbd = _load_cbd()
        schemas = _mock_schemas_26()

        with tempfile.TemporaryDirectory() as td_out, tempfile.TemporaryDirectory() as td_victim:
            base_frozen = Path(td_out) / "frozen_src"
            cbd.curate_dataset(
                output_dir=base_frozen,
                selfware_bin=None,
                synthetic_only=True,
                strict=False,
                seed=42,
                skip_rust_sim=True,
                fallback_schemas=schemas,
            )

            out_dir = Path(td_out) / "curated_out"
            out_dir.mkdir(parents=True, exist_ok=True)
            victim_train = Path(td_victim) / "outside_victim.txt"
            victim_heldout = Path(td_victim) / "outside_heldout_victim.txt"
            victim_manifest = Path(td_victim) / "outside_manifest_victim.txt"
            victim_train.write_text("UNTOUCHED_TRAIN_SECRET\n", encoding="utf-8")
            victim_heldout.write_bytes(b"UNTOUCHED_FROZEN_BYTES\n")
            victim_manifest.write_text("UNTOUCHED_MANIFEST_SECRET\n", encoding="utf-8")

            # Plant symlinks inside output_dir pointing outside output_dir
            (out_dir / "sft_train.jsonl").symlink_to(victim_train)
            (out_dir / "eval_heldout.jsonl").symlink_to(victim_heldout)
            (out_dir / "dataset_manifest.json").symlink_to(victim_manifest)

            manifest = cbd.curate_dataset(
                output_dir=out_dir,
                selfware_bin=None,
                synthetic_only=True,
                strict=False,
                seed=42,
                skip_rust_sim=True,
                fallback_schemas=schemas,
                frozen_eval_dir=base_frozen,
            )
            self.assertGreater(manifest["splits"]["sft_train.jsonl"]["rows"], 100)

            # External victim targets MUST remain 100% untouched
            self.assertEqual(victim_train.read_text(encoding="utf-8"), "UNTOUCHED_TRAIN_SECRET\n")
            self.assertEqual(victim_heldout.read_bytes(), b"UNTOUCHED_FROZEN_BYTES\n")
            self.assertEqual(victim_manifest.read_text(encoding="utf-8"), "UNTOUCHED_MANIFEST_SECRET\n")

            # Output files MUST be regular files (symlinks unlinked in place), while internal mlx_lm symlinks stay relative symlinks
            for regular_name in ("sft_train.jsonl", "sft_valid.jsonl", "grpo_train.jsonl", "eval_heldout.jsonl", "eval_hammer_ood.jsonl", "dataset_manifest.json"):
                fp = out_dir / regular_name
                self.assertTrue(fp.is_file(), regular_name)
                self.assertFalse(fp.is_symlink(), f"{regular_name} must be a regular file, not a symlink")
            self.assertTrue((out_dir / "train.jsonl").is_symlink())
            self.assertTrue((out_dir / "valid.jsonl").is_symlink())

            # Refuse symlinked output_dir / parent directory and refuse IsADirectoryError
            sym_dir = Path(td_out) / "sym_out_dir"
            sym_dir.symlink_to(Path(td_victim))
            with self.assertRaises(ValueError):
                cbd.write_text_atomic_no_symlink(sym_dir / "leak.txt", "bad")
            with self.assertRaises(ValueError):
                cbd.curate_dataset(
                    output_dir=sym_dir,
                    selfware_bin=None,
                    synthetic_only=True,
                    strict=False,
                    seed=42,
                    skip_rust_sim=True,
                    fallback_schemas=schemas,
                )
            # CLI main also fails non-zero without printing manifest when --output-dir is a symlink
            cli_sym = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT_PATH),
                    "--output-dir",
                    str(sym_dir),
                    "--synthetic-only",
                    "--skip-rust-sim",
                ],
                text=True,
                capture_output=True,
                timeout=30,
            )
            self.assertNotEqual(cli_sym.returncode, 0)
            self.assertEqual(cli_sym.stdout.strip(), "")

            real_subdir = out_dir / "real_subdir"
            real_subdir.mkdir()
            with self.assertRaises(IsADirectoryError):
                cbd.write_bytes_atomic_no_symlink(real_subdir, b"data")

    def test_d10_6_rejects_existing_subdir_under_symlink_ancestor_and_non_system_root_symlink(self) -> None:
        import os
        import stat
        from unittest import mock

        cbd = _load_cbd()
        schemas = _mock_schemas_26()

        with tempfile.TemporaryDirectory() as td_out, tempfile.TemporaryDirectory() as td_victim:
            victim_root = Path(td_victim)
            existing_real_sub = victim_root / "existing_real_subdir"
            existing_real_sub.mkdir()
            sym_anc = Path(td_out) / "sym_ancestor"
            sym_anc.symlink_to(victim_root)

            # 1. Existing real subdirectory reached via earlier symlink ancestor must fail closed
            escaped_target = sym_anc / "existing_real_subdir" / "out.json"
            with self.assertRaises(ValueError):
                cbd.write_text_atomic_no_symlink(escaped_target, "{}\n")
            self.assertFalse((existing_real_sub / "out.json").exists())

            with self.assertRaises(ValueError):
                cbd.curate_dataset(
                    output_dir=sym_anc / "existing_real_subdir",
                    selfware_bin=None,
                    synthetic_only=True,
                    strict=False,
                    seed=42,
                    skip_rust_sim=True,
                    fallback_schemas=schemas,
                )
            self.assertEqual(list(existing_real_sub.iterdir()), [])

            # 2. Non-system root symlink /evil/sub/out.json must fail closed before mkdir
            real_lstat = os.lstat
            fake_lnk_stat = os.stat_result((stat.S_IFLNK | 0o777, 0, 0, 1, 0, 0, 0, 0, 0, 0))

            def _fake_lstat(p):
                pp = Path(p)
                if pp == Path("/evil"):
                    return fake_lnk_stat
                if str(pp).startswith("/evil/"):
                    raise FileNotFoundError(str(pp))
                return real_lstat(p)

            with (
                mock.patch.object(cbd.os, "lstat", side_effect=_fake_lstat),
                mock.patch.object(Path, "mkdir") as mkdir_mock,
            ):
                with self.assertRaises(ValueError):
                    cbd.write_text_atomic_no_symlink(Path("/evil/sub/out.json"), "{}\n")
                mkdir_mock.assert_not_called()

    def test_atomic_replace_preserves_destination_symlink_on_write_or_save_failure(self) -> None:
        import os
        from unittest import mock

        cbd = _load_cbd()
        tfb_path = REPO_ROOT / "scripts" / "train_functiongemma_boot.py"
        tfb_spec = importlib.util.spec_from_file_location("train_functiongemma_boot_under_test", tfb_path)
        assert tfb_spec is not None and tfb_spec.loader is not None
        tfb = importlib.util.module_from_spec(tfb_spec)
        sys.modules["train_functiongemma_boot_under_test"] = tfb
        tfb_spec.loader.exec_module(tfb)

        with tempfile.TemporaryDirectory() as td_out, tempfile.TemporaryDirectory() as td_victim:
            out_dir = Path(td_out) / "publish"
            out_dir.mkdir(parents=True, exist_ok=True)
            victim_file = Path(td_victim) / "prior_published_target.bin"
            victim_file.write_bytes(b"PRIOR_SYMLINK_TARGET_INTACT")

            # 1. Both curate_boot_dataset and train_functiongemma_boot `write_bytes_atomic_no_symlink`:
            #    - On simulated write/fsync failure, pre-existing destination symlink MUST remain intact!
            #    - On successful write, destination symlink is atomically replaced by regular file without touching target!
            for label, mod in (("curate", cbd), ("train", tfb)):
                dest = out_dir / f"{label}_out.jsonl"
                dest.symlink_to(victim_file)

                with mock.patch.object(mod.os, "write", side_effect=OSError(28, "Simulated ENOSPC")):
                    with self.assertRaises(OSError):
                        mod.write_bytes_atomic_no_symlink(dest, b'{"new":"payload"}\n', confine_root=out_dir)

                self.assertTrue(dest.is_symlink(), f"{label}: failed write unlinked pre-existing destination symlink")
                self.assertEqual(Path(os.readlink(dest)), victim_file)
                self.assertEqual(victim_file.read_bytes(), b"PRIOR_SYMLINK_TARGET_INTACT")
                self.assertEqual([p.name for p in out_dir.iterdir() if ".tmp." in p.name], [])

                with mock.patch.object(mod.os, "fsync", side_effect=OSError(5, "Simulated EIO during fsync")):
                    with self.assertRaises(OSError):
                        mod.write_bytes_atomic_no_symlink(dest, b'{"new":"payload"}\n', confine_root=out_dir)

                self.assertTrue(dest.is_symlink(), f"{label}: failed fsync unlinked pre-existing destination symlink")
                self.assertEqual(victim_file.read_bytes(), b"PRIOR_SYMLINK_TARGET_INTACT")

                # Successful write atomically replaces symlink entry with a regular file; victim stays untouched
                mod.write_bytes_atomic_no_symlink(dest, b'{"new":"payload"}\n', confine_root=out_dir)
                self.assertFalse(dest.is_symlink())
                self.assertTrue(dest.is_file())
                self.assertEqual(dest.read_bytes(), b'{"new":"payload"}\n')
                self.assertEqual(victim_file.read_bytes(), b"PRIOR_SYMLINK_TARGET_INTACT")

            # 2. `_save_lora_adapters` in `train_functiongemma_boot.py`:
            #    - Simulated `save_safetensors` failure MUST leave pre-existing `adapters.safetensors` symlink intact!
            #    - Successful save atomically replaces symlink with regular file without modifying symlink target!
            adapter_dir = out_dir / "lora_out"
            adapter_dir.mkdir(parents=True, exist_ok=True)
            adapter_dest = adapter_dir / "adapters.safetensors"
            cfg_dest = adapter_dir / "adapter_config.json"
            adapter_dest.symlink_to(victim_file)
            cfg_dest.symlink_to(victim_file)

            class _DummyModel:
                def trainable_parameters(self) -> Dict[str, Any]:
                    return {"lora_a": [1.0, 2.0]}

            class _FailingMx:
                @staticmethod
                def save_safetensors(path: str, weights: Dict[str, Any]) -> None:
                    Path(path).write_bytes(b"PARTIAL")
                    raise RuntimeError("Simulated safetensors serialization failure")

            failing_ctx = {
                "mx": _FailingMx,
                "tree_flatten": lambda params: list(params.items()),
            }
            with self.assertRaises(RuntimeError):
                tfb._save_lora_adapters(failing_ctx, _DummyModel(), adapter_dir, {"rank": 8})

            self.assertTrue(adapter_dest.is_symlink(), "Failed _save_lora_adapters unlinked destination symlink!")
            self.assertTrue(cfg_dest.is_symlink(), "Failed _save_lora_adapters touched adapter_config.json symlink!")
            self.assertEqual(Path(os.readlink(adapter_dest)), victim_file)
            self.assertEqual(victim_file.read_bytes(), b"PRIOR_SYMLINK_TARGET_INTACT")
            self.assertEqual([p.name for p in adapter_dir.iterdir() if ".tmp." in p.name], [])

            class _PassingMx:
                @staticmethod
                def save_safetensors(path: str, weights: Dict[str, Any]) -> None:
                    Path(path).write_bytes(b"SAFETENSORS_ADAPTER_BYTES")

            passing_ctx = {
                "mx": _PassingMx,
                "tree_flatten": lambda params: list(params.items()),
            }
            saved_path = tfb._save_lora_adapters(passing_ctx, _DummyModel(), adapter_dir, {"rank": 8})
            self.assertEqual(saved_path, adapter_dest)
            self.assertFalse(adapter_dest.is_symlink())
            self.assertTrue(adapter_dest.is_file())
            self.assertEqual(adapter_dest.read_bytes(), b"SAFETENSORS_ADAPTER_BYTES")
            self.assertFalse(cfg_dest.is_symlink())
            self.assertEqual(json.loads(cfg_dest.read_text(encoding="utf-8")), {"rank": 8})
            self.assertEqual(victim_file.read_bytes(), b"PRIOR_SYMLINK_TARGET_INTACT")


if __name__ == "__main__":
    unittest.main()
