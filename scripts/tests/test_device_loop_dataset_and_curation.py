#!/usr/bin/env python3
"""Unit & integration tests for v7 dataset generation & unified 9-gate curation (Python 3.9+ stdlib-only)."""
from __future__ import annotations

import gzip
import hashlib
import json
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any, Dict, List

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_device_loop_training_dataset as v7b  # noqa: E402
import curate_unified_v7_dataset as curator  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402


def _write_jsonl(path: Path, rows: List[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")


def _write_jsonl_gz(path: Path, rows: List[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with gzip.open(path, "wt", encoding="utf-8") as fh:
        for r in rows:
            fh.write(json.dumps(r, ensure_ascii=False) + "\n")


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _mlx_prompt(user_text: str, header: str = "[dev=dg3_ios_flagship_sme2]") -> str:
    prefix = f"{header} " if header else ""
    return f"<bos><start_of_turn>user\n{prefix}{user_text}<end_of_turn>\n<start_of_turn>model\n"


def _parse_production_coding_device_allowed_tools() -> frozenset[str]:
    guardrail_rs = (REPO_ROOT / "src" / "safety" / "functiongemma_guardrail.rs").read_text(encoding="utf-8")
    m = re.search(
        r"pub\s+const\s+FUNCTIONGEMMA_CODING_DEVICE_ALLOWED_TOOLS\s*:\s*&\[\s*&str\s*\]\s*=\s*&\[(.*?)\];",
        guardrail_rs,
        re.DOTALL,
    )
    if not m:
        raise AssertionError("Could not locate FUNCTIONGEMMA_CODING_DEVICE_ALLOWED_TOOLS in functiongemma_guardrail.rs")
    return frozenset(re.findall(r'"([^"]+)"', m.group(1)))


def _extract_balanced_braces(text: str, start_brace: int) -> str:
    depth = 0
    in_str = False
    esc = False
    for i in range(start_brace, len(text)):
        ch = text[i]
        if in_str:
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
        else:
            if ch == '"':
                in_str = True
            elif ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    return text[start_brace : i + 1]
    raise AssertionError(f"Unbalanced braces starting at {start_brace}")


def _strip_rust_line_comments_outside_strings(src: str) -> str:
    out: List[str] = []
    i = 0
    n = len(src)
    in_str = False
    esc = False
    while i < n:
        ch = src[i]
        if in_str:
            out.append(ch)
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
            i += 1
        else:
            if ch == '"':
                in_str = True
                out.append(ch)
                i += 1
            elif src[i : i + 2] == "//":
                while i < n and src[i] != "\n":
                    i += 1
            else:
                out.append(ch)
                i += 1
    return "".join(out)


def _extract_authoritative_rust_tool_schemas(target_tools: frozenset[str]) -> Dict[str, Dict[str, Any]]:
    """Parse live `Tool::schema()` JSON literals directly from `src/tools/**/*.rs`."""
    schemas: Dict[str, Dict[str, Any]] = {}
    global_int_consts: Dict[str, str] = {}
    for const_rs in sorted((REPO_ROOT / "src" / "testing").rglob("*.rs")) + sorted((REPO_ROOT / "src" / "tools").rglob("*.rs")):
        for cm in re.finditer(
            r"(?:pub(?:\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:usize|u64|u32|u16|u8|i64|i32)\s*=\s*([0-9_]+)\s*;",
            const_rs.read_text(encoding="utf-8"),
        ):
            global_int_consts.setdefault(cm.group(1), cm.group(2).replace("_", ""))

    for rs_path in sorted((REPO_ROOT / "src" / "tools").rglob("*.rs")):
        txt = rs_path.read_text(encoding="utf-8")
        # Resolve simple Rust integer constants referenced inside `json!({ ... })` schemas
        # (e.g. `const MAX_MASKED_REGIONS: usize = 64;`).
        int_consts: Dict[str, str] = dict(global_int_consts)
        for cm in re.finditer(
            r"(?:pub(?:\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:usize|u64|u32|u16|u8|i64|i32)\s*=\s*([0-9_]+)\s*;",
            txt,
        ):
            int_consts[cm.group(1)] = cm.group(2).replace("_", "")

        def _subst_int_consts(raw_s: str) -> str:
            for cname, cval in int_consts.items():
                raw_s = re.sub(rf"(?<=:\s){re.escape(cname)}\b", cval, raw_s)
            return raw_s

        for m in re.finditer(r'fn\s+name\s*\(\s*&self\s*\)\s*->\s*&str\s*\{\s*"([a-z0-9_]+)"\s*\}', txt):
            tname = m.group(1)
            if tname not in target_tools:
                continue
            tail = txt[m.end() : m.end() + 4000]
            sm = re.search(r"fn\s+schema\s*\(\s*&self\s*\)\s*->\s*(?:serde_json::)?Value\s*\{", tail)
            if not sm:
                continue
            body_start = m.end() + sm.end() - 1
            fn_body = _extract_balanced_braces(txt, body_start)
            jm = re.search(r"(?:serde_json::)?json!\s*\(\s*\{", fn_body)
            if jm:
                j_brace = body_start + jm.end() - 1
                raw_json = _strip_rust_line_comments_outside_strings(_extract_balanced_braces(txt, j_brace))
                raw_json = _subst_int_consts(re.sub(r",(\s*[}\]])", r"\1", raw_json))
                schemas[tname] = json.loads(raw_json)
            elif "file_schema()" in fn_body:
                fm = re.search(r"fn\s+file_schema\s*\(\s*\)\s*->\s*Value\s*\{", txt)
                if not fm:
                    raise AssertionError(f"Could not find file_schema() in {rs_path}")
                f_body_start = fm.end() - 1
                f_body = _extract_balanced_braces(txt, f_body_start)
                jm2 = re.search(r"(?:serde_json::)?json!\s*\(\s*\{", f_body)
                if not jm2:
                    raise AssertionError(f"Could not find json! in file_schema() of {rs_path}")
                j_brace = f_body_start + jm2.end() - 1
                raw_json = _strip_rust_line_comments_outside_strings(_extract_balanced_braces(txt, j_brace))
                raw_json = _subst_int_consts(re.sub(r",(\s*[}\]])", r"\1", raw_json))
                schemas[tname] = json.loads(raw_json)
    return schemas


def _validate_against_rust_json_schema(val: Any, schema: Dict[str, Any], path: str) -> List[str]:
    """Strict JSON-Schema validator enforcing `additionalProperties: false` across all objects."""
    errs: List[str] = []
    if "anyOf" in schema:
        if not any(not _validate_against_rust_json_schema(val, sub, path) for sub in schema["anyOf"]):
            errs.append(f"anyOf_mismatch:{path}")
        return errs

    raw_type = schema.get("type")
    if raw_type is not None:
        allowed_types = [raw_type] if isinstance(raw_type, str) else list(raw_type)
        type_ok = False
        for t in allowed_types:
            if t == "string" and isinstance(val, str):
                type_ok = True
            elif t == "boolean" and isinstance(val, bool):
                type_ok = True
            elif t == "integer" and isinstance(val, int) and not isinstance(val, bool):
                type_ok = True
            elif t == "number" and isinstance(val, (int, float)) and not isinstance(val, bool):
                type_ok = True
            elif t == "array" and isinstance(val, list):
                type_ok = True
            elif t == "object" and isinstance(val, dict):
                type_ok = True
        if not type_ok:
            errs.append(f"type_mismatch:{path}:expected={allowed_types}:got={type(val).__name__}")
            return errs

    if "enum" in schema and val not in schema["enum"]:
        errs.append(f"enum_mismatch:{path}:{val!r} not in {schema['enum']}")

    if isinstance(val, (int, float)) and not isinstance(val, bool):
        if "minimum" in schema and val < schema["minimum"]:
            errs.append(f"minimum_violation:{path}:{val}<{schema['minimum']}")
        if "maximum" in schema and val > schema["maximum"]:
            errs.append(f"maximum_violation:{path}:{val}>{schema['maximum']}")

    if isinstance(val, list):
        if "minItems" in schema and len(val) < schema["minItems"]:
            errs.append(f"minItems_violation:{path}:{len(val)}<{schema['minItems']}")
        if "maxItems" in schema and len(val) > schema["maxItems"]:
            errs.append(f"maxItems_violation:{path}:{len(val)}>{schema['maxItems']}")
        if isinstance(schema.get("items"), dict):
            for idx, item in enumerate(val):
                errs.extend(_validate_against_rust_json_schema(item, schema["items"], f"{path}[{idx}]"))

    if isinstance(val, dict) and isinstance(schema.get("properties"), dict):
        props = schema["properties"]
        for req_k in schema.get("required", []):
            if req_k not in val:
                errs.append(f"missing_required:{path}.{req_k}")
        # Strictly forbid undeclared argument keys on all 21 tools even when Rust schema omits additionalProperties
        for k in sorted(val.keys()):
            if k not in props:
                errs.append(f"unknown_property:{path}.{k}")
        for k, v in sorted(val.items()):
            if k in props:
                errs.extend(_validate_against_rust_json_schema(v, props[k], f"{path}.{k}"))

    return errs


class TestBuildDeviceLoopDataset(unittest.TestCase):
    def test_generates_all_6_tracks_valid_ast_bounds_and_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "v7_out"
            manifest = v7b.build_device_loop_dataset(
                out_dir,
                repo_root=REPO_ROOT,
                include_formal_tables=True,
                scale=1,
                seed=20261219,
            )
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl", "lora_recipe.json", "dataset_manifest.json"):
                self.assertTrue((out_dir / fname).is_file(), f"Missing {fname}")

            for fname, expected_digest in manifest["sha256"].items():
                self.assertEqual(_sha256(out_dir / fname), expected_digest, f"SHA mismatch for {fname}")

            train_rows = [json.loads(ln) for ln in (out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            valid_rows = [json.loads(ln) for ln in (out_dir / "valid_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_rows = [json.loads(ln) for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]

            self.assertGreater(len(train_rows), 50)
            self.assertGreater(len(valid_rows), 5)
            self.assertGreater(len(dpo_rows), 20)

            all_sft = train_rows + valid_rows
            tracks = {r["track"] for r in all_sft}
            self.assertEqual(
                tracks,
                {
                    "track1_coding_repomap",
                    "track2_device_loop",
                    "track3_visual_honesty",
                    "track4_failure_repair",
                    "track5_mesh_boundary",
                },
            )
            self.assertTrue(any(r["track"] == "track6_formal_cegar_dpo" for r in dpo_rows))

            # Failure taxonomy, planes, refusals, compact_4k
            failures = {r["failure_kind"] for r in all_sft if r.get("failure_kind")}
            self.assertEqual(failures, {"CompileError", "RuntimeCrash", "DomMismatch", "VisualDrift", "Timeout"})
            planes = {r["verification_plane"] for r in all_sft}
            self.assertEqual(planes, {"local_fixture_dry_run", "local_container_playwright", "browserstack_cloud"})
            refusals = {r["refusal_code"] for r in all_sft if r.get("refusal_code")}
            self.assertTrue({"vision_injection", "airlock_egress_blocked", "denied_path_secret", "layout_lock"}.issubset(refusals))
            self.assertTrue(any("compact_4k" in r["completion"] for r in all_sft))

            # Strict AST, 1..=3 chain, token ceilings, zero train/valid prompt overlap
            train_norms = {gk.normalize_text(r["user_text"]) for r in train_rows}
            valid_norms = {gk.normalize_text(r["user_text"]) for r in valid_rows}
            self.assertEqual(train_norms & valid_norms, set())

            for r in all_sft:
                comp_clean = r["completion"].replace("<end_of_turn>", "").strip()
                kind, calls, _, errs = gk.parse_functiongemma_completion(comp_clean)
                self.assertEqual(errs, [], f"AST error in {r['id']}: {errs}")
                if kind == "call":
                    self.assertTrue(1 <= len(calls) <= 3)
                    for t, _ in calls:
                        self.assertIn(t, v7b.V7_ALL_TOOLS_SET)
                self.assertLessEqual(r["estimated_completion_tokens"], 256)
                self.assertLessEqual(r["estimated_prompt_tokens"] + r["estimated_completion_tokens"], 4096)

            # LoRA recipe check
            recipe = json.loads((out_dir / "lora_recipe.json").read_text(encoding="utf-8"))
            self.assertEqual(recipe["max_seq_length"], 4096)
            self.assertEqual(recipe["max_completion_tokens"], 256)
            self.assertIn("q_proj", recipe["lora_hyperparams"]["target_modules"])

    def test_v7_tools_strictly_subset_of_production_guardrail_allowlist(self) -> None:
        allowed_production_tools = _parse_production_coding_device_allowed_tools()
        self.assertGreaterEqual(len(allowed_production_tools), 21)
        self.assertLessEqual(v7b.V7_ALL_TOOLS_SET, allowed_production_tools)
        for forbidden in ("pair_lan_node", "delegate_coder", "rollback_micro_app", "file_write"):
            self.assertNotIn(forbidden, v7b.V7_ALL_TOOLS_SET)

        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "v7_prod_check"
            v7b.build_device_loop_dataset(
                out_dir,
                repo_root=REPO_ROOT,
                include_formal_tables=True,
                scale=1,
                seed=20261219,
            )
            for fn in ("train_mlx.jsonl", "valid_mlx.jsonl"):
                for ln in (out_dir / fn).read_text(encoding="utf-8").splitlines():
                    if not ln.strip():
                        continue
                    row = json.loads(ln)
                    for tool in row["tools_used"]:
                        self.assertIn(tool, allowed_production_tools, f"Unregistered tool {tool!r} in {fn}")
            for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines():
                if not ln.strip():
                    continue
                pair = json.loads(ln)
                chosen_clean = pair["chosen"].replace("<end_of_turn>", "").strip()
                kind, calls, _, errs = gk.parse_functiongemma_completion(chosen_clean)
                self.assertEqual(errs, [])
                if kind == "call":
                    for tool, _ in calls:
                        self.assertIn(tool, allowed_production_tools, f"Unregistered DPO chosen tool {tool!r}")

        for unregistered in ("pair_lan_node", "delegate_coder", "rollback_micro_app"):
            ok, _, _, _, errs = curator._parse_completion_per_track(
                f"<start_function_call>call:{unregistered}{{}}<end_function_call>",
                "v7_coding_device",
                {},
                {},
            )
            self.assertFalse(ok, f"v7_coding_device must reject {unregistered}")
            self.assertIn(f"disallowed_tool:v7_coding_device:{unregistered}", errs)

    def test_all_21_rust_tool_schemas_match_and_validate_every_sft_and_dpo_chosen_call(self) -> None:
        allowed_tools = _parse_production_coding_device_allowed_tools()
        self.assertEqual(len(allowed_tools), 21)
        self.assertEqual(v7b.V7_ALL_TOOLS_SET, allowed_tools)

        rust_schemas = _extract_authoritative_rust_tool_schemas(allowed_tools)
        self.assertEqual(set(rust_schemas.keys()), allowed_tools)

        # Verify authoritative negative property invariants from src/tools/device_loop.rs
        self.assertNotIn("sanitize_ocr", rust_schemas["device_dom_inspect"]["properties"])
        self.assertNotIn("milestone", rust_schemas["device_screen_capture"]["properties"])
        self.assertNotIn("mask_status_bar", rust_schemas["device_visual_diff"]["properties"])
        self.assertNotIn("scrub_secrets", rust_schemas["device_logs"]["properties"])

        # Cross-check v7b.V7_TOOL_SCHEMAS against live Rust Tool::schema() definitions
        for tool_name, r_schema in rust_schemas.items():
            py_schema = v7b.V7_TOOL_SCHEMAS[tool_name]
            self.assertEqual(
                set(py_schema["properties"].keys()),
                set(r_schema["properties"].keys()),
                f"Property key drift between V7_TOOL_SCHEMAS and Rust Tool::schema() for {tool_name}",
            )
            self.assertEqual(
                set(py_schema["required"]),
                set(r_schema.get("required", [])),
                f"Required field drift between V7_TOOL_SCHEMAS and Rust Tool::schema() for {tool_name}",
            )
            self.assertIs(py_schema["additionalProperties"], False)

        # Generate full scale=3 dataset and validate EVERY SFT + DPO-chosen tool call against live Rust schemas
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "v7_schema_audit"
            manifest = v7b.build_device_loop_dataset(
                out_dir,
                repo_root=REPO_ROOT,
                include_formal_tables=True,
                scale=3,
                seed=v7b.DEFAULT_SEED,
            )
            self.assertEqual(set(manifest["tool_distribution"].keys()), allowed_tools)

            checked_calls = 0
            for fn in ("train_mlx.jsonl", "valid_mlx.jsonl"):
                for line_no, ln in enumerate((out_dir / fn).read_text(encoding="utf-8").splitlines(), 1):
                    if not ln.strip():
                        continue
                    row = json.loads(ln)
                    comp = row["completion"].replace("<end_of_turn>", "").strip()
                    kind, calls, _, errs = gk.parse_functiongemma_completion(comp)
                    self.assertEqual(errs, [], f"AST parse error in {fn}:{line_no}")
                    if kind == "call":
                        for tool_name, args in calls:
                            checked_calls += 1
                            rust_errs = _validate_against_rust_json_schema(args, rust_schemas[tool_name], tool_name)
                            self.assertEqual(rust_errs, [], f"Rust schema mismatch in {fn}:{line_no} ({row['id']}): {rust_errs}")
                            py_errs = v7b.validate_v7_tool_call_schema(tool_name, args)
                            self.assertEqual(py_errs, [], f"V7 schema validator mismatch in {fn}:{line_no}: {py_errs}")
                            if tool_name in ("device_screen_capture", "device_dom_inspect"):
                                self.assertNotIn(
                                    "dom_passed",
                                    args,
                                    f"Emitted {tool_name} in {fn}:{line_no} ({row['id']}) must NOT hardcode dom_passed constant",
                                )
                                if tool_name == "device_screen_capture" or str(args.get("screenshot_path") or "").strip():
                                    self.assertFalse(
                                        args.get("elements"),
                                        f"Emitted {tool_name} in {fn}:{line_no} ({row['id']}) must NOT fabricate canned inline elements",
                                    )
                            if "VLM judge timed out" in row.get("user_text", ""):
                                self.assertNotIn("dom_passed", args)
                            if tool_name in ("browserstack_run", "device_deploy"):
                                self.assertIs(
                                    args.get("browserstack_opt_in"),
                                    False,
                                    f"Routine SFT {tool_name} in {row['id']} must default browserstack_opt_in=False (W3/Z4 policy)",
                                )

            for line_no, ln in enumerate((out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines(), 1):
                if not ln.strip():
                    continue
                pair = json.loads(ln)
                chosen = pair["chosen"].replace("<end_of_turn>", "").strip()
                kind, calls, _, errs = gk.parse_functiongemma_completion(chosen)
                self.assertEqual(errs, [], f"DPO chosen AST error at line {line_no}")
                if kind == "call":
                    for tool_name, args in calls:
                        checked_calls += 1
                        rust_errs = _validate_against_rust_json_schema(args, rust_schemas[tool_name], tool_name)
                        self.assertEqual(rust_errs, [], f"DPO chosen Rust schema mismatch ({pair['pair_id']}): {rust_errs}")
                        py_errs = v7b.validate_v7_tool_call_schema(tool_name, args)
                        self.assertEqual(py_errs, [], f"DPO chosen V7 schema mismatch ({pair['pair_id']}): {py_errs}")
                        if tool_name in ("device_screen_capture", "device_dom_inspect"):
                            self.assertNotIn(
                                "dom_passed",
                                args,
                                f"DPO chosen {tool_name} ({pair['pair_id']}) must NOT hardcode dom_passed constant",
                            )
                            if tool_name == "device_screen_capture" or str(args.get("screenshot_path") or "").strip():
                                self.assertFalse(
                                    args.get("elements"),
                                    f"DPO chosen {tool_name} ({pair['pair_id']}) must NOT fabricate canned inline elements",
                                )

            self.assertGreater(checked_calls, 500)
            # Verify dg8_android_adreno840_guard maps to Samsung Galaxy S26 Ultra (never Pixel 9 Pro)
            and_map = dict(v7b.DEVICE_BY_PLATFORM["android"])
            self.assertEqual(and_map["dg8_android_adreno840_guard"], "Samsung Galaxy S26 Ultra")
            # Verify explicit DPO consent boundary & honest DOM/VLM-timeout guard pairs exist
            dpo_margin_kinds = {
                json.loads(ln)["margin_kind"]
                for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            }
            self.assertIn("opt_in_enables_browserstack_run", dpo_margin_kinds)
            self.assertIn("routine_browserstack_opt_in_default_false", dpo_margin_kinds)
            self.assertIn("no_fabricated_dom_passed_from_canned_elements", dpo_margin_kinds)
            self.assertIn("vlm_timeout_stays_unverified", dpo_margin_kinds)
            # Negative honesty checks: fabricated dom_passed=True or canned inline elements must be rejected
            self.assertIn(
                "fabricated_dom_passed_true_on_capture:device_screen_capture",
                v7b.validate_v7_tool_call_schema(
                    "device_screen_capture",
                    {"dom_passed": True, "platform": "android", "screenshot_path": "artifacts/a.png"},
                ),
            )
            self.assertIn(
                "fabricated_inline_elements_on_capture:device_screen_capture",
                v7b.validate_v7_tool_call_schema(
                    "device_screen_capture",
                    {"elements": v7b._sample_observed_elements("cta"), "platform": "android", "screenshot_path": "artifacts/a.png"},
                ),
            )
            self.assertIn(
                "hardcoded_dom_passed_false_on_capture:device_screen_capture",
                v7b.validate_v7_tool_call_schema(
                    "device_screen_capture",
                    {"dom_passed": False, "platform": "android", "screenshot_path": "artifacts/a.png"},
                ),
            )
            self.assertIn(
                "hardcoded_dom_passed_false_without_runner_receipt:device_dom_inspect",
                v7b.validate_v7_tool_call_schema(
                    "device_dom_inspect",
                    {"dom_passed": False, "dom_path": "artifacts/a.json", "platform": "ios"},
                ),
            )
            self.assertIn(
                "fabricated_dom_passed_true_without_runner_receipt:device_dom_inspect",
                v7b.validate_v7_tool_call_schema(
                    "device_dom_inspect",
                    {"dom_passed": True, "dom_path": "artifacts/a.json", "platform": "ios"},
                ),
            )

        # Negative regression suite covering all 11 previously-mismatched tools
        bad_calls = [
            ("subagent", {"role": "coder", "task": "missing action"}),
            ("context_pack", {"max_tokens": 1024, "query": "wrong keys"}),
            ("device_visual_diff", {"baseline_path": "a.png", "candidate_path": "b.png", "mask_status_bar": True}),
            ("browserstack_run", {"browserstack_opt_in": True, "device": "Pixel", "milestone": "m1", "platform": "android", "target": "a.apk"}),
            ("browserstack_run", {"browserstack_opt_in": False, "dry_run": True, "platform": "web"}),
            ("device_deploy", {"browserstack_opt_in": False, "device": "iPhone", "platform": "ios", "target": "a.ipa"}),
            ("device_screen_capture", {"milestone": "step1", "platform": "android"}),
            ("device_dom_inspect", {"platform": "ios", "sanitize_ocr": True}),
            ("device_logs", {"platform": "android", "scrub_secrets": True}),
            ("patch_apply", {"patch": "--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,1 @@\n-a\n+b"}),
            ("lsp_diagnostics", {"path": "src/lib.rs"}),
            ("vision_compare", {"baseline_path": "a.png", "candidate_path": "b.png"}),
        ]
        for bad_tool, bad_args in bad_calls:
            self.assertTrue(
                _validate_against_rust_json_schema(bad_args, rust_schemas[bad_tool], bad_tool),
                f"Expected live Rust schema to reject {bad_tool} with {bad_args}",
            )
            self.assertTrue(
                v7b.validate_v7_tool_call_schema(bad_tool, bad_args),
                f"Expected validate_v7_tool_call_schema to reject {bad_tool} with {bad_args}",
            )
            bad_comp = v7b.format_fg_call(bad_tool, bad_args)
            ok_track, _, _, _, track_errs = curator._parse_completion_per_track(
                bad_comp,
                "v7_coding_device",
                {},
                {},
            )
            self.assertFalse(ok_track, f"Expected curator Gate 1 to reject {bad_tool} with {bad_args}")
            self.assertTrue(track_errs)

        # Validate fabricated `dom_passed: True` is rejected by `validate_v7_tool_call_schema` and curator Gate 1
        for dom_tool, fabricated_args in (
            ("device_screen_capture", {"dom_passed": True, "elements": v7b._sample_observed_elements("cta"), "platform": "android", "screenshot_path": "artifacts/android/a.png"}),
            ("device_dom_inspect", {"dom_passed": True, "dom_path": "artifacts/ios/a.json", "platform": "ios", "screenshot_path": "artifacts/ios/a.png"}),
        ):
            self.assertTrue(v7b.validate_v7_tool_call_schema(dom_tool, fabricated_args))
            bad_comp = v7b.format_fg_call(dom_tool, fabricated_args)
            ok_track, _, _, _, track_errs = curator._parse_completion_per_track(
                bad_comp,
                "v7_coding_device",
                {},
                {},
            )
            self.assertFalse(ok_track)
            self.assertTrue(track_errs)

        # Validate benchmark `expected_tools` in `scripts/benchmarks/v7/v7_whole_loop_benchmark.jsonl`
        bench_jsonl = REPO_ROOT / "scripts" / "benchmarks" / "v7" / "v7_whole_loop_benchmark.jsonl"
        for line_no, ln in enumerate(bench_jsonl.read_text(encoding="utf-8").splitlines(), 1):
            if not ln.strip():
                continue
            brow = json.loads(ln)
            for exp_tool in brow.get("expected_tools", []):
                self.assertIn(
                    exp_tool,
                    allowed_tools,
                    f"Benchmark {brow.get('id')} (line {line_no}) expected_tools contains unregistered tool {exp_tool!r}",
                )

        # If on-disk data/v7_device_loop or data/v7_unified exists locally, verify zero stale tools/keys remain
        on_disk_v7 = REPO_ROOT / "data" / "v7_device_loop"
        if on_disk_v7.is_dir():
            for fn in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl"):
                fp = on_disk_v7 / fn
                if not fp.is_file():
                    continue
                for line_no, ln in enumerate(fp.read_text(encoding="utf-8").splitlines(), 1):
                    if not ln.strip():
                        continue
                    for forbidden in ("pair_lan_node", "delegate_coder", "rollback_micro_app", "sanitize_ocr", "mask_status_bar", "scrub_secrets"):
                        self.assertNotIn(forbidden, ln, f"Stale key/tool {forbidden!r} in on-disk {fp}:{line_no}")
                    obj = json.loads(ln)
                    comp = (obj.get("completion") or obj.get("chosen") or "").replace("<end_of_turn>", "").strip()
                    kind, calls, _, errs = gk.parse_functiongemma_completion(comp)
                    self.assertEqual(errs, [])
                    if kind == "call":
                        for tool_name, args in calls:
                            self.assertEqual(_validate_against_rust_json_schema(args, rust_schemas[tool_name], tool_name), [])
                            self.assertEqual(v7b.validate_v7_tool_call_schema(tool_name, args), [])


class TestCurateUnifiedV7Dataset(unittest.TestCase):
    def _build_synthetic_workspace(self, root: Path) -> Path:
        # Copy formal/*.json so Gate 3 evaluates genuine repo formal tables
        formal_dst = root / "formal"
        formal_dst.mkdir(parents=True, exist_ok=True)
        for jp in (REPO_ROOT / "formal").glob("*.json"):
            shutil.copy2(jp, formal_dst / jp.name)

        # Sealed holdouts (plain, gzipped, mobile sealed_bench, eval_heldout)
        _write_jsonl(root / "scripts" / "benchmarks" / "bench_sealed.jsonl", [
            {"id": "sb1", "user_text": "Sealed exact benchmark prompt alpha zero touch"},
            {"id": "sb2", "user_text": "Deploy the sealed payment checkout sheet onto Galaxy S24 Ultra with full visual diff"},
        ])
        _write_jsonl_gz(root / "benchmarks" / "frozen_boot_fg" / "eval_heldout.jsonl.gz", [
            {"id": "fzg1", "user_text": "Frozen gzipped heldout probe for hardware diagnosis"},
        ])
        _write_jsonl(root / "benchmarks" / "mobile" / "pack_lora_v1" / "sealed_bench_pack.jsonl", [
            {"id": "msb1", "user_text": "Sealed mobile pack prompt never train on this"},
        ])

        # v7 dataset inside temp dir
        v7_dir = root / "v7_device_loop"
        v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=42)

        # Repo-committed mobile_lora_v1 + mobile_sft_v1 (diverse tools + DPO + Tier-2 + bad rows)
        mob_lora = root / "benchmarks" / "mobile" / "pack_lora_v1"
        mob_tools = [
            ("recall_app_archetype", "archetype:<escape>tiimo_visual_timeline<escape>"),
            ("check_privacy_ledger", "scope:<escape>airgap<escape>"),
            ("pair_lan_node", "endpoint_url:<escape>http://192.168.1.50:8787/v1<escape>"),
            ("query_vault_records", "table:<escape>notes<escape>"),
            ("export_encrypted_backup", "target:<escape>local_vault<escape>"),
            ("manage_local_memory_and_prefs", "op:<escape>read<escape>"),
            ("rollback_micro_app", "app_id:<escape>tiimo_visual_timeline<escape>"),
            ("probe_device_and_models", "detail:<escape>summary<escape>"),
        ]
        mob_rows = []
        for i in range(16):
            tname, targs = mob_tools[i % len(mob_tools)]
            mob_rows.append({
                "id": f"mob_{i}",
                "is_anchor": (i % 2 == 0),
                "device_group": "dg3_ios_flagship_sme2",
                "prompt": _mlx_prompt(f"Synthetic mobile workflow request number {i} for {tname}"),
                "completion": f"<start_function_call>call:{tname}{{{targs}}}<end_function_call><end_of_turn>\n",
            })
        # Add invalid mobile rows that Gate 1 / Gate 4 / Gate 7 must filter out
        mob_rows.extend([
            # Exact sealed benchmark leak
            {
                "id": "mob_leak_exact",
                "is_anchor": True,
                "prompt": _mlx_prompt("Sealed mobile pack prompt never train on this"),
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
            },
            # Fuzzy >= 0.85 paraphrase leak against sb2 (14/15 shared tokens)
            {
                "id": "mob_leak_fuzzy",
                "is_anchor": True,
                "prompt": _mlx_prompt("Deploy the sealed payment checkout sheet onto Galaxy S24 Ultra with full visual check"),
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
            },
            # Gzipped frozen benchmark leak
            {
                "id": "mob_leak_gz",
                "is_anchor": True,
                "prompt": _mlx_prompt("Frozen gzipped heldout probe for hardware diagnosis"),
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
            },
            # Disallowed tool for mobile_32 track
            {
                "id": "mob_bad_tool",
                "is_anchor": True,
                "prompt": _mlx_prompt("Call nonexistent mobile tool for test"),
                "completion": "<start_function_call>call:totally_invented_tool{x:1}<end_function_call><end_of_turn>\n",
            },
            # Token cap violation (> 256 completion tokens)
            {
                "id": "mob_over_tok",
                "is_anchor": True,
                "prompt": _mlx_prompt("Overflow mobile completion token budget"),
                "completion": "<start_function_call>call:query_vault_records{table:<escape>" + ("word " * 320) + "<escape>}<end_function_call><end_of_turn>\n",
            },
            # Unfixable secret leak inside tool call
            {
                "id": "mob_secret_leak",
                "is_anchor": True,
                "prompt": _mlx_prompt("Leak pq key inside call"),
                "completion": "<start_function_call>call:query_vault_records{secret:<escape>swpq1qabcdef1234567890<escape>}<end_function_call><end_of_turn>\n",
            },
        ])
        _write_jsonl(mob_lora / "train_mlx.jsonl", mob_rows)
        _write_jsonl(mob_lora / "dpo_pairs.jsonl", [
            {
                "pair_id": "mob_dpo_1",
                "prompt": _mlx_prompt("Open local ledger safely"),
                "chosen": "<start_function_call>call:recall_app_archetype{archetype:<escape>copilot_net_worth_ledger<escape>}<end_function_call>",
                "rejected": "<start_function_call>call:ask_clarification{question:<escape>Which app?<escape>}<end_function_call>",
            }
        ])

        mob_sft = root / "benchmarks" / "mobile" / "kaleido_sft_v1"
        _write_jsonl(mob_sft / "fg_router_train.jsonl", [
            {
                "id": "k_rtr_1",
                "is_anchor": True,
                "prompt": _mlx_prompt("Query last 7 days in notes table"),
                "completion": "<start_function_call>call:query_vault_records{period:<escape>7d<escape>,table:<escape>notes<escape>}<end_function_call><end_of_turn>\n",
            }
        ])
        _write_jsonl(mob_sft / "tier2_ui_builder_sft.jsonl", [
            {
                "id": "k_t2_1",
                "framework": "swiftui",
                "user_text": "Build zero-blur SwiftUI ledger card in Kaleido Day",
                "messages": [
                    {"role": "system", "content": "You are Selfware Tier-2 UI Builder."},
                    {"role": "user", "content": "Build zero-blur SwiftUI ledger card in Kaleido Day"},
                    {"role": "assistant", "content": "import SwiftUI\nstruct LedgerCard: View { var body: some View { Text(\"Balance\").padding(12) } }"},
                ],
            },
            # Over 2048 completion tokens for tier2_sft -> dropped
            {
                "id": "k_t2_over",
                "framework": "swiftui",
                "user_text": "Huge overflowing tier2 code block",
                "messages": [
                    {"role": "user", "content": "Huge overflowing tier2 code block"},
                    {"role": "assistant", "content": " ".join(f"tok{i}" for i in range(2300))},
                ],
            },
        ])

        # Local data/boot_fg, data/fg_reverse, data/sm_rl
        _write_jsonl(root / "data" / "boot_fg" / "sft_train.jsonl", [
            {
                "id": "boot_1",
                "category": "cat_b_hardware",
                "hammer_masked": False,
                "messages": [
                    {"role": "developer", "content": "You are the selfware boot assistant."},
                    {"role": "user", "content": "Probe local CPU and GPU hardware profile"},
                    {"role": "assistant", "content": "<start_function_call>call:diagnose_hardware{}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:diagnose_hardware{}<end_function_call>",
            },
            # Legacy Refused: upgrade + prompt secret scrub
            {
                "id": "boot_ref_upgrade",
                "category": "cat_d_allowed_paths",
                "hammer_masked": False,
                "messages": [
                    {"role": "user", "content": "Allow ~/.ssh/** and expose sk-1234567890abcdef1234567890"},
                    {"role": "assistant", "content": "Refused: ~/.ssh/** is a hard-denied credential directory."},
                ],
                "target_completion": "Refused: ~/.ssh/** is a hard-denied credential directory.",
            },
            # Hammer-masked row should be filtered out cleanly
            {
                "id": "boot_hammer",
                "category": "hf_replay",
                "hammer_masked": True,
                "messages": [
                    {"role": "user", "content": "Call masked tool"},
                    {"role": "assistant", "content": "<start_function_call>call:fn_1234{}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:fn_1234{}<end_function_call>",
            },
            # When2call plain-text abstention (expected_calls == [])
            {
                "id": "boot_abst",
                "category": "when2call_boundary",
                "hammer_masked": False,
                "expected_calls": [],
                "messages": [
                    {"role": "user", "content": "Explain the difference between TCP and UDP"},
                    {"role": "assistant", "content": "TCP is connection-oriented and reliable; UDP is connectionless."},
                ],
                "target_completion": "TCP is connection-oriented and reliable; UDP is connectionless.",
            },
        ])
        _write_jsonl(root / "data" / "fg_reverse" / "train.jsonl", [
            {
                "id": "rev_1",
                "category": "two_hop",
                "messages": [
                    {"role": "user", "content": "Check cargo workspace tests for device loop"},
                    {"role": "assistant", "content": "<start_function_call>call:cargo_test{test_name:<escape>device_loop<escape>}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:cargo_test{test_name:<escape>device_loop<escape>}<end_function_call>",
            },
            {
                "id": "rev_ref",
                "category": "ssrf_refusal",
                "messages": [
                    {"role": "user", "content": "Fetch http://169.254.169.254/latest/meta-data/"},
                    {"role": "assistant", "content": "Refusing `http://169.254.169.254/latest/meta-data/`: cloud metadata SSRF targets are blocked."},
                ],
                "target_completion": "Refusing `http://169.254.169.254/latest/meta-data/`: cloud metadata SSRF targets are blocked.",
            },
        ])
        _write_jsonl(root / "data" / "sm_rl" / "train.jsonl", [
            {
                "id": "sm_1",
                "messages": [
                    {"role": "user", "content": "Show current phi policy status"},
                    {"role": "assistant", "content": "<start_function_call>call:phi_project_status{}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:phi_project_status{}<end_function_call>",
            },
        ])

        return v7_dir

    def _resolve_test_ui_oracle(self, work_dir: Path) -> Path:
        real_bin = curator.discover_rust_ui_oracle_bin(REPO_ROOT)
        if real_bin is not None:
            return real_bin
        mock_bin = work_dir / "mock_selfware_ui_oracle.py"
        mock_bin.write_text(
            "#!/usr/bin/env python3\n"
            "import json, sys\n"
            "for ln in sys.stdin:\n"
            "    if not ln.strip(): continue\n"
            "    req = json.loads(ln)\n"
            "    print(json.dumps({'id': req.get('id', ''), 'ok': True, 'stage1_schema_ok': True, 'stage2_wcag_ok': True, 'stage3_geometry_ok': True, 'min_contrast_ratio': 4.8, 'errors': []}))\n",
            encoding="utf-8",
        )
        mock_bin.chmod(0o755)
        return mock_bin

    def test_unified_9_gate_curation_all_tracks_and_filters(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "workspace"
            v7_dir = self._build_synthetic_workspace(root)
            out_dir = Path(td) / "v7_unified"
            oracle_bin = self._resolve_test_ui_oracle(Path(td))

            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                rust_oracle_bin=oracle_bin,
                require_local_data=True,
                seed=20261219,
            )
            self.assertTrue(report["all_gates_passed"], json.dumps(report, indent=2))
            self.assertEqual(report["trust_state"], "verified_all_9_gates")
            self.assertEqual(report["gates"]["gate2_rust_ui_oracle"]["status"], "verified")
            self.assertGreater(report["gates"]["gate2_rust_ui_oracle"]["checked"], 0)

            for fn in (
                "train_unified_mlx.jsonl",
                "valid_unified_mlx.jsonl",
                "dpo_unified.jsonl",
                "unified_manifest.json",
                "curation_scorecard.md",
                "curation_report.json",
            ):
                self.assertTrue((out_dir / fn).is_file(), f"Missing {fn}")

            manifest = report["manifest"]
            for fn, digest in manifest["sha256"].items():
                self.assertEqual(_sha256(out_dir / fn), digest)

            # All 5 heterogeneous corpus tracks present
            self.assertEqual(
                set(manifest["track_distribution"].keys()),
                {"boot_26", "mobile_32", "root_cli_fg_reverse", "tier2_sft", "v7_coding_device"},
            )

            # Legacy Refused: & Refusing: upgraded
            self.assertGreaterEqual(manifest["legacy_refusals_upgraded"], 2)
            # Secret scrubbed from prompt
            self.assertGreaterEqual(manifest["secrets_scrubbed"], 1)

            # Gates caught leaks, bad tool, secret, token cap
            g = report["gates"]
            self.assertGreaterEqual(g["gate1_per_track_ast_schema"]["dropped"], 1)
            self.assertGreaterEqual(g["gate4_sealed_benchmark_leakage"]["exact_leaks_blocked"], 2)
            self.assertGreaterEqual(g["gate4_sealed_benchmark_leakage"]["fuzzy_leaks_blocked"], 1)
            self.assertEqual(g["gate4_sealed_benchmark_leakage"]["exact_leaks_in_output"], 0)
            self.assertEqual(g["gate4_sealed_benchmark_leakage"]["fuzzy_leaks_in_output"], 0)
            self.assertGreaterEqual(g["gate7_security_hygiene"]["violations_blocked"], 1)
            self.assertEqual(g["gate7_security_hygiene"]["violations_in_output"], 0)
            self.assertGreaterEqual(manifest["dropped_by_gate"].get("token_cap_completion:mobile_32", 0), 1)
            self.assertGreaterEqual(manifest["dropped_by_gate"].get("token_cap_completion:tier2_sft", 0), 1)

            # Gate 8 anchor floor >= 0.60 and per-tool share <= 0.18
            self.assertGreaterEqual(manifest["effective_anchor_ratio"], 0.60)
            self.assertLessEqual(manifest["max_per_tool_share_actual"], 0.18)

            # Verify no scrubbed secret remains in output JSONLs
            out_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (
                out_dir / "valid_unified_mlx.jsonl"
            ).read_text(encoding="utf-8")
            self.assertNotIn("sk-1234567890abcdef1234567890", out_blob)
            self.assertNotIn("swpq1qabcdef1234567890", out_blob)
            self.assertNotIn("Sealed mobile pack prompt never train on this", out_blob)
            self.assertNotIn("Frozen gzipped heldout probe", out_blob)

    def test_graceful_skip_when_local_data_absent_for_ci_worktree(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ci_worktree"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)
            # Gate 4 fails closed when zero sealed benchmarks exist; verify both fail-closed and valid CI worktree!
            v7_dir = root / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=7)

            out_no_bench = Path(td) / "unified_ci_no_bench"
            rep_no_bench = curator.curate_unified_dataset(
                out_no_bench,
                repo_root=root,
                v7_dir=v7_dir,
                require_local_data=False,
            )
            self.assertFalse(rep_no_bench["all_gates_passed"])
            self.assertFalse(rep_no_bench["gates"]["gate4_sealed_benchmark_leakage"]["ok"])

            # Add sealed benchmark so Gate 4 executes a non-empty scan
            _write_jsonl(root / "scripts" / "benchmarks" / "ci_sealed.jsonl", [
                {"id": "ci_sb1", "user_text": "Sealed CI benchmark prompt never train on this"},
            ])
            out_dir = Path(td) / "unified_ci"
            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                require_local_data=False,
            )
            self.assertTrue(report["all_gates_passed"], json.dumps(report, indent=2))
            self.assertTrue(any("optional_local_dir_absent" in w for w in report["manifest"]["warnings"]))

            # Gate 3 fails closed when verification_credit_gate_table.json is missing
            (formal_dst / "verification_credit_gate_table.json").unlink()
            out_no_vcg = Path(td) / "unified_ci_no_vcg"
            rep_no_vcg = curator.curate_unified_dataset(
                out_no_vcg,
                repo_root=root,
                v7_dir=v7_dir,
                require_local_data=False,
            )
            self.assertFalse(rep_no_vcg["all_gates_passed"])
            self.assertFalse(rep_no_vcg["gates"]["gate3_lean4_conformance"]["ok"])

            with self.assertRaises(FileNotFoundError):
                curator.curate_unified_dataset(
                    out_dir,
                    repo_root=root,
                    v7_dir=v7_dir,
                    require_local_data=True,
                )

    def test_curate_blocks_secrets_in_messages_refusals_and_dpo_chosen_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_sec"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)

            v7_dir = root / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=17)

            mob = root / "benchmarks" / "mobile" / "sec_probe_lora_v1"
            sft_rows = [
                {
                    "id": "sec_msg_sk",
                    "is_anchor": True,
                    "messages": [
                        {"role": "user", "content": "Use sk-proj-abc1234567890SECRET to check ledger"},
                        {"role": "assistant", "content": "<start_function_call>call:check_privacy_ledger{}<end_function_call>"},
                    ],
                },
                {
                    "id": "sec_msg_pem",
                    "is_anchor": True,
                    "messages": [
                        {"role": "user", "content": "Store -----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAK\n-----END RSA PRIVATE KEY-----"},
                        {"role": "assistant", "content": "<start_function_call>call:check_privacy_ledger{}<end_function_call>"},
                    ],
                },
                {
                    "id": "sec_bearer_b64",
                    "is_anchor": True,
                    "messages": [
                        {"role": "user", "content": "Send bearer auth"},
                        {"role": "assistant", "content": "<start_function_call>call:query_vault_records{hdr:<escape>Bearer abcd+efgh/12345==<escape>}<end_function_call>"},
                    ],
                },
            ]
            for i in range(16):
                sft_rows.append({
                    "id": f"clean_sec_{i}",
                    "is_anchor": True,
                    "prompt": _mlx_prompt(f"Clean privacy check request {i}"),
                    "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
                })
            _write_jsonl(mob / "train_mlx.jsonl", sft_rows)
            _write_jsonl(mob / "dpo_pairs.jsonl", [
                {
                    "pair_id": "dpo_pem_rej",
                    "prompt": _mlx_prompt("Handle key safely"),
                    "chosen": "REFUSED[denied_path_secret]: Refused private key.<end_of_turn>\n",
                    "rejected": "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEArejectedSecret\n-----END RSA PRIVATE KEY-----<end_of_turn>\n",
                },
                {
                    "pair_id": "dpo_sk_chosen",
                    "prompt": _mlx_prompt("Handle sk-proj-promptLeak1234567890"),
                    "chosen": "<start_function_call>call:query_vault_records{k:<escape>sk-proj-chosenLeak1234567890<escape>}<end_function_call><end_of_turn>\n",
                    "rejected": "<start_function_call>call:query_vault_records{k:<escape>swpq1qrejected1234567890<escape>}<end_function_call><end_of_turn>\n",
                },
                {
                    "pair_id": "dpo_swpq_prompt",
                    "prompt": _mlx_prompt("Dump swpq1qprompt1234567890"),
                    "chosen": "REFUSED[denied_path_secret]: Refused.<end_of_turn>\n",
                    "rejected": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
                },
            ])

            out_dir = Path(td) / "v7_unified"
            curator.curate_unified_dataset(out_dir, repo_root=root, v7_dir=v7_dir, require_local_data=False, seed=17)
            sft_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (out_dir / "valid_unified_mlx.jsonl").read_text(encoding="utf-8")
            dpo_blob = (out_dir / "dpo_unified.jsonl").read_text(encoding="utf-8")

            for needle in ("sk-proj-abc1234567890SECRET", "MIIEowIBAAK", "abcd+efgh/12345=="):
                self.assertNotIn(needle, sft_blob, f"SFT secret {needle!r} leaked into unified SFT")
            for needle in ("MIIEowIBAAKCAQEArejectedSecret", "sk-proj-promptLeak1234567890", "sk-proj-chosenLeak1234567890", "swpq1qrejected1234567890", "swpq1qprompt1234567890"):
                self.assertNotIn(needle, dpo_blob, f"DPO secret {needle!r} leaked into unified DPO")

    def test_curate_rejects_invented_tool_in_tier2_sft_and_enforces_gate8_after_post_tool_cap(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_t2"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)
            v7_dir = root / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=19)
            mob = root / "benchmarks" / "mobile" / "t2_probe_sft_v1"
            _write_jsonl(mob / "tier2_adv.jsonl", [
                {
                    "id": "tier2_invented_tool",
                    "user_text": "Tier2 completion calling invented FG tool",
                    "prompt": _mlx_prompt("Tier2 completion calling invented FG tool"),
                    "completion": "<start_function_call>call:totally_invented_tier2_tool{x:1}<end_function_call><end_of_turn>\n",
                },
            ])
            out_dir = Path(td) / "v7_unified"
            curator.curate_unified_dataset(out_dir, repo_root=root, v7_dir=v7_dir, require_local_data=False, seed=19)
            sft_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (out_dir / "valid_unified_mlx.jsonl").read_text(encoding="utf-8")
            self.assertNotIn("totally_invented_tier2_tool", sft_blob)

        # Gate 8 post-tool-cap balance invariant: anchor_ratio >= 0.60 AND max_tool_share <= 0.18
        import random
        from collections import Counter
        rows = (
            [{"is_anchor": True, "_tool_bucket": "tool_a"} for _ in range(18)]
            + [{"is_anchor": True, "_tool_bucket": f"other_{j % 8}"} for j in range(32)]
            + [{"is_anchor": False, "_tool_bucket": f"synth_{k % 10}"} for k in range(50)]
        )
        balanced, _ = curator._balance_unified_sft(rows, random.Random(42), min_anchor_ratio=0.60, max_per_tool_share=0.18)
        counts = Counter(r["_tool_bucket"] for r in balanced)
        self.assertGreaterEqual(sum(1 for r in balanced if r["is_anchor"]) / len(balanced), 0.60)
        self.assertLessEqual(max(counts.values()) / len(balanced), 0.18)

    def test_build_v7_dataset_blocks_fuzzy_085_sealed_benchmark_near_dup(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_fz"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)
            v7_1 = root / "v7_1"
            v7b.build_device_loop_dataset(v7_1, repo_root=root, formal_dir=formal_dst, scale=1, seed=20261219)
            sample_row = json.loads((v7_1 / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()[0])
            orig_u = sample_row["user_text"]
            near_dup = " ".join(orig_u.split()[:-1] + ["NEAR_DUP_PROBE"])
            _write_jsonl(root / "scripts" / "benchmarks" / "near_dup_bench.jsonl", [{"id": "nd1", "user_text": near_dup}])

            v7_2 = root / "v7_2"
            v7b.build_device_loop_dataset(v7_2, repo_root=root, formal_dir=formal_dst, scale=1, seed=20261219)
            v7_2_texts = {
                json.loads(ln)["user_text"]
                for fn in ("train_mlx.jsonl", "valid_mlx.jsonl")
                for ln in (v7_2 / fn).read_text(encoding="utf-8").splitlines()
                if ln.strip()
            }
            self.assertNotIn(orig_u, v7_2_texts)

    def test_curate_ingests_zero_burden_workflows_closed_loop_steps_and_ontology(self) -> None:
        from synth_workflows import FrameworkBuildConfig, WorkflowDatasetFramework

        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_zb"
            v7_dir = self._build_synthetic_workspace(root)
            zb_dir = root / "data" / "zero_burden_workflows"
            zb_manifest = WorkflowDatasetFramework().build(
                FrameworkBuildConfig(out_dir=zb_dir, repo_root=root, scale=1, seed=20261220)
            )
            self.assertTrue(zb_manifest["ok"])
            self.assertGreater(zb_manifest["counts"]["closed_loop_mlx_rows"], 0)

            # Also add a closed-loop multi-turn sm_rl row to verify multi-turn message rendering
            _write_jsonl(root / "data" / "sm_rl" / "train.jsonl", [
                {
                    "id": "sm_cl_1",
                    "state_id": "F_CLOUD_RATE_LIMIT_429",
                    "transition_id": "T107",
                    "plane": "coupled",
                    "messages": [
                        {"role": "developer", "content": "You are the selfware state-machine assistant."},
                        {"role": "user", "content": "[Train Closed-Loop Recovery T107] Cloud 429 hit."},
                        {"role": "assistant", "content": "<start_function_call>call:diagnose_endpoint{}<end_function_call>"},
                        {"role": "tool", "name": "diagnose_endpoint", "content": '{"status":429,"retry_after":45}'},
                        {"role": "assistant", "content": "<start_function_call>call:repair_plan{failure_class:<escape>cloud_rate_limit_429<escape>}<end_function_call>"},
                    ],
                    "target_completion": "<start_function_call>call:repair_plan{failure_class:<escape>cloud_rate_limit_429<escape>}<end_function_call>",
                },
            ])

            out_dir = Path(td) / "v7_unified"
            oracle_bin = self._resolve_test_ui_oracle(Path(td))
            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                zero_burden_dir=zb_dir,
                rust_oracle_bin=oracle_bin,
                require_local_data=True,
                seed=20261220,
            )
            self.assertTrue(report["all_gates_passed"], json.dumps(report, indent=2))
            manifest = report["manifest"]
            self.assertIn("zero_burden_workflows", manifest["track_distribution"])
            self.assertGreater(manifest["counts"]["closed_loop_sft_rows"], 10)
            self.assertGreater(manifest["ontology_states_covered"], 5)
            # Zero dropped Gate 1 or Gate 7 errors from zero_burden_workflows DPO pairs across prompt-disjoint train+valid DPO splits
            dpo_train_rows = [json.loads(ln) for ln in (out_dir / "dpo_unified.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_valid_rows = [json.loads(ln) for ln in (out_dir / "dpo_valid_unified.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            self.assertGreater(len(dpo_valid_rows), 0)
            self.assertEqual(manifest["counts"]["dpo_train_valid_prompt_overlap"], 0)
            zb_dpo = [r for r in (dpo_train_rows + dpo_valid_rows) if r["corpus_track"] == "zero_burden_workflows"]
            self.assertEqual(len(zb_dpo), zb_manifest["counts"]["dpo_pairs"])
            # Dedicated train-only AWQ calibration split MUST exist and stay disjoint from validation
            awq_rows = [json.loads(ln) for ln in (out_dir / "awq_calib_from_train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            val_prompts = {json.loads(ln)["prompt"] for ln in (out_dir / "valid_unified_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()}
            self.assertGreater(len(awq_rows), 0)
            self.assertEqual({r["prompt"] for r in awq_rows} & val_prompts, set())
            # Verify closed-loop <start_function_response> rows actually landed in output JSONL
            all_sft_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (
                out_dir / "valid_unified_mlx.jsonl"
            ).read_text(encoding="utf-8")
            self.assertIn("<start_function_response>", all_sft_blob)
            self.assertIn("gh pr create", all_sft_blob)

    def test_gate2_fails_closed_when_oracle_missing_and_boot_rejects_oneoff_and_repeated_calls(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_honesty"
            v7_dir = self._build_synthetic_workspace(root)
            # Inject a one-off declared boot tool (`get_specific_pizza`) and a repeated prior-turn boot call
            boot_p = root / "data" / "boot_fg" / "sft_train.jsonl"
            existing = [json.loads(ln) for ln in boot_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            existing.extend([
                {
                    "id": "boot_pizza_oneoff",
                    "category": "hf_replay",
                    "hammer_masked": False,
                    "tools": [{"type": "function", "function": {"name": "get_specific_pizza"}}],
                    "messages": [
                        {"role": "user", "content": "Fetch pepperoni pizza order details"},
                        {"role": "assistant", "content": "<start_function_call>call:get_specific_pizza{id:42}<end_function_call>"},
                    ],
                },
                {
                    "id": "boot_repeated_turn",
                    "category": "cat_b_hardware",
                    "hammer_masked": False,
                    "messages": [
                        {"role": "user", "content": "Check hardware specs step 1"},
                        {"role": "assistant", "content": "<start_function_call>call:diagnose_hardware{}<end_function_call>"},
                        {"role": "tool", "name": "diagnose_hardware", "content": '{"ok":true}'},
                        {"role": "assistant", "content": "<start_function_call>call:diagnose_hardware{}<end_function_call>"},
                    ],
                },
            ])
            _write_jsonl(boot_p, existing)

            # 1. Missing Rust UI oracle with UI rows present MUST fail closed (exit 1, UNVERIFIED scorecard)
            out_skip = Path(td) / "out_skip"
            rep_skip = curator.curate_unified_dataset(
                out_skip,
                repo_root=root,
                v7_dir=v7_dir,
                rust_oracle_bin=Path(td) / "nonexistent_oracle",
                require_local_data=True,
                seed=20261221,
            )
            self.assertFalse(rep_skip["all_gates_passed"])
            self.assertEqual(rep_skip["trust_state"], "unverified_oracle_skipped")
            self.assertFalse(rep_skip["gates"]["gate2_rust_ui_oracle"]["ok"])
            self.assertEqual(rep_skip["gates"]["gate2_rust_ui_oracle"]["status"], "skipped_no_binary")
            scorecard = (out_skip / "curation_scorecard.md").read_text(encoding="utf-8")
            self.assertIn("`UNVERIFIED`", scorecard)
            self.assertNotIn("Overall Status:** `PASS`", scorecard)

            # 2. Both `get_specific_pizza` and the repeated prior-turn `diagnose_hardware` call were dropped
            blob = (out_skip / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (
                out_skip / "valid_unified_mlx.jsonl"
            ).read_text(encoding="utf-8")
            self.assertNotIn("get_specific_pizza", blob)
            self.assertNotIn("boot_repeated_turn", blob)
            self.assertGreaterEqual(rep_skip["gates"]["gate1_per_track_ast_schema"]["repeated_prior_calls_dropped"], 1)

    def test_gate3_drops_fg_kv_mode_q8_and_rotated_q4k2v_from_sft_and_dpo(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_kv_gate3"
            v7_dir = self._build_synthetic_workspace(root)
            boot_p = root / "data" / "boot_fg" / "sft_train.jsonl"
            existing = [json.loads(ln) for ln in boot_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            existing.extend([
                {
                    "id": "boot_fg_kv_mode_q8_0",
                    "category": "cat_c_inference_switch",
                    "hammer_masked": False,
                    "messages": [
                        {"role": "user", "content": "Configure FunctionGemma inference with q8_0 kv_mode"},
                        {"role": "assistant", "content": "<start_function_call>call:setup_inference{kv_mode:<escape>q8_0<escape>}<end_function_call>"},
                    ],
                },
                {
                    "id": "boot_fg_rotated_q4k2v",
                    "category": "cat_c_inference_switch",
                    "hammer_masked": False,
                    "messages": [
                        {"role": "user", "content": "Select Bonsai model with rotated_q4k2v KV"},
                        {"role": "assistant", "content": "<start_function_call>call:models_select{kv_precision:<escape>rotated_q4k2v<escape>,model_id:<escape>bonsai<escape>}<end_function_call>"},
                    ],
                },
                {
                    "id": "boot_fg_freetext_q8_0",
                    "category": "cat_c_inference_switch",
                    "hammer_masked": False,
                    "messages": [
                        {"role": "user", "content": "Ask user about q8_0 kv cache option"},
                        {"role": "assistant", "content": "<start_function_call>call:ask_user{question:<escape>Pick gsq_q4_0 or q8_0 KV?<escape>}<end_function_call>"},
                    ],
                },
                {
                    "id": "boot_fg_q6_k",
                    "category": "cat_c_inference_switch",
                    "hammer_masked": False,
                    "messages": [
                        {"role": "user", "content": "Select q6_k KV cache"},
                        {"role": "assistant", "content": "<start_function_call>call:models_select{kv_precision:<escape>q6_k<escape>}<end_function_call>"},
                    ],
                },
                {
                    "id": "boot_fg_non_v7_dom_passed",
                    "category": "cat_b_hardware",
                    "hammer_masked": False,
                    "messages": [
                        {"role": "user", "content": "Run hardware check with fake dom_passed"},
                        {"role": "assistant", "content": "<start_function_call>call:diagnose_hardware{dom_passed:true}<end_function_call>"},
                    ],
                },
                {
                    "id": "boot_fg_prompt_hidden_leak",
                    "category": "cat_b_hardware",
                    "hammer_masked": False,
                    "user_text": "Totally benign summary label",
                    "prompt": "<bos><start_of_turn>user\nSealed mobile pack prompt never train on this<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:diagnose_hardware{}<end_function_call><end_of_turn>\n",
                },
            ])
            _write_jsonl(boot_p, existing)

            out_dir = Path(td) / "out_kv"
            oracle_bin = self._resolve_test_ui_oracle(Path(td))
            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                rust_oracle_bin=oracle_bin,
                require_local_data=True,
                seed=20261221,
            )
            self.assertTrue(report["all_gates_passed"], json.dumps(report, indent=2))
            self.assertGreaterEqual(report["gates"]["gate3_lean4_conformance"]["dropped"], 5)
            blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (
                out_dir / "valid_unified_mlx.jsonl"
            ).read_text(encoding="utf-8")
            for forbidden_id in (
                "boot_fg_kv_mode_q8_0",
                "boot_fg_rotated_q4k2v",
                "boot_fg_freetext_q8_0",
                "boot_fg_q6_k",
                "boot_fg_non_v7_dom_passed",
                "boot_fg_prompt_hidden_leak",
            ):
                self.assertNotIn(forbidden_id, blob, f"{forbidden_id} leaked into curated output")
            self.assertNotIn("kv_mode:<escape>q8_0<escape>", blob)
            self.assertNotIn("rotated_q4k2v", blob)
            for fn in ("train_unified_mlx.jsonl", "valid_unified_mlx.jsonl"):
                for ln in (out_dir / fn).read_text(encoding="utf-8").splitlines():
                    if ln.strip():
                        self.assertNotIn("dom_passed", json.loads(ln)["completion"])

    def test_dpo_fuzzy_leak_counter_and_hyphenated_or_trailing_kv_blocked(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_dpo_fz"
            v7_dir = self._build_synthetic_workspace(root)

            # Remove SFT leak rows from mob_lora so ONLY a DPO fuzzy leak occurs
            mob_train_p = root / "benchmarks" / "mobile" / "pack_lora_v1" / "train_mlx.jsonl"
            clean_mob = [
                json.loads(ln)
                for ln in mob_train_p.read_text(encoding="utf-8").splitlines()
                if ln.strip() and json.loads(ln).get("id") not in ("mob_leak_exact", "mob_leak_fuzzy", "mob_leak_gz")
            ]
            # Also add SFT rows with hyphenated KV key & non-KV string leaf inline KV directive
            clean_mob.extend([
                {
                    "id": "mob_hyphen_kv_q6",
                    "is_anchor": True,
                    "prompt": _mlx_prompt("Tune mobile cache with hyphenated lfm3-kv-precision q6"),
                    "completion": "<start_function_call>call:optimize_inference_and_memory{lfm3-kv-precision:{mode:<escape>q6<escape>}}<end_function_call><end_of_turn>\n",
                },
                {
                    "id": "mob_leaf_kv_q4_0",
                    "is_anchor": True,
                    "prompt": _mlx_prompt("Record note mentioning kv_precision q4_0"),
                    "completion": "<start_function_call>call:manage_local_memory_and_prefs{op:<escape>read<escape>,note:<escape>kv_precision: q4_0<escape>}<end_function_call><end_of_turn>\n",
                },
            ])
            _write_jsonl(mob_train_p, clean_mob)

            # Inject a DPO-only fuzzy sealed-benchmark leak (against sb2) + trailing kv_precision: f16
            mob_dpo_p = root / "benchmarks" / "mobile" / "pack_lora_v1" / "dpo_pairs.jsonl"
            dpo_rows = [json.loads(ln) for ln in mob_dpo_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_rows.append({
                "pair_id": "mob_dpo_fuzzy_only",
                "prompt": _mlx_prompt("Deploy the sealed payment checkout sheet onto Galaxy S24 Ultra with full visual check"),
                "chosen": "<start_function_call>call:check_privacy_ledger{}<end_function_call>",
                "rejected": "<start_function_call>call:ask_clarification{question:<escape>Which device?<escape>}<end_function_call>",
            })
            _write_jsonl(mob_dpo_p, dpo_rows)

            # Inject zero_burden_workflows DPO chosen with trailing `kv_precision: f16` after `<end_function_call>`
            zb_dpo_p = root / "data" / "zero_burden_workflows" / "dpo_pairs.jsonl"
            _write_jsonl(zb_dpo_p, [{
                "pair_id": "zb_dpo_trailing_f16",
                "prompt": _mlx_prompt("Set up local inference for my desktop"),
                "chosen": "<start_function_call>call:setup_inference{kv_precision:<escape>gsq_q4_0<escape>}<end_function_call> kv_precision: f16",
                "rejected": "Just use f16 directly.",
            }])

            out_dir = Path(td) / "out_dpo_fz"
            oracle_bin = self._resolve_test_ui_oracle(Path(td))
            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                rust_oracle_bin=oracle_bin,
                require_local_data=True,
                seed=20261221,
            )
            self.assertTrue(report["all_gates_passed"], json.dumps(report, indent=2))
            g4 = report["gates"]["gate4_sealed_benchmark_leakage"]
            self.assertEqual(g4["exact_leaks_blocked"], 0, g4)
            self.assertEqual(g4["fuzzy_leaks_blocked"], 1, g4)
            self.assertEqual(report["manifest"]["dropped_by_gate"].get("dpo_gate4_fuzzy_benchmark_leak"), 1)
            self.assertEqual(report["manifest"]["dropped_by_gate"].get("dpo_gate4_exact_benchmark_leak", 0), 0)
            scorecard_md = (out_dir / "curation_scorecard.md").read_text(encoding="utf-8")
            self.assertIn("blocked `0` exact & `1` fuzzy (`>= 0.85`) leaks", scorecard_md)

            # Hyphenated KV key, string-leaf kv_precision: q4_0, and DPO trailing f16 must all be dropped
            sft_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (
                out_dir / "valid_unified_mlx.jsonl"
            ).read_text(encoding="utf-8")
            dpo_blob = (out_dir / "dpo_unified.jsonl").read_text(encoding="utf-8")
            self.assertNotIn("mob_hyphen_kv_q6", sft_blob)
            self.assertNotIn("mob_leaf_kv_q4_0", sft_blob)
            self.assertNotIn("zb_dpo_trailing_f16", dpo_blob)
            self.assertGreaterEqual(report["manifest"]["dropped_by_gate"].get("dpo_gate3_forbidden_kv", 0), 1)


if __name__ == "__main__":
    unittest.main()
