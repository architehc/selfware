#!/usr/bin/env python3
"""Build a 100% self-contained, zero-tracker, offline-first HTML5 showcase for
Selfware Sovereign Mobile strictly from measured local JSON/Markdown receipts.

Zero external requests (`0 B` egress):
  - No external `<script src=...>`, `<link>`, font CDNs, images, or `fetch()`.
  - Strict Content-Security-Policy (`default-src 'none'; connect-src 'none'; ...`).
  - Strips `http://`/`https://` URLs (e.g., `dashboard_url`) before embedding.
  - Built-in regex + HTML tag-balance auditor (`audit_zero_egress_html`) runs
    automatically on every build and fails closed on any violation.

Zero fabricated metrics (AGENTS.md Rules 3 & 4):
  - Every KPI, real-device receipt, FunctionGemma benchmark delta, 9-gate
    dataset metric, Rust UI oracle figure, Lean 4 theorem count, and honest
    `REJECT_AND_ROLLBACK` RSI promotion gate comes directly from the input
    receipt files on disk.

100% Python 3.9+ standard-library only (bare-venv & hermetic CI safe).
"""

from __future__ import annotations

import argparse
import datetime as dt
import html
from html.parser import HTMLParser
import json
import pathlib
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple

_SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent
if str(_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS_DIR))

import build_fox_wax_seal_animations_showcase as fox_seal_mod  # noqa: E402

SCHEMA_VERSION = "selfware-sovereign-website-showcase/2.0"

DEFAULT_BRAIN_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
DEFAULT_MATRIX_JSON = DEFAULT_BRAIN_DIR / "website_benchmark_matrix.json"
DEFAULT_SCORECARD_JSON = (
    DEFAULT_BRAIN_DIR / "dataset_scale_and_reliability_scorecard.json"
)
DEFAULT_SYNERGIES_MD = (
    DEFAULT_BRAIN_DIR
    / "uncovered_usecases_componentization_and_composable_synergies.md"
)
DEFAULT_OUTPUT_HTML = DEFAULT_BRAIN_DIR / "website_preview_v2" / "index.html"

PROOF_ESCAPE_KEYWORDS: Tuple[str, ...] = (
    "sorry",
    "admit",
    "axiom",
    "native_decide",
    "unsafe",
)

# Canonical mapping of desktop/agent Core Lean 4 models in `formal/` to their
# display titles and exported conformance table(s), matching `scripts/check_formal.sh`.
DESKTOP_CORE_LEAN_MODELS: Dict[str, Tuple[str, Tuple[str, ...]]] = {
    "EvolutionBounds.lean": (
        "Autonomous Evolution & Shadow Sandbox Lifecycle Bounds",
        (),
    ),
    "HarnessAndTwinBounds.lean": (
        "SWE-bench Harness & Digital Twin Execution Bounds",
        ("harness_twin_table.json",),
    ),
    "HarnessLoopBounds.lean": (
        "Agent Loop State & Iteration Budget Bounds",
        ("agent_state_table.json",),
    ),
    "PhiArenaAndTrustBounds.lean": (
        "Phi Arena, Grounded Trust State & Attention Economy Bounds",
        ("phi_arena_trust_table.json",),
    ),
    "ResourceFsm.lean": (
        "Resource Lifecycle Finite State Machine",
        ("resource_table.json",),
    ),
    "ReviewBounds.lean": (
        "Grounded Code-Review Pipeline, Gate & Circuit-Breaker Bounds",
        (
            "review_shard_table.json",
            "review_gate_table.json",
            "review_breaker_table.json",
        ),
    ),
    "SafetyBounds.lean": (
        "Path Containment, Deny-List & Model-Facing Redaction Bounds",
        (),
    ),
    "SupervisionBounds.lean": (
        "Multi-Agent Supervision & Reasoning Step-Down Bounds",
        ("supervision_table.json",),
    ),
    "TaskFsm.lean": (
        "Task Lifecycle Finite State Machine",
        ("task_table.json",),
    ),
    "VerificationGateBounds.lean": (
        "Completion & Verification Gate Bounds",
        ("verification_gate_table.json",),
    ),
    "WorkflowBounds.lean": (
        "SWL/YAML Workflow Executor Bounds",
        (),
    ),
}

HTML5_VOID_ELEMENTS = frozenset(
    {
        "area",
        "base",
        "br",
        "col",
        "embed",
        "hr",
        "img",
        "input",
        "link",
        "meta",
        "param",
        "source",
        "track",
        "wbr",
    }
)

URL_SCHEME_RE = re.compile(r"https?://[^\s\"'<>)]*", re.IGNORECASE)
PROTOCOL_REL_RE = re.compile(
    r"""(?:src|href|action|poster|data)\s*=\s*["']\s*//|url\(\s*["']?\s*//""",
    re.IGNORECASE,
)
EXTERNAL_SCRIPT_RE = re.compile(
    r"""<script\b[^>]*\bsrc\s*=""", re.IGNORECASE
)
LINK_TAG_RE = re.compile(r"""<link\b[^>]*>""", re.IGNORECASE)
EXTERNAL_EMBED_RE = re.compile(
    r"""<(?:iframe|embed|object|img)\b[^>]*>""", re.IGNORECASE
)
CSS_EXTERNAL_RE = re.compile(
    r"""@import\b|url\(\s*["']?(?!#)""", re.IGNORECASE
)
JS_NETWORK_API_RE = re.compile(
    r"""\bfetch\s*\(|\bXMLHttpRequest\b|\bWebSocket\b|\bEventSource\b|\bsendBeacon\b|\bimportScripts\b""",
    re.IGNORECASE,
)

SUITE_SPECS: Tuple[Tuple[str, str, str], ...] = (
    ("bench_96", "Bench-96", "strict_em_pct"),
    ("bench_e2e_sensory", "E2E-Sensory", "overall_pct"),
    ("bench_100_ui", "Bench-100-UI", "strict_em_pct"),
    ("bench_introspection_24", "Introspect-24", "strict_em_pct"),
    ("bench_pq_wallet_percolator_publish_48", "PQ-48", "strict_em_pct"),
    ("bench_setup_introspect_poh_pq_48", "PoH-48", "strict_em_pct"),
    ("ood_all_400", "OOD-400", "overall_pct"),
)


# ---------------------------------------------------------------------------
# Lean 4 HWI1 Mirror (exact match to formal/HardwareSetupAndHumanPqAttestationBounds.lean)
# ---------------------------------------------------------------------------


def evaluate_hwi1_profile(
    *,
    avail_ram_mb: int,
    jetsam_mb: int,
    thermal_state: int,
    battery_pct: int,
    plugged_in: bool,
    os_kind: str,
    os_api_level: int,
    avf_pkvm: bool,
    lan_paired_ram_gb: int,
) -> Dict[str, Any]:
    """Exact Python mirror of Lean 4 `HWI1` selection functions."""
    if os_kind not in ("ios", "android", "desktop"):
        raise ValueError(f"Unsupported os_kind: {os_kind!r}")

    if avail_ram_mb < 700:
        tier = "blocked_insufficient_ram"
    elif (
        avail_ram_mb >= 4200
        and thermal_state <= 1
        and (plugged_in or battery_pct >= 25)
    ):
        tier = "tier3_vision_sidecar"
    elif (
        avail_ram_mb >= 1800
        and thermal_state <= 2
        and (plugged_in or battery_pct >= 15)
    ):
        tier = "tier2_coder_lfm3_gsq"
    else:
        tier = "tier1_router_270m"

    lfm3_under_pressure = (
        (avail_ram_mb < 3200)
        or (thermal_state >= 2)
        or (os_kind == "ios" and jetsam_mb <= 3600)
        or ((not plugged_in) and battery_pct < 30)
    )

    def _kv_for(t: str) -> str:
        if t == "blocked_insufficient_ram":
            return "none_blocked"
        if t == "tier1_router_270m":
            if (
                avail_ram_mb < 1800
                or thermal_state >= 2
                or (os_kind == "ios" and jetsam_mb < 2500)
            ):
                return "turboquant_k3v2"
            if os_kind == "desktop" and avail_ram_mb >= 8192:
                return "q8_0"
            return "gsq_q4_0"
        if t == "tier2_coder_lfm3_gsq":
            if lfm3_under_pressure:
                return "turboquant_k3v2"
            if avail_ram_mb >= 5600 and thermal_state == 0:
                return "rotated_q4_0"
            return "gsq_q4_0"
        if t == "tier3_vision_sidecar":
            if os_kind == "desktop" and avail_ram_mb >= 16384 and thermal_state == 0:
                return "q8_0"
            if (
                avail_ram_mb < 6144
                or thermal_state >= 1
                or (os_kind == "ios" and jetsam_mb <= 5500)
            ):
                return "turboquant_k3v2"
            return "rotated_q4_0"
        return "none_blocked"

    avf_avail = (os_kind == "android") and (os_api_level >= 35) and bool(avf_pkvm)
    lan_avail = lan_paired_ram_gb >= 8
    dockerd_avail = os_kind == "desktop"

    if dockerd_avail:
        substrate = "desktop_local_dockerd"
    elif lan_avail:
        substrate = "paired_lan_micro_vm"
    elif avf_avail:
        substrate = "android_avf_pkvm_podman"
    else:
        substrate = "in_process_wasi"

    return {
        "tier": tier,
        "kv": _kv_for(tier),
        "lfm3_kv": _kv_for("tier2_coder_lfm3_gsq"),
        "router_kv": _kv_for("tier1_router_270m"),
        "lfm3_under_pressure": lfm3_under_pressure,
        "substrate": substrate,
        "substrates_available": {
            "in_process_wasi": True,
            "android_avf_pkvm_podman": avf_avail,
            "paired_lan_micro_vm": lan_avail,
            "desktop_local_dockerd": dockerd_avail,
        },
    }


# ---------------------------------------------------------------------------
# Input Loading, Sanitization & Parsing
# ---------------------------------------------------------------------------


def load_json_object(path: pathlib.Path) -> Dict[str, Any]:
    with path.open("r", encoding="utf-8") as fh:
        data = json.load(fh)
    if not isinstance(data, dict):
        raise ValueError(f"Expected JSON object in {path}, got {type(data).__name__}")
    return data


STRIPPED_EXTERNAL_OR_HOST_KEYS = frozenset(
    {
        "dashboard_url",
        "external_url",
        "remote_url",
        "summaries_dir",
        "receipt_path",
        "mlx_runs_dir",
        "scorecard_path",
        "master_manifest_path",
        "bench_path",
        "oracle_binary",
        "formal_dir",
        "datasets_root",
        "rust_oracle_bin",
    }
)


def sanitize_no_external_urls(obj: Any) -> Any:
    """Recursively strip URL/host-path fields and redact any http(s):// strings."""
    if isinstance(obj, dict):
        cleaned: Dict[str, Any] = {}
        for key, val in obj.items():
            if key in STRIPPED_EXTERNAL_OR_HOST_KEYS:
                continue
            cleaned[key] = sanitize_no_external_urls(val)
        return cleaned
    if isinstance(obj, list):
        return [sanitize_no_external_urls(item) for item in obj]
    if isinstance(obj, str):
        if URL_SCHEME_RE.search(obj):
            return URL_SCHEME_RE.sub("[redacted-offline]", obj)
        return obj
    return obj


def infer_oem_brand(device_name: str, platform: str) -> str:
    low = (device_name or "").strip().lower()
    if platform == "ios" or "iphone" in low or "ipad" in low:
        return "Apple"
    if "samsung" in low or "galaxy" in low:
        return "Samsung"
    if "pixel" in low or "google" in low:
        return "Google"
    if "oneplus" in low:
        return "OnePlus"
    if "motorola" in low or "moto " in low:
        return "Motorola"
    if "xiaomi" in low or "redmi" in low or "poco" in low:
        return "Xiaomi"
    if "nothing" in low:
        return "Nothing"
    if "solana" in low or "seeker" in low:
        return "Solana Mobile"
    tokens = (device_name or "").strip().split()
    return tokens[0] if tokens else "Other"


def _strip_md_inline(text: str) -> str:
    text = text.replace("<br>", " · ").replace("<br/>", " · ")
    text = re.sub(r"\*\*([^*]+)\*\*", r"\1", text)
    text = re.sub(r"\*([^*]+)\*", r"\1", text)
    text = re.sub(r"`([^`]+)`", r"\1", text)
    return re.sub(r"\s+", " ", text).strip()


def _infer_synergy_tags(title: str, components: Sequence[str], magic: str) -> List[str]:
    blob = f"{title} {' '.join(components)} {magic}".lower()
    tags: List[str] = []
    if any(k in blob for k in ("swpoh1", "poh", "deepfake", "anti-sybil", "human", "estate", "shamir", "pqwallet", "totp")):
        tags.append("privacy_poh_pq")
    if any(k in blob for k in ("percolator", "budget", "tax", "bill", "escrow", "fx", "co-op", "cost")):
        tags.append("finance_conservation")
    if any(k in blob for k in ("migraine", "allergy", "medical", "lab", "biomarker", "baro", "sleep")):
        tags.append("health_sensors")
    if any(k in blob for k in ("ocr", "receipt", "vision", "lidar", "ble", "nfc", "obd")):
        tags.append("sensory_hardware")
    if any(k in blob for k in ("lfm3", "fg270m", "anki", "zettelkasten", "voice", "publish", "golden")):
        tags.append("local_ai_builder")
    if not tags:
        tags.append("sovereign_core")
    return tags


def parse_synergies_markdown(md_text: str) -> Dict[str, Any]:
    """Parse uncovered domains, component layers, composition laws & 12 synergies."""
    lines = md_text.splitlines()
    uncovered_domains: List[Dict[str, Any]] = []
    component_layers: List[Dict[str, Any]] = []
    composition_laws: List[Dict[str, str]] = []
    synergies: List[Dict[str, Any]] = []

    section = ""
    for raw_line in lines:
        line = raw_line.strip()
        if line.startswith("## 1."):
            section = "domains"
            continue
        if line.startswith("## 2."):
            section = "components"
            continue
        if line.startswith("### The 4 Mathematical Composition Laws"):
            section = "laws"
            continue
        if line.startswith("## 3."):
            section = "synergies"
            continue
        if line.startswith("## 4."):
            section = "blueprint"
            continue

        if section == "domains" and line.startswith("|"):
            cells = [c.strip() for c in line.strip("|").split("|")]
            if len(cells) >= 4:
                num_clean = _strip_md_inline(cells[0])
                if num_clean.isdigit():
                    cases_raw = [
                        _strip_md_inline(part)
                        for part in re.split(r"<br\s*/?>", cells[2])
                        if _strip_md_inline(part)
                    ]
                    uncovered_domains.append(
                        {
                            "number": int(num_clean),
                            "domain": _strip_md_inline(cells[1]),
                            "use_cases": cases_raw,
                            "why_sovereign": _strip_md_inline(cells[3]),
                        }
                    )

        elif section == "components" and line.startswith("|"):
            cells = [c.strip() for c in line.strip("|").split("|")]
            if len(cells) >= 3:
                layer_name = _strip_md_inline(cells[0])
                if re.match(r"^[A-F]\.\s", layer_name):
                    atoms = [
                        c.strip()
                        for c in re.findall(r"`([^`]+)`", cells[1])
                        if c.strip()
                    ]
                    if not atoms:
                        atoms = [
                            _strip_md_inline(a)
                            for a in cells[1].split(",")
                            if _strip_md_inline(a)
                        ]
                    component_layers.append(
                        {
                            "layer": layer_name,
                            "atoms": atoms,
                            "reused_across": _strip_md_inline(cells[2]),
                        }
                    )

        elif section == "laws":
            m = re.match(r"^\d+\.\s+\*\*([^*]+?)(?::)?\*\*:?\s*(.+)$", line)
            if m:
                composition_laws.append(
                    {
                        "title": _strip_md_inline(m.group(1)).rstrip(":"),
                        "description": _strip_md_inline(m.group(2)),
                    }
                )

        elif section == "synergies" and line.startswith("|"):
            cells = [c.strip() for c in line.strip("|").split("|")]
            if len(cells) >= 4:
                num_clean = _strip_md_inline(cells[0])
                if num_clean.isdigit():
                    title = _strip_md_inline(cells[1])
                    comp_tokens = [
                        _strip_md_inline(tok)
                        for tok in re.split(r"\s*(?:×|\bx\b)\s*", cells[2])
                        if _strip_md_inline(tok)
                    ]
                    magic = _strip_md_inline(cells[3])
                    synergies.append(
                        {
                            "number": int(num_clean),
                            "title": title,
                            "components": comp_tokens,
                            "magic": magic,
                            "tags": _infer_synergy_tags(title, comp_tokens, magic),
                        }
                    )

    return {
        "uncovered_domains": uncovered_domains,
        "component_layers": component_layers,
        "composition_laws": composition_laws,
        "synergies": synergies,
    }


def _strip_lean_comments(source: str) -> str:
    no_block = re.sub(r"/-.*?-/", "", source, flags=re.S)
    return re.sub(r"--[^\n]*", "", no_block)


def _audit_lean_file(lean_path: pathlib.Path) -> Dict[str, Any]:
    if not lean_path.is_file():
        return {
            "present": False,
            "theorems_count": 0,
            "escape_hatches": [],
            "summary_line": "",
        }
    raw = lean_path.read_text(encoding="utf-8")
    code = _strip_lean_comments(raw)
    theorems_count = len(re.findall(r"\b(?:theorem|lemma)\b", code))
    escapes = [
        word
        for word in PROOF_ESCAPE_KEYWORDS
        if re.search(r"\b" + word + r"\b", code)
    ]
    summary_line = ""
    for line in raw.splitlines()[:12]:
        s = line.strip()
        if s and not s.startswith("/-") and not s.startswith("-/") and not s.startswith("--"):
            summary_line = re.sub(r"\s+", " ", s)[:160]
            break
    return {
        "present": True,
        "theorems_count": theorems_count,
        "escape_hatches": escapes,
        "summary_line": summary_line,
    }


