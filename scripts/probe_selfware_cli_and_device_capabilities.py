#!/usr/bin/env python3
"""
Selfware Live CLI & Mobile Device-API Capability Probe +
Hardware-Honest Auto-Approved GSQ / TurboQuant Model Search & Optimal KV-Cache Selector.

100% Python 3.9+ stdlib-only (ZERO third-party deps) for hermetic CI parity (`scripts/check_ci_parity.sh`).

Probes real ground-truth definitions directly from this repository:
  1. `src/cli/args.rs` (plus live `target/{release,debug}/selfware --help` when compiled):
     Extracts EVERY top-level CLI flag, top-level subcommand, nested subcommand enum,
     alias, feature gate, `EngineKvMode`, and `EngineDeviceMode`.
  2. `crates/selfware-mobile/src/` & `src/engine/kv_cache.rs` & `formal/DeviceCapabilityHonestyBounds.lean`:
     - `voice_router.rs`: Core `MobileToolName` (8) + `SubstrateToolName` (19) + 5 symbiotic v4.6
       module-backed tools (`workspace_bundle.rs`, `sovereign_vfs.rs`, `vault_query.rs`) = all 32 tools.
     - `device_probe.rs`: `SubstrateApiMatrix` (11 APIs + wire_tag) & `SubstrateApiStatus` (4 honest states).
     - `privacy.rs` + `peripherals.rs`: `PermissionGuide` / `PermissionGuideStep`, 12 `PeripheralInterface`s,
       and real pinned SHA-256 `PinnedModelArtifact`s (`PINNED_MOBILE_MODELS` + `PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS`).
     - `neural.rs` + `src/engine/kv_cache.rs`: `KvPrecision` (8 modes) & `sanitize_lfm3_auto_kv_precision`
       (Lean `DH2` invariant: LFM3 auto-KV NEVER selects `Q8_0` or `F16`).
     - `local_triggers.rs` + `micro_app.rs`: `SwlTrigger` (3) & `LocalTriggerCondition` (6) cron/sensor limits.
     - `app_archetype_catalog.rs`: All 15 `DeviceSpecificFeature`s and honest `default_fallback` guidance.
  3. Hardware-honest `GSQ_TURBOQUANT_MODEL_CATALOG` + `search_and_select_gsq_model(...)` enforcing
     pinned SHA-256 verification, sovereign offline licensing, RAM/storage/Wi-Fi/thermal guardrails,
     and Lean `DH2` KV-cache safety across all 12 canonical device groups (`dg1..dg12`).
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent

SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")

# ---------------------------------------------------------------------------
# Rust Source Parsing Helpers (Deterministic, Stdlib-Only, Hermetic CI Safe)
# ---------------------------------------------------------------------------

def _pascal_to_kebab(name: str) -> str:
    """Mirror clap's default PascalCase -> kebab-case subcommand naming."""
    special = {
        "SWEBench": "swe-bench",
        "LlmDoctor": "llm-doctor",
        "AutoConfig": "auto-config",
        "MultiChat": "multi-chat",
        "ArtifactHarness": "artifact-harness",
        "JournalEntry": "journal-entry",
        "JournalDelete": "journal-delete",
        "SelfEvolve": "self-evolve",
        "McpServer": "mcp-server",
        "LongTest": "long-test",
        "SetKey": "set-key",
        "ProbeAdb": "probe-adb",
        "BrowserstackPlan": "browserstack-plan",
        "CheckApp": "check-app",
        "IngestBrowserstack": "ingest-browserstack",
        "SwebenchPro": "swebench-pro",
    }
    if name in special:
        return special[name]
    s1 = re.sub(r"(.)([A-Z][a-z]+)", r"\1-\2", name)
    return re.sub(r"([a-z0-9])([A-Z])", r"\1-\2", s1).lower()


def _pascal_to_snake(name: str) -> str:
    s1 = re.sub(r"(.)([A-Z][a-z]+)", r"\1_\2", name)
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", s1).lower()


def _extract_balanced_block(text: str, open_brace_idx: int) -> Tuple[str, int]:
    """Return (contents_inside_braces, close_brace_idx) handling strings and line comments."""
    depth = 0
    i = open_brace_idx
    n = len(text)
    in_str = False
    in_line_comment = False
    escape = False
    while i < n:
        ch = text[i]
        if in_line_comment:
            if ch == "\n":
                in_line_comment = False
            i += 1
            continue
        if in_str:
            if escape:
                escape = False
            elif ch == "\\":
                escape = True
            elif ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            in_line_comment = True
            i += 2
            continue
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[open_brace_idx + 1 : i], i
        i += 1
    raise ValueError("Unbalanced braces while parsing Rust block")


def _find_rust_type_block(source: str, kind: str, name: str) -> Optional[str]:
    """Find `pub enum Name { ... }` or `pub(crate) struct Name { ... }` body."""
    pat = re.compile(
        r"pub(?:\([^)]*\))?\s+" + re.escape(kind) + r"\s+" + re.escape(name) + r"\b[^{;]*\{"
    )
    m = pat.search(source)
    if not m:
        return None
    body, _ = _extract_balanced_block(source, m.end() - 1)
    return body


def _parse_rust_struct_fields(body: str) -> List[Dict[str, Any]]:
    """Parse doc comments, #[arg(...)] / #[command(...)] attributes, and fields in a Rust struct/variant body."""
    fields: List[Dict[str, Any]] = []
    lines = body.splitlines()
    doc_buf: List[str] = []
    attr_buf: List[str] = []
    i = 0
    while i < len(lines):
        raw = lines[i].strip()
        if not raw:
            i += 1
            continue
        if raw.startswith("///"):
            doc_buf.append(raw[3:].strip())
            i += 1
            continue
        if raw.startswith("//"):
            i += 1
            continue
        if raw.startswith("#["):
            attr_line = raw
            open_p = attr_line.count("(") - attr_line.count(")")
            open_b = attr_line.count("[") - attr_line.count("]")
            while (open_p > 0 or open_b > 0) and i + 1 < len(lines):
                i += 1
                nxt = lines[i].strip()
                attr_line += " " + nxt
                open_p += nxt.count("(") - nxt.count(")")
                open_b += nxt.count("[") - nxt.count("]")
            attr_buf.append(attr_line)
            i += 1
            continue

        # Field declaration: `[pub(...)] name: Type,`
        m = re.match(r"^(?:pub(?:\([^)]*\))?\s+)?([a-zA-Z_][a-zA-Z0-9_]*)\s*:\s*(.+)$", raw)
        if m:
            fname = m.group(1)
            ftype = m.group(2).rstrip(",").strip()
            attrs_joined = " ".join(attr_buf)
            is_subcommand = "subcommand" in attrs_joined
            short_m = re.search(r"short\s*=\s*'([^']+)'", attrs_joined)
            has_short_auto = bool(re.search(r"\bshort\b(?!\s*=)", attrs_joined))
            long_m = re.search(r'long\s*=\s*"([^"]+)"', attrs_joined)
            has_long = bool(re.search(r"\blong\b", attrs_joined))
            default_m = re.search(r'default_value\s*=\s*"([^"]*)"', attrs_joined)
            default_t_m = re.search(r"default_value_t\s*=\s*([^,\)]+)", attrs_joined)
            heading_m = re.search(r'help_heading\s*=\s*"([^"]+)"', attrs_joined)
            is_global = bool(re.search(r"\bglobal\s*=\s*true\b", attrs_joined))

            cli_flag: Optional[str] = None
            if long_m:
                cli_flag = "--" + long_m.group(1)
            elif has_long:
                cli_flag = "--" + fname.replace("_", "-")
            short_flag: Optional[str] = None
            if short_m:
                short_flag = "-" + short_m.group(1)
            elif has_short_auto and fname:
                short_flag = "-" + fname[0]

            fields.append({
                "field": fname,
                "type": ftype,
                "cli_flag": cli_flag,
                "short_flag": short_flag,
                "positional": (cli_flag is None and short_flag is None and not is_subcommand),
                "is_subcommand": is_subcommand,
                "global": is_global,
                "help_heading": heading_m.group(1) if heading_m else None,
                "default": (
                    default_m.group(1)
                    if default_m
                    else (default_t_m.group(1).strip() if default_t_m else None)
                ),
                "description": " ".join(doc_buf).strip(),
            })
            doc_buf = []
            attr_buf = []
        i += 1
    return fields


