#!/usr/bin/env python3
"""Single-source-of-truth Live Rust Tool Registry Exporter for FunctionGemma training & grammar parity.

Extracts live tool inventories directly from Rust source files (zero hardcoded stale lists):
  1. `boot` (`src/boot/chat.rs`): live BootTool JSON function definitions
  2. `mobile_strict_grammar` (`crates/selfware-mobile/src/grammar.rs`): `CANONICAL_FG_32_TOOLS`
     and `CANONICAL_FG_13_REFUSAL_CODES`
  3. `desktop_cli` (`src/tools/**/*.rs`): live `impl Tool for ...` names + descriptions

Emits a deterministic, HEAD-bound JSON snapshot (`benchmarks/live_tool_registries_v1.json`)
carrying exact Rust source SHA-256 digests so dataset curation, grammar generation, and
training SBOM audits all validate against the exact live codebase.

Pure Python 3.9+ standard library only.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

SCHEMA_VERSION = "selfware.live_tool_registries.v1"
REPO_ROOT_DEFAULT = Path(__file__).resolve().parents[1]
DEFAULT_OUT_PATH = REPO_ROOT_DEFAULT / "benchmarks" / "live_tool_registries_v1.json"

_SAFE_GIT_ENV_KEYS = ("PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "USER")


def _safe_git_env() -> Dict[str, str]:
    return {k: v for k in _SAFE_GIT_ENV_KEYS if (v := os.environ.get(k)) is not None}


def _sha256_file(path: Path) -> Optional[str]:
    if not path.is_file():
        return None
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def _canonical_json_sha256(obj: Any) -> str:
    return hashlib.sha256(
        json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    ).hexdigest()


def _git_head_sha(repo_root: Path) -> Optional[str]:
    try:
        proc = subprocess.run(
            ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            env=_safe_git_env(),
            timeout=10,
            check=False,
        )
        out = proc.stdout.strip().lower()
        if proc.returncode == 0 and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", out):
            return out
    except Exception:
        pass
    return None


def _strip_cfg_test(src: str) -> str:
    m = re.search(r"^\s*#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+tests\b", src, re.MULTILINE)
    return src[: m.start()] if m else src


def _parse_property_details(props_obj_block: str) -> Tuple[List[str], Dict[str, str], Dict[str, List[str]]]:
    """Parse top-level property keys plus optional JSON Schema `type` and `enum` per property."""
    keys: List[str] = []
    prop_types: Dict[str, str] = {}
    prop_enums: Dict[str, List[str]] = {}
    d = 0
    ins = False
    esc = False
    i = 0
    n = len(props_obj_block)
    while i < n:
        ch = props_obj_block[i]
        if ins:
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                ins = False
        else:
            if ch == "{":
                d += 1
            elif ch == "}":
                d -= 1
            elif ch == '"' and d == 1:
                j = i + 1
                while j < n and props_obj_block[j] != '"':
                    if props_obj_block[j] == "\\":
                        j += 2
                    else:
                        j += 1
                key = props_obj_block[i + 1 : j]
                k = j + 1
                while k < n and props_obj_block[k] in " \t\r\n":
                    k += 1
                if k < n and props_obj_block[k] == ":":
                    keys.append(key)
                    vstart = k + 1
                    while vstart < n and props_obj_block[vstart] in " \t\r\n":
                        vstart += 1
                    if vstart < n and props_obj_block[vstart] == "{":
                        vblock = _extract_balanced_braces(props_obj_block, vstart)
                        tm = re.search(r'"type"\s*:\s*"([a-zA-Z0-9_]+)"', vblock)
                        if tm:
                            prop_types[key] = tm.group(1)
                        em = re.search(r'"enum"\s*:\s*\[([^\]]*)\]', vblock, re.DOTALL)
                        if em:
                            evals = re.findall(r'"([^"\\]+)"', em.group(1))
                            if evals:
                                prop_enums[key] = evals
                i = j
        i += 1
    return sorted(set(keys)), prop_types, prop_enums


def _extract_schema_from_params_block(params_block: str, *, additional_properties: bool = False) -> Dict[str, Any]:
    props: List[str] = []
    prop_types: Dict[str, str] = {}
    prop_enums: Dict[str, List[str]] = {}
    pm = re.search(r'"properties"\s*:\s*\{', params_block)
    if pm:
        props_block = _extract_balanced_braces(params_block, pm.end() - 1)
        props, prop_types, prop_enums = _parse_property_details(props_block)
    req = _parse_top_level_required(params_block)
    out: Dict[str, Any] = {
        "properties": props,
        "required": req,
        "additional_properties": additional_properties,
    }
    if prop_types:
        out["property_types"] = {k: prop_types[k] for k in sorted(prop_types)}
    if prop_enums:
        out["property_enums"] = {k: prop_enums[k] for k in sorted(prop_enums)}
    return out


def _extract_openai_function_schemas(src: str) -> Dict[str, Dict[str, Any]]:
    """Extract per-tool parameter schemas from OpenAI/FunctionGemma `json!({...})` tool declarations."""
    schemas: Dict[str, Dict[str, Any]] = {}
    for m in re.finditer(r'"type"\s*:\s*"function"\s*,\s*"function"\s*:\s*\{', src, re.DOTALL):
        fn_block = _extract_balanced_braces(src, m.end() - 1)
        if not fn_block:
            continue
        nm = re.search(r'"name"\s*:\s*"([a-z0-9_]+)"', fn_block)
        if not nm:
            continue
        tname = nm.group(1)
        pm = re.search(r'"parameters"\s*:\s*\{', fn_block)
        if not pm:
            spec: Dict[str, Any] = {"properties": [], "required": [], "additional_properties": False}
        else:
            params_block = _extract_balanced_braces(fn_block, pm.end() - 1)
            spec = _extract_schema_from_params_block(params_block, additional_properties=False)
        existing = schemas.get(tname)
        if existing is None or len(spec["properties"]) > len(existing["properties"]):
            schemas[tname] = spec
    return schemas


def _extract_rust_str_array_const(src: str, const_name: str) -> List[str]:
    m = re.search(
        rf"pub\s+const\s+{re.escape(const_name)}\s*:\s*&\[&str(?:;\s*\d+)?\]\s*=\s*&\[(.*?)\];",
        src,
        re.DOTALL,
    )
    if not m:
        return []
    return list(dict.fromkeys(re.findall(r'"([^"]+)"', m.group(1))))


def _extract_voice_router_tool_decl_schemas(src: str) -> Dict[str, Dict[str, Any]]:
    """Extract `tool_decl("name", "desc", json!({ ... }))` schemas from `voice_router.rs`."""
    schemas: Dict[str, Dict[str, Any]] = {}
    for m in re.finditer(r'tool_decl\(\s*"([a-z0-9_]+)"\s*,', src):
        tname = m.group(1)
        tail = src[m.end() : m.end() + 4000]
        jm = re.search(r'(?:serde_json::)?json!\s*\(\s*\{', tail)
        if not jm:
            continue
        params_block = _extract_balanced_braces(tail, jm.end() - 1)
        if not params_block:
            continue
        schemas[tname] = _extract_schema_from_params_block(params_block, additional_properties=True)
    return schemas


def extract_live_boot_registry(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    chat_path = repo_root / "src" / "boot" / "chat.rs"
    scout_path = repo_root / "src" / "boot" / "endpoint_scout.rs"
    if not chat_path.is_file():
        return {
            "source": "src/boot/chat.rs",
            "exists": False,
            "sha256": None,
            "count": 0,
            "tools": [],
            "schemas_exported_count": 0,
            "tool_schemas": {},
        }
    src = _strip_cfg_test(chat_path.read_text(encoding="utf-8"))
    schemas = _extract_openai_function_schemas(src)
    scout_sha: Optional[str] = None
    if scout_path.is_file() and "select_endpoint_tool_declaration_json" in src:
        scout_src = _strip_cfg_test(scout_path.read_text(encoding="utf-8"))
        scout_sha = _sha256_file(scout_path)
        m_fn = re.search(r"pub\s+fn\s+select_endpoint_tool_declaration_json\s*\([^)]*\)\s*->[^{]*\{", scout_src)
        if m_fn:
            fn_body = _extract_balanced_braces(scout_src, m_fn.end() - 1)
            for tname, tspec in _extract_openai_function_schemas(fn_body).items():
                schemas.setdefault(tname, tspec)
    tools = sorted(schemas.keys())
    return {
        "source": "src/boot/chat.rs+src/boot/endpoint_scout.rs",
        "exists": True,
        "sha256": _sha256_file(chat_path),
        "endpoint_scout_sha256": scout_sha,
        "count": len(tools),
        "tools": tools,
        "schemas_exported_count": len(schemas),
        "tool_schemas": {t: schemas[t] for t in tools},
    }


def extract_live_mobile_registry(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    grammar_path = repo_root / "crates" / "selfware-mobile" / "src" / "grammar.rs"
    voice_router_path = repo_root / "crates" / "selfware-mobile" / "src" / "voice_router.rs"
    if not grammar_path.is_file():
        return {
            "source": "crates/selfware-mobile/src/grammar.rs",
            "exists": False,
            "sha256": None,
            "count": 0,
            "tools": [],
            "refusal_codes": [],
            "schemas_exported_count": 0,
            "tool_schemas": {},
        }
    src = _strip_cfg_test(grammar_path.read_text(encoding="utf-8"))
    tools = sorted(_extract_rust_str_array_const(src, "CANONICAL_FG_32_TOOLS"))
    refusals = sorted(_extract_rust_str_array_const(src, "CANONICAL_FG_13_REFUSAL_CODES"))
    dh2_kv_tools = set(_extract_rust_str_array_const(src, "CANONICAL_FG_DH2_KV_TOOLS"))
    dh2_kv_keys = sorted(_extract_rust_str_array_const(src, "CANONICAL_FG_DH2_KV_KEYS"))
    dh2_kv_precisions = _extract_rust_str_array_const(src, "CANONICAL_FG_DH2_KV_PRECISIONS")
    archetypes = _extract_rust_str_array_const(src, "CANONICAL_FG_100_ARCHETYPES")
    palettes = _extract_rust_str_array_const(src, "CANONICAL_FG_PALETTES")
    surface_materials = _extract_rust_str_array_const(src, "CANONICAL_FG_SURFACE_MATERIALS")
    font_pairs = _extract_rust_str_array_const(src, "CANONICAL_FG_FONT_PAIRS")
    densities = _extract_rust_str_array_const(src, "CANONICAL_FG_DENSITIES")
    radii = _extract_rust_str_array_const(src, "CANONICAL_FG_RADII")
    color_tunes = _extract_rust_str_array_const(src, "CANONICAL_FG_COLOR_TUNES")
    object_actions = _extract_rust_str_array_const(src, "CANONICAL_FG_OBJECT_ACTIONS")
    semantic_slots = _extract_rust_str_array_const(src, "CANONICAL_FG_SEMANTIC_SLOTS")
    device_features = _extract_rust_str_array_const(src, "CANONICAL_FG_DEVICE_FEATURES")
    device_groups = _extract_rust_str_array_const(src, "CANONICAL_FG_12_DEVICE_GROUPS")

    voice_router_sha: Optional[str] = None
    voice_schemas: Dict[str, Dict[str, Any]] = {}
    if voice_router_path.is_file():
        voice_router_sha = _sha256_file(voice_router_path)
        vr_src = _strip_cfg_test(voice_router_path.read_text(encoding="utf-8"))
        m_core = re.search(r"fn\s+core_mobile_tool_decls\s*\(\s*\)\s*->[^{]*\{", vr_src)
        if m_core:
            core_body = _extract_balanced_braces(vr_src, m_core.end() - 1)
            voice_schemas = _extract_voice_router_tool_decl_schemas(core_body)

    # Parse exact GBNF keys for `recall_app_archetype` and `sculpt_ui_surface` directly from `grammar.rs`
    gbnf_fn_m = re.search(r"pub\s+fn\s+build_functiongemma_v5_strict_gbnf\s*\([^)]*\)\s*->[^{]*\{", src)
    gbnf_body = _extract_balanced_braces(src, gbnf_fn_m.end() - 1) if gbnf_fn_m else ""
    recall_req_keys = ["archetype", "archetype_id"]
    recall_opt_m = re.search(r"recall-opt-arg ::=(.*?)\\n", gbnf_body)
    recall_opt_keys = sorted(
        set(re.findall(r'\\"([a-z0-9_]+):<escape>\\"', recall_opt_m.group(1)))
        | set(re.findall(r'\\"([a-z0-9_]+)\\"\s*(?:\)|\||\\")', recall_opt_m.group(1)))
    ) if recall_opt_m else []
    recall_props = sorted(set(recall_req_keys) | set(recall_opt_keys))

    sculpt_m = re.search(r"sculpt-arg ::=(.*?)\\n", gbnf_body)
    sculpt_props = sorted(
        set(re.findall(r'\\"([a-z0-9_]+):(?:<escape>)?\\"', sculpt_m.group(1)))
        | set(re.findall(r'\\"([a-z0-9_]+)\\"\s*(?:\)|\||\\")', sculpt_m.group(1)))
    ) if sculpt_m else []

    shared_ui_enums: Dict[str, List[str]] = {
        "palette": palettes,
        "surface_material": surface_materials,
        "color_tune": color_tunes,
        "font_pair": font_pairs,
        "density": densities,
        "radius": radii,
        "device_feature": device_features,
        "device_group": device_groups,
        "kv_precision": dh2_kv_precisions,
        "object_action": object_actions,
        "selected_slot": semantic_slots,
        "relative_to_slot": semantic_slots,
    }

    recall_prop_types: Dict[str, str] = {k: "string" for k in recall_props}
    sculpt_prop_types: Dict[str, str] = {
        k: ("number" if k == "font_scale_delta" else ("boolean" if k == "tabular_nums" else "string"))
        for k in sculpt_props
    }

    tool_schemas: Dict[str, Dict[str, Any]] = {}
    for tname in tools:
        if tname == "recall_app_archetype":
            tool_schemas[tname] = {
                "schema_source": "grammar.rs:strict_gbnf_closed",
                "properties": recall_props,
                "required": [],
                "required_one_of": list(recall_req_keys),
                "min_args": 1,
                "additional_properties": False,
                "property_types": recall_prop_types,
                "property_enums": {
                    k: shared_ui_enums[k] for k in recall_props if k in shared_ui_enums
                },
                "property_patterns": (
                    {"color_tune": r"^#[0-9A-Fa-f]{6}$"} if "color_tune" in recall_props else {}
                ),
            }
        elif tname == "sculpt_ui_surface":
            tool_schemas[tname] = {
                "schema_source": "grammar.rs:strict_gbnf_closed",
                "properties": sculpt_props,
                "required": [],
                "min_args": 1,
                "additional_properties": False,
                "property_types": sculpt_prop_types,
                "property_enums": {
                    k: shared_ui_enums[k] for k in sculpt_props if k in shared_ui_enums
                },
                "property_patterns": (
                    {"color_tune": r"^#[0-9A-Fa-f]{6}$"} if "color_tune" in sculpt_props else {}
                ),
            }
        elif tname in voice_schemas:
            vspec = dict(voice_schemas[tname])
            vspec["schema_source"] = "grammar.rs+voice_router.rs:core_mobile_tool_decls"
            vspec["dh2_kv_keys_enforced"] = list(dh2_kv_keys)
            vspec["dh2_kv_precisions"] = list(dh2_kv_precisions)
            tool_schemas[tname] = vspec
        elif tname in dh2_kv_tools:
            tool_schemas[tname] = {
                "schema_source": "grammar.rs:strict_gbnf_dh2",
                "properties": list(dh2_kv_keys),
                "required": [],
                "min_args": 1,
                "additional_properties": True,
                "property_enums": {k: list(dh2_kv_precisions) for k in dh2_kv_keys},
            }
        else:
            tool_schemas[tname] = {
                "schema_source": "grammar.rs:strict_gbnf_kv_safe",
                "properties": list(dh2_kv_keys),
                "required": [],
                "min_args": 0,
                "additional_properties": True,
                "property_enums": {k: list(dh2_kv_precisions) for k in dh2_kv_keys},
            }

    return {
        "source": "crates/selfware-mobile/src/grammar.rs+crates/selfware-mobile/src/voice_router.rs",
        "exists": True,
        "sha256": _sha256_file(grammar_path),
        "voice_router_sha256": voice_router_sha,
        "count": len(tools),
        "tools": tools,
        "refusal_codes_count": len(refusals),
        "refusal_codes": refusals,
        "gbnf_closed_enums": {
            "archetypes_count": len(archetypes),
            "dh2_kv_tools": sorted(dh2_kv_tools),
            "dh2_kv_keys": dh2_kv_keys,
            "dh2_kv_precisions": dh2_kv_precisions,
            "palettes": palettes,
            "surface_materials": surface_materials,
            "font_pairs": font_pairs,
            "densities": densities,
            "radii": radii,
            "color_tunes": color_tunes,
            "object_actions": object_actions,
            "semantic_slots": semantic_slots,
            "device_features": device_features,
            "device_groups": device_groups,
        },
        "schemas_exported_count": len(tool_schemas),
        "tool_schemas": tool_schemas,
    }


def extract_live_desktop_registry(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    tools_dir = repo_root / "src" / "tools"
    if not tools_dir.is_dir():
        return {
            "source": "src/tools/**/*.rs",
            "exists": False,
            "files_scanned": 0,
            "tree_sha256": None,
            "count": 0,
            "tools": [],
            "tool_sources": {},
            "schemas_exported_count": 0,
            "tool_schemas": {},
        }
    tool_sources: Dict[str, str] = {}
    file_hashes: Dict[str, str] = {}
    for rs in sorted(tools_dir.rglob("*.rs")):
        rel = rs.relative_to(repo_root).as_posix()
        digest = _sha256_file(rs)
        if digest:
            file_hashes[rel] = digest
        txt = _strip_cfg_test(rs.read_text(encoding="utf-8"))
        for m_impl in re.finditer(
            r"impl\s+(?:crate::tools::)?Tool\s+for\s+\w+\s*\{(.*?)"
            r"fn\s+name\s*\(\s*&self\s*\)\s*->\s*&(?:static\s+)?str\s*\{\s*\"([a-z0-9_]+)\"",
            txt,
            re.DOTALL,
        ):
            tname = m_impl.group(2)
            tool_sources.setdefault(tname, rel)
    tools = sorted(tool_sources.keys())
    desktop_schemas = extract_live_desktop_tool_schemas(repo_root)
    ordered_schemas = {k: desktop_schemas[k] for k in tools if k in desktop_schemas}
    return {
        "source": "src/tools/**/*.rs",
        "exists": True,
        "files_scanned": len(file_hashes),
        "tree_sha256": _canonical_json_sha256(file_hashes),
        "count": len(tools),
        "tools": tools,
        "tool_sources": {k: tool_sources[k] for k in tools},
        "schemas_exported_count": len(ordered_schemas),
        "tool_schemas": ordered_schemas,
    }


def _extract_balanced_braces(text: str, start: int) -> str:
    depth = 0
    in_str = False
    esc = False
    for i in range(start, len(text)):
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
                    return text[start : i + 1]
    return ""


def _parse_top_level_object_keys(obj_block: str) -> List[str]:
    keys: List[str] = []
    d = 0
    ins = False
    esc = False
    i = 0
    n = len(obj_block)
    while i < n:
        ch = obj_block[i]
        if ins:
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                ins = False
        else:
            if ch == "{":
                d += 1
            elif ch == "}":
                d -= 1
            elif ch == '"' and d == 1:
                j = i + 1
                while j < n and obj_block[j] != '"':
                    if obj_block[j] == "\\":
                        j += 2
                    else:
                        j += 1
                key = obj_block[i + 1 : j]
                k = j + 1
                while k < n and obj_block[k] in " \t\r\n":
                    k += 1
                if k < n and obj_block[k] == ":":
                    keys.append(key)
                i = j
        i += 1
    return sorted(set(keys))


def _parse_top_level_required(schema_obj_block: str) -> List[str]:
    d = 0
    ins = False
    esc = False
    i = 0
    n = len(schema_obj_block)
    while i < n:
        ch = schema_obj_block[i]
        if ins:
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                ins = False
        else:
            if ch == "{":
                d += 1
            elif ch == "}":
                d -= 1
            elif ch == '"' and d == 1:
                j = i + 1
                while j < n and schema_obj_block[j] != '"':
                    if schema_obj_block[j] == "\\":
                        j += 2
                    else:
                        j += 1
                key = schema_obj_block[i + 1 : j]
                if key == "required":
                    k = j + 1
                    while k < n and schema_obj_block[k] in " \t\r\n:":
                        k += 1
                    if k < n and schema_obj_block[k] == "[":
                        end_b = schema_obj_block.find("]", k)
                        if end_b != -1:
                            return sorted(set(re.findall(r'"([a-zA-Z0-9_]+)"', schema_obj_block[k : end_b + 1])))
                i = j
        i += 1
    return []


def extract_live_desktop_tool_schemas(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Dict[str, Any]]:
    """Extract top-level `properties`, `required`, `property_types`, and `property_enums` for every live `src/tools/**/*.rs` Tool."""
    tools_dir = repo_root / "src" / "tools"
    if not tools_dir.is_dir():
        return {}
    schemas: Dict[str, Dict[str, Any]] = {}
    for rs in sorted(tools_dir.rglob("*.rs")):
        txt = _strip_cfg_test(rs.read_text(encoding="utf-8"))
        helpers: Dict[str, str] = {}
        for hm in re.finditer(r"fn\s+(\w+_schema)\s*\(\s*\)\s*->\s*(?:serde_json::)?Value\s*\{", txt):
            helpers[hm.group(1)] = _extract_balanced_braces(txt, hm.end() - 1)
        for m in re.finditer(
            r"impl\s+(?:crate::tools::)?Tool\s+for\s+\w+\s*\{(.*?)"
            r"fn\s+name\s*\(\s*&self\s*\)\s*->\s*&(?:static\s+)?str\s*\{\s*\"([a-z0-9_]+)\"",
            txt,
            re.DOTALL,
        ):
            tname = m.group(2)
            tail = txt[m.end() : m.end() + 8000]
            sm = re.search(r"fn\s+schema\s*\(\s*&self\s*\)\s*->\s*(?:serde_json::)?Value\s*\{", tail)
            if not sm:
                continue
            body = _extract_balanced_braces(txt, m.end() + sm.end() - 1)
            for hname, hbody in helpers.items():
                if f"{hname}()" in body:
                    body = hbody
                    break
            props: List[str] = []
            prop_types: Dict[str, str] = {}
            prop_enums: Dict[str, List[str]] = {}
            req: List[str] = []
            jm = re.search(r"(?:serde_json::)?json!\s*\(\s*\{", body)
            if jm:
                root_obj = _extract_balanced_braces(body, jm.end() - 1)
                pm = re.search(r'"properties"\s*:\s*\{', root_obj)
                if pm:
                    props, prop_types, prop_enums = _parse_property_details(
                        _extract_balanced_braces(root_obj, pm.end() - 1)
                    )
                req = _parse_top_level_required(root_obj)
            # Also support imperative `props.insert("key".to_string(), ...)` builders (e.g. computer_screen)
            inserted = re.findall(r'props\.insert\(\s*"([a-zA-Z0-9_]+)"', body)
            if inserted:
                props = sorted(set(props) | set(inserted))
                if not req:
                    rm_imp = re.search(r'"required"\s*:\s*\[([^\]]*)\]', body, re.DOTALL)
                    if rm_imp:
                        req = sorted(set(re.findall(r'"([a-zA-Z0-9_]+)"', rm_imp.group(1))))
            entry: Dict[str, Any] = {
                "properties": props,
                "required": req,
                "additional_properties": False,
            }
            if prop_types:
                entry["property_types"] = {k: prop_types[k] for k in sorted(prop_types)}
            if prop_enums:
                entry["property_enums"] = {k: prop_enums[k] for k in sorted(prop_enums)}
            schemas[tname] = entry
    return schemas


def build_live_tool_registry_snapshot(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    boot = extract_live_boot_registry(repo_root)
    mobile = extract_live_mobile_registry(repo_root)
    desktop = extract_live_desktop_registry(repo_root)
    union_tools = sorted(set(boot["tools"]) | set(mobile["tools"]) | set(desktop["tools"]))
    snapshot: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "git_head_sha": _git_head_sha(repo_root),
        "live_union_count": len(union_tools),
        "live_union_tools": union_tools,
        "surfaces": {
            "boot": boot,
            "mobile_strict_grammar": mobile,
            "desktop_cli": desktop,
        },
    }
    snapshot["snapshot_sha256"] = _canonical_json_sha256(
        {
            k: v
            for k, v in snapshot.items()
            if k not in ("generated_at_utc", "git_head_sha", "snapshot_sha256")
        }
    )
    return snapshot


def validate_tool_call_args_against_schema(
    tool_name: str,
    args: Any,
    schema: Mapping[str, Any],
) -> List[str]:
    """Validate a single parsed tool call's arguments against an exported live Rust schema.

    Checks required keys, `required_one_of`, `additional_properties == False`, JSON
    `property_types`, and `property_enums` / `property_patterns` (accepting either a closed
    enum token OR a matching grammar pattern such as `#RRGGBB` hex colors for `color_tune`).
    """
    errors: List[str] = []
    if not isinstance(args, Mapping):
        return [f"non_object_args:{tool_name}"]
    if not isinstance(schema, Mapping) or not schema:
        return errors

    for rk in schema.get("required") or []:
        if rk not in args:
            errors.append(f"missing_required_arg:{tool_name}:{rk}")
        else:
            rv = args.get(rk)
            if rv is None or (isinstance(rv, str) and not rv.strip()):
                errors.append(f"empty_required_arg:{tool_name}:{rk}")

    req_one_of = list(schema.get("required_one_of") or [])
    if req_one_of and not any(
        k in args and args.get(k) is not None and (not isinstance(args.get(k), str) or bool(str(args.get(k)).strip()))
        for k in req_one_of
    ):
        errors.append(f"missing_required_one_of:{tool_name}:{req_one_of}")

    min_args = int(schema.get("min_args") or 0)
    if min_args > 0 and len(args) < min_args:
        errors.append(f"insufficient_arg_count:{tool_name}:min={min_args}:got={len(args)}")

    if schema.get("additional_properties") is False:
        allowed_props = set(schema.get("properties") or [])
        for k in sorted(args.keys()):
            if k not in allowed_props:
                errors.append(f"unknown_arg:{tool_name}:{k}")

    ptypes = schema.get("property_types") if isinstance(schema.get("property_types"), Mapping) else {}
    penums = schema.get("property_enums") if isinstance(schema.get("property_enums"), Mapping) else {}
    ppatterns = schema.get("property_patterns") if isinstance(schema.get("property_patterns"), Mapping) else {}

    for k, v in args.items():
        if v is None:
            continue
        et = str(ptypes.get(k) or "").strip().lower()
        if et == "string" and not isinstance(v, str):
            errors.append(f"arg_type_mismatch:{tool_name}:{k}:expected_string_got_{type(v).__name__}")
        elif et == "integer" and (isinstance(v, bool) or not isinstance(v, int)):
            errors.append(f"arg_type_mismatch:{tool_name}:{k}:expected_integer_got_{type(v).__name__}")
        elif et == "number" and (isinstance(v, bool) or not isinstance(v, (int, float))):
            errors.append(f"arg_type_mismatch:{tool_name}:{k}:expected_number_got_{type(v).__name__}")
        elif et == "boolean" and not isinstance(v, bool):
            errors.append(f"arg_type_mismatch:{tool_name}:{k}:expected_boolean_got_{type(v).__name__}")
        elif et == "array" and not isinstance(v, list):
            errors.append(f"arg_type_mismatch:{tool_name}:{k}:expected_array_got_{type(v).__name__}")
        elif et == "object" and not isinstance(v, Mapping):
            errors.append(f"arg_type_mismatch:{tool_name}:{k}:expected_object_got_{type(v).__name__}")

        allowed_enum = penums.get(k) if isinstance(penums.get(k), list) and penums.get(k) else None
        pattern = ppatterns.get(k) if isinstance(ppatterns.get(k), str) and ppatterns.get(k) else None
        if allowed_enum is not None or pattern is not None:
            val_s = str(v)
            in_enum = allowed_enum is not None and val_s in [str(x) for x in allowed_enum]
            in_pattern = pattern is not None and bool(re.fullmatch(pattern, val_s))
            if not (in_enum or in_pattern):
                errors.append(f"arg_enum_or_pattern_mismatch:{tool_name}:{k}:{val_s[:40]}")
    return errors


def export_live_tool_registries(
    repo_root: Path = REPO_ROOT_DEFAULT,
    out_path: Path = DEFAULT_OUT_PATH,
) -> Dict[str, Any]:
    snap = build_live_tool_registry_snapshot(repo_root)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = out_path.parent / f".{out_path.name}.tmp"
    tmp_path.write_text(json.dumps(snap, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    tmp_path.replace(out_path)
    return snap


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Export live per-surface Rust tool registries for FunctionGemma parity")
    ap.add_argument("--repo-root", type=Path, default=REPO_ROOT_DEFAULT)
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT_PATH)
    ap.add_argument("--check", action="store_true", help="Fail closed if --out does not match live Rust source")
    args = ap.parse_args(argv)

    repo_root = args.repo_root.resolve()
    out_path = args.out.resolve()
    snap = build_live_tool_registry_snapshot(repo_root)
    if args.check:
        if not out_path.is_file():
            print(f"[live_registry_export] MISSING snapshot: {out_path}")
            return 1
        existing = json.loads(out_path.read_text(encoding="utf-8"))
        if existing.get("snapshot_sha256") != snap["snapshot_sha256"]:
            print(
                f"[live_registry_export] DRIFT: snapshot={existing.get('snapshot_sha256')} "
                f"!= live={snap['snapshot_sha256']}"
            )
            return 1
        print(
            f"[live_registry_export] OK: live_union={snap['live_union_count']} "
            f"(boot={snap['surfaces']['boot']['count']}, "
            f"mobile={snap['surfaces']['mobile_strict_grammar']['count']}, "
            f"desktop={snap['surfaces']['desktop_cli']['count']})"
        )
        return 0

    export_live_tool_registries(repo_root, out_path)
    print(
        f"[live_registry_export] Wrote {out_path} (live_union={snap['live_union_count']}, "
        f"boot={snap['surfaces']['boot']['count']}, "
        f"mobile={snap['surfaces']['mobile_strict_grammar']['count']}, "
        f"desktop={snap['surfaces']['desktop_cli']['count']}, "
        f"sha256={snap['snapshot_sha256'][:16]})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