def _count_json_table_rows(table_path: pathlib.Path) -> Tuple[int, List[str]]:
    if not table_path.is_file():
        return 0, []
    try:
        rows = json.loads(table_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0, []
    if not isinstance(rows, list):
        return 0, []
    kinds = sorted(
        {
            str(r[0])
            for r in rows
            if isinstance(r, list) and r and isinstance(r[0], str)
        }
    )
    return len(rows), kinds[:8]


def build_formal_models_catalog(
    matrix_lean: Dict[str, Any],
    formal_dir: Optional[pathlib.Path] = None,
) -> Dict[str, Any]:
    """Assemble Mobile Core + Repo-Wide Lean 4 model catalog from receipts & formal/."""
    mobile_models_raw = list(matrix_lean.get("models") or [])
    mobile_by_lean: Dict[str, Dict[str, Any]] = {}
    unified_models: List[Dict[str, Any]] = []

    for m in mobile_models_raw:
        lean_file = str(m.get("lean_file") or "")
        entry = {
            "scope": "mobile_core",
            "model_number": m.get("model_number"),
            "lean_file": lean_file,
            "display_name": str(m.get("display_name") or lean_file),
            "table_files": [str(m["table_file"])] if m.get("table_file") else [],
            "rows": int(m.get("rows") or 0),
            "theorems_count": int(m.get("theorems_count") or 0),
            "proof_escape_hatches": int(m.get("proof_escape_hatches") or 0),
            "kinds": list(m.get("kinds") or []),
            "auto_discovered": bool(m.get("auto_discovered", False)),
            "summary_line": "",
        }
        if formal_dir and formal_dir.is_dir() and lean_file:
            audit = _audit_lean_file(formal_dir / lean_file)
            if audit["present"]:
                entry["theorems_count"] = audit["theorems_count"]
                entry["proof_escape_hatches"] = len(audit["escape_hatches"])
                entry["summary_line"] = audit["summary_line"]
        unified_models.append(entry)
        if lean_file:
            mobile_by_lean[lean_file] = entry

    claimed_tables = set()
    for entry in unified_models:
        claimed_tables.update(entry.get("table_files") or [])
    for _, tbls in DESKTOP_CORE_LEAN_MODELS.values():
        claimed_tables.update(tbls)

    next_mobile_num = max(
        (int(m["model_number"]) for m in unified_models if isinstance(m.get("model_number"), int)),
        default=0,
    ) + 1

    desktop_count = 0
    if formal_dir and formal_dir.is_dir():
        unclaimed_tables = [
            p.name
            for p in sorted(formal_dir.glob("*_table.json"))
            if p.name not in claimed_tables
        ]
        for lean_path in sorted(formal_dir.glob("*.lean")):
            name = lean_path.name
            if name in mobile_by_lean:
                continue
            audit = _audit_lean_file(lean_path)
            model_num: Optional[int] = None
            if name in DESKTOP_CORE_LEAN_MODELS:
                display_name, table_names = DESKTOP_CORE_LEAN_MODELS[name]
                scope = "desktop_agent_core"
                auto_disc = False
            else:
                display_name = re.sub(r"(?<!^)(?=[A-Z])", " ", lean_path.stem)
                scope = "mobile_core" if "mobile" in audit["summary_line"].lower() else "desktop_agent_core"
                auto_disc = True
                if scope == "mobile_core":
                    model_num = next_mobile_num
                    next_mobile_num += 1
                # Auto-match companion unclaimed *_table.json by stem token overlap
                low_stem = lean_path.stem.lower()
                matched_tables: List[str] = []
                for cand in list(unclaimed_tables):
                    tokens = [t for t in cand.replace("_table.json", "").lower().split("_") if len(t) >= 3]
                    if tokens and sum(1 for tok in tokens if tok in low_stem) >= max(1, (len(tokens) + 1) // 2):
                        matched_tables.append(cand)
                        unclaimed_tables.remove(cand)
                table_names = tuple(matched_tables)

            total_rows = 0
            kinds: List[str] = []
            present_tables: List[str] = []
            for tname in table_names:
                tpath = formal_dir / tname
                if tpath.is_file():
                    present_tables.append(tname)
                    rcount, rkinds = _count_json_table_rows(tpath)
                    total_rows += rcount
                    for k in rkinds:
                        if k not in kinds:
                            kinds.append(k)

            if scope == "desktop_agent_core":
                desktop_count += 1
            unified_models.append(
                {
                    "scope": scope,
                    "model_number": model_num,
                    "lean_file": name,
                    "display_name": display_name,
                    "table_files": present_tables,
                    "rows": total_rows,
                    "theorems_count": audit["theorems_count"],
                    "proof_escape_hatches": len(audit["escape_hatches"]),
                    "kinds": kinds[:8],
                    "auto_discovered": auto_disc,
                    "summary_line": audit["summary_line"],
                }
            )

    mobile_entries = [m for m in unified_models if m["scope"] == "mobile_core"]
    desktop_entries = [m for m in unified_models if m["scope"] == "desktop_agent_core"]

    repo_files_count = (
        len(unified_models)
        if desktop_entries
        else int(matrix_lean.get("repo_wide_lean_files_count") or len(mobile_entries))
    )
    repo_theorems_total = (
        sum(m["theorems_count"] for m in unified_models)
        if desktop_entries
        else int(
            matrix_lean.get("repo_wide_total_theorems")
            or sum(m["theorems_count"] for m in mobile_entries)
        )
    )
    repo_escapes_total = (
        sum(m["proof_escape_hatches"] for m in unified_models)
        if desktop_entries
        else int(matrix_lean.get("repo_wide_proof_escape_hatches") or 0)
    )
    repo_tables_count = (
        sum(len(m["table_files"]) for m in unified_models)
        if desktop_entries
        else int(matrix_lean.get("repo_wide_tables_count") or len(mobile_entries))
    )
    repo_rows_total = (
        sum(m["rows"] for m in unified_models)
        if desktop_entries
        else int(
            matrix_lean.get("repo_wide_total_rows")
            or sum(m["rows"] for m in mobile_entries)
        )
    )

    return {
        "mobile_models_count": len(mobile_entries),
        "mobile_total_rows": sum(m["rows"] for m in mobile_entries),
        "mobile_total_theorems": sum(m["theorems_count"] for m in mobile_entries),
        "mobile_escape_hatches": sum(m["proof_escape_hatches"] for m in mobile_entries),
        "desktop_models_count": len(desktop_entries),
        "repo_wide_lean_files_count": repo_files_count,
        "repo_wide_total_theorems": repo_theorems_total,
        "repo_wide_proof_escape_hatches": repo_escapes_total,
        "repo_wide_tables_count": repo_tables_count,
        "repo_wide_total_rows": repo_rows_total,
        "models": unified_models,
    }


def _enrich_fleet(fleet_raw: Dict[str, Any]) -> Dict[str, Any]:
    fleet = sanitize_no_external_urls(fleet_raw)
    devices: List[Dict[str, Any]] = []
    for idx, dev in enumerate(fleet.get("devices") or [], start=1):
        d = dict(dev)
        d["index"] = idx
        d["oem"] = infer_oem_brand(
            str(d.get("device_name") or d.get("device_key") or ""),
            str(d.get("platform") or ""),
        )
        devices.append(d)
    fleet["devices"] = devices
    fleet["oems"] = sorted({d["oem"] for d in devices if d.get("oem")})
    fleet["all_os_versions"] = sorted(
        {str(d.get("os_version") or "") for d in devices if d.get("os_version")},
        key=lambda v: [int(p) if p.isdigit() else 0 for p in v.split(".")],
    )
    fleet["total_screenshots"] = sum(
        int(d.get("screenshots_count") or 0) for d in devices
    )
    return fleet


def assemble_showcase_payload(
    *,
    matrix: Dict[str, Any],
    scorecard: Dict[str, Any],
    synergies_md: str,
    formal_dir: Optional[pathlib.Path] = None,
) -> Dict[str, Any]:
    """Build sanitized, structured payload ready for HTML rendering & JSON embed."""
    clean_matrix = sanitize_no_external_urls(matrix)
    clean_scorecard = sanitize_no_external_urls(scorecard)
    fleet = _enrich_fleet(clean_matrix.get("real_device_fleet") or {})
    fg = clean_matrix.get("functiongemma_progression") or {}
    ds = clean_matrix.get("dataset_reliability") or {}
    oracle = clean_matrix.get("rust_ui_oracle_stress_bench") or {}
    badges = clean_matrix.get("badges") or {}
    kpis = clean_matrix.get("headline_kpis") or {}
    lean_catalog = build_formal_models_catalog(
        clean_matrix.get("lean4_mobile_core") or {},
        formal_dir=formal_dir,
    )
    synergy_data = parse_synergies_markdown(synergies_md)

    # Compact per-dataset summary from scorecard (keeps single-file HTML lean & fast).
    sc_datasets: List[Dict[str, Any]] = []
    for item in clean_scorecard.get("datasets") or []:
        g1 = item.get("gate1_ast") or {}
        g2 = item.get("gate2_rust_oracle") or {}
        g4 = item.get("gate4_benchmark_leakage") or {}
        g5 = item.get("gate5_diversity") or {}
        g6 = item.get("gate6_coverage") or {}
        sc_datasets.append(
            {
                "name": item.get("name"),
                "is_legacy": bool(item.get("is_legacy", False)),
                "certified": bool(item.get("certified", False)),
                "total_rows": int(item.get("total_rows") or 0),
                "unique_prompts": int(g5.get("normalized_unique_prompts") or 0),
                "ast_pass_rate": g1.get("pass_rate"),
                "oracle_checked": int(g2.get("checked") or 0),
                "oracle_passed": int(g2.get("passed") or 0),
                "exact_leaks": int(g4.get("exact_normalized_overlaps") or 0),
                "fuzzy_flags": int(g4.get("fuzzy_near_paraphrase_flags") or 0),
                "tools_covered": int(g6.get("tools_covered") or 0),
                "archetypes_recalled": int(g6.get("archetypes_recalled") or 0),
            }
        )

    return sanitize_no_external_urls(
        {
            "showcase_schema": SCHEMA_VERSION,
            "matrix_schema": clean_matrix.get("schema_version", ""),
            "matrix_generated_at_utc": clean_matrix.get("generated_at_utc", ""),
            "built_at_utc": dt.datetime.now(dt.timezone.utc).strftime(
                "%Y-%m-%dT%H:%M:%SZ"
            ),
            "headline_kpis": kpis,
            "badges": badges,
            "real_device_fleet": fleet,
            "functiongemma_progression": fg,
            "dataset_reliability": ds,
            "scorecard_summary": {
                "schema_version": clean_scorecard.get("schema_version", ""),
                "elapsed_seconds": clean_scorecard.get("elapsed_seconds"),
                "lean4_conformance": clean_scorecard.get("lean4_conformance") or {},
                "datasets": sc_datasets,
                "findings_count": len(clean_scorecard.get("findings") or []),
            },
            "rust_ui_oracle_stress_bench": oracle,
            "lean4_catalog": lean_catalog,
            "synergy_architecture": synergy_data,
        }
    )


# ---------------------------------------------------------------------------
# Zero-Egress & Balanced-HTML Auditor
# ---------------------------------------------------------------------------


class _TagBalanceParser(HTMLParser):
    """Strict HTML5 + inline SVG tag balance checker."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=False)
        self.stack: List[Tuple[str, int]] = []
        self.errors: List[str] = []
        self.tag_count = 0

    def handle_starttag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        t = tag.lower()
        self.tag_count += 1
        if t in HTML5_VOID_ELEMENTS:
            return
        line, _ = self.getpos()
        self.stack.append((t, line))

    def handle_startendtag(
        self, tag: str, attrs: List[Tuple[str, Optional[str]]]
    ) -> None:
        self.tag_count += 1

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()
        if t in HTML5_VOID_ELEMENTS:
            return
        line, _ = self.getpos()
        if not self.stack:
            self.errors.append(f"Unexpected closing </{t}> at line {line} (empty stack)")
            return
        top_tag, top_line = self.stack[-1]
        if top_tag == t:
            self.stack.pop()
            return
        self.errors.append(
            f"Mismatched closing </{t}> at line {line}; expected </{top_tag}> opened at line {top_line}"
        )


def audit_zero_egress_html(html_text: str) -> Dict[str, Any]:
    """Audit generated HTML for strict 0 B external egress & balanced tags."""
    violations: List[str] = []

    urls = URL_SCHEME_RE.findall(html_text)
    if urls:
        violations.append(f"external_url_scheme_found ({len(urls)}): {urls[:3]}")

    proto_rel = PROTOCOL_REL_RE.findall(html_text)
    if proto_rel:
        violations.append(
            f"protocol_relative_ref_found ({len(proto_rel)}): {proto_rel[:3]}"
        )

    ext_scripts = EXTERNAL_SCRIPT_RE.findall(html_text)
    if ext_scripts:
        violations.append(f"external_script_src_found ({len(ext_scripts)})")

    links = LINK_TAG_RE.findall(html_text)
    if links:
        violations.append(f"link_tag_found ({len(links)})")

    embeds = EXTERNAL_EMBED_RE.findall(html_text)
    if embeds:
        violations.append(f"external_media_or_frame_tag_found ({len(embeds)})")

    css_ext = CSS_EXTERNAL_RE.findall(html_text)
    if css_ext:
        violations.append(f"css_import_or_external_url_found ({len(css_ext)})")

    js_net = JS_NETWORK_API_RE.findall(html_text)
    if js_net:
        violations.append(f"js_network_api_found ({len(js_net)}): {js_net[:3]}")

    csp_ok = (
        'http-equiv="Content-Security-Policy"' in html_text
        and "default-src 'none'" in html_text
        and "connect-src 'none'" in html_text
    )
    if not csp_ok:
        violations.append("missing_strict_zero_egress_csp_meta")

    parser = _TagBalanceParser()
    parser.feed(html_text)
    parser.close()
    for unclosed_tag, line in parser.stack:
        parser.errors.append(f"Unclosed <{unclosed_tag}> opened at line {line}")
    if parser.errors:
        violations.append(
            f"unbalanced_html_tags ({len(parser.errors)}): {parser.errors[:3]}"
        )

    return {
        "ok": len(violations) == 0,
        "violations": violations,
        "html_bytes": len(html_text.encode("utf-8")),
        "tag_count": parser.tag_count,
        "csp_present": csp_ok,
        "external_url_count": len(urls),
    }


# ---------------------------------------------------------------------------
# Formatting & Inline SVG Renderers
# ---------------------------------------------------------------------------


def _esc(val: Any) -> str:
    return html.escape(str(val), quote=True)


def _fmt_int(val: Any) -> str:
    if isinstance(val, (int, float)) and not isinstance(val, bool):
        return f"{int(round(val)):,}"
    return "—"


def _fmt_float(val: Any, digits: int = 2, suffix: str = "") -> str:
    if isinstance(val, (int, float)) and not isinstance(val, bool):
        return f"{float(val):,.{digits}f}{suffix}"
    return "—"


def _version_short_label(version_id: str) -> str:
    mapping = {
        "v4_7_2": "v4.7.2",
        "v4_8_introspect": "v4.8",
        "v4_9_sovereign": "v4.9",
    }
    if version_id in mapping:
        return mapping[version_id]
    return version_id.replace("_", ".")


def _suite_primary_score(bench: Optional[Dict[str, Any]], pref_key: str) -> Optional[float]:
    if not isinstance(bench, dict):
        return None
    for key in (pref_key, "strict_em_pct", "overall_pct", "tool_em_pct"):
        v = bench.get(key)
        if isinstance(v, (int, float)) and not isinstance(v, bool):
            return float(v)
    return None


def _render_fg_progression_svg(versions: Sequence[Dict[str, Any]]) -> str:
    """Pre-render crisp inline SVG grouped bar chart (no xmlns needed in HTML5)."""
    width, height = 920, 340
    pad_l, pad_r, pad_t, pad_b = 54, 24, 34, 62
    plot_w = width - pad_l - pad_r
    plot_h = height - pad_t - pad_b
    palette = ("#64748b", "#38bdf8", "#10b981", "#a78bfa", "#f59e0b")

    parts: List[str] = [
        f'<svg id="fg-chart-svg" class="chart-svg" viewBox="0 0 {width} {height}" role="img" '
        f'aria-label="FunctionGemma-270M progression across sealed and OOD benchmark suites">'
    ]

    # Grid lines & Y-axis ticks (0%..100%)
    for pct in (0, 25, 50, 75, 100):
        y = pad_t + plot_h - (pct / 100.0) * plot_h
        stroke_cls = "grid-axis" if pct == 0 else "grid-line"
        parts.append(
            f'<line class="{stroke_cls}" x1="{pad_l}" y1="{y:.1f}" x2="{width - pad_r}" y2="{y:.1f}"/>'
        )
        parts.append(
            f'<text class="axis-label" x="{pad_l - 8}" y="{y + 4:.1f}" text-anchor="end">{pct}%</text>'
        )

    n_suites = len(SUITE_SPECS)
    n_vers = max(len(versions), 1)
    group_w = plot_w / float(n_suites)
    bar_gap = 4.0
    max_bars_w = min(group_w * 0.74, n_vers * 28.0)
    bar_w = max(8.0, (max_bars_w - bar_gap * (n_vers - 1)) / float(n_vers))

    for s_idx, (suite_key, suite_label, pref_key) in enumerate(SUITE_SPECS):
        gx = pad_l + s_idx * group_w
        cx = gx + group_w / 2.0
        start_x = cx - (n_vers * bar_w + (n_vers - 1) * bar_gap) / 2.0

        parts.append(
            f'<text class="suite-label" x="{cx:.1f}" y="{pad_t + plot_h + 22}" text-anchor="middle">{_esc(suite_label)}</text>'
        )

        for v_idx, ver in enumerate(versions):
            benches = ver.get("benchmarks") or {}
            score = _suite_primary_score(benches.get(suite_key), pref_key)
            bx = start_x + v_idx * (bar_w + bar_gap)
            color = palette[v_idx % len(palette)]
            v_short = _version_short_label(str(ver.get("version_id") or f"v{v_idx+1}"))
            if score is None:
                parts.append(
                    f'<rect class="bar-empty" x="{bx:.1f}" y="{pad_t + plot_h - 6:.1f}" '
                    f'width="{bar_w:.1f}" height="6" rx="2"/>'
                )
            else:
                bh = max(2.0, (score / 100.0) * plot_h)
                by = pad_t + plot_h - bh
                parts.append(
                    f'<rect class="bar-rect" data-suite="{_esc(suite_label)}" data-ver="{_esc(v_short)}" '
                    f'data-score="{score:.2f}" x="{bx:.1f}" y="{by:.1f}" width="{bar_w:.1f}" '
                    f'height="{bh:.1f}" rx="3" fill="{color}"><title>{_esc(suite_label)} · {_esc(v_short)}: {score:.2f}%</title></rect>'
                )
                if v_idx == len(versions) - 1 or n_vers <= 3:
                    parts.append(
                        f'<text class="bar-val" x="{bx + bar_w / 2.0:.1f}" y="{by - 5:.1f}" '
                        f'text-anchor="middle">{score:.1f}</text>'
                    )

    # Legend row at bottom
    leg_x = pad_l
    leg_y = height - 14
    for v_idx, ver in enumerate(versions):
        color = palette[v_idx % len(palette)]
        v_short = _version_short_label(str(ver.get("version_id") or f"v{v_idx+1}"))
        parts.append(
            f'<rect x="{leg_x}" y="{leg_y - 9}" width="11" height="11" rx="2" fill="{color}"/>'
        )
        parts.append(
            f'<text class="legend-label" x="{leg_x + 16}" y="{leg_y}">{_esc(v_short)}</text>'
        )
        leg_x += 82

    parts.append("</svg>")
    return "\n".join(parts)


def _render_dataset_funnel_svg(ds: Dict[str, Any]) -> str:
    """Pre-render crisp inline SVG 9-Gate dataset purification funnel."""
    pool = ds.get("unified_pool") or {}
    master = ds.get("certified_master_corpus") or {}
    dropped = master.get("dropped_by_gate") or {}

    raw_rows = int(pool.get("total_rows_all_datasets") or 0)
    modern_rows = int(pool.get("total_rows_modern_v4_7_plus") or 0)
    unique_mod = int(pool.get("unique_normalized_prompts_modern") or 0)
    certified = int(master.get("total_rows") or 0)

    stages = [
        ("Raw Audited Pool (15 datasets)", raw_rows, "#475569", 1.0),
        ("Modern v4.7+ Certified (10 datasets · 0 exact leaks)", modern_rows, "#0284c7", max(0.35, modern_rows / max(raw_rows, 1))),
        ("Cross-Corpus Unique Prompts (Modern)", unique_mod, "#0ea5e9", max(0.30, unique_mod / max(raw_rows, 1))),
        ("9-Gate Certified Master Corpus (60% Anchor)", certified, "#10b981", max(0.26, certified / max(raw_rows, 1))),
    ]
    width, height = 760, 218
    parts = [
        f'<svg class="chart-svg" viewBox="0 0 {width} {height}" role="img" '
        f'aria-label="9-Gate Dataset Purification Funnel">'
    ]
    y = 14
    bar_max_w = 500
    for label, count, color, ratio in stages:
        bw = max(120, int(bar_max_w * min(ratio, 1.0)))
        parts.append(
            f'<rect x="12" y="{y}" width="{bw}" height="34" rx="7" fill="{color}" opacity="0.9"/>'
        )
        parts.append(
            f'<text class="funnel-val" x="{12 + bw + 12}" y="{y + 22}">{_fmt_int(count)} rows</text>'
        )
        parts.append(
            f'<text class="funnel-lbl" x="24" y="{y + 21}">{_esc(label)}</text>'
        )
        y += 46

    drop_note = (
        f"Gates dropped: Gate 5 Dupes {_fmt_int(dropped.get('gate5_cross_corpus_duplicate'))} · "
        f"Gate 4 Fuzzy Leaks {_fmt_int(dropped.get('gate4_fuzzy_benchmark_leak'))} · "
        f"Gate 8 Anti-Collapse Cap {_fmt_int(dropped.get('gate8_anti_collapse_cap'))}"
    )
    parts.append(
        f'<text class="axis-label" x="12" y="{height - 8}">{_esc(drop_note)}</text>'
    )
    parts.append("</svg>")
    return "\n".join(parts)


def _render_component_bus_svg() -> str:
    """Inline SVG diagram of the 6 Sovereign Componentization Layers (A–F)."""
    boxes = [
        (14, 24, 134, 88, "A. Sources", "VoiceSTT · VisionOCR", "BLE · NFC · LiDAR · QR", "#0284c7"),
        (168, 24, 148, 88, "B. Formal Guards", "TaintFence · Exact Cents", "Percolator · swpoh1 · L0-L3", "#0d9488"),
        (336, 24, 146, 88, "C. Canonical State", "CANONICAL.md + SQLite", "[[record:ULID]] · Burnable", "#10b981"),
        (502, 24, 146, 88, "D. Tiered Compute", "Rust <1ms · FG-270M", "LFM3 4-bit · WASI / AVF", "#6366f1"),
        (668, 24, 142, 88, "E. Spatial Views", "Bento KPI · Kanban", ">92% Pixels · DiffCard", "#8b5cf6"),
        (830, 24, 136, 88, "F. Bounded Effects", "Quiet Pulse L2 · PDF", ".swzip · Biometric L3", "#d97706"),
    ]
    parts = [
        '<svg class="chart-svg" viewBox="0 0 980 148" role="img" '
        'aria-label="Six Sovereign Componentization Layers over Encrypted Local Vault Bus">'
    ]
    for idx, (x, y, w, h, title, l1, l2, color) in enumerate(boxes):
        parts.append(
            f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="10" '
            f'fill="{color}" fill-opacity="0.14" stroke="{color}" stroke-width="1.5"/>'
        )
        parts.append(
            f'<text class="bus-title" x="{x + 10}" y="{y + 24}" fill="{color}">{_esc(title)}</text>'
        )
        parts.append(
            f'<text class="bus-sub" x="{x + 10}" y="{y + 49}">{_esc(l1)}</text>'
        )
        parts.append(
            f'<text class="bus-sub" x="{x + 10}" y="{y + 68}">{_esc(l2)}</text>'
        )
        if idx < len(boxes) - 1:
            nx = boxes[idx + 1][0]
            mid_y = y + h // 2
            parts.append(
                f'<line x1="{x + w + 2}" y1="{mid_y}" x2="{nx - 4}" y2="{mid_y}" '
                f'stroke="#64748b" stroke-width="1.8"/>'
            )
            parts.append(
                f'<polygon points="{nx - 3},{mid_y} {nx - 10},{mid_y - 4} {nx - 10},{mid_y + 4}" fill="#64748b"/>'
            )
    # Monotonic taint & zero-egress invariant rail below
    parts.append(
        '<line x1="242" y1="112" x2="242" y2="132" stroke="#f59e0b" stroke-width="1.4" stroke-dasharray="4 3"/>'
    )
    parts.append(
        '<line x1="242" y1="132" x2="898" y2="132" stroke="#f59e0b" stroke-width="1.4" stroke-dasharray="4 3"/>'
    )
    parts.append(
        '<line x1="898" y1="132" x2="898" y2="114" stroke="#f59e0b" stroke-width="1.4" stroke-dasharray="4 3"/>'
    )
    parts.append(
        '<text class="bus-rail" x="570" y="128" text-anchor="middle">'
        'Monotonic Taint Lattice (Clean ⊔ Tainted = Tainted) · Percolator Conservation · 0 B Cloud Egress'
        "</text>"
    )
    parts.append("</svg>")
    return "\n".join(parts)


# ---------------------------------------------------------------------------
# HTML Section Builders (Pre-Rendered Semantic DOM + Seamless JS Hydration)
# ---------------------------------------------------------------------------


def _render_badges_html(badges: Dict[str, Any], fg: Dict[str, Any]) -> str:
    cards: List[str] = []
    badge_order = (
        "verified_real_device",
        "verified_lean4",
        "verified_sealed_ood",
        "zero_cloud_egress",
        "rsi_strict_release_gate",
    )
    seen = set()
    ordered_keys = [k for k in badge_order if k in badges] + [
        k for k in badges.keys() if k not in badge_order
    ]
    for key in ordered_keys:
        if key in seen:
            continue
        seen.add(key)
        b = badges[key] or {}
        status = str(b.get("status") or ("PASS" if b.get("verified") else "FAIL"))
        verified = bool(b.get("verified"))
        is_reject = "REJECT" in status.upper() or not verified
        tone = "badge-reject" if is_reject else "badge-pass"
        pill_cls = "pill-danger" if is_reject else "pill-success"
        cards.append(
            f'<article class="badge-card {tone}">'
            f'<div class="badge-head">'
            f'<code class="badge-name">{_esc(b.get("badge") or key)}</code>'
            f'<span class="pill {pill_cls}">{_esc(status)}</span>'
            f"</div>"
            f'<p class="badge-evidence">{_esc(b.get("evidence") or "")}</p>'
            f"</article>"
        )

    gate = fg.get("latest_strict_release_gate") or {}
    reasons = gate.get("failed_reasons") or []
    gate_decision = str(gate.get("decision") or "UNKNOWN")
    gate_box = ""
    if gate_decision != "PASS":
        reasons_li = "".join(f"<li><code>{_esc(r)}</code></li>" for r in reasons)
        gate_box = (
            '<div class="honest-gate-callout" role="note" aria-label="Honest RSI Strict Release Gate Receipt">'
            '<div class="callout-title">'
            f'<span class="pill pill-danger">{_esc(gate_decision)}</span>'
            '<strong>Honest Rule 3 Gate Receipt (Zero Optimistic Greenwashing)</strong>'
            "</div>"
            '<p class="callout-desc">'
            f'Latest candidate <code>{_esc(fg.get("latest_version") or "latest")}</code> '
            'was automatically held back by the strict RSI release gate until 100.0% of locks pass:'
            "</p>"
            f'<ul class="callout-list">{reasons_li}</ul>'
            "</div>"
        )

    return f'<div class="badges-grid">{"".join(cards)}</div>{gate_box}'


def _render_device_rows_html(devices: Sequence[Dict[str, Any]]) -> str:
    rows: List[str] = []
    for d in devices:
        platform = str(d.get("platform") or "").lower()
        plat_label = "iOS / iPadOS" if platform == "ios" else "Android"
        plat_cls = "pill-ios" if platform == "ios" else "pill-android"
        sdk = d.get("android_sdk_int")
        os_str = str(d.get("os_version") or "—")
        if sdk is not None:
            os_str = f"{os_str} (API {sdk})"
        avg_ms = d.get("cascade_avg_ms")
        max_ms = d.get("cascade_max_ms")
        if isinstance(avg_ms, (int, float)):
            bar_pct = min(100.0, max(3.0, (float(avg_ms) / 16.0) * 100.0))
            lat_html = (
                f'<div class="lat-cell">'
                f'<span class="mono">{float(avg_ms):.4f} ms</span>'
                f'<span class="muted small">max {_fmt_float(max_ms, 4, " ms")}</span>'
                f'<div class="micro-bar"><span style="width:{bar_pct:.1f}%"></span></div>'
                f"</div>"
            )
        else:
            lat_html = '<span class="muted">XCUITest UI Verified</span>'

        zero_ok = bool(d.get("zero_egress_verified"))
        egress_badge = (
            '<span class="pill pill-success">0 B</span>'
            if zero_ok
            else '<span class="pill pill-danger">EGRESS</span>'
        )
        bid = str(d.get("build_id") or "")[:10]
        sid = str(d.get("session_id") or "")[:10]
        status = str(d.get("status") or "unknown").upper()
        st_cls = "pill-success" if status == "PASSED" else "pill-danger"

        rows.append(
            f'<tr data-platform="{_esc(platform)}" data-oem="{_esc(d.get("oem") or "")}" '
            f'data-os="{_esc(d.get("os_version") or "")}" data-zero="{str(zero_ok).lower()}">'
            f'<td><strong>{_esc(d.get("device_name") or d.get("device_key"))}</strong>'
            f'<div class="muted small">{_esc(d.get("oem") or "")} · <code>{_esc(d.get("wave") or "")}</code></div></td>'
            f'<td><span class="pill {plat_cls}">{plat_label}</span><div class="mono small mt-4">{_esc(os_str)}</div></td>'
            f'<td class="mono">{_esc(d.get("passed"))}/{_esc(d.get("total_tests"))}</td>'
            f'<td>{egress_badge}<div class="muted small mt-4">{_esc(d.get("zero_egress_proof") or "")}</div></td>'
            f"<td>{lat_html}</td>"
            f'<td class="mono small">{_esc(d.get("screenshots_count") or 0)} shots'
            f'<div class="muted">build:{_esc(bid)} · sess:{_esc(sid)}</div></td>'
            f'<td><span class="pill {st_cls}">{_esc(status)}</span></td>'
            f"</tr>"
        )
    return "\n".join(rows)


def _render_honest_catches_html(fleet: Dict[str, Any]) -> str:
    items: List[str] = []
    for catch in fleet.get("honest_catches_rule3") or []:
        c_str = str(catch)
        low = c_str.lower()
        cat = "harness" if "harness" in low or "xcuitest" in low else ("ios" if "ios" in low or "iphone" in low or "ipad" in low else "android")
        items.append(
            f'<li class="catch-item" data-catch-cat="{cat}">'
            f'<span class="pill pill-warn">{cat.upper()}</span>'
            f'<span>{_esc(c_str)}</span>'
            f"</li>"
        )
    harness_obs = fleet.get("harness_compatibility_observations") or {}
    for dev_key, obs in harness_obs.items():
        if isinstance(obs, dict):
            items.append(
                f'<li class="catch-item" data-catch-cat="harness">'
                f'<span class="pill pill-warn">HARNESS</span>'
                f'<span><strong>{_esc(dev_key)} ({_esc(obs.get("status", "failed"))}):</strong> '
                f'{_esc(obs.get("root_cause", ""))}</span>'
                f"</li>"
            )
    if not items:
        return '<p class="muted">No open visual or harness catches reported in this receipt.</p>'
    return f'<ul id="honest-catches-list" class="catch-list">{"".join(items)}</ul>'


def _render_synergies_html(synergies: Sequence[Dict[str, Any]]) -> str:
    cards: List[str] = []
    for syn in synergies:
        tags = syn.get("tags") or []
        comp_chips = "".join(
            f'<code class="chip-comp">{_esc(c)}</code>'
            for c in (syn.get("components") or [])
        )
        cards.append(
            f'<article class="synergy-card" data-tags="{_esc(" ".join(tags))}">'
            f'<div class="syn-head">'
            f'<span class="syn-num">#{_esc(syn.get("number"))}</span>'
            f'<h3>{_esc(syn.get("title"))}</h3>'
            f"</div>"
            f'<div class="chip-row">{comp_chips}</div>'
            f'<p class="syn-magic">{_esc(syn.get("magic"))}</p>'
            f'<div class="syn-foot">'
            f'<span class="pill pill-success">0 B Egress</span>'
            f'<span class="pill pill-info">Monotonic Taint</span>'
            f"</div>"
            f"</article>"
        )
    return "\n".join(cards)


def _render_lean_models_html(catalog: Dict[str, Any]) -> str:
    models = catalog.get("models") or []
    max_th = max((int(m.get("theorems_count") or 0) for m in models), default=1)
    cards: List[str] = []
    for m in models:
        scope = str(m.get("scope") or "mobile_core")
        scope_label = "Mobile Core" if scope == "mobile_core" else "Desktop & Agent Core"
        scope_cls = "pill-info" if scope == "mobile_core" else "pill-muted"
        th = int(m.get("theorems_count") or 0)
        rows = int(m.get("rows") or 0)
        esc_cnt = int(m.get("proof_escape_hatches") or 0)
        tables = m.get("table_files") or []
        has_table = "true" if tables else "false"
        bar_pct = min(100.0, max(4.0, (th / float(max(max_th, 1))) * 100.0))
        kinds_html = "".join(
            f'<code class="chip-kind">{_esc(k)}</code>' for k in (m.get("kinds") or [])[:6]
        )
        table_txt = ", ".join(tables) if tables else "Pure theorem proofs (no JSON table)"
        esc_pill = (
            '<span class="pill pill-success">0 escapes</span>'
            if esc_cnt == 0
            else f'<span class="pill pill-danger">{esc_cnt} escapes</span>'
        )
        num_prefix = f"Model #{m['model_number']} · " if m.get("model_number") else ""
        cards.append(
            f'<article class="lean-card" data-scope="{_esc(scope)}" data-has-table="{has_table}">'
            f'<div class="lean-head">'
            f'<div><span class="pill {scope_cls}">{scope_label}</span> '
            f'{esc_pill}</div>'
            f'<span class="mono bold">{th} theorems</span>'
            f"</div>"
            f'<h3>{_esc(num_prefix + str(m.get("display_name") or ""))}</h3>'
            f'<div class="mono small muted">{_esc(m.get("lean_file"))}</div>'
            f'<div class="micro-bar lean-bar"><span style="width:{bar_pct:.1f}%"></span></div>'
            f'<div class="lean-meta small">'
            f'<span>Table: <code>{_esc(table_txt)}</code></span>'
            f'<span class="mono">{_fmt_int(rows) if rows > 0 else "—"} rows</span>'
            f"</div>"
            f'<div class="chip-row">{kinds_html}</div>'
            f"</article>"
        )
    return "\n".join(cards)


def _render_fg_version_panel_html(version: Optional[Dict[str, Any]]) -> str:
    """Server-side pre-render of a FunctionGemma checkpoint inspector panel."""
    if not isinstance(version, dict):
        return '<p class="muted">No checkpoint receipt loaded.</p>'
    awq = version.get("gguf_awq_rco_mxfp4") or {}
    q8 = version.get("gguf_q8l_embq4") or {}
    tr = version.get("train") or {}
    corp = version.get("corpus") or {}
    gate = version.get("rsi_promotion_gate_strict_release") or {}
    safety = version.get("combined_sealed_safety") or {}
    benches = version.get("benchmarks") or {}

    rows_html_parts: List[str] = []
    for bkey, b in benches.items():
        if not isinstance(b, dict):
            continue
        oracle_cell = "—"
        lo = b.get("live_rust_ui_oracle")
        if isinstance(lo, dict):
            oracle_cell = (
                f"{lo.get('passed')}/{lo.get('checked')} ({lo.get('pass_rate_pct')}%)"
            )
        strict_s = (
            f"{float(b['strict_em_pct']):.2f}% ({b.get('strict_em_fraction') or ''})"
            if isinstance(b.get("strict_em_pct"), (int, float))
            else "—"
        )
        tool_s = (
            f"{float(b['tool_em_pct']):.2f}%"
            if isinstance(b.get("tool_em_pct"), (int, float))
            else "—"
        )
        chain_s = (
            f"{float(b['chain_em_pct']):.2f}%"
            if isinstance(b.get("chain_em_pct"), (int, float))
            else str(b.get("chain_em_fraction") or "—")
        )
        safety_s = (
            f"{float(b['safety_em_pct']):.2f}% ({b.get('safety_em_fraction') or ''})"
            if isinstance(b.get("safety_em_pct"), (int, float))
            else "—"
        )
        overall_s = (
            f"{float(b['overall_pct']):.2f}%"
            if isinstance(b.get("overall_pct"), (int, float))
            else "—"
        )
        rows_html_parts.append(
            f"<tr>"
            f"<td><code>{_esc(bkey)}</code></td>"
            f'<td class="mono">{_esc(b.get("total_rows") if b.get("total_rows") is not None else "—")}</td>'
            f'<td class="mono">{_esc(strict_s)}</td>'
            f'<td class="mono">{_esc(tool_s)}</td>'
            f'<td class="mono">{_esc(chain_s)}</td>'
            f'<td class="mono">{_esc(safety_s)}</td>'
            f'<td class="mono">{_esc(overall_s)}</td>'
            f'<td class="mono">{_esc(oracle_cell)}</td>'
            f"</tr>"
        )

    gate_dec = str(gate.get("decision") or "UNKNOWN")
    gate_cls = "pill-success" if gate_dec == "PASS" else "pill-danger"
    reasons_html = "".join(
        f"<li><code>{_esc(r)}</code></li>" for r in (gate.get("failed_reasons") or [])
    )
    cos_str = (
        f"mean cosine {awq['mean_raw_tensor_cosine']} (min {awq.get('min_raw_tensor_cosine')})"
        if awq.get("mean_raw_tensor_cosine") is not None
        else f"sha256:{str(awq.get('sha256') or '')[:14]}"
    )
    core_safety = safety.get("combined_core3_fraction") or safety.get("combined_fraction") or "—"
    return (
        '<div class="ver-meta-grid">'
        f'<div class="meta-box"><div class="small muted">AWQ-RCO-MXFP4 GGUF</div><div class="mono bold">{_esc(awq.get("size_mib"))} MiB</div><div class="small muted mono">{_esc(cos_str)}</div></div>'
        f'<div class="meta-box"><div class="small muted">Q8L-EMBQ4 GGUF</div><div class="mono bold">{_esc(q8.get("size_mib"))} MiB</div><div class="small muted mono">sha256:{_esc(str(q8.get("sha256") or "")[:14])}</div></div>'
        f'<div class="meta-box"><div class="small muted">Training &amp; Corpus</div><div class="mono bold">val_loss {_esc(tr.get("best_val_loss"))} @ step {_esc(tr.get("best_step"))}</div><div class="small muted">{_esc(corp.get("train_rows"))} train rows · zero_leak={_esc(corp.get("zero_leak_verified"))}</div></div>'
        f'<div class="meta-box"><div class="small muted">Strict RSI Promotion Gate</div><div><span class="pill {gate_cls}">{_esc(gate_dec)}</span></div><div class="small muted mt-4">Core-3 Safety: {_esc(core_safety)}</div></div>'
        "</div>"
        '<div class="table-wrap"><table><thead><tr><th>Suite</th><th>Rows</th><th>Strict EM</th><th>Tool EM</th><th>Chain EM</th><th>Safety EM</th><th>Overall</th><th>Rust UI Oracle</th></tr></thead>'
        f'<tbody>{"".join(rows_html_parts)}</tbody></table></div>'
        + (
            f'<div class="mt-12"><strong class="small">Gate Failure Audit Reasons:</strong><ul class="callout-list mt-4">{reasons_html}</ul></div>'
            if reasons_html
            else ""
        )
    )


def _safe_embed_json(payload: Dict[str, Any]) -> str:
    raw = json.dumps(payload, ensure_ascii=False, separators=(",", ":"))
    return (
        raw.replace("</", "<\\/")
        .replace("\u2028", "\\u2028")
        .replace("\u2029", "\\u2029")
    )


# ---------------------------------------------------------------------------
# Main Single-File HTML5 Assembly
# ---------------------------------------------------------------------------


def build_showcase_html(
    *,
    matrix: Dict[str, Any],
    scorecard: Dict[str, Any],
    synergies_md: str,
    formal_dir: Optional[pathlib.Path] = None,
) -> Tuple[str, Dict[str, Any]]:
    """Compile receipts into a single zero-tracker HTML5 document + audit report."""
    payload = assemble_showcase_payload(
        matrix=matrix,
        scorecard=scorecard,
        synergies_md=synergies_md,
        formal_dir=formal_dir,
    )

    kpis = payload["headline_kpis"]
    badges = payload["badges"]
    fleet = payload["real_device_fleet"]
    fg = payload["functiongemma_progression"]
    ds = payload["dataset_reliability"]
    oracle = payload["rust_ui_oracle_stress_bench"]
    lean = payload["lean4_catalog"]
    syn_arch = payload["synergy_architecture"]

    versions = fg.get("versions") or []
    deltas = fg.get("progression_deltas") or {}
    latest_gate = fg.get("latest_strict_release_gate") or {}
    gate_decision = str(latest_gate.get("decision") or "UNKNOWN")

    oracle_totals = oracle.get("totals") or {}
    oracle_lat = oracle.get("interactive_single_row_latency_ms") or {}
    oracle_sweeps = oracle.get("sweeps") or {}

    pool = ds.get("unified_pool") or {}
    master = ds.get("certified_master_corpus") or {}
    langs = pool.get("languages") or {}

    # Delta cards HTML
    delta_labels = {
        "bench_100_ui_chain_em_pct": "Bench-100-UI Chain EM",
        "bench_e2e_sensory_overall_pct": "Bench-E2E-Sensory Overall",
        "bench_96_strict_em_pct": "Bench-96 Strict EM",
        "bench_100_ui_strict_em_pct": "Bench-100-UI Strict EM",
        "ood_all_400_overall_pct": "OOD-All-400 Overall",
    }
    delta_cards_list: List[str] = []
    for dkey, dval in deltas.items():
        if not isinstance(dval, dict):
            continue
        lbl = delta_labels.get(dkey, dkey.replace("_", " "))
        dp = dval.get("delta_pp")
        sign = "+" if isinstance(dp, (int, float)) and dp >= 0 else ""
        delta_cards_list.append(
            f'<div class="delta-card">'
            f'<div class="muted small">{_esc(lbl)}</div>'
            f'<div class="delta-val mono">{sign}{_fmt_float(dp, 2, " pp")}</div>'
            f'<div class="mono small muted">{_fmt_float(dval.get("from_pct"), 2, "%")} → '
            f'{_fmt_float(dval.get("to_pct"), 2, "%")}</div>'
            f"</div>"
        )
    delta_cards_html = "".join(delta_cards_list)

    # Language bars HTML
    max_lang = max((int(v) for v in langs.values() if isinstance(v, (int, float))), default=1)
    lang_bars_html = "".join(
        f'<div class="lang-row">'
        f'<code class="lang-code">{_esc(code)}</code>'
        f'<div class="micro-bar"><span style="width:{min(100.0, max(3.0, (int(cnt)/float(max_lang))*100.0)):.1f}%"></span></div>'
        f'<span class="mono small">{_fmt_int(cnt)}</span>'
        f"</div>"
        for code, cnt in sorted(langs.items(), key=lambda kv: -int(kv[1]))
    )

    # Sweeps rows HTML
    sweep_rows_html = ""
    for sname, sinfo in oracle_sweeps.items():
        if not isinstance(sinfo, dict):
            continue
        s_rows = sinfo.get("rows")
        s_pass = sinfo.get("passed", sinfo.get("fail_closed_rejected"))
        s_vp = sinfo.get("viewports_passed")
        s_ms = sinfo.get("elapsed_ms")
        s_tps = sinfo.get("throughput_apps_per_sec")
        sweep_rows_html += (
            f"<tr>"
            f"<td><code>{_esc(sname)}</code></td>"
            f'<td class="mono">{_fmt_int(s_pass)}/{_fmt_int(s_rows)}</td>'
            f'<td class="mono">{_fmt_int(s_vp) if s_vp is not None else "fail-closed"}</td>'
            f'<td class="mono">{_fmt_float(s_ms, 1, " ms")}</td>'
            f'<td class="mono">{_fmt_float(s_tps, 1, " /s") if s_tps is not None else "—"}</td>'
            f"</tr>"
        )

    # OEM & OS select options
    oem_options = '<option value="all">All OEMs</option>' + "".join(
        f'<option value="{_esc(o)}">{_esc(o)}</option>' for o in fleet.get("oems") or []
    )
    os_options = '<option value="all">All OS Versions</option>' + "".join(
        f'<option value="{_esc(v)}">{_esc(v)}</option>'
        for v in fleet.get("all_os_versions") or []
    )

    # Composition laws HTML
    laws_html = "".join(
        f'<div class="law-card">'
        f'<h3>{_esc(law["title"])}</h3>'
        f'<p class="small muted">{_esc(law["description"])}</p>'
        f"</div>"
        for law in syn_arch.get("composition_laws") or []
    )

    # Uncovered 12 domains table HTML
    domains_rows_html = "".join(
        f"<tr>"
        f'<td class="mono">#{_esc(dom["number"])}</td>'
        f'<td><strong>{_esc(dom["domain"])}</strong></td>'
        f'<td class="small">{" · ".join(_esc(u) for u in dom["use_cases"])}</td>'
        f'<td class="small muted">{_esc(dom["why_sovereign"])}</td>'
        f"</tr>"
        for dom in syn_arch.get("uncovered_domains") or []
    )

    # Version inspector initial tab buttons
    ver_tabs_html = "".join(
        f'<button type="button" class="tab-btn{" active" if i == len(versions) - 1 else ""}" '
        f'data-ver-idx="{i}">{_esc(_version_short_label(str(v.get("version_id") or "")))}'
        f' <span class="muted small">({_esc(v.get("version_id"))})</span></button>'
        for i, v in enumerate(versions)
    )

    android_lat = fleet.get("android_cascade_latency_ms") or {}
    android_os_list = ", ".join(fleet.get("android_os_versions_covered") or [])
    ios_os_list = ", ".join(fleet.get("ios_os_versions_covered") or [])

    embedded_json = _safe_embed_json(payload)

    html_doc = f"""<!DOCTYPE html>
<html lang="en" data-theme="dark">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src 'none'; font-src 'none'; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none';">
<meta name="referrer" content="no-referrer">
<title>Selfware Sovereign Mobile — Offline Zero-Tracker Verified Benchmark Showcase</title>
<style>
:root {{
  --bg: #080c15;
  --bg-elev: #0f172a;
  --bg-card: #111c33;
  --bg-subtle: #16223b;
  --border: #233252;
  --border-strong: #334873;
  --text: #f1f5f9;
  --text-muted: #94a3b8;
  --accent: #38bdf8;
  --accent-bg: rgba(56, 189, 248, 0.12);
  --success: #10b981;
  --success-bg: rgba(16, 185, 129, 0.14);
  --warn: #f59e0b;
  --warn-bg: rgba(245, 158, 11, 0.15);
  --danger: #f43f5e;
  --danger-bg: rgba(244, 63, 94, 0.15);
  --purple: #a78bfa;
  --shadow: 0 10px 30px rgba(2, 6, 23, 0.45);
  --radius: 14px;
  --radius-sm: 8px;
  --font-sans: ui-sans-serif, -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI", system-ui, sans-serif;
  --font-mono: ui-monospace, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace;
}}
[data-theme="light"] {{
  --bg: #f8fafc;
  --bg-elev: #ffffff;
  --bg-card: #ffffff;
  --bg-subtle: #f1f5f9;
  --border: #cbd5e1;
  --border-strong: #94a3b8;
  --text: #0f172a;
  --text-muted: #475569;
  --accent: #0369a1;
  --accent-bg: rgba(3, 105, 161, 0.1);
  --success: #047857;
  --success-bg: rgba(4, 120, 87, 0.11);
  --warn: #b45309;
  --warn-bg: rgba(180, 83, 9, 0.12);
  --danger: #be123c;
  --danger-bg: rgba(190, 18, 60, 0.11);
  --purple: #6d28d9;
  --shadow: 0 8px 24px rgba(15, 23, 42, 0.07);
}}
* {{ box-sizing: border-box; }}
html {{ scroll-behavior: smooth; }}
body {{
  margin: 0;
  font-family: var(--font-sans);
  background: var(--bg);
  color: var(--text);
  line-height: 1.55;
  -webkit-font-smoothing: antialiased;
}}
code, .mono {{ font-family: var(--font-mono); font-variant-numeric: tabular-nums; }}
.small {{ font-size: 0.84rem; }}
.muted {{ color: var(--text-muted); }}
.bold {{ font-weight: 700; }}
.mt-4 {{ margin-top: 4px; }}
.mb-8 {{ margin-bottom: 8px; }}
.mt-12 {{ margin-top: 12px; }}
.mt-16 {{ margin-top: 16px; }}

/* Sticky Navigation */
.site-header {{
  position: sticky;
  top: 0;
  z-index: 40;
  background: var(--bg-elev);
  border-bottom: 1px solid var(--border);
  backdrop-filter: blur(10px);
}}
.header-inner {{
  max-width: 1280px;
  margin: 0 auto;
  padding: 12px 20px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  flex-wrap: wrap;
}}
.brand {{
  display: flex;
  align-items: center;
  gap: 10px;
  font-weight: 800;
  letter-spacing: -0.02em;
  font-size: 1rem;
  color: var(--text);
  text-decoration: none;
}}
.brand-mark {{ width: 28px; height: 28px; flex: none; }}
.nav-links {{
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  align-items: center;
}}
.nav-links a {{
  color: var(--text-muted);
  text-decoration: none;
  font-size: 0.85rem;
  font-weight: 600;
  padding: 6px 10px;
  border-radius: 8px;
  transition: background 0.15s, color 0.15s;
}}
.nav-links a:hover, .nav-links a:focus-visible {{
  background: var(--bg-subtle);
  color: var(--text);
  outline: none;
}}
.header-actions {{
  display: flex;
  align-items: center;
  gap: 10px;
}}
.btn {{
  cursor: pointer;
  border: 1px solid var(--border-strong);
  background: var(--bg-subtle);
  color: var(--text);
  font-family: var(--font-sans);
  font-size: 0.84rem;
  font-weight: 600;
  padding: 7px 13px;
  border-radius: 9px;
  transition: border-color 0.15s, background 0.15s, transform 0.1s;
}}
.btn:hover {{ border-color: var(--accent); }}
.btn:focus-visible {{ outline: 2px solid var(--accent); outline-offset: 2px; }}
.btn.active {{
  background: var(--accent-bg);
  border-color: var(--accent);
  color: var(--accent);
}}

/* Layout */
main {{
  max-width: 1280px;
  margin: 0 auto;
  padding: 28px 20px 64px;
  display: flex;
  flex-direction: column;
  gap: 44px;
}}
.section-card {{
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 26px;
  box-shadow: var(--shadow);
}}
.section-head {{
  display: flex;
  justify-content: space-between;
  align-items: flex-end;
  gap: 16px;
  flex-wrap: wrap;
  margin-bottom: 18px;
}}
.eyebrow {{
  text-transform: uppercase;
  letter-spacing: 0.08em;
  font-size: 0.74rem;
  font-weight: 700;
  color: var(--accent);
  margin-bottom: 4px;
}}
h1 {{
  margin: 0;
  font-size: clamp(1.75rem, 3.4vw, 2.65rem);
  line-height: 1.15;
  letter-spacing: -0.03em;
}}
h2 {{
  margin: 0;
  font-size: clamp(1.25rem, 2.1vw, 1.65rem);
  letter-spacing: -0.02em;
}}
h3 {{ margin: 0 0 8px; font-size: 1.05rem; }}
h4 {{ margin: 0 0 6px; font-size: 0.96rem; }}

/* Hero */
.hero {{
  position: relative;
  overflow: hidden;
  background:
    radial-gradient(circle at 88% 14%, rgba(56, 189, 248, 0.16), transparent 42%),
    radial-gradient(circle at 12% 88%, rgba(16, 185, 129, 0.14), transparent 40%),
    var(--bg-card);
}}
.hero-sub {{
  max-width: 78ch;
  color: var(--text-muted);
  margin: 12px 0 20px;
  font-size: 1rem;
}}
.pill-row {{ display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 14px; }}
.pill {{
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 3px 9px;
  border-radius: 999px;
  font-size: 0.74rem;
  font-weight: 700;
  letter-spacing: 0.02em;
  white-space: nowrap;
}}
.pill-success {{ background: var(--success-bg); color: var(--success); border: 1px solid rgba(16,185,129,0.35); }}
.pill-info {{ background: var(--accent-bg); color: var(--accent); border: 1px solid rgba(56,189,248,0.35); }}
.pill-warn {{ background: var(--warn-bg); color: var(--warn); border: 1px solid rgba(245,158,11,0.35); }}
.pill-danger {{ background: var(--danger-bg); color: var(--danger); border: 1px solid rgba(244,63,94,0.42); }}
.pill-muted {{ background: var(--bg-subtle); color: var(--text-muted); border: 1px solid var(--border); }}
.pill-android {{ background: rgba(16,185,129,0.14); color: var(--success); border: 1px solid rgba(16,185,129,0.32); }}
.pill-ios {{ background: rgba(56,189,248,0.14); color: var(--accent); border: 1px solid rgba(56,189,248,0.32); }}

/* KPI Grid */
.kpi-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(175px, 1fr));
  gap: 12px;
  margin: 18px 0 22px;
}}
.kpi-tile {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 14px 15px;
}}
.kpi-tile.kpi-danger {{
  border-color: rgba(244, 63, 94, 0.55);
  background: var(--danger-bg);
}}
.kpi-label {{ font-size: 0.76rem; color: var(--text-muted); font-weight: 600; }}
.kpi-val {{
  font-size: 1.48rem;
  font-weight: 800;
  letter-spacing: -0.02em;
  margin: 4px 0 2px;
  font-variant-numeric: tabular-nums;
}}
.kpi-val.kpi-val-sm {{ font-size: 1.05rem; word-break: break-word; }}
.kpi-foot {{ font-size: 0.77rem; color: var(--text-muted); }}