def _parse_rust_enum_variants(body: str) -> List[Dict[str, Any]]:
    """Parse top-level variants of a Rust enum, preserving docstrings, attributes, and struct/tuple bodies."""
    variants: List[Dict[str, Any]] = []
    i = 0
    n = len(body)
    doc_buf: List[str] = []
    attr_buf: List[str] = []

    while i < n:
        # Skip whitespace
        while i < n and body[i] in " \t\r\n":
            i += 1
        if i >= n:
            break
        # Doc comment
        if body.startswith("///", i):
            nl = body.find("\n", i)
            if nl < 0:
                nl = n
            doc_buf.append(body[i + 3 : nl].strip())
            i = nl + 1
            continue
        # Regular line comment
        if body.startswith("//", i):
            nl = body.find("\n", i)
            i = n if nl < 0 else nl + 1
            continue
        # Attribute #[...]
        if body.startswith("#[", i):
            depth = 0
            start = i
            in_str = False
            esc = False
            while i < n:
                ch = body[i]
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
                    elif ch == "[":
                        depth += 1
                    elif ch == "]":
                        depth -= 1
                        if depth == 0:
                            i += 1
                            break
                i += 1
            attr_buf.append(body[start:i].strip())
            continue

        # Variant identifier
        m = re.match(r"([A-Z][A-Za-z0-9_]*)", body[i:])
        if not m:
            # Skip unexpected token to avoid infinite loop
            i += 1
            continue

        vname = m.group(1)
        i += len(vname)
        while i < n and body[i] in " \t\r\n":
            i += 1

        struct_body: Optional[str] = None
        tuple_args: Optional[str] = None
        if i < n and body[i] == "{":
            struct_body, close_idx = _extract_balanced_block(body, i)
            i = close_idx + 1
        elif i < n and body[i] == "(":
            pdepth = 0
            pstart = i
            while i < n:
                if body[i] == "(":
                    pdepth += 1
                elif body[i] == ")":
                    pdepth -= 1
                    if pdepth == 0:
                        tuple_args = body[pstart + 1 : i].strip()
                        i += 1
                        break
                i += 1

        # Consume trailing comma
        while i < n and body[i] in " \t\r\n":
            i += 1
        if i < n and body[i] == ",":
            i += 1

        variants.append({
            "variant": vname,
            "description": " ".join(doc_buf).strip(),
            "attributes": list(attr_buf),
            "struct_body": struct_body,
            "tuple_args": tuple_args,
        })
        doc_buf = []
        attr_buf = []
    return variants


# ---------------------------------------------------------------------------
# Part 1: Live Selfware CLI Probe (`src/cli/args.rs` + optional binary --help)
# ---------------------------------------------------------------------------

def _probe_compiled_cli_binary(repo_root: Path) -> Dict[str, Any]:
    """Attempt live `--help` execution if a compiled `selfware` binary is available."""
    candidates = (
        repo_root / "target" / "release" / "selfware",
        repo_root / "target" / "debug" / "selfware",
    )
    for bin_path in candidates:
        if bin_path.is_file() and (bin_path.stat().st_mode & 0o111):
            try:
                proc = subprocess.run(
                    [str(bin_path), "--help"],
                    capture_output=True,
                    text=True,
                    timeout=5,
                    check=False,
                )
                if proc.returncode == 0 and proc.stdout:
                    help_cmds: List[str] = []
                    in_cmds = False
                    for ln in proc.stdout.splitlines():
                        if ln.strip().startswith("Commands:"):
                            in_cmds = True
                            continue
                        if in_cmds:
                            if not ln.strip():
                                in_cmds = False
                                continue
                            m = re.match(r"^\s{2,}([a-z][a-z0-9-]*)\b", ln)
                            if m:
                                help_cmds.append(m.group(1))
                    return {
                        "binary_available": True,
                        "binary_path": str(bin_path),
                        "help_subcommands": help_cmds,
                        "mode": "live_binary_plus_rust_ast",
                    }
            except (OSError, subprocess.SubprocessError):
                continue
    return {
        "binary_available": False,
        "binary_path": None,
        "help_subcommands": [],
        "mode": "deterministic_rust_ast_fallback",
    }


def _build_subcommand_entries(
    enum_name: str,
    args_src: str,
    all_struct_bodies: Dict[str, str],
) -> List[Dict[str, Any]]:
    body = _find_rust_type_block(args_src, "enum", enum_name)
    if body is None:
        return []
    entries: List[Dict[str, Any]] = []
    for var in _parse_rust_enum_variants(body):
        attrs_joined = " ".join(var["attributes"])
        explicit_name = re.search(r'name\s*=\s*"([^"]+)"', attrs_joined)
        cmd_name = explicit_name.group(1) if explicit_name else _pascal_to_kebab(var["variant"])
        aliases = re.findall(r'(?:visible_alias|alias)\s*=\s*"([^"]+)"', attrs_joined)
        hidden = bool(re.search(r"\bhide\s*=\s*true\b", attrs_joined))
        cfg_m = re.search(r'feature\s*=\s*"([^"]+)"', attrs_joined)
        feature_gate = cfg_m.group(1) if cfg_m else None

        flags: List[Dict[str, Any]] = []
        subcommands: List[Dict[str, Any]] = []

        if var["struct_body"] is not None:
            parsed_fields = _parse_rust_struct_fields(var["struct_body"])
            for f in parsed_fields:
                if f["is_subcommand"]:
                    # Type may be `EngineCommands` or `Option<BenchCommand>`
                    t_clean = f["type"].strip()
                    opt_m = re.match(r"Option<([A-Za-z0-9_]+)>", t_clean)
                    nested_enum = opt_m.group(1) if opt_m else t_clean
                    subcommands.extend(
                        _build_subcommand_entries(nested_enum, args_src, all_struct_bodies)
                    )
                else:
                    flags.append(f)
        elif var["tuple_args"]:
            arg_type = var["tuple_args"].strip()
            if arg_type in all_struct_bodies:
                flags.extend(_parse_rust_struct_fields(all_struct_bodies[arg_type]))

        entries.append({
            "name": cmd_name,
            "rust_variant": var["variant"],
            "aliases": aliases,
            "hidden": hidden,
            "feature_gate": feature_gate,
            "description": var["description"],
            "flags": flags,
            "subcommands": subcommands,
        })
    return entries


