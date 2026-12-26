#!/usr/bin/env python3
"""HEAD-bound FunctionGemma Training SBOM & Live-Registry Schema Parity Auditor.

Extracts live tool registries directly from Rust source (`src/boot/chat.rs`,
`src/tools/**/*.rs`, `crates/selfware-mobile/src/grammar.rs`), compares them
against the unified v7 training catalog, audits cross-surface KV defaults and
`models/boot-assistant-ft/functiongemma_release_manifest.json`, and emits a
HEAD-bound Training SBOM (`selfware.functiongemma_training_sbom.v1`).

Pure Python 3.9+ standard library only (zero third-party dependencies).
Honesty contract (`AGENTS.md` Rules 3 & 4): never reports parity or promotion
readiness as green when live Rust surfaces diverge, when artifacts/tests are
missing, or when the release manifest is unsigned configuration guidance.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple

SCHEMA_VERSION = "selfware.functiongemma_training_sbom.v1"
REPO_ROOT_DEFAULT = Path(__file__).resolve().parents[1]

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


def _run_git(repo_root: Path, args: Sequence[str]) -> Tuple[int, str]:
    try:
        proc = subprocess.run(
            ["git", "-C", str(repo_root), *args],
            capture_output=True,
            text=True,
            env=_safe_git_env(),
            timeout=10,
            check=False,
        )
        return proc.returncode, proc.stdout.strip()
    except Exception:
        return 1, ""


def get_git_provenance(repo_root: Path) -> Dict[str, Any]:
    rc_head, head_sha = _run_git(repo_root, ["rev-parse", "HEAD"])
    rc_stat, porcelain = _run_git(repo_root, ["status", "--porcelain"])
    valid_head = bool(rc_head == 0 and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", head_sha.lower()))
    return {
        "git_head_sha": head_sha.lower() if valid_head else None,
        "git_head_verified": valid_head,
        "git_tree_dirty": bool(porcelain) if rc_stat == 0 else None,
    }


def _strip_cfg_test(src: str) -> str:
    m = re.search(r"^\s*#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+tests\b", src, re.MULTILINE)
    return src[: m.start()] if m else src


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


def extract_live_boot_tools(repo_root: Path) -> Dict[str, Any]:
    chat_path = repo_root / "src" / "boot" / "chat.rs"
    scout_path = repo_root / "src" / "boot" / "endpoint_scout.rs"
    if not chat_path.is_file():
        return {"source": str(chat_path), "exists": False, "sha256": None, "count": 0, "tools": []}
    src = _strip_cfg_test(chat_path.read_text(encoding="utf-8"))
    tools_set = set(
        re.findall(
            r'"type"\s*:\s*"function"\s*,\s*"function"\s*:\s*\{\s*"name"\s*:\s*"([a-z0-9_]+)"',
            src,
            re.DOTALL,
        )
    )
    scout_sha: Optional[str] = None
    if scout_path.is_file() and "select_endpoint_tool_declaration_json" in src:
        scout_src = _strip_cfg_test(scout_path.read_text(encoding="utf-8"))
        scout_sha = _sha256_file(scout_path)
        m_fn = re.search(r"pub\s+fn\s+select_endpoint_tool_declaration_json\s*\([^)]*\)\s*->[^{]*\{", scout_src)
        if m_fn:
            fn_body = _extract_balanced_braces(scout_src, m_fn.end() - 1)
            tools_set.update(
                re.findall(
                    r'"type"\s*:\s*"function"\s*,\s*"function"\s*:\s*\{\s*"name"\s*:\s*"([a-z0-9_]+)"',
                    fn_body,
                    re.DOTALL,
                )
            )
    tools = sorted(tools_set)
    return {
        "source": "src/boot/chat.rs+src/boot/endpoint_scout.rs",
        "exists": True,
        "sha256": _sha256_file(chat_path),
        "endpoint_scout_sha256": scout_sha,
        "count": len(tools),
        "tools": tools,
    }


def extract_live_mobile_strict_tools(repo_root: Path) -> Dict[str, Any]:
    grammar_path = repo_root / "crates" / "selfware-mobile" / "src" / "grammar.rs"
    if not grammar_path.is_file():
        return {"source": str(grammar_path), "exists": False, "sha256": None, "tools": []}
    src = grammar_path.read_text(encoding="utf-8")
    m = re.search(
        r"pub const CANONICAL_FG_32_TOOLS\s*:\s*&\[&str;\s*\d+\]\s*=\s*&\[(.*?)\];",
        src,
        re.DOTALL,
    )
    tools = sorted(set(re.findall(r'"([a-z0-9_]+)"', m.group(1)))) if m else []
    return {
        "source": "crates/selfware-mobile/src/grammar.rs",
        "exists": True,
        "sha256": _sha256_file(grammar_path),
        "count": len(tools),
        "tools": tools,
    }


def extract_live_desktop_cli_tools(repo_root: Path) -> Dict[str, Any]:
    tools_dir = repo_root / "src" / "tools"
    if not tools_dir.is_dir():
        return {"source": "src/tools", "exists": False, "tree_sha256": None, "tools": []}
    tools = set()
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
            tools.add(m_impl.group(2))
    sorted_tools = sorted(tools)
    return {
        "source": "src/tools/**/*.rs",
        "exists": True,
        "files_scanned": len(file_hashes),
        "tree_sha256": _canonical_json_sha256(file_hashes),
        "count": len(sorted_tools),
        "tools": sorted_tools,
    }


def _load_module(name: str, path: Path) -> Any:
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load Python module {name} from {path}")
    mod = importlib.util.module_from_spec(spec)
    scripts_dir = str(path.parent)
    added = False
    if scripts_dir not in sys.path:
        sys.path.insert(0, scripts_dir)
        added = True
    try:
        spec.loader.exec_module(mod)
    finally:
        if added:
            try:
                sys.path.remove(scripts_dir)
            except ValueError:
                pass
    return mod


_CALL_TOOL_RE = re.compile(r"<start_function_call>call:([a-z0-9_]+)\{")


def _audit_on_disk_dataset_live_parity(
    data_dir: Path,
    *,
    live_boot_set: set,
    live_mobile_set: set,
    live_desktop_set: set,
    live_union_set: set,
    repo_root: Optional[Path] = None,
    live_snap: Optional[Dict[str, Any]] = None,
    exp_mod: Optional[Any] = None,
) -> Dict[str, Any]:
    train_p = data_dir / "train_unified_mlx.jsonl"
    valid_p = data_dir / "valid_unified_mlx.jsonl"
    dpo_p = data_dir / "dpo_unified.jsonl"
    if not train_p.is_file():
        return {
            "dataset_on_disk_audited": False,
            "data_dir": str(data_dir),
            "dataset_parity_ok": True,
            "non_live_tool_calls": 0,
            "non_live_tools_found": [],
            "surface_isolation_violations": 0,
            "covered_live_tools_count": 0,
            "missing_live_tools_count": 0,
            "missing_live_tools": [],
            "missing_required_args": 0,
            "arg_type_errors": 0,
            "arg_enum_or_pattern_errors": 0,
        }

    covered_tools = set()
    non_live_calls = 0
    non_live_tools = set()
    surface_violations = 0
    missing_required_args = 0
    arg_type_errors = 0
    arg_enum_or_pattern_errors = 0

    hp_mod = None
    if repo_root is not None and live_snap is not None and exp_mod is not None:
        hp_path = repo_root / "scripts" / "bench_model_intent_honeypots.py"
        if hp_path.is_file():
            try:
                hp_mod = _load_module("_audit_hp_parser", hp_path)
            except Exception:
                hp_mod = None
    surf_schemas: Dict[str, Dict[str, Dict[str, Any]]] = {}
    if live_snap is not None:
        for s_name in ("boot", "mobile_strict_grammar", "desktop_cli"):
            surf_schemas[s_name] = dict(((live_snap.get("surfaces") or {}).get(s_name) or {}).get("tool_schemas") or {})

    def _schema_for_track(track_name: str, tname: str) -> Optional[Dict[str, Any]]:
        if track_name == "boot_26":
            order = ("boot", "desktop_cli", "mobile_strict_grammar")
        elif track_name == "mobile_32":
            order = ("mobile_strict_grammar", "boot", "desktop_cli")
        elif track_name in ("desktop_live_120", "v7_coding_device", "root_cli_fg_reverse"):
            order = ("desktop_cli", "boot", "mobile_strict_grammar")
        else:
            order = ("boot", "mobile_strict_grammar", "desktop_cli")
        for s_name in order:
            sc = surf_schemas.get(s_name, {}).get(tname)
            if sc:
                return sc
        return None

    dpo_valid_p = data_dir / "dpo_valid_unified.jsonl"
    dpo_files = {dpo_p, dpo_valid_p}
    for fp, field_name in (
        (train_p, "completion"),
        (valid_p, "completion"),
        (dpo_p, "chosen"),
        (dpo_valid_p, "chosen"),
    ):
        if not fp.is_file():
            continue
        is_dpo = fp in dpo_files
        for ln in fp.read_text(encoding="utf-8").splitlines():
            s = ln.strip()
            if not s:
                continue
            obj = json.loads(s)
            txt = str(obj.get(field_name) or "")
            tools = _CALL_TOOL_RE.findall(txt)
            for t in tools:
                if t not in live_union_set:
                    non_live_calls += 1
                    non_live_tools.add(t)
                elif not is_dpo:
                    covered_tools.add(t)
            if hp_mod is not None and exp_mod is not None and ("<start_function_call>" in txt or "call:" in txt):
                ctrack = str(obj.get("corpus_track") or obj.get("track") or "")
                parsed_calls = hp_mod.parse_all_tool_calls({"content": txt})
                if not parsed_calls and ("<start_function_call>" in txt or "call:" in txt):
                    arg_type_errors += 1
                for tname, targs in parsed_calls:
                    sc = _schema_for_track(ctrack, tname)
                    if not sc:
                        continue
                    for err in exp_mod.validate_tool_call_args_against_schema(tname, targs, sc):
                        if err.startswith(("missing_required_arg:", "empty_required_arg:", "missing_required_one_of:")):
                            missing_required_args += 1
                        elif err.startswith(("arg_type_mismatch:", "arg_type_error:", "non_object_args:")):
                            arg_type_errors += 1
                        elif err.startswith(("arg_enum_or_pattern_mismatch:", "arg_enum_or_pattern_error:")):
                            arg_enum_or_pattern_errors += 1

    surface_specs = (
        ("surfaces/boot_train_mlx.jsonl", live_boot_set),
        ("surfaces/boot_valid_mlx.jsonl", live_boot_set),
        ("surfaces/mobile_32_train_mlx.jsonl", live_mobile_set),
        ("surfaces/mobile_32_valid_mlx.jsonl", live_mobile_set),
        ("surfaces/desktop_cli_train_mlx.jsonl", live_desktop_set),
        ("surfaces/desktop_cli_valid_mlx.jsonl", live_desktop_set),
    )
    surface_files_checked = 0
    for rel_sf, allowed_set in surface_specs:
        sfp = data_dir / rel_sf
        if not sfp.is_file():
            continue
        surface_files_checked += 1
        for ln in sfp.read_text(encoding="utf-8").splitlines():
            s = ln.strip()
            if not s:
                continue
            obj = json.loads(s)
            for t in _CALL_TOOL_RE.findall(str(obj.get("completion") or "")):
                if t not in allowed_set:
                    surface_violations += 1

    missing_live = sorted(live_union_set - covered_tools)
    dataset_parity_ok = bool(
        non_live_calls == 0
        and surface_violations == 0
        and len(missing_live) == 0
        and surface_files_checked == len(surface_specs)
        and missing_required_args == 0
        and arg_type_errors == 0
        and arg_enum_or_pattern_errors == 0
    )
    return {
        "dataset_on_disk_audited": True,
        "data_dir": str(data_dir),
        "surface_files_checked": surface_files_checked,
        "non_live_tool_calls": non_live_calls,
        "non_live_tools_found": sorted(non_live_tools),
        "surface_isolation_violations": surface_violations,
        "covered_live_tools_count": len(covered_tools),
        "missing_live_tools_count": len(missing_live),
        "missing_live_tools": missing_live,
        "missing_required_args": missing_required_args,
        "arg_type_errors": arg_type_errors,
        "arg_enum_or_pattern_errors": arg_enum_or_pattern_errors,
        "dataset_parity_ok": dataset_parity_ok,
    }


def audit_live_registry_parity(repo_root: Path, *, data_dir: Optional[Path] = None) -> Dict[str, Any]:
    boot_live = extract_live_boot_tools(repo_root)
    mobile_live = extract_live_mobile_strict_tools(repo_root)
    desktop_live = extract_live_desktop_cli_tools(repo_root)

    curator_path = repo_root / "scripts" / "curate_unified_v7_dataset.py"
    curator_mod = _load_module("_audit_curate_v7", curator_path)

    train_boot_set = set(getattr(curator_mod, "BOOT_26_TOOLS_SET"))
    train_mobile_set = set(getattr(curator_mod, "EXTENDED_MOBILE_TOOLS_SET"))
    train_root_cli_set = set(getattr(curator_mod, "ROOT_CLI_TOOLS_SET"))
    train_unified_all_set = set(getattr(curator_mod, "TIER2_ALLOWED_TOOLS_SET"))

    live_boot_set = set(boot_live["tools"])
    live_mobile_set = set(mobile_live["tools"])
    live_desktop_set = set(desktop_live["tools"])
    live_union_set = live_boot_set | live_mobile_set | live_desktop_set

    boot_missing = sorted(live_boot_set - train_boot_set)
    boot_extra = sorted(train_boot_set - live_boot_set)
    mobile_missing = sorted(live_mobile_set - train_mobile_set)
    mobile_extra = sorted(train_mobile_set - live_mobile_set)
    mobile_extra_in_unified = sorted(train_unified_all_set - live_mobile_set)
    desktop_missing = sorted(live_desktop_set - train_unified_all_set)
    desktop_missing_from_root_cli_set = sorted(live_desktop_set - train_root_cli_set)
    desktop_extra_in_root_cli_set = sorted(train_root_cli_set - live_desktop_set)
    unified_missing_live = sorted(live_union_set - train_unified_all_set)
    unified_extra_non_live = sorted(train_unified_all_set - live_union_set)

    boot_parity = len(boot_missing) == 0 and len(boot_extra) == 0
    mobile_coverage_ok = len(mobile_missing) == 0
    mobile_exact_surface_match = len(mobile_missing) == 0 and len(mobile_extra) == 0
    desktop_coverage_ok = (
        len(desktop_missing) == 0
        and len(desktop_missing_from_root_cli_set) == 0
        and len(desktop_extra_in_root_cli_set) == 0
    )
    no_non_live_tools = len(unified_extra_non_live) == 0 and len(unified_missing_live) == 0

    # Verify committed `benchmarks/live_tool_registries_v1.json` snapshot freshness & per-surface argument schemas
    snapshot_path = repo_root / "benchmarks" / "live_tool_registries_v1.json"
    exporter_path = repo_root / "scripts" / "export_live_tool_registries.py"
    snapshot_fresh = False
    snapshot_sha256: Optional[str] = None
    live_snap: Optional[Dict[str, Any]] = None
    exp_mod: Optional[Any] = None
    if exporter_path.is_file():
        try:
            exp_mod = _load_module("_audit_live_reg_export", exporter_path)
            live_snap = exp_mod.build_live_tool_registry_snapshot(repo_root)
            if snapshot_path.is_file():
                disk_snap = json.loads(snapshot_path.read_text(encoding="utf-8"))
                snapshot_sha256 = disk_snap.get("snapshot_sha256")
                snapshot_fresh = bool(snapshot_sha256 and snapshot_sha256 == live_snap.get("snapshot_sha256"))
        except Exception:
            snapshot_fresh = False

    boot_schemas_cnt = int(((live_snap or {}).get("surfaces") or {}).get("boot", {}).get("schemas_exported_count", 0))
    mobile_schemas_cnt = int(
        ((live_snap or {}).get("surfaces") or {}).get("mobile_strict_grammar", {}).get("schemas_exported_count", 0)
    )
    desktop_schemas_cnt = int(
        ((live_snap or {}).get("surfaces") or {}).get("desktop_cli", {}).get("schemas_exported_count", 0)
    )
    all_live_tools_have_schemas = bool(
        live_snap is not None
        and boot_schemas_cnt == len(live_boot_set)
        and mobile_schemas_cnt == len(live_mobile_set)
        and desktop_schemas_cnt == len(live_desktop_set)
    )

    eff_data_dir = data_dir if data_dir is not None else (repo_root / "data" / "v7_unified")
    dataset_audit = _audit_on_disk_dataset_live_parity(
        eff_data_dir,
        live_boot_set=live_boot_set,
        live_mobile_set=live_mobile_set,
        live_desktop_set=live_desktop_set,
        live_union_set=live_union_set,
        repo_root=repo_root,
        live_snap=live_snap,
        exp_mod=exp_mod,
    )

    # Strict parity requires every live per-surface allowlist + exported argument schemas + live snapshot +
    # on-disk dataset (when present) to match live Rust registries 1:1 with zero non-live ghost tools.
    live_registry_parity_passed = bool(
        boot_live["exists"]
        and mobile_live["exists"]
        and desktop_live["exists"]
        and boot_parity
        and mobile_coverage_ok
        and mobile_exact_surface_match
        and desktop_coverage_ok
        and no_non_live_tools
        and all_live_tools_have_schemas
        and snapshot_fresh
        and dataset_audit["dataset_parity_ok"]
    )

    return {
        "curator_source": "scripts/curate_unified_v7_dataset.py",
        "curator_sha256": _sha256_file(curator_path),
        "live_registry_snapshot_path": "benchmarks/live_tool_registries_v1.json",
        "live_registry_snapshot_sha256": snapshot_sha256,
        "live_registry_snapshot_fresh": snapshot_fresh,
        "all_live_tools_have_schemas": all_live_tools_have_schemas,
        "unified_v7_catalog_count": len(train_unified_all_set),
        "live_union_count": len(live_union_set),
        "surfaces": {
            "boot": {
                "source": boot_live["source"],
                "sha256": boot_live["sha256"],
                "endpoint_scout_sha256": boot_live.get("endpoint_scout_sha256"),
                "live_count": len(live_boot_set),
                "schemas_exported_count": boot_schemas_cnt,
                "training_boot_set_count": len(train_boot_set),
                "missing_from_training": boot_missing,
                "extra_in_training": boot_extra,
                "parity_ok": boot_parity,
            },
            "mobile_strict_grammar": {
                "source": mobile_live["source"],
                "sha256": mobile_live["sha256"],
                "live_count": len(live_mobile_set),
                "schemas_exported_count": mobile_schemas_cnt,
                "training_mobile_ext_count": len(train_mobile_set),
                "missing_from_unified_v7": mobile_missing,
                "extra_in_mobile_track": mobile_extra,
                "unified_tools_outside_mobile_32_count": len(mobile_extra_in_unified),
                "exact_surface_match": mobile_exact_surface_match,
                "live_tools_covered_by_unified": mobile_coverage_ok,
            },
            "desktop_cli": {
                "source": desktop_live["source"],
                "tree_sha256": desktop_live.get("tree_sha256"),
                "files_scanned": desktop_live.get("files_scanned", 0),
                "live_count": len(live_desktop_set),
                "schemas_exported_count": desktop_schemas_cnt,
                "training_root_cli_set_count": len(train_root_cli_set),
                "missing_from_unified_v7_count": len(desktop_missing),
                "missing_from_unified_v7": desktop_missing,
                "missing_from_root_cli_set_count": len(desktop_missing_from_root_cli_set),
                "extra_in_root_cli_set_count": len(desktop_extra_in_root_cli_set),
                "live_tools_covered_by_unified": desktop_coverage_ok,
            },
        },
        "unified_missing_live_tools_count": len(unified_missing_live),
        "unified_missing_live_tools": unified_missing_live,
        "unified_extra_non_live_tools_count": len(unified_extra_non_live),
        "unified_extra_non_live_tools": unified_extra_non_live,
        "on_disk_dataset_audit": dataset_audit,
        "live_registry_parity_passed": live_registry_parity_passed,
    }


def audit_kv_policy_consistency(repo_root: Path) -> Dict[str, Any]:
    def _match_one(rel: str, pattern: str) -> Optional[str]:
        fp = repo_root / rel
        if not fp.is_file():
            return None
        m = re.search(pattern, fp.read_text(encoding="utf-8"), re.DOTALL)
        return m.group(1) if m else None

    engine_default = _match_one(
        "src/engine/kv_cache.rs",
        r"pub const DEFAULT_FALLBACK_KV_PRECISION:\s*KvPrecision\s*=\s*KvPrecision::(\w+);",
    )
    offline_fallback_kv = _match_one(
        "src/boot/offline_fallback.rs",
        r'"gemma3"\s*\|\s*"gemma"\s*\|\s*"functiongemma"\s*=>\s*\{.*?Some\(([^)]+)\)',
    )
    hf_hub_ollama_kv = _match_one(
        "src/boot/hf_hub.rs",
        r"async fn query_ollama_local_tags_at.*?let kv = kv_override\.unwrap_or\(KvPrecision::(\w+)\);",
    )
    state_machine_boot_kv = _match_one(
        "src/boot/state_machine.rs",
        r'model_id:\s*"boot-assistant".*?kv_precision:\s*KvPrecision::(\w+)',
    )
    mobile_router_const = _match_one(
        "crates/selfware-mobile/src/neural.rs",
        r"pub const ROUTER_KV_PRECISION:\s*KvPrecision\s*=\s*KvPrecision::(\w+);",
    )
    mobile_standby_default = _match_one(
        "crates/selfware-mobile/src/neural.rs",
        r"router_kv_precision:\s*KvPrecision::(\w+),",
    )

    root_cli_kv_consistent = (
        engine_default == "GsqQ4_0"
        and offline_fallback_kv in ("DEFAULT_FALLBACK_KV_PRECISION", "KvPrecision::GsqQ4_0")
        and hf_hub_ollama_kv == "GsqQ4_0"
        and state_machine_boot_kv == "GsqQ4_0"
    )
    all_surfaces_kv_consistent = bool(
        root_cli_kv_consistent
        and mobile_router_const == "GsqQ4_0"
        and mobile_standby_default == "GsqQ4_0"
    )
    return {
        "engine_default_fallback_kv": engine_default,
        "root_offline_fallback_gemma3_kv": offline_fallback_kv,
        "root_hf_hub_ollama_default_kv": hf_hub_ollama_kv,
        "root_state_machine_boot_kv": state_machine_boot_kv,
        "mobile_router_kv_precision_const": mobile_router_const,
        "mobile_standby_router_kv_default": mobile_standby_default,
        "root_cli_kv_consistent": root_cli_kv_consistent,
        "all_surfaces_kv_consistent": all_surfaces_kv_consistent,
    }


def compute_manifest_canonical_sha256(manifest: Dict[str, Any]) -> str:
    lines = [
        "selfware.functiongemma_release_manifest.transcript.v2",
        f"schema_version={str(manifest.get('schema_version') or '').strip()}",
        f"git_head_sha={str(manifest.get('git_head_sha') or '').strip().lower()}",
        f"default_promoted_model={str(manifest.get('default_promoted_model') or '').strip()}",
    ]
    full_sha = str(manifest.get("full_canonical_payload_sha256") or "").strip().lower()
    if full_sha:
        lines.append(f"full_canonical_payload_sha256={full_sha}")
    for entry in manifest.get("models") or []:
        sha = str(entry.get("sha256") or "").strip().lower() or "none"
        lines.append(
            f"model={str(entry.get('filename') or '').strip()}|"
            f"{str(entry.get('model_id') or '').strip()}|"
            f"{str(entry.get('promotion_state') or '').strip()}|{sha}"
        )
    return hashlib.sha256(("\n".join(lines) + "\n").encode("utf-8")).hexdigest()


def compute_manifest_full_canonical_sha256(manifest: Dict[str, Any]) -> str:
    """Compute a complete canonical SHA-256 covering runtime/KV policy, evaluation scopes,
    physical/sealed flags, receipt bindings, and working-diff binding (everything except
    signature metadata and volatile timestamps)."""
    covered = {
        k: v
        for k, v in manifest.items()
        if k
        not in (
            "generated_at_utc",
            "canonical_payload_sha256",
            "full_canonical_payload_sha256",
            "ed25519_public_key_hex",
            "ed25519_signature_hex",
            "signature_status",
        )
    }
    return _canonical_json_sha256(covered)


def _compute_working_diff_sha256(repo_root: Path) -> Optional[str]:
    rc_st, st_out = _run_git(repo_root, ["status", "--porcelain"])
    rc_df, df_out = _run_git(repo_root, ["diff", "HEAD", "--stat"])
    if rc_st != 0:
        return None
    blob = f"STATUS:\n{st_out}\nDIFF_STAT:\n{df_out if rc_df == 0 else ''}\n"
    return hashlib.sha256(blob.encode("utf-8")).hexdigest()


def _resolve_immutable_base_revision(base_model: str) -> Dict[str, Any]:
    """Resolve local Hugging Face cache commit snapshot hash for `base_model` without network access."""
    slug = str(base_model or "").strip()
    if not slug or "/" not in slug:
        return {"base_model": slug, "hf_snapshot_revision": None, "resolved_from_local_cache": False}
    cache_dir = Path.home() / ".cache" / "huggingface" / "hub" / f"models--{slug.replace('/', '--')}"
    refs_main = cache_dir / "refs" / "main"
    if refs_main.is_file():
        rev = refs_main.read_text(encoding="utf-8").strip()
        if re.fullmatch(r"[0-9a-f]{40}", rev):
            return {"base_model": slug, "hf_snapshot_revision": rev, "resolved_from_local_cache": True}
    snaps = cache_dir / "snapshots"
    if snaps.is_dir():
        cands = sorted(p.name for p in snaps.iterdir() if p.is_dir() and re.fullmatch(r"[0-9a-f]{40}", p.name))
        if cands:
            return {"base_model": slug, "hf_snapshot_revision": cands[-1], "resolved_from_local_cache": True}
    return {"base_model": slug, "hf_snapshot_revision": None, "resolved_from_local_cache": False}


def _natural_run_sort_key(path: Path) -> Tuple[int, int, str]:
    m = re.match(r"^unified_v(\d+)_run(\d+)", path.name)
    if m:
        return (int(m.group(1)), int(m.group(2)), path.name)
    m_tail = re.search(r"(\d+)$", path.name)
    return (0, int(m_tail.group(1)) if m_tail else -1, path.name)


def discover_unified_v7_run_dirs(repo_root: Path) -> List[Path]:
    """Dynamically discover EVERY `models/unified_v<N>_run<M>*` directory (naturally sorted by version, run)."""
    models_dir = repo_root / "models"
    if not models_dir.is_dir():
        return []
    found = [
        p
        for p in models_dir.iterdir()
        if p.is_dir() and re.fullmatch(r"unified_v\d+_run\d+[a-z0-9_-]*", p.name)
    ]
    return sorted(found, key=_natural_run_sort_key)


discover_unified_run_dirs = discover_unified_v7_run_dirs


def _collect_local_stage_receipts(repo_root: Path, data_dir: Optional[Path] = None) -> Dict[str, Any]:
    """Audit on-disk unified-v7 training/export/evaluation receipts honestly (never fabricating missing stages)."""
    run_candidates = [
        repo_root / "models" / "unified_v7_run2",
        repo_root / "models" / "unified_v7_run1",
    ]
    run_dir = next((p for p in run_candidates if (p / "unified_v7_training_recipe.json").is_file()), run_candidates[-1])
    rel_run_dir = str(run_dir.relative_to(repo_root))
    recipe_path = run_dir / "unified_v7_training_recipe.json"
    quant_path = run_dir / "quant_awq_rco_gsq_4bit_report.json"
    gguf_path = run_dir / "functiongemma-270m-unified-v7-AWQ-RCO-GSQ-4BIT.gguf"
    hp_v7_candidates = [
        run_dir / "honeypot_v4_live_unified_v7_run2.json",
        run_dir / "honeypot_v4_live_unified_v7.json",
    ]
    hp_v7_path = next((p for p in hp_v7_candidates if p.is_file()), hp_v7_candidates[-1])
    hp_v5_path = run_dir / "honeypot_v4_live_v5_baseline.json"
    out: Dict[str, Any] = {
        "candidate_run_dir": rel_run_dir,
        "recipe_present": recipe_path.is_file(),
        "recipe_trust_state": None,
        "stage0_completed": False,
        "stage1_completed": False,
        "stage2_completed": False,
        "stage1_adapter_reused": False,
        "stage2_adapter_reused": False,
        "fresh_training_without_adapter_reuse": False,
        "recipe_dataset_hashes_match_disk": False,
        "export_gguf_completed": False,
        "candidate_gguf_present": gguf_path.is_file(),
        "candidate_gguf_sha256": _sha256_file(gguf_path) if gguf_path.is_file() else None,
        "quant_cosine_gate_passed": False,
        "live_honeypot_v4_v7_present": hp_v7_path.is_file(),
        "live_honeypot_v4_v5_present": hp_v5_path.is_file(),
    }
    if recipe_path.is_file():
        try:
            rd = json.loads(recipe_path.read_text(encoding="utf-8"))
            out["recipe_trust_state"] = rd.get("trust_state")
            le = rd.get("live_execution") if isinstance(rd.get("live_execution"), dict) else {}
            s0 = le.get("stage0_qlora_base") or {}
            s1 = le.get("stage1_sft") or {}
            s2 = le.get("stage2_dpo") or {}
            ex = le.get("export_gguf") or {}
            out["stage0_completed"] = bool(s0.get("status") == "completed")
            out["stage1_completed"] = bool(s1.get("status") == "completed")
            out["stage2_completed"] = bool(s2.get("status") == "completed")
            out["stage1_adapter_reused"] = bool(s1.get("reused_verified_stage1_adapter") is True)
            out["stage2_adapter_reused"] = bool(s2.get("reused_verified_stage2_adapter") is True)
            out["fresh_training_without_adapter_reuse"] = bool(
                out["stage1_completed"]
                and out["stage2_completed"]
                and not out["stage1_adapter_reused"]
                and not out["stage2_adapter_reused"]
            )
            out["export_gguf_completed"] = bool(ex.get("status") == "completed")
            eff_dd = data_dir or (repo_root / "data" / "v7_unified")
            sbom_ds = (
                ((rd.get("training_sbom") or {}).get("training_inputs") or {}).get("dataset_files_sha256")
                if isinstance(rd.get("training_sbom"), dict)
                else None
            )
            ds_obj = sbom_ds if isinstance(sbom_ds, dict) else {}
            checks = []
            for fname in (
                "train_unified_mlx.jsonl",
                "valid_unified_mlx.jsonl",
                "dpo_unified.jsonl",
                "dpo_valid_unified.jsonl",
            ):
                rec_sha = str(ds_obj.get(fname) or "").strip().lower()
                fp = eff_dd / fname
                if rec_sha and fp.is_file():
                    checks.append(rec_sha == (_sha256_file(fp) or ""))
                else:
                    checks.append(False)
            out["recipe_dataset_hashes_match_disk"] = bool(checks and all(checks))
        except Exception:
            pass
    if quant_path.is_file():
        try:
            qd = json.loads(quant_path.read_text(encoding="utf-8"))
            out["quant_cosine_gate_passed"] = bool(qd.get("ok") is True and qd.get("cosine_gate_passed") is True)
        except Exception:
            pass
    return out


def audit_release_manifest(repo_root: Path, current_head_sha: Optional[str]) -> Dict[str, Any]:
    rel = "models/boot-assistant-ft/functiongemma_release_manifest.json"
    path = repo_root / rel
    rc_ls, tracked_out = _run_git(repo_root, ["ls-files", rel])
    git_tracked = bool(rc_ls == 0 and tracked_out.strip() == rel)
    if not path.is_file():
        return {
            "path": rel,
            "exists": False,
            "git_tracked": git_tracked,
            "sha256": None,
            "canonical_hash_valid": False,
            "head_bound_to_current_head": False,
            "head_bound_to_reachable_ancestor": False,
            "head_ancestor_unverifiable_shallow_clone": False,
            "attestation_tier": "missing",
            "ed25519_signed": False,
        }
    manifest = json.loads(path.read_text(encoding="utf-8"))
    computed_canon = compute_manifest_canonical_sha256(manifest)
    recorded_canon = str(manifest.get("canonical_payload_sha256") or "").strip().lower()
    computed_full_canon = compute_manifest_full_canonical_sha256(manifest)
    recorded_full_canon = str(manifest.get("full_canonical_payload_sha256") or "").strip().lower()
    recorded_head = str(manifest.get("git_head_sha") or "").strip().lower() or None
    exact_head_match = bool(recorded_head and current_head_sha and recorded_head == current_head_sha)
    reachable_ancestor = False
    shallow_unverifiable = False
    if exact_head_match:
        reachable_ancestor = True
    elif recorded_head and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", recorded_head):
        rc_obj, _ = _run_git(repo_root, ["cat-file", "-e", f"{recorded_head}^{{commit}}"])
        if rc_obj == 0:
            rc_anc, _ = _run_git(repo_root, ["merge-base", "--is-ancestor", recorded_head, "HEAD"])
            reachable_ancestor = rc_anc == 0
        else:
            rc_sh, sh_out = _run_git(repo_root, ["rev-parse", "--is-shallow-repository"])
            shallow_unverifiable = bool(rc_sh == 0 and sh_out.strip().lower() == "true")
    has_sig = bool(manifest.get("ed25519_public_key_hex")) and bool(manifest.get("ed25519_signature_hex"))
    tier = str(manifest.get("attestation_tier") or "unsigned_configuration_guidance")
    if tier == "ed25519_signed_release_attestation" and not has_sig:
        tier = "invalid_claimed_signed_without_signature"
    return {
        "path": rel,
        "exists": True,
        "git_tracked": git_tracked,
        "sha256": _sha256_file(path),
        "schema_version": manifest.get("schema_version"),
        "git_head_sha": recorded_head,
        "head_bound_to_current_head": exact_head_match,
        "head_bound_to_reachable_ancestor": reachable_ancestor,
        "head_ancestor_unverifiable_shallow_clone": shallow_unverifiable,
        "canonical_payload_sha256": recorded_canon or None,
        "computed_canonical_payload_sha256": computed_canon,
        "canonical_hash_valid": bool(recorded_canon and recorded_canon == computed_canon),
        "full_canonical_payload_sha256": recorded_full_canon or None,
        "computed_full_canonical_payload_sha256": computed_full_canon,
        "full_canonical_hash_valid": bool(recorded_full_canon and recorded_full_canon == computed_full_canon),
        "attestation_tier": tier,
        "ed25519_signed": bool(has_sig and tier == "ed25519_signed_release_attestation"),
        "default_promoted_model": manifest.get("default_promoted_model"),
    }


def build_head_bound_training_sbom(
    repo_root: Path = REPO_ROOT_DEFAULT,
    *,
    data_dir: Optional[Path] = None,
    extra_dpo_paths: Sequence[Path] = (),
    base_model: str = "unsloth/functiongemma-270m-it",
    seed: int = 20260420,
) -> Dict[str, Any]:
    eff_data_dir = data_dir or (repo_root / "data" / "v7_unified")
    git_prov = get_git_provenance(repo_root)
    parity = audit_live_registry_parity(repo_root, data_dir=eff_data_dir)
    kv_audit = audit_kv_policy_consistency(repo_root)
    manifest_audit = audit_release_manifest(repo_root, git_prov.get("git_head_sha"))

    hp_path = repo_root / "scripts" / "bench_model_intent_honeypots.py"
    hp_contract = None
    if hp_path.is_file():
        m_sc = re.search(r'SCORING_CONTRACT_VERSION\s*=\s*"([^"]+)"', hp_path.read_text(encoding="utf-8"))
        hp_contract = m_sc.group(1) if m_sc else None

    dataset_hashes: Dict[str, Optional[str]] = {}
    for fname in (
        "train_unified_mlx.jsonl",
        "valid_unified_mlx.jsonl",
        "awq_calib_from_train_mlx.jsonl",
        "dpo_unified.jsonl",
        "dpo_valid_unified.jsonl",
        "curation_scorecard.json",
    ):
        fp = eff_data_dir / fname
        if fp.is_file():
            dataset_hashes[fname] = _sha256_file(fp)
    for ep in extra_dpo_paths:
        if ep.is_file():
            dataset_hashes[f"extra_dpo:{ep.name}"] = _sha256_file(ep)

    # Honest check for Fresh-Styles pinned artifacts locally
    fresh_styles_candidates = [
        repo_root / "models" / "boot-assistant-ft" / "functiongemma-270m-fresh-styles-awq-rco-gsq-4bit.gguf",
        repo_root / "models" / "fresh_styles" / "adapters.safetensors",
    ]
    fresh_styles_present = any(p.is_file() for p in fresh_styles_candidates)

    v7_trained_artifacts = [
        repo_root / "models" / "boot-assistant-ft" / "functiongemma-270m-unified-v7-AWQ-RCO-GSQ-4BIT.gguf",
        repo_root / "models" / "boot-assistant-ft" / "functiongemma-270m-unified-v7-gsq-rco-mxfp4.gguf",
    ]
    v7_gguf_present = any(p.is_file() for p in v7_trained_artifacts)

    sealed_final_dir = repo_root / "benchmarks" / "sealed_final_test_v1"
    sealed_manifest_path = sealed_final_dir / "sealed_final_test_manifest.json"
    sealed_final_audit: Dict[str, Any] = {
        "manifest_path": "benchmarks/sealed_final_test_v1/sealed_final_test_manifest.json",
        "corpus_ready": False,
        "test_jsonl_sha256": None,
        "row_count": 0,
        "source_disjoint_verified": False,
        "evaluated_models_count": 0,
        "evaluated_verified": False,
    }
    if sealed_manifest_path.is_file():
        try:
            sm = json.loads(sealed_manifest_path.read_text(encoding="utf-8"))
            tpath = sealed_final_dir / str(sm.get("test_file") or "")
            actual_tsha = _sha256_file(tpath)
            recorded_tsha = str(sm.get("test_jsonl_sha256") or "")
            leak_ok = (
                bool((sm.get("leakage_audit") or {}).get("source_disjoint_verified") is True)
                and int((sm.get("leakage_audit") or {}).get("exact_leaks", 1)) == 0
                and int((sm.get("leakage_audit") or {}).get("fuzzy_leaks", 1)) == 0
            )
            evals = []
            quality_passing_evals = []
            for e in (sm.get("evaluations") or []):
                if not isinstance(e, dict):
                    continue
                if e.get("kv_contract_verified") is not True:
                    continue
                if not re.fullmatch(r"[0-9a-f]{64}", str(e.get("gguf_sha256") or "").lower()):
                    continue
                rcpt_name = str(e.get("evaluation_receipt_file") or "").strip()
                rcpt_sha = str(e.get("evaluation_receipt_sha256") or "").strip().lower()
                if not rcpt_name or not re.fullmatch(r"[0-9a-f]{64}", rcpt_sha):
                    continue
                rcpt_path = sealed_final_dir / rcpt_name
                if not rcpt_path.is_file():
                    continue
                if e.get("collection_mode") != "runner_collected_http":
                    continue
                rcpt_doc = json.loads(rcpt_path.read_text(encoding="utf-8"))
                computed_rcpt_sha = _canonical_json_sha256(
                    {k: v for k, v in rcpt_doc.items() if k not in ("evaluated_at_utc", "evaluation_receipt_sha256")}
                )
                row_results = rcpt_doc.get("row_results") or []
                full_transcripts_present = bool(
                    len(row_results) == int(sm.get("row_count", 0))
                    and all(
                        isinstance(rr, dict)
                        and isinstance(rr.get("raw_response"), dict)
                        and isinstance(rr.get("parsed_calls"), list)
                        for rr in row_results
                    )
                )
                digest_bound = bool(
                    rcpt_doc.get("model_digest_bound_to_runtime") is True
                    and str((rcpt_doc.get("runtime_quant_receipt") or {}).get("model_sha256") or "").strip().lower()
                    == str(e.get("gguf_sha256") or "").strip().lower()
                )
                if (
                    computed_rcpt_sha == rcpt_sha
                    and rcpt_doc.get("collection_mode") == "runner_collected_http"
                    and rcpt_doc.get("gguf_sha256") == e.get("gguf_sha256")
                    and rcpt_doc.get("test_jsonl_sha256") == actual_tsha
                    and full_transcripts_present
                    and digest_bound
                ):
                    evals.append(e)
                    if rcpt_doc.get("quality_threshold_passed") is True and e.get("quality_threshold_passed") is True:
                        quality_passing_evals.append(e)
            corpus_ok = bool(actual_tsha and actual_tsha == recorded_tsha and leak_ok and int(sm.get("row_count", 0)) >= 60)
            sealed_final_audit = {
                "manifest_path": "benchmarks/sealed_final_test_v1/sealed_final_test_manifest.json",
                "corpus_ready": corpus_ok,
                "test_jsonl_sha256": actual_tsha,
                "row_count": int(sm.get("row_count", 0)),
                "source_disjoint_verified": leak_ok,
                "evaluated_models_count": len(evals),
                "evaluated_verified": bool(corpus_ok and len(evals) > 0 and sm.get("evaluated_verified") is True),
                "quality_threshold_passed": bool(corpus_ok and len(quality_passing_evals) > 0),
            }
        except Exception:
            pass

    gates = {
        "git_head_bound": bool(git_prov["git_head_verified"]),
        "git_tree_clean": git_prov["git_tree_dirty"] is False,
        "release_manifest_tracked_and_head_bound": bool(
            manifest_audit["git_tracked"]
            and manifest_audit["canonical_hash_valid"]
            and manifest_audit["head_bound_to_current_head"]
        ),
        "release_manifest_ed25519_signed": bool(manifest_audit["ed25519_signed"]),
        "live_registry_parity_passed": bool(parity["live_registry_parity_passed"]),
        "root_cli_kv_consistent": bool(kv_audit["root_cli_kv_consistent"]),
        "all_surfaces_kv_consistent": bool(kv_audit["all_surfaces_kv_consistent"]),
        "honeypot_real_sandbox_v4_present": hp_contract == "real_sandbox_split_effects_v4",
        "independent_sealed_final_test_corpus_ready": bool(sealed_final_audit["corpus_ready"]),
        "independent_sealed_final_test_verified": bool(sealed_final_audit["evaluated_verified"]),
        "independent_sealed_final_quality_passed": bool(sealed_final_audit.get("quality_threshold_passed")),
        "physical_device_exact_artifact_verified": False,
    }
    blocking_reasons = [k for k, ok in gates.items() if not ok]

    base_rev = _resolve_immutable_base_revision(base_model)
    stage_receipts = _collect_local_stage_receipts(repo_root, data_dir=eff_data_dir)
    working_diff_sha256 = _compute_working_diff_sha256(repo_root)

    sbom: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "git_provenance": {**git_prov, "working_diff_sha256": working_diff_sha256},
        "environment": {
            "python_version": sys.version.split()[0],
            "platform": sys.platform,
            "cargo_lock_sha256": _sha256_file(repo_root / "Cargo.lock"),
            "cargo_toml_sha256": _sha256_file(repo_root / "Cargo.toml"),
            "pyproject_or_requirements_sha256": _sha256_file(repo_root / "requirements.txt"),
        },
        "training_inputs": {
            "base_model": base_model,
            "immutable_base_revision": base_rev,
            "seed": int(seed),
            "data_dir": str(eff_data_dir),
            "dataset_files_sha256": dataset_hashes,
        },
        "stage_receipts": stage_receipts,
        "release_manifest_audit": manifest_audit,
        "live_registry_parity": parity,
        "kv_policy_audit": kv_audit,
        "honeypot_scorer_audit": {
            "path": "scripts/bench_model_intent_honeypots.py",
            "sha256": _sha256_file(hp_path),
            "scoring_contract": hp_contract,
        },
        "independent_sealed_final_test_audit": sealed_final_audit,
        "local_artifact_presence": {
            "unified_v7_gguf_present": v7_gguf_present,
            "fresh_styles_pinned_artifacts_present": fresh_styles_present,
        },
        "promotion_gates": gates,
        "blocking_reasons": blocking_reasons,
        "ready_for_production_training_promotion": len(blocking_reasons) == 0,
    }
    sbom["sbom_sha256"] = _canonical_json_sha256(
        {k: v for k, v in sbom.items() if k not in ("generated_at_utc", "sbom_sha256")}
    )
    return sbom


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="HEAD-bound FunctionGemma Training SBOM & Live-Registry Parity Auditor")
    ap.add_argument("--repo-root", type=Path, default=REPO_ROOT_DEFAULT)
    ap.add_argument("--data-dir", type=Path, default=None)
    ap.add_argument("--json-out", type=Path, default=None)
    ap.add_argument("--require-live-parity", action="store_true", help="Exit 1 unless live_registry_parity_passed is True")
    ap.add_argument(
        "--require-promotion-ready",
        action="store_true",
        help="Exit 1 unless every promotion gate in the HEAD-bound SBOM passes",
    )
    args = ap.parse_args(argv)

    sbom = build_head_bound_training_sbom(
        repo_root=args.repo_root.resolve(),
        data_dir=args.data_dir,
    )
    payload = json.dumps(sbom, indent=2, ensure_ascii=False) + "\n"
    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(payload, encoding="utf-8")
    else:
        print(payload, end="")

    if args.require_live_parity and not sbom["live_registry_parity"]["live_registry_parity_passed"]:
        return 1
    if args.require_promotion_ready and not sbom["ready_for_production_training_promotion"]:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