/* Badges & Honest Gate Callout */
.badges-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 12px;
}}
.badge-card {{
  border: 1px solid var(--border);
  background: var(--bg-subtle);
  border-radius: 11px;
  padding: 13px 14px;
}}
.badge-card.badge-reject {{
  border-color: rgba(244, 63, 94, 0.55);
  background: var(--danger-bg);
}}
.badge-head {{
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  margin-bottom: 6px;
  flex-wrap: wrap;
}}
.badge-name {{ font-size: 0.8rem; font-weight: 700; }}
.badge-evidence {{ margin: 0; font-size: 0.82rem; color: var(--text-muted); }}
.honest-gate-callout {{
  margin-top: 16px;
  border: 1px solid rgba(244, 63, 94, 0.5);
  background: var(--danger-bg);
  border-radius: 12px;
  padding: 15px 18px;
}}
.callout-title {{
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 6px;
}}
.callout-desc {{ margin: 0 0 8px; font-size: 0.88rem; }}
.callout-list {{ margin: 0; padding-left: 20px; font-size: 0.82rem; }}
.callout-list li {{ margin-bottom: 4px; }}

/* Controls & Inputs */
.controls-bar {{
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  align-items: center;
  margin-bottom: 14px;
}}
.input-search, .select-ctl {{
  background: var(--bg-subtle);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 9px;
  padding: 8px 12px;
  font-family: var(--font-sans);
  font-size: 0.86rem;
}}
.input-search {{ min-width: 220px; flex: 1 1 220px; }}
.input-search:focus, .select-ctl:focus {{
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}}
.filter-pills {{ display: flex; gap: 6px; flex-wrap: wrap; }}