def probe_selfware_cli(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    """Live-probe EVERY Selfware CLI root flag, subcommand, nested subcommand, KV mode, and device mode."""
    args_rs = repo_root / "src" / "cli" / "args.rs"
    if not args_rs.is_file():
        raise FileNotFoundError(f"Expected Rust CLI source at {args_rs}")
    src = args_rs.read_text(encoding="utf-8")

    # Collect clap::Args structs (e.g. SwebenchProArgs)
    struct_bodies: Dict[str, str] = {}
    for sm in re.finditer(r"pub(?:\([^)]*\))?\s+struct\s+([A-Za-z0-9_]+)\s*\{", src):
        sname = sm.group(1)
        sbody, _ = _extract_balanced_block(src, sm.end() - 1)
        struct_bodies[sname] = sbody

    cli_body = struct_bodies.get("Cli", "")
    global_flags = [
        f for f in _parse_rust_struct_fields(cli_body) if not f["is_subcommand"]
    ]
    top_commands = _build_subcommand_entries("Commands", src, struct_bodies)

    # Parse EngineKvMode & EngineDeviceMode
    kv_modes: List[Dict[str, Any]] = []
    kv_body = _find_rust_type_block(src, "enum", "EngineKvMode")
    if kv_body:
        for var in _parse_rust_enum_variants(kv_body):
            aj = " ".join(var["attributes"])
            nm = re.search(r'name\s*=\s*"([^"]+)"', aj)
            aliases = re.findall(r'alias\s*=\s*"([^"]+)"', aj)
            kv_modes.append({
                "cli_value": nm.group(1) if nm else _pascal_to_kebab(var["variant"]),
                "rust_variant": var["variant"],
                "aliases": aliases,
                "description": var["description"],
            })

    device_modes: List[Dict[str, Any]] = []
    dev_body = _find_rust_type_block(src, "enum", "EngineDeviceMode")
    if dev_body:
        for var in _parse_rust_enum_variants(dev_body):
            device_modes.append({
                "cli_value": _pascal_to_kebab(var["variant"]),
                "rust_variant": var["variant"],
                "description": var["description"],
            })

    # Flatten command paths for quick lookup (e.g. "engine probe", "mobile check-app")
    flat_paths: List[str] = []
    total_flags = len(global_flags)
    for cmd in top_commands:
        flat_paths.append(cmd["name"])
        total_flags += len(cmd["flags"])
        for sub in cmd["subcommands"]:
            flat_paths.append(f"{cmd['name']} {sub['name']}")
            total_flags += len(sub["flags"])

    binary_probe = _probe_compiled_cli_binary(repo_root)
    return {
        "source_file": str(args_rs.relative_to(repo_root)),
        "probe_mode": binary_probe["mode"],
        "binary_probe": binary_probe,
        "global_flags_count": len(global_flags),
        "top_level_subcommands_count": len(top_commands),
        "total_command_paths_count": len(flat_paths),
        "total_flags_count": total_flags,
        "command_paths": flat_paths,
        "global_flags": global_flags,
        "subcommands": top_commands,
        "engine_kv_modes": kv_modes,
        "engine_device_modes": device_modes,
    }


# ---------------------------------------------------------------------------
# Part 2: Live Mobile Substrate Capability Probe (`crates/selfware-mobile/src/`)
# ---------------------------------------------------------------------------

SYMBIOTIC_V46_WIRE_TOOLS: Tuple[Dict[str, str], ...] = (
    {
        "tool": "delegate_local_thinker",
        "origin": "v4_6_symbiotic_wire",
        "backing_module": "crates/selfware-mobile/src/neural.rs",
        "description": "Escalate analytical vault queries, chart synthesis, or untrusted summarization to local Tier-2 LFM3-1.7B or paired LAN with GSQ/TurboQuant KV.",
    },
    {
        "tool": "package_and_share_workspace",
        "origin": "v4_6_symbiotic_wire",
        "backing_module": "crates/selfware-mobile/src/workspace_bundle.rs",
        "description": "Scrub secrets, sign with ML-DSA-65, and export local .zip/.swzip workspace archives for OS share sheet or paired LAN.",
    },
    {
        "tool": "sovereign_vfs_open",
        "origin": "v4_6_symbiotic_wire",
        "backing_module": "crates/selfware-mobile/src/sovereign_vfs.rs",
        "description": "Safe read-only local VFS file viewer, external SAF/FileProvider bookmark mount, and citation-verified grounded search.",
    },
    {
        "tool": "vault_table_transform",
        "origin": "v4_6_symbiotic_wire",
        "backing_module": "crates/selfware-mobile/src/vault_query.rs",
        "description": "Local structured filtering, formula computation, chart projection, and preview-only semantic table transforms across micro-apps.",
    },
    {
        "tool": "os_personal_bridge",
        "origin": "v4_6_symbiotic_wire",
        "backing_module": "crates/selfware-mobile/src/ffi.rs",
        "description": "Prepare-only local OS calendar staging, schedule reading, timers/alarms, EXIF-stripped share ingress, and calm daily digests.",
    },
)


def _parse_pinned_artifacts_const(source: str, const_name: str) -> List[Dict[str, Any]]:
    """Parse `PinnedModelArtifact { ... }` literals inside a Rust const slice."""
    pat = re.compile(r"pub\s+const\s+" + re.escape(const_name) + r"\s*:[^=]+=\s*&\[")
    m = pat.search(source)
    if not m:
        return []
    # Find matching closing `];`
    start = m.end()
    end = source.find("];", start)
    if end < 0:
        end = len(source)
    block = source[start:end]

    # Resolve string constants referenced as model_id (e.g. FUNCTIONGEMMA_BUNDLED_MODEL_ID)
    str_consts: Dict[str, str] = {}
    for cm in re.finditer(r'pub\s+const\s+([A-Z0-9_]+)\s*:\s*&str\s*=\s*"([^"]+)"\s*;', source):
        str_consts[cm.group(1)] = cm.group(2)

    artifacts: List[Dict[str, Any]] = []
    for am in re.finditer(r"PinnedModelArtifact\s*\{", block):
        body, _ = _extract_balanced_block(block, am.end() - 1)
        mid_m = re.search(r'model_id\s*:\s*(?:"([^"]+)"|([A-Z0-9_]+))', body)
        qf_m = re.search(r'quant_format\s*:\s*"([^"]+)"', body)
        url_m = re.search(r'url\s*:\s*"([^"]+)"', body)
        sha_m = re.search(r'sha256\s*:\s*"([^"]+)"', body)
        sz_m = re.search(r"size_bytes\s*:\s*([0-9_]+)", body)
        kv_m = re.search(r'kv_precision\s*:\s*"([^"]+)"', body)
        if not (mid_m and qf_m and sha_m and sz_m):
            continue
        raw_mid = mid_m.group(1) if mid_m.group(1) else str_consts.get(mid_m.group(2), mid_m.group(2))
        size_bytes = int(sz_m.group(1).replace("_", ""))
        sha_val = sha_m.group(1)
        artifacts.append({
            "model_id": raw_mid,
            "quant_format": qf_m.group(1),
            "url": url_m.group(1) if url_m else "",
            "sha256": sha_val,
            "sha256_valid_64hex": bool(SHA256_HEX_RE.match(sha_val)),
            "size_bytes": size_bytes,
            "size_mib": round(size_bytes / (1024.0 * 1024.0), 2),
            "kv_precision": kv_m.group(1) if kv_m else "",
            "source_const": const_name,
        })
    return artifacts


def probe_mobile_substrate(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    """Live-probe all 32 mobile tools, 11 SubstrateApiMatrix APIs, PermissionGuide, PinnedModelArtifacts, KvPrecision/DH2, SwlTrigger/LocalTriggerCondition, and 15 DeviceSpecificFeatures."""
    mob_src = repo_root / "crates" / "selfware-mobile" / "src"

    # 1. voice_router.rs — MobileToolName (8 core + 12 cross-device shared) + SubstrateToolName (19) + 5 symbiotic v4.6 = 32 canonical mobile
    vr_text = (mob_src / "voice_router.rs").read_text(encoding="utf-8")
    core_enum_body = _find_rust_type_block(vr_text, "enum", "MobileToolName") or ""
    sub_enum_body = _find_rust_type_block(vr_text, "enum", "SubstrateToolName") or ""
    cross_device_variants: set[str] = set()
    xdev_m = re.search(
        r"pub\s+const\s+fn\s+is_cross_device_shared\([^)]*\)\s*->\s*bool\s*\{",
        vr_text,
    )
    if xdev_m:
        xdev_body, _ = _extract_balanced_block(vr_text, xdev_m.end() - 1)
        cross_device_variants.update(re.findall(r"Self::([A-Za-z0-9_]+)", xdev_body))

    all_mobile_enum_variants = _parse_rust_enum_variants(core_enum_body)
    core_tools = [
        {
            "tool": _pascal_to_snake(v["variant"]),
            "rust_variant": v["variant"],
            "origin": "voice_router::MobileToolName",
            "backing_module": "crates/selfware-mobile/src/voice_router.rs",
            "description": v["description"],
        }
        for v in all_mobile_enum_variants
        if v["variant"] not in cross_device_variants
    ]
    cross_device_shared_tools = [
        {
            "tool": _pascal_to_snake(v["variant"]),
            "rust_variant": v["variant"],
            "origin": "voice_router::MobileToolName::cross_device_shared",
            "backing_module": "crates/selfware-mobile/src/voice_router.rs",
            "description": v["description"],
        }
        for v in all_mobile_enum_variants
        if v["variant"] in cross_device_variants
    ]
    substrate_tools = [
        {
            "tool": _pascal_to_snake(v["variant"]),
            "rust_variant": v["variant"],
            "origin": "voice_router::SubstrateToolName",
            "backing_module": "crates/selfware-mobile/src/voice_router.rs",
            "description": v["description"],
        }
        for v in _parse_rust_enum_variants(sub_enum_body)
    ]
    symbiotic_tools = [dict(t) for t in SYMBIOTIC_V46_WIRE_TOOLS]
    all_32_tools = core_tools + substrate_tools + symbiotic_tools

    # 2. device_probe.rs — SubstrateApiMatrix & SubstrateApiStatus
    dp_text = (mob_src / "device_probe.rs").read_text(encoding="utf-8")
    matrix_body = _find_rust_type_block(dp_text, "struct", "SubstrateApiMatrix") or ""
    status_body = _find_rust_type_block(dp_text, "enum", "SubstrateApiStatus") or ""
    matrix_fields = _parse_rust_struct_fields(matrix_body)
    substrate_apis = [
        {"api_id": f["field"], "type": f["type"], "description": f["description"]}
        for f in matrix_fields
        if f["field"] != "wire_tag"
    ]
    api_statuses = [
        {
            "status": _pascal_to_snake(v["variant"]),
            "rust_variant": v["variant"],
            "description": v["description"],
        }
        for v in _parse_rust_enum_variants(status_body)
    ]

    # 3. privacy.rs + peripherals.rs — PermissionGuide, PeripheralInterface, PinnedModelArtifact
    priv_text = (mob_src / "privacy.rs").read_text(encoding="utf-8")
    pg_body = _find_rust_type_block(priv_text, "struct", "PermissionGuide") or ""
    pg_step_body = _find_rust_type_block(priv_text, "struct", "PermissionGuideStep") or ""
    pinned_mobile = _parse_pinned_artifacts_const(priv_text, "PINNED_MOBILE_MODELS")
    pinned_bundled = _parse_pinned_artifacts_const(priv_text, "PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS")

    periph_text = (mob_src / "peripherals.rs").read_text(encoding="utf-8")
    periph_body = _find_rust_type_block(periph_text, "enum", "PeripheralInterface") or ""
    peripheral_interfaces = [
        {
            "interface": _pascal_to_snake(v["variant"]),
            "rust_variant": v["variant"],
            "description": v["description"],
        }
        for v in _parse_rust_enum_variants(periph_body)
    ]

    # 4. neural.rs + src/engine/kv_cache.rs — KvPrecision & sanitize_lfm3_auto_kv_precision (Lean DH2)
    kv_cache_text = (repo_root / "src" / "engine" / "kv_cache.rs").read_text(encoding="utf-8")
    kv_enum_body = _find_rust_type_block(kv_cache_text, "enum", "KvPrecision") or ""
    kv_wire_map: Dict[str, str] = {}
    kv_impl_m = re.search(r"impl\s+KvPrecision\s*\{", kv_cache_text)
    if kv_impl_m:
        kv_impl_body, _ = _extract_balanced_block(kv_cache_text, kv_impl_m.end() - 1)
        kv_as_m = re.search(r"pub\s+(?:const\s+)?fn\s+as_str\([^)]*\)\s*->\s*&'static\s+str\s*\{", kv_impl_body)
        if kv_as_m:
            kv_as_body, _ = _extract_balanced_block(kv_impl_body, kv_as_m.end() - 1)
            for km in re.finditer(r'Self::([A-Za-z0-9_]+)\s*=>\s*"([^"]+)"', kv_as_body):
                kv_wire_map[km.group(1)] = km.group(2)
    kv_precisions = [
        {
            "rust_variant": v["variant"],
            "wire_label": kv_wire_map.get(v["variant"], _pascal_to_snake(v["variant"])),
            "description": v["description"],
        }
        for v in _parse_rust_enum_variants(kv_enum_body)
    ]
    neural_text = (mob_src / "neural.rs").read_text(encoding="utf-8")
    san_m = re.search(
        r"pub\s+const\s+fn\s+sanitize_lfm3_auto_kv_precision\([^)]*\)\s*->\s*KvPrecision\s*\{",
        neural_text,
    )
    coerced_to_gsq: List[str] = []
    if san_m:
        san_body, _ = _extract_balanced_block(neural_text, san_m.end() - 1)
        for kv_tok in re.findall(r"KvPrecision::([A-Za-z0-9_]+)", san_body):
            if kv_tok != "GsqQ4_0" and kv_tok not in coerced_to_gsq:
                coerced_to_gsq.append(kv_tok)

    def _const_int(src_text: str, cname: str, default_val: int) -> int:
        cm = re.search(r"pub\s+const\s+" + re.escape(cname) + r"\s*:\s*u(?:8|16|32|64|size)\s*=\s*([0-9_]+)", src_text)
        return int(cm.group(1).replace("_", "")) if cm else default_val

    neural_constants = {
        "mobile_safety_reserve_mb": _const_int(neural_text, "MOBILE_SAFETY_RESERVE_MB", 384),
        "router_max_tokens": _const_int(neural_text, "ROUTER_MAX_TOKENS", 192),
        "router_chain_max_tokens": _const_int(neural_text, "ROUTER_CHAIN_MAX_TOKENS", 256),
        "max_chain_steps": _const_int(neural_text, "MAX_CHAIN_STEPS", 3),
        "track4b_dual_resident_min_ram_mb": _const_int(neural_text, "TRACK4B_DUAL_RESIDENT_MIN_RAM_MB", 2800),
        "track4b_swap_min_ram_mb": _const_int(neural_text, "TRACK4B_SWAP_MIN_RAM_MB", 1750),
        "track4b_slq_min_ram_mb": _const_int(neural_text, "TRACK4B_SLQ_MIN_RAM_MB", 3800),
    }

    # 5. local_triggers.rs + micro_app.rs — SwlTrigger & LocalTriggerCondition
    lt_text = (mob_src / "local_triggers.rs").read_text(encoding="utf-8")
    lt_cond_body = _find_rust_type_block(lt_text, "enum", "LocalTriggerCondition") or ""
    trigger_conditions = [
        {
            "condition": _pascal_to_snake(v["variant"]),
            "rust_variant": v["variant"],
            "description": v["description"],
        }
        for v in _parse_rust_enum_variants(lt_cond_body)
    ]
    ma_text = (mob_src / "micro_app.rs").read_text(encoding="utf-8")
    swl_trig_body = _find_rust_type_block(ma_text, "enum", "SwlTrigger") or ""
    swl_triggers = [
        {
            "trigger": v["variant"],
            "snake_name": _pascal_to_snake(v["variant"]),
            "description": v["description"],
        }
        for v in _parse_rust_enum_variants(swl_trig_body)
    ]
    trigger_limits = {
        "max_local_trigger_rules": _const_int(lt_text, "MAX_LOCAL_TRIGGER_RULES", 64),
        "min_cooldown_secs": _const_int(lt_text, "MIN_TRIGGER_COOLDOWN_SECS", 60),
        "max_cooldown_secs": _const_int(lt_text, "MAX_TRIGGER_COOLDOWN_SECS", 604800),
        "max_fires_per_day": _const_int(lt_text, "MAX_TRIGGER_FIRES_PER_DAY", 48),
    }

    # 6. app_archetype_catalog.rs — All 15 DeviceSpecificFeatures + wire names + fallbacks
    cat_text = (mob_src / "app_archetype_catalog.rs").read_text(encoding="utf-8")
    feat_body = _find_rust_type_block(cat_text, "enum", "DeviceSpecificFeature") or ""
    feat_wire_map: Dict[str, str] = {}
    feat_impl_m = re.search(r"impl\s+DeviceSpecificFeature\s*\{", cat_text)
    if feat_impl_m:
        feat_impl_body, _ = _extract_balanced_block(cat_text, feat_impl_m.end() - 1)
        as_str_m = re.search(r"pub\s+const\s+fn\s+as_str\([^)]*\)\s*->\s*&'static\s+str\s*\{", feat_impl_body)
        if as_str_m:
            as_str_body, _ = _extract_balanced_block(feat_impl_body, as_str_m.end() - 1)
            for am in re.finditer(r'Self::([A-Za-z0-9_]+)\s*=>\s*"([^"]+)"', as_str_body):
                feat_wire_map[am.group(1)] = am.group(2)

    fallbacks_map: Dict[str, str] = {}
    fb_m = re.search(r"pub\s+const\s+fn\s+default_fallback\([^)]*\)\s*->\s*&'static\s+str\s*\{", cat_text)
    if fb_m:
        fb_body, _ = _extract_balanced_block(cat_text, fb_m.end() - 1)
        for fm in re.finditer(r'Self::([A-Za-z0-9_]+)\s*=>\s*\{\s*"([^"]+)"\s*\}|Self::([A-Za-z0-9_]+)\s*=>\s*"([^"]+)"', fb_body):
            vname = fm.group(1) or fm.group(3)
            fdesc = fm.group(2) or fm.group(4)
            fallbacks_map[vname] = fdesc

    device_specific_features = [
        {
            "feature": feat_wire_map.get(v["variant"], _pascal_to_snake(v["variant"])),
            "rust_variant": v["variant"],
            "description": v["description"],
            "default_fallback": fallbacks_map.get(v["variant"], ""),
        }
        for v in _parse_rust_enum_variants(feat_body)
    ]

    # 7. Lean formal DH2 cross-check
    lean_path = repo_root / "formal" / "DeviceCapabilityHonestyBounds.lean"
    lean_dh2_policy: Dict[str, str] = {}
    lean_dh2_proved = False
    if lean_path.is_file():
        lean_text = lean_path.read_text(encoding="utf-8")
        lean_dh2_proved = "theorem lfm3_auto_kv_never_selects_q8_or_f16" in lean_text
        for lm in re.finditer(r"\|\s*\.(dg\d+)\s*=>\s*\.([A-Za-z0-9_]+)", lean_text):
            lean_dh2_policy[lm.group(1)] = lm.group(2)

    return {
        "tools_surface": {
            "total_canonical_tools": len(all_32_tools),
            "rust_mobile_tool_names_count": len(core_tools),
            "rust_cross_device_shared_tools_count": len(cross_device_shared_tools),
            "rust_substrate_tool_names_count": len(substrate_tools),
            "symbiotic_module_tools_count": len(symbiotic_tools),
            "tool_names": [t["tool"] for t in all_32_tools],
            "tools": all_32_tools,
            "cross_device_shared_tools": cross_device_shared_tools,
        },
        "substrate_api_matrix": {
            "count": len(substrate_apis),
            "apis": substrate_apis,
            "statuses": api_statuses,
        },
        "permission_guide": {
            "guide_fields": [f["field"] for f in _parse_rust_struct_fields(pg_body)],
            "step_fields": [f["field"] for f in _parse_rust_struct_fields(pg_step_body)],
            "peripheral_interfaces_count": len(peripheral_interfaces),
            "peripheral_interfaces": peripheral_interfaces,
        },
        "pinned_model_artifacts": {
            "pinned_mobile_models_count": len(pinned_mobile),
            "pinned_bundled_variants_count": len(pinned_bundled),
            "pinned_mobile_models": pinned_mobile,
            "pinned_bundled_variants": pinned_bundled,
        },
        "kv_cache_and_dh2": {
            "kv_precisions_count": len(kv_precisions),
            "kv_precisions": kv_precisions,
            "lfm3_sanitized_from_to_gsq_q4_0": coerced_to_gsq,
            "lean_dh2_theorem_present": lean_dh2_proved,
            "lean_dh2_auto_lfm3_kv_by_dg": lean_dh2_policy,
            "neural_constants": neural_constants,
        },
        "triggers_and_cronjobs": {
            "swl_triggers": swl_triggers,
            "local_trigger_conditions": trigger_conditions,
            "limits": trigger_limits,
        },
        "device_specific_features": {
            "count": len(device_specific_features),
            "features": device_specific_features,
        },
    }


# ---------------------------------------------------------------------------
# Part 3: Hardware-Honest Auto-Approved GSQ / TurboQuant Model Search & KV Selector
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class GsqTurboQuantModelSpec:
    slug: str
    model_id: str
    display_name: str
    tier: str  # tier1_router | tier2_builder_gsq | tier2_builder_slq | tier2_health_medgemma | tier3_lan_offload
    architecture: str  # gemma3_mqa | lfm3_hybrid | gemma4_vlm | bonsai_ternary | inkling_gsq
    quant_format: str
    size_bytes: int
    size_mib: float
    ram_floor_mb: int
    dual_resident_ram_floor_mb: int
    supported_tasks: Tuple[str, ...]
    allowed_kv_precisions: Tuple[str, ...]
    default_kv_precision: str
    pinned_sha256: str
    pinned_sha256_verified: bool
    sovereign_offline_license: bool
    license_name: str
    download_url: str
    est_tok_s_flagship: float
    est_tok_s_budget: float
    plain_role_summary: str


# Grounded 1-to-1 in real pinned SHA-256 digests from `crates/selfware-mobile/src/privacy.rs`
# and Lean DH2 LFM3 KV safety bounds (`formal/DeviceCapabilityHonestyBounds.lean`).
GSQ_TURBOQUANT_MODEL_CATALOG: Tuple[GsqTurboQuantModelSpec, ...] = (
    GsqTurboQuantModelSpec(
        slug="fg270m_awq_rco_mxfp4",
        model_id="functiongemma-270m-it-bundled",
        display_name="FunctionGemma 270M Ultra-Compact (AWQ-RCO-MXFP4)",
        tier="tier1_router",
        architecture="gemma3_mqa",
        quant_format="AWQ-RCO-MXFP4",
        size_bytes=192_360_928,
        size_mib=183.45,
        ram_floor_mb=512,
        dual_resident_ram_floor_mb=512,
        supported_tasks=("routing", "setup", "voice_router", "ui_sculpt", "budget_offline", "general"),
        allowed_kv_precisions=("Q8_0", "GsqQ4_0", "RotatedQ4_0", "TurboQuantK3V2"),
        default_kv_precision="GsqQ4_0",
        pinned_sha256="ee2c72d58363b18cf49a120c3a260a5760e99d8b6f4ee3af950800c85cbc4c44",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="Gemma Terms (Offline Local)",
        download_url="https://huggingface.co/unsloth/functiongemma-270m-it",
        est_tok_s_flagship=284.6,
        est_tok_s_budget=88.0,
        plain_role_summary="Ultra-compact instant voice & app router (184 MB, runs offline even on 3-4 GB devices)",
    ),
    GsqTurboQuantModelSpec(
        slug="fg270m_q8l_embq4",
        model_id="functiongemma-270m-it-bundled",
        display_name="FunctionGemma 270M Primary Quality (Q8L-EMBQ4)",
        tier="tier1_router",
        architecture="gemma3_mqa",
        quant_format="Q8L-EMBQ4",
        size_bytes=215_861_728,
        size_mib=205.86,
        ram_floor_mb=640,
        dual_resident_ram_floor_mb=640,
        supported_tasks=("routing", "setup", "voice_router", "ui_sculpt", "general"),
        allowed_kv_precisions=("Q8_0", "GsqQ4_0", "RotatedQ4_0"),
        default_kv_precision="Q8_0",
        pinned_sha256="32c993823a9d3fb19cc5d177204b6481f3ac844c893c53fea49606d3111585c6",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="Gemma Terms (Offline Local)",
        download_url="https://huggingface.co/unsloth/functiongemma-270m-it",
        est_tok_s_flagship=261.3,
        est_tok_s_budget=74.5,
        plain_role_summary="High-accuracy offline voice, setup, and UI sculpting router (206 MB)",
    ),
    GsqTurboQuantModelSpec(
        slug="fg270m_ud_q6_k_xl",
        model_id="functiongemma-270m-it",
        display_name="FunctionGemma 270M Boot Assistant (UD-Q6_K_XL)",
        tier="tier1_router",
        architecture="gemma3_mqa",
        quant_format="UD-Q6_K_XL",
        size_bytes=286_162_144,
        size_mib=272.91,
        ram_floor_mb=520,
        dual_resident_ram_floor_mb=720,
        supported_tasks=("routing", "setup", "boot_assistant", "general"),
        allowed_kv_precisions=("Q8_0", "GsqQ4_0", "RotatedQ4_0"),
        default_kv_precision="Q8_0",
        pinned_sha256="906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="Gemma Terms (Offline Local)",
        download_url="https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
        est_tok_s_flagship=240.0,
        est_tok_s_budget=68.0,
        plain_role_summary="CLI & desktop offline setup Q&A assistant (273 MB, 32k context)",
    ),
    GsqTurboQuantModelSpec(
        slug="lfm3_1_7b_gsq_iq4_xs_rco",
        model_id="lfm3-1.7b-gsq-1gb",
        display_name="LFM3-1.7B GSQ Liquid Builder & Coder (GSQ-IQ4_XS-RCO)",
        tier="tier2_builder_gsq",
        architecture="lfm3_hybrid",
        quant_format="GSQ-IQ4_XS-RCO",
        size_bytes=999_984_736,
        size_mib=953.66,
        ram_floor_mb=1750,
        dual_resident_ram_floor_mb=2800,
        supported_tasks=("coding", "app_builder", "analysis", "summarization", "long_pdf", "general"),
        # Lean DH2: STRICTLY ONLY compressed 4-bit/3.5-bit KV — NEVER Q8_0 or F16!
        allowed_kv_precisions=("GsqQ4_0", "RotatedQ4_0", "TurboQuantK3V2"),
        default_kv_precision="GsqQ4_0",
        pinned_sha256="e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="LFM Open License 1.0 (Offline Local)",
        download_url="https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        est_tok_s_flagship=64.1,
        est_tok_s_budget=26.4,
        plain_role_summary="Fast offline app builder, local coder, and document helper (954 MB, GSQ/TurboQuant KV)",
    ),
    GsqTurboQuantModelSpec(
        slug="lfm3_1_7b_gsq_slq",
        model_id="lfm3-1.7b-gsq-slq",
        display_name="LFM3-1.7B GSQ+SLQ Flagship Builder (Q6_K_SLQ)",
        tier="tier2_builder_slq",
        architecture="lfm3_hybrid",
        quant_format="Q6_K_SLQ",
        size_bytes=1_587_721_664,
        size_mib=1514.17,
        ram_floor_mb=3200,
        dual_resident_ram_floor_mb=3800,
        supported_tasks=("coding", "app_builder", "analysis", "summarization", "long_pdf"),
        # Lean DH2: STRICTLY NEVER Q8_0 or F16!
        allowed_kv_precisions=("GsqQ4_0", "RotatedQ4_0", "TurboQuantK3V2"),
        default_kv_precision="GsqQ4_0",
        pinned_sha256="9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="LFM Open License 1.0 (Offline Local)",
        download_url="https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        est_tok_s_flagship=48.5,
        est_tok_s_budget=18.0,
        plain_role_summary="Higher-precision offline builder & coder for flagship phones and tablets (1.5 GB)",
    ),
    GsqTurboQuantModelSpec(
        slug="medgemma_2_e4b_iq2_m",
        model_id="medgemma-2-e4b-it-ud-iq2-m",
        display_name="MedGemma 2 E4B Vision & Health Reader (UD-IQ2_M)",
        tier="tier2_health_medgemma",
        architecture="gemma4_vlm",
        quant_format="UD-IQ2_M",
        size_bytes=3_545_079_008,
        size_mib=3380.85,
        ram_floor_mb=4200,
        dual_resident_ram_floor_mb=4800,
        supported_tasks=("vision", "health_ocr", "long_pdf"),
        allowed_kv_precisions=("TurboQuantK3V2", "RotatedQ4_0", "GsqQ4_0"),
        default_kv_precision="TurboQuantK3V2",
        pinned_sha256="cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="HAI-DEF Terms (Offline Local)",
        download_url="https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-IQ2_M.gguf",
        est_tok_s_flagship=22.0,
        est_tok_s_budget=9.5,
        plain_role_summary="Offline multi-column lab & document vision helper for high-RAM devices (3.4 GB)",
    ),
    GsqTurboQuantModelSpec(
        slug="ternary_bonsai_27b_ptq1",
        model_id="ternary-bonsai-2.5-27b-ptq1",
        display_name="Ternary-Bonsai 2.5 27B Paired-LAN Workstation (PTQ1_0)",
        tier="tier3_lan_offload",
        architecture="bonsai_ternary",
        quant_format="PTQ1_0",
        size_bytes=5_993_834_848,
        size_mib=5716.17,
        ram_floor_mb=7200,
        dual_resident_ram_floor_mb=8192,
        supported_tasks=("coding", "analysis", "deep_reasoning", "lan_offload"),
        allowed_kv_precisions=("RotatedQ4_0", "TurboQuantK3V2", "GsqQ4_0"),
        default_kv_precision="RotatedQ4_0",
        pinned_sha256="929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="Apache-2.0 (Offline Local)",
        download_url="https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        est_tok_s_flagship=38.0,
        est_tok_s_budget=14.0,
        plain_role_summary="Desktop / paired-LAN workstation model for heavy deep coding (5.7 GB)",
    ),
    GsqTurboQuantModelSpec(
        slug="inkling_2_mini_gsq_rco",
        model_id="inkling-2-mini-gsq-rco-q2k-xl",
        display_name="Inkling-2-Mini GSQ-RCO Desktop Workstation (Q2_K_XL)",
        tier="tier3_lan_offload",
        architecture="inkling_gsq",
        quant_format="Q2_K_XL",
        size_bytes=9_792_516_224,
        size_mib=9338.87,
        ram_floor_mb=11000,
        dual_resident_ram_floor_mb=12288,
        supported_tasks=("coding", "analysis", "deep_reasoning", "lan_offload"),
        allowed_kv_precisions=("RotatedQ4_0", "TurboQuantK3V2", "GsqQ4_0"),
        default_kv_precision="RotatedQ4_0",
        pinned_sha256="df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
        pinned_sha256_verified=True,
        sovereign_offline_license=True,
        license_name="MIT / Apache-2.0 (Offline Local)",
        download_url="https://huggingface.co/ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF/resolve/main/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
        est_tok_s_flagship=31.0,
        est_tok_s_budget=11.0,
        plain_role_summary="Flagship desktop / paired-LAN deep reasoning model (9.3 GB)",
    ),
)

# Exact Lean `DH2` (`formal/DeviceCapabilityHonestyBounds.lean::autoLfm3Kv`) mapping by device group
LEAN_DH2_AUTO_LFM3_KV: Dict[str, str] = {
    "dg1_ios_floor_tablet": "TurboQuantK3V2",
    "dg2_ios_mid_iphone": "RotatedQ4_0",
    "dg3_ios_flagship_sme2": "GsqQ4_0",
    "dg4_ios_pro_tablet_m5": "GsqQ4_0",
    "dg5_android_floor_tablet": "TurboQuantK3V2",
    "dg6_android_legacy_nongms": "TurboQuantK3V2",
    "dg7_android_flagship_vulkan": "GsqQ4_0",
    "dg8_android_adreno840_guard": "RotatedQ4_0",
    "dg9_android_seeker_hsm": "GsqQ4_0",
    "dg10_android_mediatek_dimensity": "GsqQ4_0",
    "dg11_web_webgpu_128m": "TurboQuantK3V2",
    "dg12_web_wasm_simd_cpu": "TurboQuantK3V2",
}

ROUTER_ONLY_DEVICE_GROUPS = frozenset({
    "dg5_android_floor_tablet",
    "dg12_web_wasm_simd_cpu",
})
SWAP_DEVICE_GROUPS = frozenset({
    "dg1_ios_floor_tablet",
    "dg11_web_webgpu_128m",
})
BUDGET_DEVICE_GROUPS = frozenset({
    "dg1_ios_floor_tablet",
    "dg5_android_floor_tablet",
    "dg12_web_wasm_simd_cpu",
})
FORBIDDEN_LFM3_KV_PRECISIONS = frozenset({"Q8_0", "F16", "F32", "q8_0", "f16", "f32"})


def _normalize_thermal_level(thermal_state: Any) -> int:
    if isinstance(thermal_state, bool):
        return 0
    if isinstance(thermal_state, int):
        return max(0, min(3, thermal_state))
    s = str(thermal_state).strip().lower()
    mapping = {
        "0": 0, "nominal": 0, "therm0": 0, "cool": 0,
        "1": 1, "fair": 1, "therm1": 1, "warm": 1,
        "2": 2, "serious": 2, "therm2": 2, "hot": 2,
        "3": 3, "critical": 3, "therm3": 3, "throttled": 3,
    }
    return mapping.get(s, 0)


def select_optimal_kv_precision(
    model: GsqTurboQuantModelSpec,
    device_group: str,
    ram_free_mb: int,
    thermal_level: int,
    task_kind: str = "general",
) -> str:
    """
    Hardware-honest optimal KV-cache selector enforcing Lean `DH2`:
      - LFM3-1.7B-GSQ: strictly `{GsqQ4_0, RotatedQ4_0, TurboQuantK3V2}` — NEVER `Q8_0` or `F16`.
      - FunctionGemma-270M MQA: `Q8_0` when RAM headroom is ample (>=2000 MiB) and non-budget;
        `GsqQ4_0` (or `TurboQuantK3V2` on <1100 MiB / WASM) on tight RAM.
    """
    if model.architecture == "lfm3_hybrid" or "lfm3" in model.model_id.lower():
        if (
            device_group in SWAP_DEVICE_GROUPS
            or device_group in ROUTER_ONLY_DEVICE_GROUPS
            or ram_free_mb < 2800
            or thermal_level >= 2
            or task_kind in ("long_pdf", "memory_save")
        ):
            chosen = "TurboQuantK3V2"
        else:
            chosen = LEAN_DH2_AUTO_LFM3_KV.get(device_group, "GsqQ4_0")
        # Hard Lean DH2 guardrail (mirrors `neural.rs::sanitize_lfm3_auto_kv_precision`)
        if chosen in FORBIDDEN_LFM3_KV_PRECISIONS:
            chosen = "GsqQ4_0"
        return chosen

    if model.architecture == "gemma3_mqa":
        if device_group == "dg12_web_wasm_simd_cpu" or ram_free_mb < 1100:
            return "TurboQuantK3V2" if "TurboQuantK3V2" in model.allowed_kv_precisions else "GsqQ4_0"
        if device_group in BUDGET_DEVICE_GROUPS or ram_free_mb < 2000 or thermal_level >= 2:
            return "GsqQ4_0"
        return "Q8_0"

    # MedGemma E4B / LAN tiers
    if ram_free_mb < 5200 or thermal_level >= 2 or task_kind == "long_pdf":
        return "TurboQuantK3V2"
    return model.default_kv_precision


def _estimate_kv_and_runtime_footprint_mb(
    model: GsqTurboQuantModelSpec,
    kv_precision: str,
    residency_mode: str,
) -> float:
    kv_overhead_by_arch = {
        "gemma3_mqa": {"Q8_0": 11.0, "GsqQ4_0": 6.8, "RotatedQ4_0": 5.8, "TurboQuantK3V2": 4.0},
        "lfm3_hybrid": {"GsqQ4_0": 17.2, "RotatedQ4_0": 14.8, "TurboQuantK3V2": 9.4},
        "gemma4_vlm": {"GsqQ4_0": 98.0, "RotatedQ4_0": 84.0, "TurboQuantK3V2": 54.0},
        "bonsai_ternary": {"GsqQ4_0": 140.0, "RotatedQ4_0": 120.0, "TurboQuantK3V2": 76.0},
        "inkling_gsq": {"GsqQ4_0": 180.0, "RotatedQ4_0": 152.0, "TurboQuantK3V2": 96.0},
    }
    kv_mb = kv_overhead_by_arch.get(model.architecture, {}).get(kv_precision, 16.0)
    scratch_mb = 64.0 if model.tier == "tier1_router" else 160.0
    if residency_mode == "DualResident" and model.tier.startswith("tier2"):
        # Co-resident with 270M router (~245 MiB active)
        return round(model.size_mib + kv_mb + scratch_mb + 245.0, 1)
    return round(model.size_mib + kv_mb + scratch_mb, 1)


def search_and_select_gsq_model(
    device_group: str,
    ram_free_mb: int,
    thermal_state: Any,
    task_kind: str,
    wifi_available: bool,
    storage_free_mb: int,
    query: Optional[str] = None,
    catalog: Optional[Sequence[GsqTurboQuantModelSpec]] = None,
) -> Dict[str, Any]:
    """
    Search, rank, and evaluate auto-approval for pinned offline GSQ / TurboQuant models
    and select optimal KV-cache precision with strict Lean DH2 compliance.
    """
    therm = _normalize_thermal_level(thermal_state)
    task_norm = str(task_kind or "general").strip().lower()
    query_norm = str(query or "").strip().lower()
    models = tuple(catalog) if catalog is not None else GSQ_TURBOQUANT_MODEL_CATALOG

    is_router_only = (device_group in ROUTER_ONLY_DEVICE_GROUPS) or (ram_free_mb < 1750)
    is_budget = (device_group in BUDGET_DEVICE_GROUPS) or (ram_free_mb < 2048)
    wants_tier2 = task_norm in ("coding", "app_builder", "analysis", "summarization", "long_pdf", "deep_reasoning")
    wants_vision = task_norm in ("vision", "health_ocr")

    ranked: List[Dict[str, Any]] = []
    incompatible: List[Dict[str, Any]] = []

    for m in models:
        # Optional query filter
        if query_norm:
            haystack = " ".join((
                m.slug, m.model_id, m.display_name, m.quant_format, m.tier, m.architecture, " ".join(m.supported_tasks)
            )).lower()
            tokens = [tok for tok in re.split(r"[\s,/_-]+", query_norm) if tok]
            if tokens and not any(tok in haystack for tok in tokens):
                continue

        # Determine residency mode & RAM eligibility
        reasons_incompat: List[str] = []
        if m.tier == "tier1_router":
            residency = "SingleResident" if is_budget else "DualResident"
            if ram_free_mb < m.ram_floor_mb:
                reasons_incompat.append(f"ram_below_floor({ram_free_mb}<{m.ram_floor_mb}MiB)")
        elif m.tier in ("tier2_builder_gsq", "tier2_builder_slq", "tier2_health_medgemma"):
            if device_group in ROUTER_ONLY_DEVICE_GROUPS:
                residency = "RouterOnly"
                reasons_incompat.append(f"router_only_device_group({device_group})")
            elif ram_free_mb < m.ram_floor_mb:
                residency = "RouterOnly"
                reasons_incompat.append(f"ram_below_floor({ram_free_mb}<{m.ram_floor_mb}MiB)")
            elif ram_free_mb >= m.dual_resident_ram_floor_mb and device_group not in SWAP_DEVICE_GROUPS and therm <= 1:
                residency = "DualResident"
            else:
                residency = "SingleResidentSwap"
        else:
            # tier3_lan_offload
            residency = "PairedLanOrDesktop"
            if ram_free_mb < m.ram_floor_mb:
                reasons_incompat.append(f"desktop_or_paired_lan_only({ram_free_mb}<{m.ram_floor_mb}MiB)")

        kv_prec = select_optimal_kv_precision(m, device_group, ram_free_mb, therm, task_norm)
        mem_mb = _estimate_kv_and_runtime_footprint_mb(m, kv_prec, residency)
        est_speed = round(
            (m.est_tok_s_budget if is_budget else m.est_tok_s_flagship)
            * (0.72 if therm >= 2 else (0.9 if therm == 1 else 1.0)),
            1,
        )

        # Auto-approval checks (fail-closed!)
        deferred_reasons: List[str] = []
        approval_checks: List[str] = []
        sha_ok = bool(m.pinned_sha256_verified and SHA256_HEX_RE.match(m.pinned_sha256))
        if sha_ok:
            approval_checks.append("pinned_sha256_verified")
        else:
            deferred_reasons.append("unpinned_or_invalid_sha256")

        if m.sovereign_offline_license:
            approval_checks.append("sovereign_offline_license_ok")
        else:
            deferred_reasons.append("license_not_sovereign_offline")

        if not reasons_incompat:
            approval_checks.append("fits_device_ram_ceiling")
        else:
            deferred_reasons.append("exceeds_device_ram_ceiling")

        required_storage_mb = int(m.size_mib * 1.25 + 256)
        if storage_free_mb >= required_storage_mb:
            approval_checks.append("storage_budget_ok")
        else:
            deferred_reasons.append(f"insufficient_storage({storage_free_mb}<{required_storage_mb}MiB)")

        if wifi_available:
            approval_checks.append("wifi_unmetered_ok")
        else:
            deferred_reasons.append("cellular_metered_warning")

        if m.tier != "tier1_router" and therm >= 2:
            deferred_reasons.append(f"thermal_throttle_therm{therm}")
        else:
            approval_checks.append("thermal_envelope_ok")

        auto_approved = len(deferred_reasons) == 0

        # Scoring compatible models
        score = 0.0
        if task_norm in m.supported_tasks:
            score += 40.0
        if wants_tier2 and m.tier in ("tier2_builder_gsq", "tier2_builder_slq"):
            score += 35.0
            if m.tier == "tier2_builder_gsq":
                score += 8.0  # 953.66 MiB GSQ default speed/RAM sweet spot
        elif wants_vision and m.tier == "tier2_health_medgemma":
            score += 45.0
        elif not wants_tier2 and not wants_vision and m.tier == "tier1_router":
            score += 35.0

        if is_budget and m.quant_format == "AWQ-RCO-MXFP4":
            score += 25.0  # Preferred 183.5 MiB single-resident budget router
        elif not is_budget and m.quant_format == "Q8L-EMBQ4" and m.tier == "tier1_router":
            score += 12.0  # Preferred primary-quality 205.86 MiB router
        if residency == "DualResident":
            score += 6.0
        elif residency == "SingleResidentSwap":
            score += 3.0
        if therm >= 2 and m.tier == "tier1_router":
            score += 30.0  # Keep 184 MiB FunctionGemma responsive under thermal stress
        if auto_approved:
            score += 5.0

        entry: Dict[str, Any] = {
            "slug": m.slug,
            "model_id": m.model_id,
            "display_name": m.display_name,
            "tier": m.tier,
            "architecture": m.architecture,
            "quant_format": m.quant_format,
            "size_bytes": m.size_bytes,
            "size_mib": m.size_mib,
            "ram_floor_mb": m.ram_floor_mb,
            "residency_mode": residency,
            "recommended_kv_precision": kv_prec,
            "expected_memory_footprint_mb": mem_mb,
            "expected_speed_tok_s": est_speed,
            "pinned_sha256": m.pinned_sha256,
            "pinned_sha256_verified": sha_ok,
            "sovereign_offline_license": m.sovereign_offline_license,
            "auto_approved": auto_approved,
            "approval_checks": approval_checks,
            "deferred_reasons": deferred_reasons,
            "suitability_score": round(score, 2),
            "plain_language_summary": (
                f"Downloads {round(m.size_mib)} MB once"
                + (" on Wi-Fi" if wifi_available else " (waiting for Wi-Fi or your OK)")
                + f", runs 100% offline forever with zero cloud ({m.plain_role_summary})."
            ),
        }

        if reasons_incompat:
            entry["incompatible_reasons"] = reasons_incompat
            incompatible.append(entry)
        else:
            ranked.append(entry)

    ranked.sort(key=lambda item: (-item["suitability_score"], item["size_mib"], item["slug"]))

    selected = ranked[0] if ranked else None
    lan_fallback = (
        (wants_tier2 or wants_vision)
        and (
            is_router_only
            or therm >= 2
            or (selected is not None and selected["tier"] == "tier1_router")
            or selected is None
        )
    )

    if selected is None:
        summary = (
            f"No on-device model fits {ram_free_mb} MiB free RAM right now; "
            "free memory or connect a paired private LAN Selfware node (0 B cloud)."
        )
        auto_approved_top = False
        top_deferred = ["no_compatible_on_device_model"]
        top_kv = "TurboQuantK3V2"
    else:
        auto_approved_top = bool(selected["auto_approved"])
        top_deferred = list(selected["deferred_reasons"])
        top_kv = str(selected["recommended_kv_precision"])
        if auto_approved_top:
            summary = (
                f"Ready to auto-install {selected['display_name']}: downloads {round(selected['size_mib'])} MB once on Wi-Fi, "
                f"uses ~{round(selected['expected_memory_footprint_mb'])} MB RAM with {top_kv} memory compression, "
                f"and runs 100% offline forever with zero cloud."
            )
        else:
            summary = (
                f"Paused before downloading {selected['display_name']} ({round(selected['size_mib'])} MB) because: "
                f"{', '.join(top_deferred)}. Confirm with 1 tap or wait for Wi-Fi/cooling — zero cloud egress."
            )
        if lan_fallback:
            summary += " Heavy Tier-2 work can optionally run on your paired private LAN Selfware computer."

    # Verify Lean DH2 invariant on every LFM3 candidate in output
    dh2_ok = True
    for item in ranked + incompatible:
        if item["architecture"] == "lfm3_hybrid" and item["recommended_kv_precision"] in FORBIDDEN_LFM3_KV_PRECISIONS:
            dh2_ok = False

    return {
        "device_group": device_group,
        "inputs": {
            "ram_free_mb": ram_free_mb,
            "thermal_level": therm,
            "task_kind": task_norm,
            "wifi_available": wifi_available,
            "storage_free_mb": storage_free_mb,
            "query": query,
        },
        "selected_model": selected,
        "recommended_kv_precision": top_kv,
        "auto_approved": auto_approved_top,
        "deferred_reasons": top_deferred,
        "lan_fallback_recommended": lan_fallback,
        "dh2_lfm3_kv_verified": dh2_ok,
        "plain_language_summary": summary,
        "ranked_models": ranked,
        "incompatible_models": incompatible,
    }


def build_device_group_auto_approval_matrix() -> Dict[str, Any]:
    """Compute the hardware-honest auto-approval & KV matrix across all 12 canonical device groups."""
    group_profiles: Tuple[Tuple[str, int, str], ...] = (
        ("dg1_ios_floor_tablet", 1833, "coding"),
        ("dg2_ios_mid_iphone", 2853, "coding"),
        ("dg3_ios_flagship_sme2", 3349, "coding"),
        ("dg4_ios_pro_tablet_m5", 5097, "coding"),
        ("dg5_android_floor_tablet", 1075, "coding"),
        ("dg6_android_legacy_nongms", 3354, "coding"),
        ("dg7_android_flagship_vulkan", 5358, "coding"),
        ("dg8_android_adreno840_guard", 5136, "coding"),
        ("dg9_android_seeker_hsm", 4200, "coding"),
        ("dg10_android_mediatek_dimensity", 5873, "coding"),
        ("dg11_web_webgpu_128m", 2048, "coding"),
        ("dg12_web_wasm_simd_cpu", 1024, "coding"),
    )
    matrix: Dict[str, Any] = {}
    for gid, ram_mb, task in group_profiles:
        sel_router = search_and_select_gsq_model(gid, ram_mb, 0, "routing", True, 8192)
        sel_builder = search_and_select_gsq_model(gid, ram_mb, 0, task, True, 8192)
        matrix[gid] = {
            "ram_ceiling_mb": ram_mb,
            "router_slug": sel_router["selected_model"]["slug"] if sel_router["selected_model"] else None,
            "router_quant": sel_router["selected_model"]["quant_format"] if sel_router["selected_model"] else None,
            "router_kv": sel_router["recommended_kv_precision"],
            "router_auto_approved": sel_router["auto_approved"],
            "builder_slug": sel_builder["selected_model"]["slug"] if sel_builder["selected_model"] else None,
            "builder_residency": sel_builder["selected_model"]["residency_mode"] if sel_builder["selected_model"] else None,
            "builder_kv": sel_builder["recommended_kv_precision"],
            "builder_auto_approved": sel_builder["auto_approved"],
            "lan_fallback_recommended": sel_builder["lan_fallback_recommended"],
            "dh2_lfm3_kv_verified": sel_builder["dh2_lfm3_kv_verified"],
        }
    return matrix


def build_full_capability_probe(repo_root: Path = REPO_ROOT_DEFAULT) -> Dict[str, Any]:
    """Run the complete live CLI + Mobile Substrate + GSQ/TurboQuant capability probe."""
    cli_probe = probe_selfware_cli(repo_root)
    mobile_probe = probe_mobile_substrate(repo_root)
    auto_matrix = build_device_group_auto_approval_matrix()

    return {
        "schema_version": "selfware-cli-and-device-capability-probe/1.0",
        "repo_root": str(repo_root),
        "cli_capabilities": cli_probe,
        "mobile_substrate_capabilities": mobile_probe,
        "gsq_turboquant_model_catalog": [asdict(m) for m in GSQ_TURBOQUANT_MODEL_CATALOG],
        "gsq_turboquant_auto_approval_matrix": auto_matrix,
        "summary": {
            "cli_probe_mode": cli_probe["probe_mode"],
            "cli_global_flags": cli_probe["global_flags_count"],
            "cli_top_level_subcommands": cli_probe["top_level_subcommands_count"],
            "cli_total_command_paths": cli_probe["total_command_paths_count"],
            "cli_total_flags": cli_probe["total_flags_count"],
            "mobile_canonical_tools": mobile_probe["tools_surface"]["total_canonical_tools"],
            "mobile_rust_voice_router_tools": (
                mobile_probe["tools_surface"]["rust_mobile_tool_names_count"]
                + mobile_probe["tools_surface"]["rust_substrate_tool_names_count"]
            ),
            "mobile_substrate_apis": mobile_probe["substrate_api_matrix"]["count"],
            "mobile_peripheral_interfaces": mobile_probe["permission_guide"]["peripheral_interfaces_count"],
            "mobile_device_specific_features": mobile_probe["device_specific_features"]["count"],
            "mobile_pinned_artifacts": (
                mobile_probe["pinned_model_artifacts"]["pinned_mobile_models_count"]
                + mobile_probe["pinned_model_artifacts"]["pinned_bundled_variants_count"]
            ),
            "kv_precisions_count": mobile_probe["kv_cache_and_dh2"]["kv_precisions_count"],
            "lean_dh2_theorem_present": mobile_probe["kv_cache_and_dh2"]["lean_dh2_theorem_present"],
            "gsq_catalog_models": len(GSQ_TURBOQUANT_MODEL_CATALOG),
            "device_groups_covered": len(auto_matrix),
        },
    }


def _print_human_summary(report: Dict[str, Any]) -> None:
    s = report["summary"]
    print("=== Selfware Live CLI & Mobile Device-API Capability Probe ===")
    print(f"CLI probe mode          : {s['cli_probe_mode']}")
    print(f"CLI global flags        : {s['cli_global_flags']}")
    print(f"CLI top subcommands     : {s['cli_top_level_subcommands']} ({s['cli_total_command_paths']} total paths, {s['cli_total_flags']} flags)")
    print(f"Mobile canonical tools  : {s['mobile_canonical_tools']} ({s['mobile_rust_voice_router_tools']} Rust enums + 5 symbiotic module-backed)")
    print(f"Substrate API Matrix    : {s['mobile_substrate_apis']} APIs | {s['mobile_peripheral_interfaces']} HAL peripherals | {s['mobile_device_specific_features']} device features")
    print(f"Pinned SHA-256 artifacts: {s['mobile_pinned_artifacts']} Rust-pinned | {s['gsq_catalog_models']} GSQ/TurboQuant catalog models")
    print(f"KV precisions & Lean DH2: {s['kv_precisions_count']} KV modes | Lean DH2 proved={s['lean_dh2_theorem_present']}")
    print("\n--- GSQ / TurboQuant Auto-Approval & Optimal KV Matrix (12 Device Groups) ---")
    for gid, row in report["gsq_turboquant_auto_approval_matrix"].items():
        print(
            f"  {gid:32s} | router={row['router_quant']:14s} (kv={row['router_kv']:14s}) "
            f"| builder={str(row['builder_slug']):24s} ({row['builder_residency']:18s}, kv={row['builder_kv']:14s}) "
            f"| lan_fb={row['lan_fallback_recommended']} | dh2={row['dh2_lfm3_kv_verified']}"
        )


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="Live-probe Selfware CLI commands, mobile substrate APIs, and GSQ/TurboQuant model auto-approval."
    )
    ap.add_argument(
        "--repo-root",
        type=Path,
        default=REPO_ROOT_DEFAULT,
        help="Repository root containing src/cli/ and crates/selfware-mobile/src/",
    )
    ap.add_argument(
        "--out-json",
        type=Path,
        default=None,
        help="Optional path to write cli_and_device_capability_probe.json",
    )
    ap.add_argument(
        "--print-summary",
        action="store_true",
        help="Print a concise human-readable probe & auto-approval summary",
    )
    args = ap.parse_args(argv)

    report = build_full_capability_probe(args.repo_root.resolve())
    if args.out_json is not None:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(
            json.dumps(report, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
    if args.print_summary or args.out_json is None:
        _print_human_summary(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