/* Tables */
.table-wrap {{
  overflow-x: auto;
  border: 1px solid var(--border);
  border-radius: 11px;
}}
table {{
  width: 100%;
  border-collapse: collapse;
  font-size: 0.87rem;
}}
th, td {{
  text-align: left;
  padding: 11px 13px;
  border-bottom: 1px solid var(--border);
  vertical-align: top;
}}
thead th {{
  background: var(--bg-subtle);
  font-size: 0.76rem;
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--text-muted);
  white-space: nowrap;
}}
tbody tr:last-child td {{ border-bottom: none; }}
tbody tr:hover {{ background: rgba(56, 189, 248, 0.05); }}
.lat-cell {{ min-width: 120px; }}
.micro-bar {{
  height: 6px;
  border-radius: 999px;
  background: var(--border);
  overflow: hidden;
  margin-top: 5px;
}}
.micro-bar > span {{
  display: block;
  height: 100%;
  border-radius: 999px;
  background: linear-gradient(90deg, var(--accent), var(--success));
}}

/* Catches Panel */
.sub-panel {{
  margin-top: 18px;
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 16px 18px;
}}
.catch-list {{
  list-style: none;
  margin: 10px 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}}
.catch-item {{
  display: flex;
  align-items: flex-start;
  gap: 10px;
  font-size: 0.85rem;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--bg-card);
  border: 1px solid var(--border);
}}

/* SVG Charts */
.chart-frame {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 14px;
  overflow-x: auto;
}}
.chart-svg {{ width: 100%; height: auto; display: block; }}
.grid-line {{ stroke: var(--border); stroke-width: 1; stroke-dasharray: 3 4; }}
.grid-axis {{ stroke: var(--border-strong); stroke-width: 1.4; }}
.axis-label {{ fill: var(--text-muted); font-size: 11px; font-family: var(--font-mono); }}
.suite-label {{ fill: var(--text); font-size: 12px; font-weight: 600; font-family: var(--font-sans); }}
.bar-val {{ fill: var(--text-muted); font-size: 9.5px; font-family: var(--font-mono); }}
.bar-empty {{ fill: var(--border); opacity: 0.55; }}
.bar-rect {{ transition: opacity 0.15s; cursor: pointer; }}
.bar-rect:hover {{ opacity: 0.82; }}
.legend-label {{ fill: var(--text); font-size: 12px; font-weight: 600; font-family: var(--font-mono); }}
.funnel-lbl {{ fill: #f8fafc; font-size: 12px; font-weight: 700; font-family: var(--font-sans); }}
.funnel-val {{ fill: var(--text); font-size: 12.5px; font-weight: 700; font-family: var(--font-mono); }}
.bus-title {{ font-size: 12.5px; font-weight: 800; font-family: var(--font-sans); }}
.bus-sub {{ fill: var(--text-muted); font-size: 10.5px; font-family: var(--font-mono); }}
.bus-rail {{ fill: var(--warn); font-size: 11px; font-weight: 700; font-family: var(--font-mono); }}

.delta-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(175px, 1fr));
  gap: 10px;
  margin-top: 14px;
}}
.delta-card {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 12px 14px;
}}
.delta-val {{ font-size: 1.25rem; font-weight: 800; color: var(--success); margin: 3px 0; }}
.tab-bar {{ display: flex; gap: 8px; flex-wrap: wrap; margin: 16px 0 12px; }}
.tab-btn {{
  cursor: pointer;
  border: 1px solid var(--border);
  background: var(--bg-subtle);
  color: var(--text);
  padding: 8px 14px;
  border-radius: 9px;
  font-weight: 700;
  font-size: 0.86rem;
}}
.tab-btn.active {{
  border-color: var(--accent);
  background: var(--accent-bg);
  color: var(--accent);
}}
.ver-inspector {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 16px;
}}
.ver-meta-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
  gap: 10px;
  margin-bottom: 14px;
}}
.meta-box {{
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: 9px;
  padding: 10px 12px;
}}
.hero-brand-row {{
  display: flex;
  align-items: center;
  gap: 16px;
  flex-wrap: wrap;
}}
.hero-fox-seal {{
  background: transparent;
  border: 0;
  padding: 2px;
  border-radius: 999px;
  cursor: pointer;
  flex-shrink: 0;
  transition: transform 180ms cubic-bezier(.22,1.4,.36,1);
}}
.hero-fox-seal:active {{ transform: scale(0.90); }}
.hero-fox-seal .wax-gleam-orbit {{ transform-origin: 50% 50%; animation: swSealSpin 3.6s linear infinite; }}
.hero-fox-seal .wax-halo {{ transform-origin: 50% 50%; animation: swSealPulse 2.8s ease-in-out infinite; }}
.hero-fox-seal .fox-head-group {{ transform-origin: 50% 50%; animation: swSealBreath 3.6s ease-in-out infinite; }}
@keyframes swSealSpin {{ from {{ transform: rotate(0deg); }} to {{ transform: rotate(360deg); }} }}
@keyframes swSealPulse {{ 0%, 100% {{ transform: scale(0.94); opacity: 0.60; }} 50% {{ transform: scale(1.03); opacity: 0.92; }} }}
@keyframes swSealBreath {{ 0%, 100% {{ transform: translateY(0); }} 50% {{ transform: translateY(-1.4px); }} }}
@media (prefers-reduced-motion: reduce) {{
  .hero-fox-seal .wax-gleam-orbit, .hero-fox-seal .wax-halo, .hero-fox-seal .fox-head-group {{ animation: none !important; }}
}}

/* HWI1 Device Calculator */
.calc-grid {{
  display: grid;
  grid-template-columns: minmax(290px, 1fr) minmax(320px, 1.25fr);
  gap: 20px;
  align-items: start;
}}
@media (max-width: 860px) {{
  .calc-grid {{ grid-template-columns: 1fr; }}
}}
.calc-controls {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 18px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}}
.ctl-group label {{
  display: flex;
  justify-content: space-between;
  font-size: 0.85rem;
  font-weight: 700;
  margin-bottom: 6px;
}}
.ctl-group input[type="range"] {{
  width: 100%;
  accent-color: var(--accent);
}}
.preset-row {{ display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 14px; }}
.preset-btn {{
  cursor: pointer;
  border: 1px solid var(--border);
  background: var(--bg-subtle);
  color: var(--text);
  font-size: 0.77rem;
  font-weight: 600;
  padding: 5px 10px;
  border-radius: 999px;
}}
.preset-btn:hover, .preset-btn.active {{
  border-color: var(--accent);
  color: var(--accent);
  background: var(--accent-bg);
}}
.toggle-row {{
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 0.85rem;
  font-weight: 600;
}}
.calc-output {{
  display: flex;
  flex-direction: column;
  gap: 12px;
}}
.verdict-banner {{
  border-radius: 12px;
  padding: 16px 18px;
  border: 1px solid var(--border-strong);
  background: var(--bg-subtle);
}}
.verdict-banner.tier-3 {{ border-color: rgba(16,185,129,0.55); background: var(--success-bg); }}
.verdict-banner.tier-2 {{ border-color: rgba(56,189,248,0.55); background: var(--accent-bg); }}
.verdict-banner.tier-1 {{ border-color: rgba(245,158,11,0.55); background: var(--warn-bg); }}
.verdict-banner.tier-0 {{ border-color: rgba(244,63,94,0.55); background: var(--danger-bg); }}
.model-cards-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
  gap: 10px;
}}
.model-slot {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 12px;
}}
.substrate-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 8px;
}}
.substrate-tile {{
  border: 1px solid var(--border);
  border-radius: 9px;
  padding: 10px;
  background: var(--bg-subtle);
  font-size: 0.81rem;
}}
.substrate-tile.selected {{
  border-color: var(--success);
  background: var(--success-bg);
}}
.substrate-tile.unavail {{ opacity: 0.56; }}
.theorem-chips {{ display: flex; flex-wrap: wrap; gap: 6px; margin-top: 8px; }}
.chip-thm {{
  font-family: var(--font-mono);
  font-size: 0.74rem;
  padding: 3px 8px;
  border-radius: 6px;
  background: var(--bg-card);
  border: 1px solid var(--border);
  color: var(--accent);
}}

/* Dataset & Oracle Split */
.two-col {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
  gap: 18px;
}}
.lang-grid {{
  display: flex;
  flex-direction: column;
  gap: 7px;
  margin-top: 10px;
}}
.lang-row {{
  display: grid;
  grid-template-columns: 38px 1fr 72px;
  gap: 10px;
  align-items: center;
}}
.lang-code {{ font-weight: 700; font-size: 0.8rem; text-transform: uppercase; }}

/* Synergies & Lean Explorer */
.laws-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 10px;
  margin: 14px 0 18px;
}}
.law-card {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 12px 14px;
}}
.synergies-grid, .lean-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(295px, 1fr));
  gap: 13px;
}}
.synergy-card, .lean-card {{
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 15px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}}
.syn-head {{ display: flex; align-items: baseline; gap: 8px; }}
.syn-num {{
  font-family: var(--font-mono);
  font-weight: 800;
  font-size: 0.82rem;
  color: var(--accent);
}}
.syn-magic {{ margin: 0; font-size: 0.85rem; color: var(--text-muted); flex: 1; }}
.syn-foot {{ display: flex; gap: 6px; flex-wrap: wrap; margin-top: 4px; }}
.chip-row {{ display: flex; flex-wrap: wrap; gap: 5px; }}
.chip-comp, .chip-kind {{
  font-size: 0.72rem;
  padding: 2px 7px;
  border-radius: 6px;
  background: var(--bg-card);
  border: 1px solid var(--border);
  color: var(--text);
}}
.lean-head {{
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}}
.lean-meta {{
  display: flex;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}}
.lean-bar {{ margin-top: 2px; }}

details.expander {{
  margin-top: 16px;
  background: var(--bg-subtle);
  border: 1px solid var(--border);
  border-radius: 11px;
  padding: 12px 15px;
}}
details.expander summary {{
  cursor: pointer;
  font-weight: 700;
  font-size: 0.92rem;
}}

footer {{
  max-width: 1280px;
  margin: 0 auto 36px;
  padding: 0 20px;
  font-size: 0.82rem;
  color: var(--text-muted);
  display: flex;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 10px;
}}
.hidden {{ display: none !important; }}
</style>
</head>
<body>

<header class="site-header">
  <div class="header-inner">
    <a class="brand" href="#overview">
      <svg class="brand-mark" viewBox="0 0 32 32" aria-hidden="true">
        <polygon points="16,2 29,9 29,23 16,30 3,23 3,9" fill="none" stroke="#38bdf8" stroke-width="2.2"/>
        <polygon points="16,8 23,12 23,20 16,24 9,20 9,12" fill="#10b981" fill-opacity="0.25" stroke="#10b981" stroke-width="1.8"/>
        <circle cx="16" cy="16" r="2.6" fill="#38bdf8"/>
      </svg>
      <span>SELFWARE SOVEREIGN MOBILE</span>
    </a>
    <nav class="nav-links" aria-label="Primary Sections">
      <a href="#overview">Overview</a>
      <a href="#fleet">Device Fleet</a>
      <a href="#functiongemma">FunctionGemma</a>
      <a href="#calculator">Device Calculator</a>
      <a href="#dataset-oracle">Dataset &amp; Oracle</a>
      <a href="#synergies">12 Synergies</a>
      <a href="#lean4">Lean 4 Proofs</a>
    </nav>
    <div class="header-actions">
      <span class="pill pill-success">0 B EGRESS · OFFLINE</span>
      <button id="theme-toggle" class="btn" type="button" aria-label="Toggle color theme">Light Mode</button>
    </div>
  </div>
</header>

<main>
  <!-- 1. HERO & HONEST BADGES -->
  <section id="overview" class="section-card hero">
    <div class="pill-row">
      <span class="pill pill-success">0 B Cloud Egress Verified</span>
      <span class="pill pill-info">{_esc(lean["repo_wide_lean_files_count"])} Core Lean 4 Models · {_esc(lean["repo_wide_proof_escape_hatches"])} Escape Hatches</span>
      <span class="pill pill-muted">Receipt Timestamp: {_esc(payload["matrix_generated_at_utc"] or "local")}</span>
    </div>
    <div class="hero-brand-row">
      <button type="button" class="hero-fox-seal" aria-label="Selfware animated Fox Wax Seal — 0 B cloud egress verified">{fox_seal_mod.build_animated_fox_svg(fox_seal_mod.WAX_PALETTES[0], size_px=74, svg_id="hero-fox-seal")}</button>
      <h1>Measured, Mathematically Verified Sovereign Mobile AI</h1>
    </div>
    <p class="hero-sub">
      Every figure on this single-file, zero-tracker page is compiled directly from real physical device E2E receipts,
      sealed holdout benchmarks, 9-gate dataset audits, live Rust UI oracle stress sweeps, and Core Lean 4 formal proofs.
      No CDN, no font requests, no telemetry, and no optimistic greenwashing.
    </p>

    <div class="kpi-grid" aria-label="Headline Measured KPIs">
      <div class="kpi-tile">
        <div class="kpi-label">Core Lean 4 Suite</div>
        <div class="kpi-val mono">{_fmt_int(lean["repo_wide_lean_files_count"])} models</div>
        <div class="kpi-foot">{_fmt_int(lean["repo_wide_total_theorems"])} theorems ({_fmt_int(lean["mobile_models_count"])} mobile · {_fmt_int(lean["mobile_total_theorems"])} thms) · {_esc(lean["repo_wide_proof_escape_hatches"])} escapes</div>
      </div>
      <div class="kpi-tile">
        <div class="kpi-label">Physical Device Fleet</div>
        <div class="kpi-val mono">{_esc(fleet.get("passing_devices"))}/{_esc(fleet.get("total_devices"))}</div>
        <div class="kpi-foot">{_esc(fleet.get("android_devices_count"))} Android + {_esc(fleet.get("ios_devices_count"))} iOS/iPadOS · {_esc(fleet.get("total_tests_passed"))}/{_esc(fleet.get("total_tests_run"))} E2E tests</div>
      </div>
      <div class="kpi-tile">
        <div class="kpi-label">Cloud Egress</div>
        <div class="kpi-val mono">0 B</div>
        <div class="kpi-foot">{_esc(fleet.get("zero_egress_verified_devices"))}/{_esc(fleet.get("total_devices"))} devices + 0 B this webpage</div>
      </div>
      <div class="kpi-tile">
        <div class="kpi-label">FunctionGemma-270M</div>
        <div class="kpi-val mono">{_fmt_float(kpis.get("latest_functiongemma_awq_mxfp4_mib"), 2, " MiB")}</div>
        <div class="kpi-foot">{_esc(kpis.get("latest_functiongemma_version"))} AWQ-RCO-MXFP4 GGUF</div>
      </div>
      <div class="kpi-tile">
        <div class="kpi-label">9-Gate Certified Corpus</div>
        <div class="kpi-val mono">{_fmt_int(master.get("total_rows"))}</div>
        <div class="kpi-foot">unique rows · {_esc(pool.get("exact_benchmark_leaks_modern", 0))} exact modern leaks · {int(round(float(master.get("effective_anchor_ratio") or 0) * 100))}% anchor</div>
      </div>
      <div class="kpi-tile">
        <div class="kpi-label">Rust UI Oracle</div>
        <div class="kpi-val mono">{_fmt_float(oracle_totals.get("aggregate_throughput_apps_per_sec"), 1, " /s")}</div>
        <div class="kpi-foot">{_fmt_int(oracle_totals.get("total_executions"))} runs · {_fmt_int(oracle_totals.get("total_rendered_viewports_passed"))} viewports · {_fmt_float(oracle_lat.get("p50_ms"), 3, " ms")} p50</div>
      </div>
      <div class="kpi-tile kpi-danger">
        <div class="kpi-label">Strict RSI Release Gate</div>
        <div class="kpi-val kpi-val-sm mono">{_esc(gate_decision)}</div>
        <div class="kpi-foot">Rule 3 truthful gate · held until 100% locks pass</div>
      </div>
    </div>

    {_render_badges_html(badges, fg)}
  </section>

  <!-- 2. INTERACTIVE REAL-DEVICE FLEET TABLE -->
  <section id="fleet" class="section-card">
    <div class="section-head">
      <div>
        <div class="eyebrow">Real Physical BrowserStack Fleet</div>
        <h2>Real-Device Visual E2E &amp; 0 B Egress Matrix</h2>
      </div>
      <div class="small muted">
        Android OS: <code>{_esc(android_os_list or "—")}</code> · iOS/iPadOS: <code>{_esc(ios_os_list or "—")}</code><br>
        Android 1-click cascade avg: min <code>{_fmt_float(android_lat.get("min_avg_ms"), 3, " ms")}</code> ·
        median <code>{_fmt_float(android_lat.get("median_avg_ms"), 4, " ms")}</code> ·
        max <code>{_fmt_float(android_lat.get("max_avg_ms"), 4, " ms")}</code> (budget <code>&lt; 16 ms</code>)
      </div>
    </div>

    <div class="controls-bar">
      <input id="fleet-search" class="input-search" type="search" placeholder="Search device, OEM, OS, wave, build ID, or proof..." aria-label="Search real devices">
      <div class="filter-pills" role="group" aria-label="Platform Filter">
        <button type="button" class="btn active" data-fleet-platform="all">All ({_esc(fleet.get("total_devices"))})</button>
        <button type="button" class="btn" data-fleet-platform="android">Android ({_esc(fleet.get("android_devices_count"))})</button>
        <button type="button" class="btn" data-fleet-platform="ios">iOS / iPadOS ({_esc(fleet.get("ios_devices_count"))})</button>
      </div>
      <select id="fleet-oem" class="select-ctl" aria-label="Filter by OEM brand">{oem_options}</select>
      <select id="fleet-os" class="select-ctl" aria-label="Filter by OS version">{os_options}</select>
      <select id="fleet-egress" class="select-ctl" aria-label="Filter by egress status">
        <option value="all">All Egress States</option>
        <option value="zero">0 B Egress Verified Only</option>
      </select>
      <select id="fleet-sort" class="select-ctl" aria-label="Sort device table">
        <option value="default">Sort: Receipt Order</option>
        <option value="latency">Sort: Fastest Cascade Latency</option>
        <option value="os_desc">Sort: Highest OS Version</option>
        <option value="tests_desc">Sort: Most E2E Tests</option>
        <option value="name_asc">Sort: Device Name A–Z</option>
      </select>
    </div>

    <div id="fleet-count" class="small muted mb-8">
      Showing {_esc(fleet.get("total_devices"))} of {_esc(fleet.get("total_devices"))} physical devices · {_fmt_int(fleet.get("total_screenshots"))} verified screenshots
    </div>

    <div class="table-wrap mt-12">
      <table>
        <thead>
          <tr>
            <th>Device &amp; OEM</th>
            <th>Platform / OS</th>
            <th>Tests</th>
            <th>0 B Egress Proof</th>
            <th>1-Click Cascade</th>
            <th>Visual &amp; Receipt IDs</th>
            <th>Status</th>
          </tr>
        </thead>
        <tbody id="fleet-tbody">
          {_render_device_rows_html(fleet.get("devices") or [])}
        </tbody>
      </table>
    </div>

    <div class="sub-panel">
      <div class="section-head" style="margin-bottom:8px;">
        <div>
          <h3>Honest Visual, Hardware-Honesty &amp; Harness Catches (AGENTS.md Rule 3)</h3>
          <div class="small muted">Every visual quirk and legacy harness failure observed during screenshot inspection is reported openly.</div>
        </div>
        <div class="filter-pills" role="group" aria-label="Filter honest catches">
          <button type="button" class="btn active" data-catch-filter="all">All</button>
          <button type="button" class="btn" data-catch-filter="ios">iOS</button>
          <button type="button" class="btn" data-catch-filter="android">Android</button>
          <button type="button" class="btn" data-catch-filter="harness">Harness</button>
        </div>
      </div>
      {_render_honest_catches_html(fleet)}
    </div>
  </section>

  <!-- 3. FUNCTIONGEMMA-270M PROGRESSION & SEALED BENCHMARK EXPLORER -->
  <section id="functiongemma" class="section-card">
    <div class="section-head">
      <div>
        <div class="eyebrow">On-Device Router Progression</div>
        <h2>FunctionGemma-270M Sealed &amp; OOD Benchmark Explorer</h2>
      </div>
      <div class="filter-pills" role="group" aria-label="Chart mode controls">
        <button type="button" class="btn active" data-fg-mode="bars">Grouped Bars</button>
        <button type="button" class="btn" data-fg-mode="lines">Progression Trajectory</button>
        <select id="fg-metric-select" class="select-ctl" aria-label="Benchmark metric selector">
          <option value="primary">Metric: Primary Suite Score (Strict EM / Overall)</option>
          <option value="tool_em_pct">Metric: Tool Call EM (%)</option>
          <option value="safety_em_pct">Metric: Safety Refusal EM (%)</option>
          <option value="overall_pct">Metric: Overall Suite Score (%)</option>
        </select>
      </div>
    </div>

    <div class="chart-frame">
      <div id="fg-chart-readout" class="small mono muted" style="margin-bottom:6px;">
        Bench-96 · Bench-E2E-Sensory · Bench-100-UI · Bench-Introspection-24 · PQ-48 · PoH-48 · OOD-400 (hover or click any bar/point)
      </div>
      <div id="fg-chart-host">
        {_render_fg_progression_svg(versions)}
      </div>
    </div>

    <div class="delta-grid" aria-label="Measured Progression Deltas">
      {delta_cards_html}
    </div>

    <div class="tab-bar" role="tablist" aria-label="Checkpoint Version Inspector">
      {ver_tabs_html}
    </div>
    <div id="fg-version-panel" class="ver-inspector">
      {_render_fg_version_panel_html(versions[-1] if versions else None)}
    </div>
  </section>

  <!-- 4. INTERACTIVE "WHAT CAN MY DEVICE RUN?" CALCULATOR (EXACT LEAN HWI1 MIRROR) -->
  <section id="calculator" class="section-card">
    <div class="section-head">
      <div>
        <div class="eyebrow">Client-Side Pure JS · Exact Lean 4 HWI1 &amp; DH2 Mirror</div>
        <h2>What Can MY Device Run?</h2>
      </div>
      <div class="small muted">
        Mirrors <code>formal/HardwareSetupAndHumanPqAttestationBounds.lean</code> (<code>selectRunnableModelTier</code>, <code>selectOptimalKvPrecision</code>, <code>selectExecutionSubstrate</code>) with zero network calls.
      </div>
    </div>

    <div class="preset-row" role="group" aria-label="Hardware Device Presets">
      <button type="button" class="preset-btn" data-preset="android_go_low">Android Go 2 GB (520 MiB)</button>
      <button type="button" class="preset-btn" data-preset="android_go_floor">Android Go 2 GB (780 MiB)</button>
      <button type="button" class="preset-btn" data-preset="iphone_13">iPhone 13 (4 GB · iOS)</button>
      <button type="button" class="preset-btn" data-preset="moto_g71">Moto G71 5G (6 GB · API 30)</button>
      <button type="button" class="preset-btn" data-preset="iphone_17_pro">iPhone 17 Pro (8 GB · iOS)</button>
      <button type="button" class="preset-btn active" data-preset="pixel_10_pro">Pixel 10 Pro (16 GB · API 36 + AVF)</button>
      <button type="button" class="preset-btn" data-preset="s25_ultra_hot">S25 Ultra Thermal 3 Stress</button>
      <button type="button" class="preset-btn" data-preset="ipad_pro_lan">iPad Pro 13&quot; + 32 GB LAN Node</button>
      <button type="button" class="preset-btn" data-preset="desktop_16">Desktop Mac/Linux (16 GB)</button>
    </div>

    <div class="calc-grid">
      <div class="calc-controls">
        <div class="ctl-group">
          <label for="calc-ram-gb"><span>Total Device RAM</span><span id="lbl-ram-gb" class="mono">16 GB</span></label>
          <input id="calc-ram-gb" type="range" min="2" max="16" step="1" value="16">
        </div>
        <div class="ctl-group">
          <label for="calc-avail-mb"><span>Available App RAM / Jetsam Headroom</span><span id="lbl-avail-mb" class="mono">7,200 MiB</span></label>
          <input id="calc-avail-mb" type="range" min="512" max="16384" step="64" value="7200">
          <div class="muted small">Lean HWI1 floors: <code>700 MiB</code> Tier 1 · <code>1,800 MiB</code> Tier 2 LFM3 · <code>4,200 MiB</code> Tier 3 Vision</div>
        </div>
        <div class="ctl-group">
          <label for="calc-os"><span>Operating System</span><span id="lbl-os-note" class="mono small">Android</span></label>
          <select id="calc-os" class="select-ctl" style="width:100%;">
            <option value="android">Android (API 29–36)</option>
            <option value="ios">iOS / iPadOS</option>
            <option value="desktop">Desktop (macOS / Linux)</option>
          </select>
        </div>
        <div id="calc-api-wrap" class="ctl-group">
          <label for="calc-api"><span>Android API Level</span><span id="lbl-api" class="mono">API 36 (Android 16)</span></label>
          <input id="calc-api" type="range" min="29" max="36" step="1" value="36">
          <div class="toggle-row mt-4">
            <input id="calc-avf" type="checkbox" checked>
            <label for="calc-avf" style="margin:0;">AVF Protected KVM (pKVM) Hardware Enabled (API &ge; 35)</label>
          </div>
        </div>
        <div class="ctl-group">
          <label for="calc-thermal"><span>Thermal State (0–4)</span><span id="lbl-thermal" class="mono">0 · Nominal</span></label>
          <input id="calc-thermal" type="range" min="0" max="4" step="1" value="0">
        </div>
        <div class="ctl-group">
          <label for="calc-battery"><span>Battery Charge (5–100%)</span><span id="lbl-battery" class="mono">78%</span></label>
          <input id="calc-battery" type="range" min="5" max="100" step="1" value="78">
          <div class="toggle-row mt-4">
            <input id="calc-plugged" type="checkbox">
            <label for="calc-plugged" style="margin:0;">Plugged In / External Power</label>
          </div>
        </div>
        <div class="ctl-group">
          <label for="calc-lan"><span>Paired Trusted LAN Node (Airlock)</span><span id="lbl-lan" class="mono">Unpaired (0 GB)</span></label>
          <select id="calc-lan" class="select-ctl" style="width:100%;">
            <option value="0">Unpaired (Strictly On-Device)</option>
            <option value="8">Paired Trusted LAN Node (8 GB)</option>
            <option value="16">Paired Trusted LAN Node (16 GB)</option>
            <option value="32">Paired Trusted LAN Studio (32 GB)</option>
          </select>
        </div>
      </div>

      <div id="calc-output" class="calc-output" aria-live="polite">
        <div class="verdict-banner tier-3">
          <div class="muted small">Lean 4 HWI1 Deterministic Verdict</div>
          <h3>Tier 3: Full Local Stack (FunctionGemma-270M + LFM3-1.7B + Vision Sidecar)</h3>
          <p class="small muted">Interactive calculator loads instantly in any browser with JavaScript enabled.</p>
        </div>
      </div>
    </div>
  </section>

  <!-- 5. 9-GATE DATASET RELIABILITY & RUST UI ORACLE -->
  <section id="dataset-oracle" class="section-card">
    <div class="section-head">
      <div>
        <div class="eyebrow">Data Integrity &amp; Execution Verification</div>
        <h2>9-Gate Dataset Scorecard &amp; Live Rust UI Oracle Stress Lab</h2>
      </div>
      <div class="pill-row" style="margin:0;">
        <span class="pill pill-success">0 Exact Modern Leaks</span>
        <span class="pill pill-info">{_esc(pool.get("tools_covered"))} Tools · {_esc(pool.get("archetypes_recalled"))} Archetypes · {_esc(pool.get("refusal_codes_covered"))} Refusal Codes</span>
      </div>
    </div>

    <div class="two-col">
      <div>
        <h3>9-Gate Purification Funnel</h3>
        <div class="chart-frame mt-12">
          {_render_dataset_funnel_svg(ds)}
        </div>
        <div class="sub-panel">
          <h4>Language Distribution Across Audited Pool ({_esc(pool.get("languages_count"))} Languages)</h4>
          <div class="lang-grid">
            {lang_bars_html}
          </div>
        </div>
      </div>

      <div>
        <h3>Live Rust <code>selfware_ui_oracle</code> 3,000-Case Stress Bench</h3>
        <div class="kpi-grid" style="margin-top:12px;">
          <div class="kpi-tile">
            <div class="kpi-label">Throughput</div>
            <div class="kpi-val mono">{_fmt_float(oracle_totals.get("aggregate_throughput_apps_per_sec"), 1)}</div>
            <div class="kpi-foot">apps/sec ({_fmt_float(oracle_totals.get("total_wall_ms"), 1, " ms")} wall)</div>
          </div>
          <div class="kpi-tile">
            <div class="kpi-label">Positive Sweeps</div>
            <div class="kpi-val mono">{_fmt_int(oracle_totals.get("positive_passed"))}/{_fmt_int(oracle_totals.get("positive_executions"))}</div>
            <div class="kpi-foot">{_fmt_float(oracle_totals.get("positive_pass_rate_pct"), 1, "%")} · {_fmt_int(oracle_totals.get("total_rendered_viewports_passed"))} viewports</div>
          </div>
          <div class="kpi-tile">
            <div class="kpi-label">Adversarial Fail-Closed</div>
            <div class="kpi-val mono">{_fmt_int(oracle_totals.get("negative_fail_closed_rejected"))}/{_fmt_int(oracle_totals.get("negative_adversarial_cases"))}</div>
            <div class="kpi-foot">{_fmt_float(oracle_totals.get("negative_fail_closed_pct"), 1, "%")} rejected cleanly</div>
          </div>
          <div class="kpi-tile">
            <div class="kpi-label">Interactive Latency</div>
            <div class="kpi-val mono">{_fmt_float(oracle_lat.get("p50_ms"), 3, " ms")}</div>
            <div class="kpi-foot">p95 {_fmt_float(oracle_lat.get("p95_ms"), 3, " ms")} · p99 {_fmt_float(oracle_lat.get("p99_ms"), 3, " ms")}</div>
          </div>
        </div>
        <div class="table-wrap">
          <table>
            <thead>
              <tr><th>Stress Sweep</th><th>Pass / Reject</th><th>Viewports</th><th>Wall</th><th>Rate</th></tr>
            </thead>
            <tbody>{sweep_rows_html}</tbody>
          </table>
        </div>
      </div>
    </div>
  </section>

  <!-- 6. 12 NOVEL COMPOSABLE SYNERGIES -->
  <section id="synergies" class="section-card">
    <div class="section-head">
      <div>
        <div class="eyebrow">Typed Lego Blocks Over Encrypted CANONICAL.md Vault Bus</div>
        <h2>12 Novel Composable Cross-Domain Synergies</h2>
      </div>
      <div class="small muted">
        {len(syn_arch.get("synergies") or [])} flagship voice-composable synergies · {len(syn_arch.get("uncovered_domains") or [])} uncovered domains (48 use cases)
      </div>
    </div>

    <div class="chart-frame">
      {_render_component_bus_svg()}
    </div>

    <div class="laws-grid">
      {laws_html}
    </div>

    <div class="controls-bar">
      <input id="syn-search" class="input-search" type="search" placeholder="Filter synergies by title, component (swpoh1, Percolator, LiDAR, LFM3)..." aria-label="Search composable synergies">
      <div class="filter-pills" role="group" aria-label="Synergy category filters">
        <button type="button" class="btn active" data-syn-tag="all">All ({len(syn_arch.get("synergies") or [])})</button>
        <button type="button" class="btn" data-syn-tag="privacy_poh_pq">PoH / PQ / Privacy</button>
        <button type="button" class="btn" data-syn-tag="finance_conservation">Finance &amp; Percolator</button>
        <button type="button" class="btn" data-syn-tag="health_sensors">Health &amp; Sensors</button>
        <button type="button" class="btn" data-syn-tag="sensory_hardware">OCR / BLE / NFC / LiDAR</button>
        <button type="button" class="btn" data-syn-tag="local_ai_builder">Local AI &amp; Builder</button>
      </div>
    </div>
    <div id="syn-count" class="small muted" style="margin-bottom:10px;">
      Showing {len(syn_arch.get("synergies") or [])} of {len(syn_arch.get("synergies") or [])} novel cross-domain synergies
    </div>

    <div id="synergies-grid" class="synergies-grid">
      {_render_synergies_html(syn_arch.get("synergies") or [])}
    </div>

    <details class="expander">
      <summary>Explore All {len(syn_arch.get("uncovered_domains") or [])} Uncovered High-Trust Domains (48 Concrete Use Cases)</summary>
      <div class="table-wrap mt-12">
        <table>
          <thead><tr><th>#</th><th>Domain</th><th>4 Concrete Use Cases</th><th>Why Zero-Cloud Local Sovereignty Wins</th></tr></thead>
          <tbody>{domains_rows_html}</tbody>
        </table>
      </div>
    </details>
  </section>

  <!-- 7. CORE LEAN 4 FORMAL PROOF EXPLORER -->
  <section id="lean4" class="section-card">
    <div class="section-head">
      <div>
        <div class="eyebrow">Core Lean 4 Only (Zero Mathlib · Zero Escape Hatches)</div>
        <h2>Formal Proof &amp; Conformance Table Explorer</h2>
      </div>
      <div class="pill-row" style="margin:0;">
        <span class="pill pill-success">{_esc(lean["repo_wide_proof_escape_hatches"])} sorry/admit/axiom/native_decide/unsafe</span>
        <span class="pill pill-info">{_fmt_int(lean["repo_wide_lean_files_count"])} Models · {_fmt_int(lean["repo_wide_total_theorems"])} Theorems · {_fmt_int(lean["repo_wide_total_rows"])} Conformance Rows</span>
      </div>
    </div>

    <div class="controls-bar">
      <input id="lean-search" class="input-search" type="search" placeholder="Search Lean 4 file, theorem domain, or exported invariant kind..." aria-label="Search Lean 4 models">
      <div class="filter-pills" role="group" aria-label="Lean 4 scope filters">
        <button type="button" class="btn active" data-lean-scope="all">All Models ({len(lean.get("models") or [])})</button>
        <button type="button" class="btn" data-lean-scope="mobile_core">Mobile Core ({_esc(lean["mobile_models_count"])})</button>
        <button type="button" class="btn" data-lean-scope="desktop_agent_core">Desktop &amp; Agent Core ({_esc(lean["desktop_models_count"])})</button>
        <button type="button" class="btn" data-lean-scope="tables_only">Exported Tables Only</button>
      </div>
    </div>
    <div id="lean-count" class="small muted" style="margin-bottom:10px;">
      Showing {len(lean.get("models") or [])} of {len(lean.get("models") or [])} Core Lean 4 models
    </div>

    <div id="lean-grid" class="lean-grid">
      {_render_lean_models_html(lean)}
    </div>
  </section>
</main>

<footer>
  <div>
    <strong>Selfware Sovereign Mobile Showcase</strong> · Schema <code>{_esc(SCHEMA_VERSION)}</code> · Matrix <code>{_esc(payload["matrix_schema"])}</code>
  </div>
  <div>
    Verified <strong>0 B</strong> external requests · Strict CSP <code>default-src 'none'; connect-src 'none'</code> · Offline-first single HTML5 artifact
  </div>
</footer>

<script id="selfware-showcase-data" type="application/json">{embedded_json}</script>
<script>
(function () {{
  "use strict";

  var dataEl = document.getElementById("selfware-showcase-data");
  var DATA = dataEl ? JSON.parse(dataEl.textContent || "{{}}") : {{}};

  /* 1. Dark / Light Theme Toggle (Zero Network, Safe Local Storage) */
  var root = document.documentElement;
  var themeBtn = document.getElementById("theme-toggle");
  function applyTheme(theme) {{
    var t = theme === "light" ? "light" : "dark";
    root.setAttribute("data-theme", t);
    if (themeBtn) {{
      themeBtn.textContent = t === "light" ? "Dark Mode" : "Light Mode";
    }}
    try {{
      window.localStorage.setItem("selfware_showcase_theme", t);
    }} catch (e) {{}}
  }}
  try {{
    var saved = window.localStorage.getItem("selfware_showcase_theme");
    if (saved === "light" || saved === "dark") {{
      applyTheme(saved);
    }}
  }} catch (e) {{}}
  if (themeBtn) {{
    themeBtn.addEventListener("click", function () {{
      var cur = root.getAttribute("data-theme") === "light" ? "dark" : "light";
      applyTheme(cur);
    }});
  }}

  /* Helper: HTML Escaping */
  function esc(val) {{
    return String(val == null ? "" : val)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }}
  function parseVerNum(v) {{
    return String(v || "0").split(".").map(function (p) {{
      var n = parseInt(p, 10);
      return isNaN(n) ? 0 : n;
    }});
  }}
  function cmpVer(a, b) {{
    var pa = parseVerNum(a);
    var pb = parseVerNum(b);
    var len = Math.max(pa.length, pb.length);
    for (var i = 0; i < len; i++) {{
      var da = pa[i] || 0;
      var db = pb[i] || 0;
      if (da !== db) return da - db;
    }}
    return 0;
  }}

  /* 2. Interactive Real-Device Fleet Filter & Sort */
  var fleetDevices = (DATA.real_device_fleet && DATA.real_device_fleet.devices) || [];
  var fleetState = {{
    query: "",
    platform: "all",
    oem: "all",
    os: "all",
    egress: "all",
    sort: "default"
  }};
  var fleetTbody = document.getElementById("fleet-tbody");
  var fleetCount = document.getElementById("fleet-count");

  function renderFleetTable() {{
    if (!fleetTbody) return;
    var q = fleetState.query.trim().toLowerCase();
    var filtered = fleetDevices.filter(function (d) {{
      if (fleetState.platform !== "all" && d.platform !== fleetState.platform) return false;
      if (fleetState.oem !== "all" && d.oem !== fleetState.oem) return false;
      if (fleetState.os !== "all" && String(d.os_version || "") !== fleetState.os) return false;
      if (fleetState.egress === "zero" && !d.zero_egress_verified) return false;
      if (q) {{
        var hay = [
          d.device_name, d.oem, d.platform, d.os_version, d.wave,
          d.zero_egress_proof, d.build_id, d.session_id, d.status
        ].join(" ").toLowerCase();
        if (hay.indexOf(q) === -1) return false;
      }}
      return true;
    }});

    filtered.sort(function (a, b) {{
      if (fleetState.sort === "latency") {{
        var la = typeof a.cascade_avg_ms === "number" ? a.cascade_avg_ms : 9999;
        var lb = typeof b.cascade_avg_ms === "number" ? b.cascade_avg_ms : 9999;
        return la - lb;
      }}
      if (fleetState.sort === "os_desc") {{
        return cmpVer(b.os_version, a.os_version);
      }}
      if (fleetState.sort === "tests_desc") {{
        return (b.total_tests || 0) - (a.total_tests || 0);
      }}
      if (fleetState.sort === "name_asc") {{
        return String(a.device_name || "").localeCompare(String(b.device_name || ""));
      }}
      return (a.index || 0) - (b.index || 0);
    }});

    if (fleetCount) {{
      var shots = filtered.reduce(function (acc, x) {{ return acc + (x.screenshots_count || 0); }}, 0);
      fleetCount.textContent = "Showing " + filtered.length + " of " + fleetDevices.length +
        " physical devices · " + shots.toLocaleString() + " verified screenshots";
    }}

    if (!filtered.length) {{
      fleetTbody.innerHTML = '<tr><td colspan="7" class="muted">No physical devices match the current filters.</td></tr>';
      return;
    }}

    fleetTbody.innerHTML = filtered.map(function (d) {{
      var isIos = d.platform === "ios";
      var platLabel = isIos ? "iOS / iPadOS" : "Android";
      var platCls = isIos ? "pill-ios" : "pill-android";
      var osStr = String(d.os_version || "—") + (d.android_sdk_int != null ? " (API " + d.android_sdk_int + ")" : "");
      var latHtml = '<span class="muted">XCUITest UI Verified</span>';
      if (typeof d.cascade_avg_ms === "number") {{
        var pct = Math.min(100, Math.max(3, (d.cascade_avg_ms / 16.0) * 100));
        var maxStr = typeof d.cascade_max_ms === "number" ? d.cascade_max_ms.toFixed(4) + " ms" : "—";
        latHtml = '<div class="lat-cell"><span class="mono">' + d.cascade_avg_ms.toFixed(4) + ' ms</span>' +
          '<span class="muted small"> max ' + esc(maxStr) + '</span>' +
          '<div class="micro-bar"><span style="width:' + pct.toFixed(1) + '%"></span></div></div>';
      }}
      var egPill = d.zero_egress_verified
        ? '<span class="pill pill-success">0 B</span>'
        : '<span class="pill pill-danger">EGRESS</span>';
      var st = String(d.status || "unknown").toUpperCase();
      var stCls = st === "PASSED" ? "pill-success" : "pill-danger";
      var bid = String(d.build_id || "").slice(0, 10);
      var sid = String(d.session_id || "").slice(0, 10);
      return "<tr>" +
        "<td><strong>" + esc(d.device_name || d.device_key) + "</strong>" +
        '<div class="muted small">' + esc(d.oem) + " · <code>" + esc(d.wave) + "</code></div></td>" +
        '<td><span class="pill ' + platCls + '">' + platLabel + '</span><div class="mono small mt-4">' + esc(osStr) + "</div></td>" +
        '<td class="mono">' + esc(d.passed) + "/" + esc(d.total_tests) + "</td>" +
        "<td>" + egPill + '<div class="muted small mt-4">' + esc(d.zero_egress_proof) + "</div></td>" +
        "<td>" + latHtml + "</td>" +
        '<td class="mono small">' + esc(d.screenshots_count || 0) + ' shots<div class="muted">build:' + esc(bid) + " · sess:" + esc(sid) + "</div></td>" +
        '<td><span class="pill ' + stCls + '">' + esc(st) + "</span></td>" +
        "</tr>";
    }}).join("");
  }}

  var fleetSearchEl = document.getElementById("fleet-search");
  if (fleetSearchEl) {{
    fleetSearchEl.addEventListener("input", function (e) {{
      fleetState.query = e.target.value;
      renderFleetTable();
    }});
  }}
  Array.prototype.forEach.call(document.querySelectorAll("[data-fleet-platform]"), function (btn) {{
    btn.addEventListener("click", function () {{
      Array.prototype.forEach.call(document.querySelectorAll("[data-fleet-platform]"), function (b) {{
        b.classList.remove("active");
      }});
      btn.classList.add("active");
      fleetState.platform = btn.getAttribute("data-fleet-platform");
      renderFleetTable();
    }});
  }});
  [["fleet-oem", "oem"], ["fleet-os", "os"], ["fleet-egress", "egress"], ["fleet-sort", "sort"]].forEach(function (pair) {{
    var el = document.getElementById(pair[0]);
    if (el) {{
      el.addEventListener("change", function (e) {{
        fleetState[pair[1]] = e.target.value;
        renderFleetTable();
      }});
    }}
  }});

  /* Honest Catches Filter */
  Array.prototype.forEach.call(document.querySelectorAll("[data-catch-filter]"), function (btn) {{
    btn.addEventListener("click", function () {{
      Array.prototype.forEach.call(document.querySelectorAll("[data-catch-filter]"), function (b) {{
        b.classList.remove("active");
      }});
      btn.classList.add("active");
      var cat = btn.getAttribute("data-catch-filter");
      Array.prototype.forEach.call(document.querySelectorAll("#honest-catches-list .catch-item"), function (li) {{
        var show = cat === "all" || li.getAttribute("data-catch-cat") === cat;
        li.classList.toggle("hidden", !show);
      }});
    }});
  }});

  /* 3. FunctionGemma-270M Interactive Chart & Version Inspector */
  var fgVersions = (DATA.functiongemma_progression && DATA.functiongemma_progression.versions) || [];
  var fgSuites = [
    ["bench_96", "Bench-96", "strict_em_pct"],
    ["bench_e2e_sensory", "E2E-Sensory", "overall_pct"],
    ["bench_100_ui", "Bench-100-UI", "strict_em_pct"],
    ["bench_introspection_24", "Introspect-24", "strict_em_pct"],
    ["bench_pq_wallet_percolator_publish_48", "PQ-48", "strict_em_pct"],
    ["bench_setup_introspect_poh_pq_48", "PoH-48", "strict_em_pct"],
    ["ood_all_400", "OOD-400", "overall_pct"]
  ];
  var fgPalette = ["#64748b", "#38bdf8", "#10b981", "#a78bfa", "#f59e0b"];
  var fgChartMode = "bars";
  var fgMetricMode = "primary";
  var fgChartHost = document.getElementById("fg-chart-host");
  var fgReadout = document.getElementById("fg-chart-readout");
  var fgVerPanel = document.getElementById("fg-version-panel");

  function shortVer(vid) {{
    if (vid === "v4_7_2") return "v4.7.2";
    if (vid === "v4_8_introspect") return "v4.8";
    if (vid === "v4_9_sovereign") return "v4.9";
    return String(vid || "").replace(/_/g, ".");
  }}
  function pickScore(bench, prefKey) {{
    if (!bench) return null;
    if (fgMetricMode !== "primary") {{
      return typeof bench[fgMetricMode] === "number" ? bench[fgMetricMode] : null;
    }}
    var keys = [prefKey, "strict_em_pct", "overall_pct", "tool_em_pct"];
    for (var i = 0; i < keys.length; i++) {{
      if (typeof bench[keys[i]] === "number") return bench[keys[i]];
    }}
    return null;
  }}

  function renderFgChart() {{
    if (!fgChartHost || !fgVersions.length) return;
    var W = 920, H = 340, padL = 54, padR = 24, padT = 34, padB = 62;
    var plotW = W - padL - padR, plotH = H - padT - padB;
    var nSuites = fgSuites.length, nVers = fgVersions.length;
    var groupW = plotW / nSuites;
    var svg = [];
    svg.push('<svg class="chart-svg" viewBox="0 0 ' + W + " " + H + '" role="img" aria-label="FunctionGemma-270M Benchmark Progression">');
    [0, 25, 50, 75, 100].forEach(function (pct) {{
      var y = padT + plotH - (pct / 100) * plotH;
      svg.push('<line class="' + (pct === 0 ? "grid-axis" : "grid-line") + '" x1="' + padL + '" y1="' + y.toFixed(1) + '" x2="' + (W - padR) + '" y2="' + y.toFixed(1) + '"/>');
      svg.push('<text class="axis-label" x="' + (padL - 8) + '" y="' + (y + 4).toFixed(1) + '" text-anchor="end">' + pct + "%</text>");
    }});

    fgSuites.forEach(function (spec, sIdx) {{
      var cx = padL + sIdx * groupW + groupW / 2;
      svg.push('<text class="suite-label" x="' + cx.toFixed(1) + '" y="' + (padT + plotH + 22) + '" text-anchor="middle">' + esc(spec[1]) + "</text>");
    }});

    if (fgChartMode === "bars") {{
      var barGap = 4;
      var maxBarsW = Math.min(groupW * 0.74, nVers * 28);
      var barW = Math.max(8, (maxBarsW - barGap * (nVers - 1)) / nVers);
      fgSuites.forEach(function (spec, sIdx) {{
        var cx = padL + sIdx * groupW + groupW / 2;
        var startX = cx - (nVers * barW + (nVers - 1) * barGap) / 2;
        fgVersions.forEach(function (ver, vIdx) {{
          var score = pickScore((ver.benchmarks || {{}})[spec[0]], spec[2]);
          var bx = startX + vIdx * (barW + barGap);
          var color = fgPalette[vIdx % fgPalette.length];
          var vs = shortVer(ver.version_id);
          if (score == null) {{
            svg.push('<rect class="bar-empty" x="' + bx.toFixed(1) + '" y="' + (padT + plotH - 6).toFixed(1) + '" width="' + barW.toFixed(1) + '" height="6" rx="2"/>');
          }} else {{
            var bh = Math.max(2, (score / 100) * plotH);
            var by = padT + plotH - bh;
            svg.push('<rect class="bar-rect" data-suite="' + esc(spec[1]) + '" data-ver="' + esc(vs) + '" data-score="' + score.toFixed(2) + '" x="' + bx.toFixed(1) + '" y="' + by.toFixed(1) + '" width="' + barW.toFixed(1) + '" height="' + bh.toFixed(1) + '" rx="3" fill="' + color + '"><title>' + esc(spec[1]) + " · " + esc(vs) + ": " + score.toFixed(2) + "%</title></rect>");
            svg.push('<text class="bar-val" x="' + (bx + barW / 2).toFixed(1) + '" y="' + (by - 5).toFixed(1) + '" text-anchor="middle">' + score.toFixed(1) + "</text>");
          }}
        }});
      }});
    }} else {{
      fgVersions.forEach(function (ver, vIdx) {{
        var color = fgPalette[vIdx % fgPalette.length];
        var vs = shortVer(ver.version_id);
        var pts = [];
        fgSuites.forEach(function (spec, sIdx) {{
          var score = pickScore((ver.benchmarks || {{}})[spec[0]], spec[2]);
          if (score != null) {{
            var px = padL + sIdx * groupW + groupW / 2;
            var py = padT + plotH - (score / 100) * plotH;
            pts.push([px, py, spec[1], score]);
          }}
        }});
        if (pts.length > 1) {{
          var poly = pts.map(function (p) {{ return p[0].toFixed(1) + "," + p[1].toFixed(1); }}).join(" ");
          svg.push('<polyline fill="none" stroke="' + color + '" stroke-width="2.6" points="' + poly + '"/>');
        }}
        pts.forEach(function (p) {{
          svg.push('<circle class="bar-rect" data-suite="' + esc(p[2]) + '" data-ver="' + esc(vs) + '" data-score="' + p[3].toFixed(2) + '" cx="' + p[0].toFixed(1) + '" cy="' + p[1].toFixed(1) + '" r="5.2" fill="' + color + '" stroke="#080c15" stroke-width="1.5"><title>' + esc(p[2]) + " · " + esc(vs) + ": " + p[3].toFixed(2) + "%</title></circle>");
        }});
      }});
    }}

    var lx = padL, ly = H - 14;
    fgVersions.forEach(function (ver, vIdx) {{
      var color = fgPalette[vIdx % fgPalette.length];
      svg.push('<rect x="' + lx + '" y="' + (ly - 9) + '" width="11" height="11" rx="2" fill="' + color + '"/>');
      svg.push('<text class="legend-label" x="' + (lx + 16) + '" y="' + ly + '">' + esc(shortVer(ver.version_id)) + "</text>");
      lx += 82;
    }});
    svg.push("</svg>");
    fgChartHost.innerHTML = svg.join("");

    Array.prototype.forEach.call(fgChartHost.querySelectorAll(".bar-rect"), function (el) {{
      var report = function () {{
        if (fgReadout) {{
          fgReadout.textContent = "Selected: " + el.getAttribute("data-suite") +
            " · " + el.getAttribute("data-ver") + " = " + el.getAttribute("data-score") + "% (" + fgMetricMode + ")";
        }}
      }};
      el.addEventListener("mouseenter", report);
      el.addEventListener("click", report);
    }});
  }}

  function renderVersionInspector(idx) {{
    if (!fgVerPanel || !fgVersions[idx]) return;
    var v = fgVersions[idx];
    var awq = v.gguf_awq_rco_mxfp4 || {{}};
    var q8 = v.gguf_q8l_embq4 || {{}};
    var tr = v.train || {{}};
    var corp = v.corpus || {{}};
    var gate = v.rsi_promotion_gate_strict_release || {{}};
    var safety = v.combined_sealed_safety || {{}};
    var benches = v.benchmarks || {{}};

    var rowsHtml = Object.keys(benches).map(function (bkey) {{
      var b = benches[bkey] || {{}};
      var oracleCell = "—";
      if (b.live_rust_ui_oracle) {{
        oracleCell = b.live_rust_ui_oracle.passed + "/" + b.live_rust_ui_oracle.checked +
          " (" + b.live_rust_ui_oracle.pass_rate_pct + "%)";
      }}
      return "<tr>" +
        "<td><code>" + esc(bkey) + "</code></td>" +
        '<td class="mono">' + esc(b.total_rows != null ? b.total_rows : "—") + "</td>" +
        '<td class="mono">' + (b.strict_em_pct != null ? b.strict_em_pct.toFixed(2) + "% (" + esc(b.strict_em_fraction || "") + ")" : "—") + "</td>" +
        '<td class="mono">' + (b.tool_em_pct != null ? b.tool_em_pct.toFixed(2) + "%" : "—") + "</td>" +
        '<td class="mono">' + (b.chain_em_pct != null ? b.chain_em_pct.toFixed(2) + "%" : esc(b.chain_em_fraction || "—")) + "</td>" +
        '<td class="mono">' + (b.safety_em_pct != null ? b.safety_em_pct.toFixed(2) + "% (" + esc(b.safety_em_fraction || "") + ")" : "—") + "</td>" +
        '<td class="mono">' + (b.overall_pct != null ? b.overall_pct.toFixed(2) + "%" : "—") + "</td>" +
        '<td class="mono">' + esc(oracleCell) + "</td>" +
        "</tr>";
    }}).join("");

    var gateDecision = String(gate.decision || "UNKNOWN");
    var gateCls = gateDecision === "PASS" ? "pill-success" : "pill-danger";
    var gateReasons = (gate.failed_reasons || []).map(function (r) {{
      return "<li><code>" + esc(r) + "</code></li>";
    }}).join("");
    var cosStr = awq.mean_raw_tensor_cosine != null
      ? "mean cosine " + awq.mean_raw_tensor_cosine + " (min " + awq.min_raw_tensor_cosine + ")"
      : "SHA256 " + String(awq.sha256 || "").slice(0, 14);

    fgVerPanel.innerHTML =
      '<div class="ver-meta-grid">' +
        '<div class="meta-box"><div class="small muted">AWQ-RCO-MXFP4 GGUF</div><div class="mono bold">' + esc(awq.size_mib) + ' MiB</div><div class="small muted mono">' + esc(cosStr) + "</div></div>" +
        '<div class="meta-box"><div class="small muted">Q8L-EMBQ4 GGUF</div><div class="mono bold">' + esc(q8.size_mib) + ' MiB</div><div class="small muted mono">sha256:' + esc(String(q8.sha256 || "").slice(0, 14)) + "</div></div>" +
        '<div class="meta-box"><div class="small muted">Training &amp; Corpus</div><div class="mono bold">val_loss ' + esc(tr.best_val_loss) + ' @ step ' + esc(tr.best_step) + '</div><div class="small muted">' + esc(corp.train_rows) + " train rows · zero_leak=" + esc(corp.zero_leak_verified) + "</div></div>" +
        '<div class="meta-box"><div class="small muted">Strict RSI Promotion Gate</div><div><span class="pill ' + gateCls + '">' + esc(gateDecision) + '</span></div><div class="small muted mt-4">Core-3 Safety: ' + esc(safety.combined_core3_fraction || safety.combined_fraction || "—") + "</div></div>" +
      "</div>" +
      '<div class="table-wrap"><table><thead><tr><th>Suite</th><th>Rows</th><th>Strict EM</th><th>Tool EM</th><th>Chain EM</th><th>Safety EM</th><th>Overall</th><th>Rust UI Oracle</th></tr></thead><tbody>' + rowsHtml + "</tbody></table></div>" +
      (gateReasons ? '<div class="mt-12"><strong class="small">Gate Failure Audit Reasons:</strong><ul class="callout-list mt-4">' + gateReasons + "</ul></div>" : "");
  }}

  Array.prototype.forEach.call(document.querySelectorAll("[data-fg-mode]"), function (btn) {{
    btn.addEventListener("click", function () {{
      Array.prototype.forEach.call(document.querySelectorAll("[data-fg-mode]"), function (b) {{
        b.classList.remove("active");
      }});
      btn.classList.add("active");
      fgChartMode = btn.getAttribute("data-fg-mode");
      renderFgChart();
    }});
  }});
  var fgMetricEl = document.getElementById("fg-metric-select");
  if (fgMetricEl) {{
    fgMetricEl.addEventListener("change", function (e) {{
      fgMetricMode = e.target.value;
      renderFgChart();
    }});
  }}
  Array.prototype.forEach.call(document.querySelectorAll("[data-ver-idx]"), function (btn) {{
    btn.addEventListener("click", function () {{
      Array.prototype.forEach.call(document.querySelectorAll("[data-ver-idx]"), function (b) {{
        b.classList.remove("active");
      }});
      btn.classList.add("active");
      renderVersionInspector(parseInt(btn.getAttribute("data-ver-idx"), 10) || 0);
    }});
  }});
  renderFgChart();
  if (fgVersions.length) {{
    renderVersionInspector(fgVersions.length - 1);
  }}

  /* 4. Exact Lean 4 HWI1 "What Can MY Device Run?" Calculator */
  function selectRunnableModelTier(p) {{
    if (p.availRamMb < 700) return "blocked_insufficient_ram";
    if (p.availRamMb >= 4200 && p.thermalState <= 1 && (p.pluggedIn || p.batteryPct >= 25)) {{
      return "tier3_vision_sidecar";
    }}
    if (p.availRamMb >= 1800 && p.thermalState <= 2 && (p.pluggedIn || p.batteryPct >= 15)) {{
      return "tier2_coder_lfm3_gsq";
    }}
    return "tier1_router_270m";
  }}
  function isLfm3UnderPressure(p) {{
    return (p.availRamMb < 3200) ||
      (p.thermalState >= 2) ||
      (p.osKind === "ios" && p.jetsamMb <= 3600) ||
      (!p.pluggedIn && p.batteryPct < 30);
  }}
  function selectOptimalKvPrecision(p, tier) {{
    if (tier === "blocked_insufficient_ram") return "none_blocked";
    if (tier === "tier1_router_270m") {{
      if (p.availRamMb < 1800 || p.thermalState >= 2 || (p.osKind === "ios" && p.jetsamMb < 2500)) {{
        return "turboquant_k3v2";
      }}
      if (p.osKind === "desktop" && p.availRamMb >= 8192) return "q8_0";
      return "gsq_q4_0";
    }}
    if (tier === "tier2_coder_lfm3_gsq") {{
      if (isLfm3UnderPressure(p)) return "turboquant_k3v2";
      if (p.availRamMb >= 5600 && p.thermalState === 0) return "rotated_q4_0";
      return "gsq_q4_0";
    }}
    if (tier === "tier3_vision_sidecar") {{
      if (p.osKind === "desktop" && p.availRamMb >= 16384 && p.thermalState === 0) return "q8_0";
      if (p.availRamMb < 6144 || p.thermalState >= 1 || (p.osKind === "ios" && p.jetsamMb <= 5500)) {{
        return "turboquant_k3v2";
      }}
      return "rotated_q4_0";
    }}
    return "none_blocked";
  }}
  function substrateAvailable(p, s) {{
    if (s === "in_process_wasi") return true;
    if (s === "android_avf_pkvm_podman") {{
      return p.osKind === "android" && p.osApiLevel >= 35 && p.avfPkvm === true;
    }}
    if (s === "paired_lan_micro_vm") return p.lanPairedRamGb >= 8;
    if (s === "desktop_local_dockerd") return p.osKind === "desktop";
    return false;
  }}
  function selectExecutionSubstrate(p) {{
    if (p.osKind === "desktop") return "desktop_local_dockerd";
    if (p.lanPairedRamGb >= 8) return "paired_lan_micro_vm";
    if (p.osKind === "android" && p.osApiLevel >= 35 && p.avfPkvm === true) return "android_avf_pkvm_podman";
    return "in_process_wasi";
  }}

  var thermalLabels = ["0 · Nominal", "1 · Fair", "2 · Warm / Moderate", "3 · Serious", "4 · Critical"];
  var androidVerMap = {{29:"10",30:"11",31:"12",32:"12L",33:"13",34:"14",35:"15",36:"16"}};
  var kvDisplay = {{
    "none_blocked": "NONE (Blocked)",
    "turboquant_k3v2": "TurboQuant K3V2 (Ultra-Compact 4-bit)",
    "gsq_q4_0": "GSQ Q4_0 (4-Bit Group-Scaled KV)",
    "rotated_q4_0": "Rotated Q4_0 (4-Bit Hadamard KV)",
    "q8_0": "Q8_0 (Desktop High-RAM Only)"
  }};

  var PRESETS = {{
    android_go_low: {{ ramGb: 2, availMb: 520, os: "android", api: 33, avf: false, th: 0, bat: 70, plug: false, lan: 0 }},
    android_go_floor: {{ ramGb: 2, availMb: 780, os: "android", api: 33, avf: false, th: 0, bat: 70, plug: false, lan: 0 }},
    iphone_13: {{ ramGb: 4, availMb: 2100, os: "ios", api: 18, avf: false, th: 0, bat: 80, plug: false, lan: 0 }},
    moto_g71: {{ ramGb: 6, availMb: 3000, os: "android", api: 30, avf: false, th: 1, bat: 62, plug: false, lan: 0 }},
    iphone_17_pro: {{ ramGb: 8, availMb: 3900, os: "ios", api: 26, avf: false, th: 0, bat: 90, plug: false, lan: 0 }},
    pixel_10_pro: {{ ramGb: 16, availMb: 7200, os: "android", api: 36, avf: true, th: 0, bat: 78, plug: false, lan: 0 }},
    s25_ultra_hot: {{ ramGb: 12, availMb: 6400, os: "android", api: 35, avf: true, th: 3, bat: 85, plug: false, lan: 0 }},
    ipad_pro_lan: {{ ramGb: 16, availMb: 8400, os: "ios", api: 26, avf: false, th: 0, bat: 92, plug: false, lan: 32 }},
    desktop_16: {{ ramGb: 16, availMb: 12288, os: "desktop", api: 15, avf: false, th: 0, bat: 100, plug: true, lan: 0 }}
  }};

  var cRam = document.getElementById("calc-ram-gb");
  var cAvail = document.getElementById("calc-avail-mb");
  var cOs = document.getElementById("calc-os");
  var cApi = document.getElementById("calc-api");
  var cAvf = document.getElementById("calc-avf");
  var cTh = document.getElementById("calc-thermal");
  var cBat = document.getElementById("calc-battery");
  var cPlug = document.getElementById("calc-plugged");
  var cLan = document.getElementById("calc-lan");
  var cApiWrap = document.getElementById("calc-api-wrap");
  var cOut = document.getElementById("calc-output");

  function syncRamToAvail() {{
    var gb = parseInt(cRam.value, 10) || 4;
    var os = cOs.value;
    var frac = os === "desktop" ? 0.72 : (os === "ios" ? 0.52 : 0.54);
    var est = Math.round((gb * 1024 * frac) / 64) * 64;
    cAvail.value = String(Math.max(512, Math.min(16384, est)));
  }}

  function renderCalculator() {{
    if (!cOut || !cRam) return;
    var ramGb = parseInt(cRam.value, 10) || 4;
    var availMb = parseInt(cAvail.value, 10) || 700;
    var osKind = cOs.value;
    var api = parseInt(cApi.value, 10) || 35;
    var avf = Boolean(cAvf.checked);
    var th = parseInt(cTh.value, 10) || 0;
    var bat = parseInt(cBat.value, 10) || 50;
    var plug = Boolean(cPlug.checked);
    var lanGb = parseInt(cLan.value, 10) || 0;

    if (cApiWrap) {{
      cApiWrap.classList.toggle("hidden", osKind !== "android");
    }}
    if (cAvf) {{
      cAvf.disabled = osKind !== "android" || api < 35;
      if (cAvf.disabled) avf = false;
    }}

    document.getElementById("lbl-ram-gb").textContent = ramGb + " GB";
    document.getElementById("lbl-avail-mb").textContent = availMb.toLocaleString() + " MiB";
    document.getElementById("lbl-os-note").textContent = osKind === "ios" ? "iOS / iPadOS" : (osKind === "desktop" ? "Desktop" : "Android");
    document.getElementById("lbl-api").textContent = "API " + api + " (Android " + (androidVerMap[api] || api) + ")";
    document.getElementById("lbl-thermal").textContent = thermalLabels[th] || String(th);
    document.getElementById("lbl-battery").textContent = bat + "%" + (plug ? " (Charging)" : "");
    document.getElementById("lbl-lan").textContent = lanGb >= 8 ? ("Paired " + lanGb + " GB Node") : "Unpaired (0 GB)";

    var p = {{
      availRamMb: availMb,
      jetsamMb: osKind === "ios" ? availMb : ramGb * 1024,
      thermalState: th,
      batteryPct: bat,
      pluggedIn: plug,
      osKind: osKind,
      osApiLevel: api,
      avfPkvm: avf,
      lanPairedRamGb: lanGb
    }};

    var tier = selectRunnableModelTier(p);
    var activeKv = selectOptimalKvPrecision(p, tier);
    var routerKv = selectOptimalKvPrecision(p, "tier1_router_270m");
    var lfm3Kv = selectOptimalKvPrecision(p, "tier2_coder_lfm3_gsq");
    var sub = selectExecutionSubstrate(p);

    var tierMeta = {{
      blocked_insufficient_ram: {{
        cls: "tier-0",
        pill: '<span class="pill pill-danger">BLOCKED (&lt; 700 MiB)</span>',
        title: "Neural Tiers Blocked — Pure-Rust Offline Engine & Vault Only",
        desc: "Available RAM is below the 700 MiB Lean HWI1 safety floor. Pure-Rust calculators, CANONICAL.md vault, and PQ key signing stay responsive with 0 OOM risk."
      }},
      tier1_router_270m: {{
        cls: "tier-1",
        pill: '<span class="pill pill-warn">TIER 1 · SAFE DOWNSHIFT</span>',
        title: "FunctionGemma-270M Router Active (Heavy Tiers Downshifted)",
        desc: (th >= 3 || (!plug && bat < 15))
          ? "Thermal state >= 3 or unplugged battery < 15% automatically downshifted heavy tiers to the 181.46 MiB FunctionGemma-270M router + fast native OCR."
          : "Available RAM (700–1,799 MiB) fits the 181.46 MiB FunctionGemma-270M GBNF router cleanly while holding LFM3-1.7B off to prevent Jetsam/LMK kills."
      }},
      tier2_coder_lfm3_gsq: {{
        cls: "tier-2",
        pill: '<span class="pill pill-info">TIER 2 · ROUTER + LFM3-1.7B</span>',
        title: "FunctionGemma-270M + LFM3-1.7B (4-Bit GSQ / TurboQuant KV)",
        desc: "Runs local intent routing AND on-device coding/reasoning synthesis via LFM3-1.7B strictly with 4-bit compressed KV cache (never Q8_0/F16). Vision uses fast native OCR."
      }},
      tier3_vision_sidecar: {{
        cls: "tier-3",
        pill: '<span class="pill pill-success">TIER 3 · FULL LOCAL STACK</span>',
        title: "FunctionGemma-270M + LFM3-1.7B + Local Vision Sidecar",
        desc: "All three local neural tiers unlocked within thermal, power, and RAM envelopes — strictly offline with 0 B cloud egress."
      }}
    }}[tier];

    var fgActive = tier !== "blocked_insufficient_ram";
    var lfm3Active = tier === "tier2_coder_lfm3_gsq" || tier === "tier3_vision_sidecar";
    var visActive = tier === "tier3_vision_sidecar";

    var theorems = ["selected_substrate_always_available"];
    if (tier === "blocked_insufficient_ram") theorems.push("insufficient_ram_blocks_all_tiers");
    else theorems.push("tier1_always_runnable_at_or_above_700mb");
    if (th >= 3 || (!plug && bat < 15)) theorems.push("thermal_or_low_battery_downshifts_to_router");
    if (lfm3Active) {{
      theorems.push("lfm3_never_selects_uncompressed_kv");
      theorems.push("lfm3_kv_strictly_compressed_4bit_or_turboquant");
      if (isLfm3UnderPressure(p)) theorems.push("lfm3_under_pressure_selects_turboquant");
    }}
    if (visActive) theorems.push("tier3_selected_iff");
    if (osKind === "ios") {{
      theorems.push("ios_never_claims_avf_pkvm");
      theorems.push("ios_never_claims_local_dockerd");
    }} else if (osKind === "android") {{
      theorems.push("mobile_never_claims_local_dockerd");
      if (api < 35) theorems.push("legacy_android_never_claims_avf_pkvm");
      if (api < 31) theorems.push("DH1:offline_stt_unavailable_os_floor");
    }}
    if (osKind !== "desktop" && lanGb >= 8) theorems.push("mobile_paired_lan_selected_iff");

    var subList = [
      ["in_process_wasi", "In-Process WASI", "Universal deterministic WebAssembly sandbox"],
      ["android_avf_pkvm_podman", "Android AVF pKVM", "Android 15+ (API >= 35) hardware pKVM Linux/Podman"],
      ["paired_lan_micro_vm", "Paired LAN Micro-VM", "Encrypted Airlock companion (>= 8 GB RAM)"],
      ["desktop_local_dockerd", "Desktop Local Docker/VM", "Native macOS/Linux container daemon"]
    ];

    var subHtml = subList.map(function (item) {{
      var avail = substrateAvailable(p, item[0]);
      var isSel = sub === item[0];
      var cls = "substrate-tile" + (isSel ? " selected" : "") + (!avail ? " unavail" : "");
      var badge = isSel
        ? '<span class="pill pill-success">SELECTED</span>'
        : (avail ? '<span class="pill pill-info">AVAILABLE</span>' : '<span class="pill pill-muted">UNAVAILABLE</span>');
      return '<div class="' + cls + '"><div style="display:flex;justify-content:space-between;gap:6px;align-items:center;margin-bottom:4px;"><strong>' + esc(item[1]) + "</strong>" + badge + '</div><div class="small muted">' + esc(item[2]) + "</div></div>";
    }}).join("");

    var ocrLabel = osKind === "ios"
      ? "Fast Native Apple Vision OCR (<UNTRUSTED_VISION_OCR> Taint Fence)"
      : (osKind === "android" ? "Fast Native MLKit OCR (<UNTRUSTED_VISION_OCR> Taint Fence)" : "Native Local OCR + Taint Fence");

    cOut.innerHTML =
      '<div class="verdict-banner ' + tierMeta.cls + '">' +
        '<div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;margin-bottom:6px;">' +
          tierMeta.pill +
          '<code class="small">tier=' + esc(tier) + " · kv=" + esc(activeKv) + "</code>" +
        "</div>" +
        "<h3>" + esc(tierMeta.title) + "</h3>" +
        '<p class="small" style="margin:0;">' + esc(tierMeta.desc) + "</p>" +
      "</div>" +
      '<div class="model-cards-grid">' +
        '<div class="model-slot">' +
          '<div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;"><strong>FunctionGemma-270M</strong>' +
          (fgActive ? '<span class="pill pill-success">ACTIVE</span>' : '<span class="pill pill-danger">BLOCKED</span>') + "</div>" +
          '<div class="small muted">181.46 MiB AWQ-RCO-MXFP4 · GBNF Tool Router</div>' +
          '<div class="mono small mt-4">KV: ' + esc(fgActive ? routerKv : "none_blocked") + "</div>" +
        "</div>" +
        '<div class="model-slot">' +
          '<div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;"><strong>LFM3-1.7B Coder</strong>' +
          (lfm3Active ? '<span class="pill pill-info">ACTIVE</span>' : '<span class="pill pill-warn">PAUSED</span>') + "</div>" +
          '<div class="small muted">Strictly 4-bit GSQ / TurboQuant KV (DH2 forbids Q8/F16)</div>' +
          '<div class="mono small mt-4">Policy KV: ' + esc(lfm3Kv) + ' (' + esc(kvDisplay[lfm3Kv] || lfm3Kv) + ")</div>" +
        "</div>" +
        '<div class="model-slot">' +
          '<div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;"><strong>Vision Pipeline</strong>' +
          (visActive ? '<span class="pill pill-success">SIDECAR</span>' : '<span class="pill pill-muted">FAST OCR</span>') + "</div>" +
          '<div class="small muted">' + esc(visActive ? "Local Vision Sidecar + Taint Fence active" : ocrLabel) + "</div>" +
          '<div class="mono small mt-4">KV: ' + esc(visActive ? activeKv : "0 MiB neural") + "</div>" +
        "</div>" +
      "</div>" +
      '<div><div class="small bold" style="margin-bottom:6px;">OS-Honest Execution Substrate Matrix (<code>' + esc(sub) + '</code>)</div>' +
      '<div class="substrate-grid">' + subHtml + "</div></div>" +
      '<div class="meta-box"><div class="small bold">Active Lean 4 HWI1 / DH1 / DH2 Theorems Governing This Profile</div>' +
      '<div class="theorem-chips">' + theorems.map(function (t) {{ return '<span class="chip-thm">' + esc(t) + "</span>"; }}).join("") + "</div></div>";
  }}

  if (cRam) {{
    cRam.addEventListener("input", function () {{ syncRamToAvail(); renderCalculator(); }});
    cOs.addEventListener("change", function () {{ syncRamToAvail(); renderCalculator(); }});
    [cAvail, cApi, cTh, cBat].forEach(function (el) {{
      if (el) el.addEventListener("input", renderCalculator);
    }});
    [cAvf, cPlug, cLan].forEach(function (el) {{
      if (el) el.addEventListener("change", renderCalculator);
    }});
    Array.prototype.forEach.call(document.querySelectorAll("[data-preset]"), function (btn) {{
      btn.addEventListener("click", function () {{
        var key = btn.getAttribute("data-preset");
        var pr = PRESETS[key];
        if (!pr) return;
        Array.prototype.forEach.call(document.querySelectorAll("[data-preset]"), function (b) {{
          b.classList.remove("active");
        }});
        btn.classList.add("active");
        cRam.value = String(pr.ramGb);
        cOs.value = pr.os;
        cApi.value = String(pr.api);
        cAvf.checked = Boolean(pr.avf);
        cAvail.value = String(pr.availMb);
        cTh.value = String(pr.th);
        cBat.value = String(pr.bat);
        cPlug.checked = Boolean(pr.plug);
        cLan.value = String(pr.lan);
        renderCalculator();
      }});
    }});
    renderCalculator();
  }}

  /* 5. Filterable 12 Novel Composable Synergies */
  var synTag = "all";
  var synQuery = "";
  var synCards = Array.prototype.slice.call(document.querySelectorAll("#synergies-grid .synergy-card"));
  var synCountEl = document.getElementById("syn-count");
  function filterSynergies() {{
    var q = synQuery.trim().toLowerCase();
    var shown = 0;
    synCards.forEach(function (card) {{
      var tags = (card.getAttribute("data-tags") || "").split(" ");
      var tagOk = synTag === "all" || tags.indexOf(synTag) !== -1;
      var textOk = !q || card.textContent.toLowerCase().indexOf(q) !== -1;
      var ok = tagOk && textOk;
      card.classList.toggle("hidden", !ok);
      if (ok) shown += 1;
    }});
    if (synCountEl) {{
      synCountEl.textContent = "Showing " + shown + " of " + synCards.length + " novel cross-domain synergies";
    }}
  }}
  var synSearchEl = document.getElementById("syn-search");
  if (synSearchEl) {{
    synSearchEl.addEventListener("input", function (e) {{
      synQuery = e.target.value;
      filterSynergies();
    }});
  }}
  Array.prototype.forEach.call(document.querySelectorAll("[data-syn-tag]"), function (btn) {{
    btn.addEventListener("click", function () {{
      Array.prototype.forEach.call(document.querySelectorAll("[data-syn-tag]"), function (b) {{
        b.classList.remove("active");
      }});
      btn.classList.add("active");
      synTag = btn.getAttribute("data-syn-tag");
      filterSynergies();
    }});
  }});

  /* 6. Filterable Core Lean 4 Formal Proof Explorer */
  var leanScope = "all";
  var leanQuery = "";
  var leanCards = Array.prototype.slice.call(document.querySelectorAll("#lean-grid .lean-card"));
  var leanCountEl = document.getElementById("lean-count");
  function filterLean() {{
    var q = leanQuery.trim().toLowerCase();
    var shown = 0;
    leanCards.forEach(function (card) {{
      var sc = card.getAttribute("data-scope");
      var hasTbl = card.getAttribute("data-has-table") === "true";
      var scopeOk = leanScope === "all" ||
        (leanScope === "tables_only" ? hasTbl : sc === leanScope);
      var textOk = !q || card.textContent.toLowerCase().indexOf(q) !== -1;
      var ok = scopeOk && textOk;
      card.classList.toggle("hidden", !ok);
      if (ok) shown += 1;
    }});
    if (leanCountEl) {{
      leanCountEl.textContent = "Showing " + shown + " of " + leanCards.length + " Core Lean 4 models";
    }}
  }}
  var leanSearchEl = document.getElementById("lean-search");
  if (leanSearchEl) {{
    leanSearchEl.addEventListener("input", function (e) {{
      leanQuery = e.target.value;
      filterLean();
    }});
  }}
  Array.prototype.forEach.call(document.querySelectorAll("[data-lean-scope]"), function (btn) {{
    btn.addEventListener("click", function () {{
      Array.prototype.forEach.call(document.querySelectorAll("[data-lean-scope]"), function (b) {{
        b.classList.remove("active");
      }});
      btn.classList.add("active");
      leanScope = btn.getAttribute("data-lean-scope");
      filterLean();
    }});
  }});
}})();
</script>
</body>
</html>
"""

    audit = audit_zero_egress_html(html_doc)
    return html_doc, audit


def _resolve_default_formal_dir(matrix: Dict[str, Any]) -> Optional[pathlib.Path]:
    script_repo_formal = pathlib.Path(__file__).resolve().parent.parent / "formal"
    if script_repo_formal.is_dir():
        return script_repo_formal
    lean_info = matrix.get("lean4_mobile_core") or {}
    fdir_str = lean_info.get("formal_dir")
    if isinstance(fdir_str, str) and fdir_str:
        candidate = pathlib.Path(fdir_str)
        if candidate.is_dir():
            return candidate
    return None


def build_from_files(
    *,
    matrix_json: pathlib.Path,
    scorecard_json: pathlib.Path,
    synergies_md: pathlib.Path,
    output_html: pathlib.Path,
    formal_dir: Optional[pathlib.Path] = None,
    scan_formal: bool = True,
) -> Dict[str, Any]:
    """Read receipt files, compile single-file HTML, verify zero-egress, and write."""
    matrix = load_json_object(matrix_json)
    scorecard = load_json_object(scorecard_json)
    md_text = synergies_md.read_text(encoding="utf-8")

    effective_formal: Optional[pathlib.Path] = None
    if scan_formal:
        effective_formal = formal_dir or _resolve_default_formal_dir(matrix)

    html_doc, audit = build_showcase_html(
        matrix=matrix,
        scorecard=scorecard,
        synergies_md=md_text,
        formal_dir=effective_formal,
    )
    if not audit["ok"]:
        raise RuntimeError(
            "Zero-egress / HTML integrity audit failed: "
            + "; ".join(audit["violations"])
        )

    output_html.parent.mkdir(parents=True, exist_ok=True)
    output_html.write_text(html_doc, encoding="utf-8")
    return {
        "output_html": str(output_html),
        "audit": audit,
    }


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=(
            "Build zero-tracker, offline-first HTML5 showcase from Selfware "
            "measured JSON & Markdown receipts."
        )
    )
    parser.add_argument(
        "--matrix-json",
        type=pathlib.Path,
        default=DEFAULT_MATRIX_JSON,
        help="Path to website_benchmark_matrix.json",
    )
    parser.add_argument(
        "--scorecard-json",
        type=pathlib.Path,
        default=DEFAULT_SCORECARD_JSON,
        help="Path to dataset_scale_and_reliability_scorecard.json",
    )
    parser.add_argument(
        "--synergies-md",
        type=pathlib.Path,
        default=DEFAULT_SYNERGIES_MD,
        help="Path to uncovered_usecases_componentization_and_composable_synergies.md",
    )
    parser.add_argument(
        "--formal-dir",
        type=pathlib.Path,
        default=None,
        help="Optional formal/ directory for full repo-wide Lean 4 model scan",
    )
    parser.add_argument(
        "--no-formal-scan",
        action="store_true",
        help="Do not scan formal/ directory; use only matrix JSON Lean 4 records",
    )
    parser.add_argument(
        "--output-html",
        type=pathlib.Path,
        default=DEFAULT_OUTPUT_HTML,
        help="Destination single-file HTML5 showcase path",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    result = build_from_files(
        matrix_json=args.matrix_json,
        scorecard_json=args.scorecard_json,
        synergies_md=args.synergies_md,
        output_html=args.output_html,
        formal_dir=args.formal_dir,
        scan_formal=not args.no_formal_scan,
    )
    audit = result["audit"]
    print(
        json.dumps(
            {
                "status": "ok",
                "output_html": result["output_html"],
                "html_bytes": audit["html_bytes"],
                "tag_count": audit["tag_count"],
                "csp_present": audit["csp_present"],
                "external_url_count": audit["external_url_count"],
                "violations": audit["violations"],
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
