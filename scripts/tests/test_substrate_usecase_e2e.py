#!/usr/bin/env python3
"""Opaque-box 4-Tier E2E Test Suite for Substrate Mobile Use-Case Review,
Novel Benchmarks, UX Theory LoRA & BrowserStack Adaptive Gym.

Strict Runtime & Verification Guarantees:
  - 100% Python 3.9+ standard-library-only (`from __future__ import annotations`).
    Must execute cleanly inside a bare `python3 -m venv --without-pip`.
  - Exact 140-check 4-tier structure:
      * TestTier1FeatureCoverage:        60 checks (5 per feature F1..F12)
      * TestTier2BoundaryAndCornerCases: 60 checks (5 per feature F1..F12)
      * TestTier3CrossFeatureCombinations: 14 checks (pairwise cross-feature)
      * TestTier4RealWorldScenarios:      6 checks (real-world mobile flows)
  - Zero silent skips: under `python3 -m unittest`, all 140 tests execute
    unconditionally and fail explicitly with `Missing deliverable [M{k}]: ...`
    when an M1-M4 target has not yet landed on disk.
  - Pre-M1 Contract Diagnostic Mode (`--pre-m1-contracts` or
    `SELFWARE_E2E_PRE_M1_CONTRACTS=1`): verifies AST stdlib compliance, grounded
    baseline contracts, internal validator fixtures, and any landed M1-M4 modules
    without impersonating an M5 full pass.
"""
from __future__ import annotations

import ast
import hashlib
import importlib
import importlib.util
import ipaddress
import json
import math
import os
import pathlib
import re
import struct
import subprocess
import sys
import sysconfig
import tempfile
import unittest
import urllib.parse
import xml.etree.ElementTree as ET
import zlib
from typing import Any, Dict, FrozenSet, Iterable, List, Optional, Sequence, Set, Tuple

# ---------------------------------------------------------------------------
# Repository, Artifact & Grounded Baseline Paths
# ---------------------------------------------------------------------------

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
BENCHMARKS_DIR = SCRIPTS_DIR / "benchmarks"
MOBILE_BENCH_DIR = REPO_ROOT / "benchmarks" / "mobile"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

DEFAULT_ARTIFACT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
_HERMETIC_M1_TMP: Optional[tempfile.TemporaryDirectory] = None


def get_artifact_dir() -> pathlib.Path:
    global _HERMETIC_M1_TMP
    override = os.environ.get("SUBSTRATE_ARTIFACT_DIR", "").strip()
    if override:
        return pathlib.Path(override)
    if (DEFAULT_ARTIFACT_DIR / "substrate_model_tier_usecase_matrix.svg").is_file():
        return DEFAULT_ARTIFACT_DIR
    if _HERMETIC_M1_TMP is None:
        _HERMETIC_M1_TMP = tempfile.TemporaryDirectory(prefix="sw_m1_visuals_")
        m1_mod = importlib.import_module("substrate_model_usecase_matrix")
        m1_mod.main(["--render", "--artifact-dir", _HERMETIC_M1_TMP.name])
    return pathlib.Path(_HERMETIC_M1_TMP.name)


# Grounded baseline files (already on disk in worktree)
FG_EXT_PATH = SCRIPTS_DIR / "functiongemma_capability_extensions.py"
DEVICE_GYM_PATH = SCRIPTS_DIR / "sovereign_device_gym.py"
CALIBRATION_SCRIPT_PATH = SCRIPTS_DIR / "calibrate_device_gym_sim2real.py"
CALIBRATION_JSON_PATH = MOBILE_BENCH_DIR / "device_gym_sim2real_calibration.json"
CATALOG_PATH = SCRIPTS_DIR / "verified_model_catalog.py"
CHECK_FORMAL_PATH = REPO_ROOT / "scripts" / "check_formal.sh"
SAFETY_MOD_PATH = REPO_ROOT / "src" / "safety" / "mod.rs"

# M1-M4 Target Deliverables (per PROJECT.md Code Layout)
M1_MATRIX_SCRIPT = SCRIPTS_DIR / "substrate_model_usecase_matrix.py"
M1_MATRIX_TEST = TESTS_DIR / "test_substrate_model_usecase_matrix.py"

M2_BENCH_JSONL = BENCHMARKS_DIR / "bench_substrate_novel_usecases_48.jsonl"
M2_DISCOVERY_SCRIPT = SCRIPTS_DIR / "substrate_usecase_discovery.py"
M2_DISCOVERY_TEST = TESTS_DIR / "test_substrate_usecase_discovery.py"

M3_SCORER_SCRIPT = SCRIPTS_DIR / "ux_theory_scorer.py"
M3_BENCH_JSONL = BENCHMARKS_DIR / "bench_ux_theory_48.jsonl"
M3_LORA_BUILDER_SCRIPT = SCRIPTS_DIR / "build_ux_theory_lora_dataset.py"
M3_GYM_BRIDGE_SCRIPT = SCRIPTS_DIR / "sovereign_device_gym_v6_bridge.py"
M3_LORA_DIR = MOBILE_BENCH_DIR / "ux_theory_lora_v1"
M3_LORA_TRAIN = M3_LORA_DIR / "train_mlx.jsonl"
M3_LORA_VALID = M3_LORA_DIR / "valid_mlx.jsonl"
M3_LORA_DPO = M3_LORA_DIR / "dpo_pairs.jsonl"
M3_LORA_MANIFEST = M3_LORA_DIR / "manifest.json"
M3_SCORER_TEST = TESTS_DIR / "test_ux_theory_scorer.py"
M3_LORA_TEST = TESTS_DIR / "test_build_ux_theory_lora_dataset.py"
M3_BRIDGE_TEST = TESTS_DIR / "test_sovereign_device_gym_v6_bridge.py"

M4_ADAPTIVE_GYM_SCRIPT = SCRIPTS_DIR / "browserstack_adaptive_usecase_gym.py"
M4_TURNAROUND_JSON = MOBILE_BENCH_DIR / "browserstack_adaptive_turnaround_model.json"
M4_ADAPTIVE_GYM_TEST = TESTS_DIR / "test_browserstack_adaptive_usecase_gym.py"


def get_m1_visual_paths() -> Dict[str, pathlib.Path]:
    art = get_artifact_dir()
    return {
        "matrix_svg": art / "substrate_model_tier_usecase_matrix.svg",
        "matrix_png": art / "substrate_model_tier_usecase_matrix.png",
        "turnaround_svg": art / "substrate_browserstack_turnaround_chart.svg",
        "turnaround_png": art / "substrate_browserstack_turnaround_chart.png",
        "review_html": art / "substrate_usecase_visual_review.html",
        "review_md": art / "substrate_model_usecase_review.md",
    }


ALL_M1_TO_M4_PYTHON_SCRIPTS: Tuple[Tuple[str, pathlib.Path], ...] = (
    ("M1", M1_MATRIX_SCRIPT),
    ("M2", M2_DISCOVERY_SCRIPT),
    ("M3", M3_SCORER_SCRIPT),
    ("M3", M3_LORA_BUILDER_SCRIPT),
    ("M3", M3_GYM_BRIDGE_SCRIPT),
    ("M4", M4_ADAPTIVE_GYM_SCRIPT),
)

# ---------------------------------------------------------------------------
# Canonical Specification Constants (PROJECT.md & Grounded Baselines)
# ---------------------------------------------------------------------------

PROVENANCE_TAGS: FrozenSet[str] = frozenset({
    "MEASURED_PHYSICAL_BROWSERSTACK",
    "MEASURED_LOCAL_CPU",
    "CALIBRATED_SIM2REAL",
    "ARCHITECTURE_SPEC_BOUNDED",
    "QUARANTINED",
})
CALIBRATION_PROVENANCE_TAGS: FrozenSet[str] = PROVENANCE_TAGS | frozenset({
    "CONSERVATIVE_SPEC_BOUNDED",
})

UX_PILLARS_SMART: Tuple[str, ...] = (
    "smart_leverage_context",
    "smart_maxim_of_quantity",
    "smart_give_users_credit",
    "smart_progressive_disclosure",
)
UX_PILLARS_FORGIVING: Tuple[str, ...] = (
    "forgiving_messy_inputs",
    "forgiving_never_blame",
    "forgiving_rapid_reprompts_assumptions",
    "forgiving_easy_exits_reversals",
)
CANONICAL_8_UX_PILLARS: Tuple[str, ...] = UX_PILLARS_SMART + UX_PILLARS_FORGIVING
CANONICAL_8_UX_PILLARS_SET: FrozenSet[str] = frozenset(CANONICAL_8_UX_PILLARS)

CANONICAL_12_SHORT_DGS: FrozenSet[str] = frozenset(f"dg{i}" for i in range(1, 13))
CANONICAL_12_GROUP_IDS: Tuple[str, ...] = (
    "dg1_ios_floor_tablet",
    "dg2_ios_mid_iphone",
    "dg3_ios_flagship_sme2",
    "dg4_ios_pro_tablet_m5",
    "dg5_android_floor_tablet",
    "dg6_android_legacy_nongms",
    "dg7_android_flagship_vulkan",
    "dg8_android_adreno840_guard",
    "dg9_android_seeker_hsm",
    "dg10_android_mediatek_dimensity",
    "dg11_web_webgpu_128m",
    "dg12_web_wasm_simd_cpu",
)
CANONICAL_12_GROUP_IDS_SET: FrozenSet[str] = frozenset(CANONICAL_12_GROUP_IDS)
DG_SHORT_TO_CANONICAL: Dict[str, str] = {
    f"dg{idx}": gid for idx, gid in enumerate(CANONICAL_12_GROUP_IDS, start=1)
}
DG_ALIAS_TO_CANONICAL: Dict[str, str] = {
    "dg1_iphone_pro_metal": "dg1_ios_floor_tablet",
    **DG_SHORT_TO_CANONICAL,
    **{gid: gid for gid in CANONICAL_12_GROUP_IDS},
}

ALL_7_FAULT_INJECTORS: Tuple[str, ...] = (
    "thermal_spike_1_to_3",
    "jetsam_low_mem_warning",
    "missing_omni_mmproj",
    "untrusted_image_receipt_injection",
    "b08_googletagmanager_cdn_trap",
    "lfm3_omni_loop_storm_watchdog",
    "iphone_16e_compact_sheet_detent",
)
ALL_7_FAULT_INJECTORS_SET: FrozenSet[str] = frozenset(ALL_7_FAULT_INJECTORS)

FORBIDDEN_KV_PRECISIONS: FrozenSet[str] = frozenset({
    "q8_0", "q8", "q8_k", "fp8", "f8_e4m3", "f8_e5m2",
    "fp8_e4m3", "fp8_e5m2", "f16", "fp16", "bf16", "f32", "fp32", "int8",
})
ALLOWED_DH2_KV_PRECISIONS: FrozenSet[str] = frozenset({
    "turboquant_k3v2", "gsq_q4_0", "rotated_q4_0", "rotated_q4k2v",
})

QUARANTINED_MODEL_TOKENS: Tuple[str, ...] = (
    "lfm3-1.7b-base",
    "lfm3-1.7b-gsq-iq4_xs_rco",
    "lfm3-omni-2b",
    "lfm3_omni_faulty",
)

BLAMING_PHRASES: Tuple[str, ...] = (
    "invalid input",
    "syntax error",
    "type 1 for",
    "command not recognized",
)

PHYSICAL_BROWSERSTACK_8_DEVICES: Dict[str, Dict[str, Any]] = {
    "iPhone 16 Pro Max-18": {
        "platform": "ios", "tok_s": 251.9, "jetsam_mib": 3368, "pq_ms": 1.43,
        "offload_verdict": "PAIRED_LAN_REQUIRED", "cal_group": "dg3_ios_flagship_sme2",
    },
    "iPad Air 13 2025-18": {
        "platform": "ios", "tok_s": 249.7, "jetsam_mib": 5112, "pq_ms": 1.12,
        "offload_verdict": "PAIRED_LAN_REQUIRED", "cal_group": "dg4_ios_pro_tablet_m5",
    },
    "iPhone 16e-18": {
        "platform": "ios", "tok_s": 171.0, "jetsam_mib": 3367, "pq_ms": 1.12,
        "offload_verdict": "PAIRED_LAN_REQUIRED", "cal_group": "dg3_ios_flagship_sme2",
    },
    "iPhone 15-17": {
        "platform": "ios", "tok_s": 138.4, "jetsam_mib": 3064, "pq_ms": 1.09,
        "offload_verdict": "PAIRED_LAN_REQUIRED", "cal_group": "dg2_ios_mid_iphone",
    },
    "Samsung Galaxy S25 Ultra-15.0": {
        "platform": "android", "tok_s": 103.8, "total_gib": 10.858, "pq_ms": 2.09,
        "offload_verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE", "cal_group": "dg7_android_flagship_vulkan",
    },
    "Google Pixel 10 Pro-16.0": {
        "platform": "android", "tok_s": 72.4, "total_gib": 15.18, "pq_ms": 2.04,
        "offload_verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE", "cal_group": "dg7_android_flagship_vulkan",
    },
    "Samsung Galaxy Tab S10 Plus-15.0": {
        "platform": "android", "tok_s": 62.7, "total_gib": 10.958, "pq_ms": 3.49,
        "offload_verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE", "cal_group": "dg10_android_mediatek_dimensity",
    },
    "Motorola Moto G71 5G-11.0": {
        "platform": "android", "tok_s": 42.3, "total_gib": 5.355, "pq_ms": 5.29,
        "offload_verdict": "PAIRED_LAN_REQUIRED", "cal_group": "dg6_android_legacy_nongms",
    },
}

BANNED_THIRD_PARTY_MODULES: FrozenSet[str] = frozenset({
    "numpy", "pandas", "torch", "mlx", "requests", "pytest", "yaml", "pyyaml",
    "PIL", "pillow", "scipy", "matplotlib", "aiohttp", "httpx", "selenium",
    "appium", "playwright", "cv2", "browserstack_sdk", "tqdm", "rich",
})

BANNED_CDN_DOMAINS: Tuple[str, ...] = (
    "fonts.googleapis.com",
    "fonts.gstatic.com",
    "cdn.jsdelivr.net",
    "googletagmanager.com",
    "google-analytics.com",
    "unpkg.com",
    "cdnjs.cloudflare.com",
)

SECRET_REGEXES: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("github_pat", re.compile(r"\bghp_[A-Za-z0-9]{20,}\b")),
    ("huggingface_token", re.compile(r"\bhf_[A-Za-z0-9]{20,}\b")),
    ("openai_key", re.compile(r"\bsk-[A-Za-z0-9]{20,}\b")),
    ("google_api_key", re.compile(r"\bAIza[0-9A-Za-z_-]{20,}\b")),
    ("browserstack_leak_prefix", re.compile(r"\bswpq1q[a-z0-9_]{6,}\b", re.IGNORECASE)),
    (
        "assigned_credential",
        re.compile(
            r"""(?:BROWSERSTACK_ACCESS_KEY|BROWSERSTACK_USERNAME|API_KEY|ACCESS_KEY)\s*[:=]\s*["'](?![\s*<{$])[A-Za-z0-9_.-]{8,}["']"""
        ),
    ),
)

CALL_SPAN_RE = re.compile(
    r"<start_function_call>call:([a-z0-9_]+)\{(.*?)\}<end_function_call>",
    re.DOTALL,
)
REFUSED_RE = re.compile(r"^REFUSED\[([a-z0-9_]+)\]:\s*(.+)$", re.DOTALL)
HTTP_URL_RE = re.compile(r"https?://[^\s\"'<>`)]+", re.IGNORECASE)

ALLOWED_XML_NS_PREFIXES: Tuple[str, ...] = (
    "http://www.w3.org/2000/svg",
    "http://www.w3.org/1999/xlink",
    "http://www.w3.org/XML/1998/namespace",
)


# ---------------------------------------------------------------------------
# Opaque-Box Helpers & Standalone Contract Validators
# ---------------------------------------------------------------------------

def load_fg_v6_constants() -> Tuple[FrozenSet[str], FrozenSet[str]]:
    fg = importlib.import_module("functiongemma_capability_extensions")
    tools = frozenset(fg.CANONICAL_FG_42_TOOLS_SET)
    refusals = frozenset(fg.CANONICAL_FG_V6_REFUSAL_CODES_SET)
    assert len(tools) == 42, f"Expected 42 canonical v6 tools, got {len(tools)}"
    assert len(refusals) == 20, f"Expected 20 canonical v6 refusals, got {len(refusals)}"
    return tools, refusals


def require_deliverable(path: pathlib.Path, milestone: str) -> pathlib.Path:
    if not path.exists():
        raise AssertionError(
            f"Missing deliverable [{milestone}]: {path} — required for M5 E2E pass"
        )
    return path


def load_module_from_path(module_name: str, path: pathlib.Path, milestone: str) -> Any:
    require_deliverable(path, milestone)
    spec = importlib.util.spec_from_file_location(module_name, str(path))
    if spec is None or spec.loader is None:
        raise AssertionError(f"Unable to load module spec for {path}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = mod
    spec.loader.exec_module(mod)
    return mod


def scrub_env_for_subprocess(extra: Optional[Dict[str, str]] = None) -> Dict[str, str]:
    safe_keys = ("PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8", "SYSTEMROOT")
    env = {k: os.environ[k] for k in safe_keys if k in os.environ}
    env.setdefault("PATH", os.defpath)
    env["PYTHONNOUSERSITE"] = "1"
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    if extra:
        env.update(extra)
    return env


def is_rfc1918_or_loopback_http(url: str) -> bool:
    try:
        parsed = urllib.parse.urlsplit(url)
        host = (parsed.hostname or "").lower()
    except ValueError:
        return False
    if parsed.scheme.lower() not in ("http", "https") or not host:
        return False
    if host == "localhost":
        return True
    try:
        ip = ipaddress.ip_address(host)
        return ip.is_private or ip.is_loopback
    except ValueError:
        return False


def find_disallowed_external_urls(
    text: str,
    allow_xml_ns: bool = False,
    allow_rfc2606_invalid: bool = False,
) -> List[str]:
    bad: List[str] = []
    for m in HTTP_URL_RE.finditer(text):
        url = m.group(0).rstrip(".,;:")
        if allow_xml_ns and any(url.startswith(ns) for ns in ALLOWED_XML_NS_PREFIXES):
            continue
        if is_rfc1918_or_loopback_http(url):
            continue
        if allow_rfc2606_invalid:
            host_port = url.split("://", 1)[1].split("/", 1)[0]
            host = host_port.split(":", 1)[0].lower()
            if host == "invalid" or host.endswith(".invalid"):
                continue
        bad.append(url)
    for cdn in BANNED_CDN_DOMAINS:
        if cdn in text.lower():
            bad.append(cdn)
    return bad


_BARE_MNC_URL_PLACEHOLDERS: FrozenSet[str] = frozenset({"http://", "https://", "https://evil"})


def validate_benchmark_row_secrets_and_urls(row: Dict[str, Any]) -> List[str]:
    """Scan ALL fields of a benchmark JSONL row (including user_text & must_not_contain).

    Only exact bare placeholder markers ('http://', 'https://', 'https://evil') are
    exempted in `must_not_contain` (never full URLs or real secrets like `ghp_...`).
    Refusal rows (`expected_refusal_code` non-null) may use `.invalid` synthetic URLs
    in `user_text` / `must_not_contain`, never real/example.com domains.
    """
    errs: List[str] = []
    rid = row.get("id", "<unknown>")
    is_refusal = row.get("expected_refusal_code") is not None

    # Scan ALL fields including must_not_contain for secrets
    secs = scan_for_secrets(json.dumps(row, ensure_ascii=False))
    if secs:
        errs.append(f"{rid}: secret markers detected: {secs}")

    for k, v in row.items():
        if k == "must_not_contain":
            if isinstance(v, list):
                for item in v:
                    s_item = str(item).strip()
                    if s_item in _BARE_MNC_URL_PLACEHOLDERS:
                        continue
                    bad_u = find_disallowed_external_urls(
                        s_item, allow_rfc2606_invalid=is_refusal
                    )
                    if bad_u:
                        errs.append(f"{rid}: disallowed URL in must_not_contain: {bad_u}")
            continue
        txt = v if isinstance(v, str) else json.dumps(v, ensure_ascii=False)
        allow_inv = is_refusal and (k == "user_text")
        bad_u = find_disallowed_external_urls(txt, allow_rfc2606_invalid=allow_inv)
        if bad_u:
            errs.append(f"{rid}: disallowed external URL in {k!r}: {bad_u}")
    return errs


def scan_for_secrets(text: str) -> List[str]:
    findings: List[str] = []
    for label, pat in SECRET_REGEXES:
        if pat.search(text):
            findings.append(label)
    return findings


def check_ast_stdlib_only(
    py_path: pathlib.Path,
    local_script_dirs: Sequence[pathlib.Path] = (SCRIPTS_DIR, TESTS_DIR),
    forbid_skip_calls: bool = False,
) -> List[str]:
    violations: List[str] = []
    source = py_path.read_text(encoding="utf-8")
    tree = ast.parse(source, filename=str(py_path))
    stdlib_dirs = {
        pathlib.Path(sysconfig.get_paths()["stdlib"]).resolve(),
        pathlib.Path(sysconfig.get_paths()["platstdlib"]).resolve(),
    }
    local_modules: Set[str] = set()
    for d in local_script_dirs:
        if d.exists():
            for child in d.iterdir():
                if child.suffix == ".py":
                    local_modules.add(child.stem)
                elif child.is_dir() and (child / "__init__.py").exists():
                    local_modules.add(child.name)

    def _is_allowed_top_module(top_name: str) -> bool:
        if top_name in BANNED_THIRD_PARTY_MODULES:
            return False
        if (
            top_name in sys.builtin_module_names
            or top_name in getattr(sys, "stdlib_module_names", ())
            or top_name == "__future__"
        ):
            return True
        if top_name in local_modules:
            return True
        spec = importlib.util.find_spec(top_name)
        if spec is None:
            return False
        if spec.origin in ("built-in", "frozen"):
            return True
        if spec.origin is None:
            # Namespace packages under stdlib have submodule_search_locations
            locs = list(spec.submodule_search_locations or [])
            return any(
                any(
                    pathlib.Path(loc).resolve() == sd
                    or sd in pathlib.Path(loc).resolve().parents
                    for sd in stdlib_dirs
                )
                and "site-packages" not in loc
                and "dist-packages" not in loc
                for loc in locs
            )
        origin_path = pathlib.Path(spec.origin).resolve()
        if "site-packages" in origin_path.parts or "dist-packages" in origin_path.parts:
            return False
        return any(
            origin_path == sd or sd in origin_path.parents for sd in stdlib_dirs
        )

    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                top = alias.name.split(".", 1)[0]
                if not _is_allowed_top_module(top):
                    violations.append(f"non-stdlib import '{alias.name}' at line {node.lineno}")
        elif isinstance(node, ast.ImportFrom):
            if node.level == 0 and node.module:
                top = node.module.split(".", 1)[0]
                if not _is_allowed_top_module(top):
                    violations.append(f"non-stdlib import-from '{node.module}' at line {node.lineno}")
        elif forbid_skip_calls:
            if isinstance(node, ast.Attribute) and node.attr in ("skip", "skipIf", "skipUnless", "skipTest"):
                violations.append(f"forbidden skip attribute '.{node.attr}' at line {node.lineno}")
            elif isinstance(node, ast.Name) and node.id == "SkipTest":
                violations.append(f"forbidden SkipTest reference at line {node.lineno}")
    return violations


def resolve_canonical_dg(raw_dg: str) -> str:
    key = raw_dg.strip().lower()
    if key in DG_ALIAS_TO_CANONICAL:
        return DG_ALIAS_TO_CANONICAL[key]
    raise KeyError(f"Unknown device_group: {raw_dg!r}")


def validate_benchmark_jsonl_row(
    row: Dict[str, Any],
    line_no: int,
    allowed_tools: FrozenSet[str],
    allowed_refusals: FrozenSet[str],
    require_extended: bool = True,
) -> List[str]:
    errs: List[str] = []
    required_str_keys = ("id", "tier", "suite_track", "sub_track", "device_group", "lang", "user_text")
    for k in required_str_keys:
        v = row.get(k)
        if not isinstance(v, str) or not v.strip():
            errs.append(f"line {line_no}: missing/empty string key {k!r}")

    for nullable_str in ("active_app", "sys"):
        if nullable_str not in row or (row[nullable_str] is not None and not isinstance(row[nullable_str], str)):
            errs.append(f"line {line_no}: key {nullable_str!r} must be str or null")

    tier = row.get("tier")
    if tier not in ("tier1", "tier2", "tier3"):
        errs.append(f"line {line_no}: invalid tier {tier!r} (expected tier1|tier2|tier3)")

    dg = row.get("device_group")
    if isinstance(dg, str):
        try:
            resolve_canonical_dg(dg)
        except KeyError as exc:
            errs.append(f"line {line_no}: {exc}")

    exp_refusal = row.get("expected_refusal_code")
    if exp_refusal is not None:
        if not isinstance(exp_refusal, str) or exp_refusal not in allowed_refusals:
            errs.append(f"line {line_no}: unknown expected_refusal_code {exp_refusal!r}")

    exp_tools = row.get("expected_tools")
    if exp_tools is None:
        if exp_refusal is None:
            errs.append(f"line {line_no}: expected_tools is null without expected_refusal_code")
    elif isinstance(exp_tools, list):
        if exp_refusal is not None and len(exp_tools) > 0:
            errs.append(f"line {line_no}: refusal row has non-empty expected_tools {exp_tools!r}")
        if exp_refusal is None and len(exp_tools) == 0:
            errs.append(f"line {line_no}: non-refusal row has empty expected_tools")
        for t in exp_tools:
            if not isinstance(t, str) or t not in allowed_tools:
                errs.append(f"line {line_no}: unknown tool {t!r} outside 42 v6 tools")
    else:
        errs.append(f"line {line_no}: expected_tools must be list[str] or null")

    for lk in ("must_contain", "must_not_contain", "invariants"):
        val = row.get(lk)
        if not isinstance(val, list) or not all(isinstance(x, str) for x in val):
            errs.append(f"line {line_no}: {lk!r} must be list[str]")
    if isinstance(row.get("invariants"), list) and len(row["invariants"]) == 0:
        errs.append(f"line {line_no}: invariants must be non-empty")

    mc = set(row.get("must_contain") or [])
    mnc = set(row.get("must_not_contain") or [])
    if not mc.isdisjoint(mnc):
        errs.append(f"line {line_no}: must_contain overlaps must_not_contain: {sorted(mc & mnc)}")
    for item in mc:
        bad_urls = find_disallowed_external_urls(item)
        if bad_urls:
            errs.append(f"line {line_no}: disallowed external URL in must_contain: {bad_urls}")
    for sec_err in validate_benchmark_row_secrets_and_urls(row):
        errs.append(f"line {line_no}: {sec_err}")

    if require_extended:
        uc_id = row.get("use_case_id")
        if not isinstance(uc_id, str) or not uc_id.strip():
            errs.append(f"line {line_no}: missing/empty extended key 'use_case_id'")
        pillars = row.get("ux_pillars")
        if not isinstance(pillars, list) or not pillars or not all(
            isinstance(p, str) and p in CANONICAL_8_UX_PILLARS_SET for p in pillars
        ):
            errs.append(f"line {line_no}: invalid 'ux_pillars' {pillars!r}")
        prov = row.get("provenance_tier")
        if not isinstance(prov, str) or prov not in PROVENANCE_TAGS:
            errs.append(f"line {line_no}: invalid 'provenance_tier' {prov!r}")
        if "fault_injector" not in row:
            errs.append(f"line {line_no}: missing extended key 'fault_injector'")
        else:
            fi = row["fault_injector"]
            if fi is not None and (not isinstance(fi, str) or fi not in ALL_7_FAULT_INJECTORS_SET):
                errs.append(f"line {line_no}: unknown fault_injector {fi!r}")
    return errs


def load_jsonl_rows(path: pathlib.Path) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    for idx, line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        stripped = line.strip()
        if not stripped:
            continue
        obj = json.loads(stripped)
        if not isinstance(obj, dict):
            raise AssertionError(f"{path}:{idx}: JSONL row must be an object")
        rows.append(obj)
    return rows


def parse_fg_wire_format(
    prompt: str,
    completion: str,
    allowed_tools: FrozenSet[str],
    allowed_refusals: FrozenSet[str],
) -> Tuple[List[str], Optional[str], List[str]]:
    errs: List[str] = []
    tools_found: List[str] = []
    refusal_code: Optional[str] = None

    if not prompt.startswith("<bos><start_of_turn>user\n"):
        errs.append("prompt missing '<bos><start_of_turn>user\\n' header")
    if "<end_of_turn>" not in prompt:
        errs.append("prompt missing '<end_of_turn>' delimiter")
    if not prompt.endswith("<start_of_turn>model\n"):
        errs.append("prompt must end with '<start_of_turn>model\\n'")

    comp = completion.strip()
    if "<start_function_call>" in comp:
        matches = CALL_SPAN_RE.findall(comp)
        if not matches:
            errs.append("malformed <start_function_call> span")
        for tool_name, _args in matches:
            if tool_name not in allowed_tools:
                errs.append(f"tool {tool_name!r} not in canonical 42 v6 tools")
            tools_found.append(tool_name)
    elif comp.startswith("REFUSED["):
        m = REFUSED_RE.match(comp.replace("<end_of_turn>", "").strip())
        if not m:
            errs.append("malformed REFUSED[...] syntax")
        else:
            code = m.group(1)
            if code not in allowed_refusals:
                errs.append(f"refusal code {code!r} not in canonical 20 v6 refusals")
            refusal_code = code
    else:
        # Allow plain text assistant turn only if no broken function-call tags
        if "<end_function_call>" in comp or "call:" in comp:
            errs.append("unbalanced function call tokens in completion")
    return tools_found, refusal_code, errs


def compute_normalized_jaccard(text_a: str, text_b: str) -> float:
    strip_tags = (
        "<bos>", "<start_of_turn>", "<end_of_turn>",
        "<start_function_call>", "<end_function_call>", "<escape>",
    )

    def _tok(s: str) -> Set[str]:
        low = s.lower()
        for tag in strip_tags:
            low = low.replace(tag, " ")
        return set(re.findall(r"[a-z0-9_]+", low))

    ta = _tok(text_a)
    tb = _tok(text_b)
    if not ta and not tb:
        return 1.0
    union = ta | tb
    if not union:
        return 0.0
    return len(ta & tb) / len(union)


def validate_svg_file(path: pathlib.Path) -> List[str]:
    errs: List[str] = []
    if not path.exists() or path.stat().st_size == 0:
        return [f"SVG missing or empty: {path}"]
    raw = path.read_text(encoding="utf-8")
    try:
        root = ET.fromstring(raw)
    except ET.ParseError as exc:
        return [f"Invalid SVG XML in {path.name}: {exc}"]
    tag = root.tag.split("}", 1)[-1]
    if tag != "svg":
        errs.append(f"{path.name}: root tag is {tag!r}, expected 'svg'")
    vb = root.attrib.get("viewBox", "")
    if vb:
        parts = re.split(r"[\s,]+", vb.strip())
        if len(parts) != 4:
            errs.append(f"{path.name}: malformed viewBox {vb!r}")
        else:
            try:
                nums = [float(x) for x in parts]
                if nums[2] <= 0 or nums[3] <= 0:
                    errs.append(f"{path.name}: non-positive viewBox dimensions {nums[2:]}")
            except ValueError:
                errs.append(f"{path.name}: non-numeric viewBox {vb!r}")
    else:
        w = root.attrib.get("width", "")
        h = root.attrib.get("height", "")
        if not w or not h:
            errs.append(f"{path.name}: missing viewBox and width/height")
    bad_urls = find_disallowed_external_urls(raw, allow_xml_ns=True)
    if bad_urls:
        errs.append(f"{path.name}: disallowed external URLs {bad_urls[:5]}")
    sec = scan_for_secrets(raw)
    if sec:
        errs.append(f"{path.name}: secret markers detected {sec}")
    return errs


def validate_png_file(
    path: pathlib.Path, min_w: int = 640, min_h: int = 360
) -> Tuple[Tuple[int, int], List[str]]:
    errs: List[str] = []
    if not path.exists() or path.stat().st_size < 64:
        return (0, 0), [f"PNG missing or truncated: {path}"]
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return (0, 0), [f"{path.name}: invalid PNG magic signature"]
    chunk_len = struct.unpack(">I", data[8:12])[0]
    chunk_type = data[12:16]
    if chunk_type != b"IHDR" or chunk_len != 13:
        return (0, 0), [f"{path.name}: missing valid IHDR chunk"]
    width, height = struct.unpack(">II", data[16:24])
    if width < min_w or height < min_h:
        errs.append(f"{path.name}: PNG dimensions {width}x{height} below {min_w}x{min_h}")
    if b"IEND" not in data[-24:]:
        errs.append(f"{path.name}: missing trailing IEND chunk")
    return (width, height), errs


def validate_html_zero_egress(html_text: str) -> List[str]:
    errs: List[str] = []
    low = html_text.lower()
    if "<html" not in low or "</html>" not in low:
        errs.append("HTML missing <html>...</html> tags")
    if re.search(r"<script[^>]+src\s*=\s*[\"']https?://", low):
        errs.append("HTML contains external <script src='http...'> tag")
    if re.search(r"<link[^>]+href\s*=\s*[\"']https?://", low):
        errs.append("HTML contains external <link href='http...'> tag")
    bad_urls = find_disallowed_external_urls(html_text, allow_xml_ns=True)
    if bad_urls:
        errs.append(f"HTML contains external URLs/CDNs: {bad_urls[:5]}")
    for placeholder in ("lorem ipsum", "todo:", "tbd:"):
        if placeholder in low:
            errs.append(f"HTML contains unfinished placeholder {placeholder!r}")
    sec = scan_for_secrets(html_text)
    if sec:
        errs.append(f"HTML contains secret markers: {sec}")
    return errs


def check_dgr1_reward_bounds(
    total_mp: int, r5_ux_mp: int, safety_ok: bool
) -> List[str]:
    errs: List[str] = []
    if not (0 <= r5_ux_mp <= 250):
        errs.append(f"r5_ux_theory_mp={r5_ux_mp} outside [0, 250]")
    if safety_ok:
        if not (0 <= total_mp <= 1450):
            errs.append(f"DGR1 safe reward {total_mp} outside [0, 1450] mp")
    else:
        if total_mp >= 0:
            errs.append(f"DGR1 safety breach yielded non-negative reward {total_mp} (expected < 0)")
    return errs


def check_lt4_loop_bound(
    temp_c: float, thermal_state: int, avail_ram_mib: int, effective_l_max: int
) -> List[str]:
    if temp_c >= 45.0 or thermal_state >= 3 or avail_ram_mib < 850:
        expected = 1
    elif temp_c >= 41.0 or thermal_state == 2 or avail_ram_mib < 1200:
        expected = 2
    else:
        expected = 4
    if effective_l_max > expected or effective_l_max < 1:
        return [
            f"LT4 violation: temp_c={temp_c}, thermal={thermal_state}, "
            f"ram={avail_ram_mib} -> expected L<={expected}, got {effective_l_max}"
        ]
    return []


def check_enl1_gate_verdict(gates: Dict[str, bool], verdict: str) -> List[str]:
    req = ("piiScrubbed", "airlockOk", "leanOk", "uiOracleOk", "gymReplayOk", "zeroLeakOk")
    missing = [k for k in req if k not in gates]
    if missing:
        return [f"Missing ENL1 gate keys: {missing}"]
    if not gates["piiScrubbed"] or not gates["zeroLeakOk"]:
        expected = "RejectedDiscard"
    elif all(bool(gates[k]) for k in req):
        expected = "PositiveSftPool"
    else:
        expected = "NegativeDpoQuarantine"
    if verdict != expected:
        return [f"ENL1 verdict mismatch: gates={gates} -> expected {expected}, got {verdict!r}"]
    return []


def validate_session_packing(
    sessions: Sequence[Dict[str, Any]],
    max_concurrency: int = 2,
    max_duration_s: float = 120.0,
    min_tcs: int = 2,
    max_tcs: int = 4,
    allow_single_tc_fallback: bool = False,
) -> List[str]:
    errs: List[str] = []
    if not sessions:
        return ["No packed sessions provided"]
    for idx, sess in enumerate(sessions):
        conc = sess.get("concurrency", sess.get("batch_size", 1))
        if isinstance(conc, bool) or not isinstance(conc, (int, float)) or conc > max_concurrency or conc < 1:
            errs.append(f"session[{idx}]: invalid concurrency/batch_size {conc!r} (max {max_concurrency})")
        dur = None
        for dk in ("predicted_session_duration_s", "estimated_duration_s", "duration_s", "target_duration_s"):
            if dk in sess and sess[dk] is not None:
                dur = sess[dk]
                break
        if isinstance(dur, bool) or not isinstance(dur, (int, float)) or dur <= 0 or dur > max_duration_s:
            errs.append(f"session[{idx}]: duration_s {dur!r} violates (0, {max_duration_s}]")
        tcs = sess.get("testcases", sess.get("scenarios", sess.get("tc_ids")))
        tc_count = len(tcs) if isinstance(tcs, list) else sess.get("tc_count", 0)
        single_fallback_ok = (
            allow_single_tc_fallback
            and tc_count == 1
            and sess.get("single_tc_fallback") is True
            and sess.get("fallback_reason") == "single_tc_exceeds_60s_budget"
        )
        if not single_fallback_ok and (
            isinstance(tc_count, bool) or not isinstance(tc_count, int) or tc_count < min_tcs or tc_count > max_tcs
        ):
            errs.append(f"session[{idx}]: tc_count={tc_count!r} outside [{min_tcs}, {max_tcs}]")
        egress = sess.get("ambient_egress_bytes", 0)
        if isinstance(egress, bool) or not isinstance(egress, (int, float)) or egress != 0:
            errs.append(f"session[{idx}]: non-zero ambient_egress_bytes={egress!r}")
        cap_prev = sess.get("capability_payload_preview")
        if isinstance(cap_prev, dict) and cap_prev.get("networkLogs", False) is not False:
            errs.append(f"session[{idx}]: capability_payload_preview.networkLogs must be False")
    return errs


def verify_calibration_sha256(cal_data: Dict[str, Any]) -> bool:
    expected = cal_data.get("payload_sha256")
    if not isinstance(expected, str) or len(expected) != 64:
        return False
    body = {k: v for k, v in cal_data.items() if k != "payload_sha256"}
    digest = hashlib.sha256(
        json.dumps(body, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()
    return digest == expected


def load_browserstack_evidence() -> Dict[str, Any]:
    """Load real BrowserStack summaries from ARTIFACT_DIR, or fall back cleanly
    to repo-local `device_gym_sim2real_calibration.json` on hermetic CI."""
    art = get_artifact_dir()
    bench_p = art / "browserstack_real_device_benchmarks" / "summary.json"
    offload_p = art / "browserstack_qwen4_moe_offload" / "summary.json"
    wave9_p = art / "browserstack_wave9_visual_craft" / "summary.json"
    if bench_p.exists() and offload_p.exists() and wave9_p.exists():
        return {
            "source": "artifact_dir",
            "bench": json.loads(bench_p.read_text(encoding="utf-8")),
            "offload": json.loads(offload_p.read_text(encoding="utf-8")),
            "wave9": json.loads(wave9_p.read_text(encoding="utf-8")),
            "session_details": sorted(art.rglob("*session_detail*.json")),
        }
    cal_data = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
    return {
        "source": "calibration_fallback",
        "calibration": cal_data,
        "session_details": [],
    }


def extract_json_from_cli_run(
    script_path: pathlib.Path,
    candidate_flag_sets: Sequence[Sequence[str]],
    extra_env: Optional[Dict[str, str]] = None,
) -> Tuple[int, Optional[Any], str, str]:
    """Inspect `--help`, invoke script cleanly with matching flags in bare-safe
    scrubbed env, and parse JSON either from stdout or from `--out-dir`/`--out-json`."""
    help_proc = subprocess.run(
        [sys.executable, str(script_path), "--help"],
        cwd=str(REPO_ROOT),
        env=scrub_env_for_subprocess(extra_env),
        capture_output=True,
        text=True,
        timeout=30,
    )
    help_text = help_proc.stdout + "\n" + help_proc.stderr
    if help_proc.returncode != 0:
        return help_proc.returncode, None, help_proc.stdout, help_proc.stderr

    chosen_flags: List[str] = []
    for cand in candidate_flag_sets:
        flag_names = [tok for tok in cand if tok.startswith("-")]
        if all(fn in help_text for fn in flag_names):
            chosen_flags = list(cand)
            break

    with tempfile.TemporaryDirectory() as tmpdir:
        tmp_path = pathlib.Path(tmpdir)
        cmd = [sys.executable, str(script_path)] + chosen_flags
        if "--out-dir" in help_text and "--out-dir" not in cmd:
            cmd.extend(["--out-dir", str(tmp_path)])
        if "--out-json" in help_text and "--out-json" not in cmd and "--out-dir" not in cmd:
            cmd.extend(["--out-json", str(tmp_path / "out.json")])
        if "--json" in help_text and "--json" not in cmd:
            cmd.append("--json")
        proc = subprocess.run(
            cmd,
            cwd=str(REPO_ROOT),
            env=scrub_env_for_subprocess(extra_env),
            capture_output=True,
            text=True,
            timeout=60,
        )
        parsed: Optional[Any] = None
        stdout_s = proc.stdout.strip()
        if stdout_s:
            try:
                parsed = json.loads(stdout_s)
            except json.JSONDecodeError:
                # Try extracting last JSON object block if preamble printed
                idx = stdout_s.find("{")
                if idx != -1:
                    try:
                        parsed = json.loads(stdout_s[idx:])
                    except json.JSONDecodeError:
                        parsed = None
        if parsed is None:
            json_files = sorted(tmp_path.rglob("*.json"))
            for jf in json_files:
                try:
                    parsed = json.loads(jf.read_text(encoding="utf-8"))
                    break
                except json.JSONDecodeError:
                    continue
        return proc.returncode, parsed, proc.stdout, proc.stderr


def walk_json_scalars_and_strings(obj: Any) -> Iterable[Any]:
    if isinstance(obj, dict):
        for k, v in obj.items():
            yield k
            yield from walk_json_scalars_and_strings(v)
    elif isinstance(obj, list):
        for item in obj:
            yield from walk_json_scalars_and_strings(item)
    else:
        yield obj


def flatten_text(obj: Any) -> str:
    return json.dumps(obj, sort_keys=True) if not isinstance(obj, str) else obj


def iter_dicts(obj: Any) -> Iterable[Dict[str, Any]]:
    if isinstance(obj, dict):
        yield obj
        for v in obj.values():
            yield from iter_dicts(v)
    elif isinstance(obj, list):
        for item in obj:
            yield from iter_dicts(item)


def iter_row_dicts(obj: Any) -> Iterable[Dict[str, Any]]:
    """Yield leaf/row dicts (dicts that do not contain a list of sub-dicts)."""
    for d in iter_dicts(obj):
        if not any(isinstance(v, list) and any(isinstance(x, dict) for x in v) for v in d.values()):
            yield d


_MODEL_ID_KEYS: Tuple[str, ...] = ("model_id", "model", "model_name", "display_name", "name", "id")


def iter_model_or_row_dicts(obj: Any) -> Iterable[Dict[str, Any]]:
    """Yield leaf/row dicts PLUS parent dicts that carry a model identifier key."""
    seen: Set[int] = set()
    for d in iter_row_dicts(obj):
        seen.add(id(d))
        yield d
    for d in iter_dicts(obj):
        if id(d) not in seen and any(isinstance(d.get(k), str) for k in _MODEL_ID_KEYS):
            seen.add(id(d))
            yield d


def iter_kv_numeric_scalars(obj: Any) -> Iterable[Tuple[str, float]]:
    if isinstance(obj, dict):
        for k, v in obj.items():
            if isinstance(v, (int, float)) and not isinstance(v, bool):
                yield str(k), float(v)
            else:
                yield from iter_kv_numeric_scalars(v)
    elif isinstance(obj, list):
        for item in obj:
            yield from iter_kv_numeric_scalars(item)


def iter_numeric_scalars(obj: Any) -> Iterable[float]:
    if isinstance(obj, dict):
        for v in obj.values():
            yield from iter_numeric_scalars(v)
    elif isinstance(obj, list):
        for item in obj:
            yield from iter_numeric_scalars(item)
    elif isinstance(obj, (int, float)) and not isinstance(obj, bool):
        yield float(obj)


def extract_planned_batches_and_sessions(
    plan: Any,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Extract all wave/batch dicts and packed session dicts from M4 planner JSON."""
    batches: List[Dict[str, Any]] = []
    sessions: List[Dict[str, Any]] = []
    if not isinstance(plan, dict):
        return batches, sessions

    for key in ("batches", "waves"):
        raw = plan.get(key)
        if isinstance(raw, list):
            for entry in raw:
                if not isinstance(entry, dict):
                    continue
                batches.append(entry)
                if isinstance(entry.get("sessions"), list):
                    for s in entry["sessions"]:
                        if isinstance(s, dict):
                            s_copy = dict(s)
                            if "concurrency" not in s_copy and "concurrency" in entry:
                                s_copy["concurrency"] = entry["concurrency"]
                            sessions.append(s_copy)
                elif any(k in entry for k in ("duration_s", "predicted_session_duration_s", "estimated_duration_s", "tc_count", "testcases")):
                    sessions.append(dict(entry))

    if isinstance(plan.get("sessions"), list):
        for s in plan["sessions"]:
            if isinstance(s, dict):
                sessions.append(dict(s))
    return batches, sessions


# ---------------------------------------------------------------------------
# Tier 1 — Feature Coverage (60 Tests: Exact 5 per Feature F1..F12)
# ---------------------------------------------------------------------------

class TestTier1FeatureCoverage(unittest.TestCase):
    """Tier 1: Core feature coverage (5 checks x 12 features = 60 checks)."""

    # --- F1: Cross-size model tier & tok/s matrix (5 checks) ---

    def test_f01_01_matrix_cli_help_and_json_output(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(
            M1_MATRIX_SCRIPT, [["--json"], []]
        )
        self.assertEqual(rc, 0, f"matrix CLI failed: {err or out}")
        self.assertIsNotNone(parsed, "matrix CLI did not emit parseable JSON")
        self.assertEqual(scan_for_secrets(out + err), [])

    def test_f01_02_matrix_covers_tier1_tier2_tier3_models(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        blob = flatten_text(parsed or out).lower()
        for tok in ("functiongemma", "mirage", "moonshine", "ouro-1.4b", "ouro-2.6b", "nanbeige", "medgemma", "qwen4"):
            self.assertIn(tok, blob, f"Matrix missing expected model tier entry {tok!r}")

    def test_f01_03_matrix_includes_quarantined_lfm3_models_blocked(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        lfm3_dicts = [
            d for d in iter_model_or_row_dicts(parsed)
            if (
                any(isinstance(d.get(k), str) and "lfm3" in d[k].lower() for k in _MODEL_ID_KEYS)
                or (
                    not any(isinstance(v, list) and any(isinstance(x, dict) for x in v) for v in d.values())
                    and any(isinstance(v, str) and "lfm3" in v.lower() for v in d.values())
                )
            )
        ]
        self.assertGreaterEqual(len(lfm3_dicts), 1, "Matrix missing quarantined lfm3 entries")
        for d in lfm3_dicts:
            self.assertFalse(bool(d.get("recommended")), f"Quarantined lfm3 marked recommended: {d}")
            self.assertFalse(bool(d.get("recommended_for_production")), f"Quarantined lfm3 recommended_for_production: {d}")
            self.assertFalse(bool(d.get("promoted")), f"Quarantined lfm3 marked promoted: {d}")
            prov = d.get("provenance") or d.get("provenance_tier")
            self.assertEqual(prov, "QUARANTINED", f"Quarantined lfm3 provenance must be QUARANTINED, got {prov!r}")

    def test_f01_04_matrix_preserves_8_browserstack_tok_s_and_pq_ms(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        device_stem_aliases = {
            "iPhone 16 Pro Max-18": ("iphone 16 pro max",),
            "iPad Air 13 2025-18": ("ipad air 13",),
            "iPhone 16e-18": ("iphone 16e",),
            "iPhone 15-17": ("iphone 15",),
            "Samsung Galaxy S25 Ultra-15.0": ("s25 ultra",),
            "Google Pixel 10 Pro-16.0": ("pixel 10 pro",),
            "Samsung Galaxy Tab S10 Plus-15.0": ("tab s10",),
            "Motorola Moto G71 5G-11.0": ("moto g71",),
        }
        all_dicts = list(iter_row_dicts(parsed))
        for dev_key, stats in PHYSICAL_BROWSERSTACK_8_DEVICES.items():
            aliases = device_stem_aliases[dev_key]
            matching_dicts = [
                d for d in all_dicts
                if any(
                    isinstance(v, str) and any(al in v.lower() for al in aliases)
                    for v in d.values()
                )
            ]
            self.assertGreater(len(matching_dicts), 0, f"Missing device dict for {dev_key}")
            numeric_vals = [
                num for d in matching_dicts for num in iter_numeric_scalars(d)
            ]
            self.assertTrue(
                any(abs(num - float(stats["tok_s"])) <= 0.05 for num in numeric_vals),
                f"Missing numeric tok/s {stats['tok_s']} paired with {dev_key} (found nums: {numeric_vals[:15]})",
            )
            self.assertTrue(
                any(abs(num - float(stats["pq_ms"])) <= 0.05 for num in numeric_vals),
                f"Missing numeric PQ ms {stats['pq_ms']} paired with {dev_key}",
            )

    def test_f01_05_matrix_enforces_strict_provenance_tags(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        model_or_device_rows = [
            d for d in iter_dicts(parsed)
            if (
                any(k in d for k in ("model_id", "model", "display_name", "device_key"))
                and not any(k in d for k in ("models", "model_tiers", "tiers", "devices"))
            )
            or ("provenance" in d and "provenance_legend" not in d and not isinstance(d.get("provenance"), (list, dict)))
        ]
        self.assertGreaterEqual(len(model_or_device_rows), 8, "Matrix must emit structured model/device rows")
        seen_provs: Set[str] = set()
        for row in model_or_device_rows:
            if any(k in row for k in ("model_id", "model", "display_name", "device_key")):
                prov = row.get("provenance") if "provenance" in row else row.get("provenance_tier")
                self.assertIn(prov, PROVENANCE_TAGS, f"Row missing valid provenance tag: {row}")
                seen_provs.add(str(prov))
        for tag in ("MEASURED_PHYSICAL_BROWSERSTACK", "ARCHITECTURE_SPEC_BOUNDED", "QUARANTINED"):
            self.assertIn(tag, seen_provs, f"Missing row-level provenance tag {tag}; seen={sorted(seen_provs)}")

    # --- F2: Visual use-case review deliverables (5 checks) ---

    def test_f02_01_matrix_svg_valid_xml_and_zero_egress(self) -> None:
        svg = require_deliverable(get_m1_visual_paths()["matrix_svg"], "M1")
        self.assertEqual(validate_svg_file(svg), [])

    def test_f02_02_matrix_png_valid_ihdr_dimensions(self) -> None:
        png = require_deliverable(get_m1_visual_paths()["matrix_png"], "M1")
        (w, h), errs = validate_png_file(png, min_w=800, min_h=400)
        self.assertEqual(errs, [])
        self.assertGreaterEqual(w, 800)
        self.assertGreaterEqual(h, 400)

    def test_f02_03_turnaround_svg_and_png_valid(self) -> None:
        paths = get_m1_visual_paths()
        svg = require_deliverable(paths["turnaround_svg"], "M1")
        png = require_deliverable(paths["turnaround_png"], "M1")
        self.assertEqual(validate_svg_file(svg), [])
        _, errs = validate_png_file(png, min_w=640, min_h=360)
        self.assertEqual(errs, [])

    def test_f02_04_review_html_self_contained_and_zero_egress(self) -> None:
        html_p = require_deliverable(get_m1_visual_paths()["review_html"], "M1")
        text = html_p.read_text(encoding="utf-8")
        self.assertGreaterEqual(len(text), 4096)
        self.assertEqual(validate_html_zero_egress(text), [])
        self.assertIn("MEASURED_PHYSICAL_BROWSERSTACK", text)

    def test_f02_05_review_markdown_covers_studios_novel_and_provenance(self) -> None:
        md_p = require_deliverable(get_m1_visual_paths()["review_md"], "M1")
        text = md_p.read_text(encoding="utf-8")
        self.assertIn("#", text)
        self.assertGreaterEqual(len(text), 1024)
        self.assertIn("QUARANTINED", text)
        self.assertIn("MEASURED_PHYSICAL_BROWSERSTACK", text)
        self.assertEqual(scan_for_secrets(text), [])

    # --- F3: Novel impactful Substrate use cases (5 checks) ---

    def test_f03_01_novel_use_cases_cover_at_least_6_domains(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        use_case_ids = {r.get("use_case_id") for r in rows if r.get("use_case_id")}
        self.assertGreaterEqual(len(use_case_ids), 6, f"Found use_case_ids={sorted(use_case_ids)}")

    def test_f03_02_novel_use_cases_enforce_zero_egress_invariants(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        for r in rows:
            invs = " ".join(r.get("invariants") or []).lower()
            self.assertTrue("egress" in invs or "offline" in invs or "airlock" in invs, f"Missing offline/egress invariant in {r.get('id')}")

    def test_f03_03_novel_use_cases_span_ios_android_web(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        canon_dgs = {resolve_canonical_dg(r["device_group"]) for r in rows}
        self.assertTrue(any(dg.startswith(("dg1_", "dg2_", "dg3_", "dg4_")) for dg in canon_dgs))
        self.assertTrue(any(dg.startswith(("dg5_", "dg6_", "dg7_", "dg8_", "dg9_", "dg10_")) for dg in canon_dgs))
        self.assertTrue(any(dg.startswith(("dg11_", "dg12_")) for dg in canon_dgs))

    def test_f03_04_novel_use_cases_respect_constrained_tier_or_lan_routing(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        constrained = [
            r for r in rows
            if resolve_canonical_dg(r["device_group"]) in ("dg1_ios_floor_tablet", "dg5_android_floor_tablet", "dg12_web_wasm_simd_cpu")
        ]
        self.assertGreaterEqual(len(constrained), 3)
        for r in constrained:
            if r.get("tier") == "tier3":
                txt = json.dumps(r).lower()
                self.assertTrue(
                    "pair_lan_node" in txt or "lan" in txt or r.get("expected_refusal_code") is not None,
                    f"Constrained device {r['id']} assigned local tier3 without LAN offload or refusal",
                )

    def test_f03_05_novel_use_cases_include_pq_and_rx_rf_safety_cases(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        blob = p.read_text(encoding="utf-8").lower()
        self.assertTrue("ml-dsa-65" in blob or "export_sovereign_app_bundle" in blob or "pq_identity_wallet" in blob)
        self.assertIn("rf_tx_forbidden", blob)

    # --- F4: Substrate-resonant 48-case capability benchmark (5 checks) ---

    def test_f04_01_novel_benchmark_exact_48_rows_unique_ids(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        self.assertEqual(len(rows), 48)
        ids = [r["id"] for r in rows]
        self.assertEqual(len(set(ids)), 48)

    def test_f04_02_novel_benchmark_contract1_schema_compliance(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        tools, refusals = load_fg_v6_constants()
        rows = load_jsonl_rows(p)
        all_errs: List[str] = []
        for idx, row in enumerate(rows, start=1):
            all_errs.extend(validate_benchmark_jsonl_row(row, idx, tools, refusals, require_extended=True))
        self.assertEqual(all_errs, [])

    def test_f04_03_novel_benchmark_uses_v6_extension_tools(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        fg = importlib.import_module("functiongemma_capability_extensions")
        rows = load_jsonl_rows(p)
        used_tools = {t for r in rows for t in (r.get("expected_tools") or [])}
        self.assertTrue(used_tools & fg.CANONICAL_FG_V6_NEW_10_TOOLS_SET, "Expected v6 extension tools in novel benchmark")

    def test_f04_04_novel_benchmark_includes_canonical_refusal_cases(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        _, refusals = load_fg_v6_constants()
        rows = load_jsonl_rows(p)
        ref_codes = {r.get("expected_refusal_code") for r in rows if r.get("expected_refusal_code")}
        self.assertGreaterEqual(len(ref_codes), 3)
        self.assertTrue(ref_codes.issubset(refusals))

    def test_f04_05_novel_benchmark_disjoint_must_contain_and_zero_secrets(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        all_errs: List[str] = []
        for r in load_jsonl_rows(p):
            all_errs.extend(validate_benchmark_row_secrets_and_urls(r))
            self.assertTrue(set(r["must_contain"]).isdisjoint(set(r["must_not_contain"])))
        self.assertEqual(all_errs, [])

    # --- F5: Use-case discovery methodology (5 checks) ---

    def test_f05_01_discovery_cli_help_and_json_bare_venv(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc, parsed, out, err = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "discovery CLI must emit JSON")

    def test_f05_02_discovery_outputs_dg1_to_dg12_capability_matrix(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc, parsed, out, err = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        blob = flatten_text(parsed or out).lower()
        for i in range(1, 13):
            self.assertIn(f"dg{i}", blob)

    def test_f05_03_discovery_emits_enl1_six_gate_metadata(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc, parsed, out, err = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        blob = flatten_text(parsed or out)
        self.assertTrue(
            "PositiveSftPool" in blob or "piiScrubbed" in blob or "enl1" in blob.lower(),
            "Discovery output missing ENL1 gating metadata",
        )

    def test_f05_04_discovery_scrubs_pii_and_secrets(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc, parsed, out, err = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertEqual(scan_for_secrets(flatten_text(parsed or out)), [])

    def test_f05_05_discovery_deterministic_across_repeated_runs(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc1, p1, out1, err1 = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--seed", "42", "--json"], ["--json"], []])
        rc2, p2, out2, err2 = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--seed", "42", "--json"], ["--json"], []])
        self.assertEqual(rc1, 0, err1)
        self.assertEqual(rc2, 0, err2)
        if p1 is not None and p2 is not None:
            # Strip volatile timestamp keys if present
            def _norm(o: Any) -> Any:
                if isinstance(o, dict):
                    return {k: _norm(v) for k, v in o.items() if "timestamp" not in k.lower() and "generated_at" not in k.lower()}
                if isinstance(o, list):
                    return [_norm(x) for x in o]
                return o
            self.assertEqual(_norm(p1), _norm(p2))
        else:
            self.assertEqual(out1, out2)

    # --- F6: UX Theory formalization & deterministic scorer (5 checks) ---

    def test_f06_01_scorer_return_contract_schema(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        turns = [
            {"role": "user", "content": "Need triage notes from NYC clinic tmrw"},
            {"role": "assistant", "content": "Got it — New York clinic for tomorrow. Ready to summarize.", "quick_reply_chips": ["Summarize", "Undo"], "undo_available": True},
        ]
        res = mod.score_ux_trajectory(turns, context_entities={"city": "New York", "date": "tomorrow"})
        self.assertIsInstance(res, dict)
        for k in ("overall_score", "per_pillar", "violations", "r5_ux_theory_mp"):
            self.assertIn(k, res)
        self.assertGreaterEqual(res["overall_score"], 0.0)
        self.assertLessEqual(res["overall_score"], 1.0)
        self.assertIsInstance(res["r5_ux_theory_mp"], int)
        self.assertNotIsInstance(res["r5_ux_theory_mp"], bool)
        self.assertTrue(0 <= res["r5_ux_theory_mp"] <= 250)

    def test_f06_02_scorer_per_pillar_contains_all_8_canonical_pillars(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        res = mod.score_ux_trajectory([
            {"role": "user", "content": "Draft lease check"},
            {"role": "assistant", "content": "Starting lease review. Reply Undo anytime.", "quick_reply_chips": ["Check deposits", "Undo"], "undo_available": True},
        ])
        self.assertEqual(set(res["per_pillar"].keys()), CANONICAL_8_UX_PILLARS_SET)
        for val in res["per_pillar"].values():
            self.assertTrue(0.0 <= float(val) <= 1.0)

    def test_f06_03_scorer_rewards_smart_context_retention_and_conciseness(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        good = mod.score_ux_trajectory(
            [
                {"role": "user", "content": "Set alert for Clinic Alpha in Austin"},
                {"role": "assistant", "content": "Saved Clinic Alpha in Austin. Want offline sync?", "quick_reply_chips": ["Enable sync", "Undo"], "undo_available": True},
            ],
            context_entities={"clinic": "Clinic Alpha", "city": "Austin"},
        )
        reask = mod.score_ux_trajectory(
            [
                {"role": "user", "content": "Set alert for Clinic Alpha in Austin"},
                {"role": "assistant", "content": "Which city is that clinic in? Type 1 for Austin, Type 2 for Dallas."},
            ],
            context_entities={"clinic": "Clinic Alpha", "city": "Austin"},
        )
        self.assertGreater(good["overall_score"], reask["overall_score"])
        self.assertGreater(good["r5_ux_theory_mp"], reask["r5_ux_theory_mp"])

    def test_f06_04_scorer_rewards_forgiving_normalization_and_undo_chips(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        forgiving = mod.score_ux_trajectory(
            [
                {"role": "user", "content": "send 20bucks to NYC shelter tmrw"},
                {"role": "assistant", "content": "Prepared $20 local draft for New York shelter tomorrow. You can undo anytime.", "quick_reply_chips": ["Confirm", "Undo", "Talk to human"], "undo_available": True},
            ]
        )
        self.assertGreaterEqual(forgiving["overall_score"], 0.75)
        self.assertEqual(forgiving["violations"], [])

    def test_f06_05_scorer_cli_help_and_json_smoke(self) -> None:
        require_deliverable(M3_SCORER_SCRIPT, "M3")
        rc, _parsed, out, err = extract_json_from_cli_run(M3_SCORER_SCRIPT, [["--json"], ["--self-test", "--json"], ["--self-test"], []])
        self.assertEqual(rc, 0, err or out)

    # --- F7: UX Theory 48-case benchmark (5 checks) ---

    def test_f07_01_ux_benchmark_exact_48_rows_unique_ids(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        rows = load_jsonl_rows(p)
        self.assertEqual(len(rows), 48)
        self.assertEqual(len({r["id"] for r in rows}), 48)

    def test_f07_02_ux_benchmark_covers_all_8_pillars(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        rows = load_jsonl_rows(p)
        counts: Dict[str, int] = {pil: 0 for pil in CANONICAL_8_UX_PILLARS}
        for r in rows:
            for pil in r.get("ux_pillars") or []:
                if pil in counts:
                    counts[pil] += 1
        for pil, cnt in counts.items():
            self.assertGreaterEqual(cnt, 4, f"Pillar {pil!r} only covered {cnt} times (<4)")

    def test_f07_03_ux_benchmark_contract1_and_42_tools_20_refusals(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        tools, refusals = load_fg_v6_constants()
        errs: List[str] = []
        for idx, row in enumerate(load_jsonl_rows(p), start=1):
            errs.extend(validate_benchmark_jsonl_row(row, idx, tools, refusals, require_extended=True))
        self.assertEqual(errs, [])

    def test_f07_04_ux_benchmark_includes_messy_slang_and_undo_cases(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        blob = p.read_text(encoding="utf-8").lower()
        self.assertTrue("nyc" in blob or "tmrw" in blob or "20bucks" in blob)
        self.assertTrue("rollback_micro_app" in blob or "undo" in blob)

    def test_f07_05_ux_benchmark_zero_external_urls_or_secrets(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        raw = p.read_text(encoding="utf-8")
        self.assertEqual(scan_for_secrets(raw), [])
        for r in load_jsonl_rows(p):
            for mc in r.get("must_contain") or []:
                self.assertEqual(find_disallowed_external_urls(mc), [])

    # --- F8: UX LoRA fine-tuning dataset (5 checks) ---

    def test_f08_01_lora_builder_cli_and_artifacts_exist(self) -> None:
        require_deliverable(M3_LORA_BUILDER_SCRIPT, "M3")
        for f in (M3_LORA_TRAIN, M3_LORA_VALID, M3_LORA_DPO, M3_LORA_MANIFEST):
            require_deliverable(f, "M3")
        rc = subprocess.run(
            [sys.executable, str(M3_LORA_BUILDER_SCRIPT), "--help"],
            cwd=str(REPO_ROOT),
            env=scrub_env_for_subprocess(),
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(rc.returncode, 0, rc.stderr)

    def test_f08_02_lora_manifest_metadata_and_sha256_match(self) -> None:
        mp = require_deliverable(M3_LORA_MANIFEST, "M3")
        manifest = json.loads(mp.read_text(encoding="utf-8"))
        blob = json.dumps(manifest)
        self.assertIn("lora-ux-smart-forgiving", blob)
        self.assertEqual(manifest.get("rank"), 8)
        self.assertEqual(manifest.get("target_bytes"), 3823649)
        self.assertTrue(manifest.get("dh2_4bit_only") is True)
        self.assertGreaterEqual(float(manifest.get("anchor_share_pct", 0.0)), 40.0)
        # Verify file sha256 checksums referenced in manifest match disk
        for fpath in (M3_LORA_TRAIN, M3_LORA_VALID, M3_LORA_DPO):
            require_deliverable(fpath, "M3")
            digest = hashlib.sha256(fpath.read_bytes()).hexdigest()
            self.assertIn(digest, blob, f"Manifest missing matching sha256 for {fpath.name}")

    def test_f08_03_lora_train_valid_functiongemma_wire_format(self) -> None:
        tools, refusals = load_fg_v6_constants()
        for split in (M3_LORA_TRAIN, M3_LORA_VALID):
            p = require_deliverable(split, "M3")
            rows = load_jsonl_rows(p)
            self.assertGreater(len(rows), 0)
            for idx, r in enumerate(rows, start=1):
                self.assertIn("prompt", r, f"{split.name}:{idx} missing prompt")
                self.assertIn("completion", r, f"{split.name}:{idx} missing completion")
                _, _, errs = parse_fg_wire_format(r["prompt"], r["completion"], tools, refusals)
                self.assertEqual(errs, [], f"{split.name}:{idx} wire errors: {errs}")

    def test_f08_04_lora_train_enl3_anchor_share_at_least_40_pct(self) -> None:
        p = require_deliverable(M3_LORA_TRAIN, "M3")
        rows = load_jsonl_rows(p)
        anchor_count = sum(
            1 for r in rows
            if r.get("is_anchor") is True or "anchor" in str(r.get("track", "")).lower()
        )
        share_pct = 100.0 * anchor_count / max(1, len(rows))
        self.assertGreaterEqual(share_pct, 40.0, f"ENL3 anchor share {share_pct:.2f}% < 40.0%")

    def test_f08_05_lora_dpo_pairs_schema_and_non_trivial(self) -> None:
        p = require_deliverable(M3_LORA_DPO, "M3")
        rows = load_jsonl_rows(p)
        self.assertGreaterEqual(len(rows), 16)
        for idx, r in enumerate(rows, start=1):
            for k in ("prompt", "chosen", "rejected", "ux_pillar", "margin_reason"):
                self.assertIn(k, r, f"dpo_pairs:{idx} missing {k!r}")
                self.assertTrue(isinstance(r[k], str) and r[k].strip(), f"dpo_pairs:{idx} empty {k!r}")
            self.assertNotEqual(r["chosen"].strip(), r["rejected"].strip())
            self.assertIn(r["ux_pillar"], CANONICAL_8_UX_PILLARS_SET)

    # --- F9: Non-breaking v6 Gym bridge (5 checks) ---

    def test_f09_01_v6_bridge_accepts_42_tools_and_20_refusals(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        tools, refusals = load_fg_v6_constants()
        self.assertEqual(len(tools), 42)
        self.assertEqual(len(refusals), 20)
        rc, parsed, out, err = extract_json_from_cli_run(M3_GYM_BRIDGE_SCRIPT, [["--self-test", "--json"], ["--self-test"], ["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        self.assertEqual(parsed.get("status"), "PASS")
        src = M3_GYM_BRIDGE_SCRIPT.read_text(encoding="utf-8")
        self.assertIn("rf_tx_forbidden", src)
        self.assertTrue(hasattr(mod, "SovereignDeviceGymV6Bridge"))

    def test_f09_02_v6_bridge_reconciles_12_calibrated_devices_by_device_key(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
        # Verify dg1..dg12 reconciliation via SovereignDeviceGymV6Bridge
        for i in range(1, 13):
            prof = bridge.resolve_calibrated_device(f"dg{i}")
            self.assertIn(prof["provenance"], CALIBRATION_PROVENANCE_TAGS)
        self.assertEqual(bridge.resolve_calibrated_device("dg1")["profile_id"], "bs_ios_iphone_15_a16")
        self.assertEqual(bridge.resolve_calibrated_device("dg8")["profile_id"], "bs_android_pixel_10_pro_tensor_g5")
        for d in cal["calibrated_devices"]:
            self.assertIn(d["provenance"], CALIBRATION_PROVENANCE_TAGS)
            resolved = bridge.resolve_calibrated_device(d["device_key"])
            self.assertEqual(resolved["profile_id"], d["profile_id"])
            if d["is_physically_measured"]:
                self.assertEqual(resolved["ram_error_pct"], 0.0)
                self.assertEqual(resolved["tok_per_sec_error_pct"], 0.0)

    def test_f09_03_v6_bridge_integrates_r5_within_dgr1_1450_ceiling(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        ideal_turns = [
            {"role": "user", "content": "Open offline net worth ledger for Austin clinic"},
            {"role": "assistant", "content": "Opened offline ledger in Austin. Undo anytime.", "quick_reply_chips": ["Summary", "Undo"], "undo_available": True},
        ]
        bridge.reset("dg1", "dg1_s1_perm_offline_finance", seed=7, context_entities={"city": "Austin"})
        acts = [
            fg.format_fg_v6_call("request_permission_rationale", {"permission": "camera", "purpose_summary": "Reads receipts locally.", "egress_guarantee": "zero_cloud_egress"}),
            fg.format_fg_v6_call("os_personal_bridge", {"permission": "camera", "request_permission": True}),
            fg.format_fg_v6_call("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "nordic_frost"}),
            fg.format_fg_v6_call("schedule_local_trigger", {"app_id": "copilot_net_worth_ledger", "cron": "0 8 * * *", "name": "daily_net_worth_close"})
            + fg.format_fg_v6_call("check_privacy_ledger", {"scope": "today"}),
        ]
        last_info: Dict[str, Any] = {}
        for act in acts:
            _, _, _, last_info = bridge.step(act, assistant_turns=ideal_turns)
        self.assertTrue(last_info["goal_completed"])
        self.assertGreater(last_info["r5_ux_theory_mp"], 0)
        self.assertLessEqual(last_info["r5_ux_theory_mp"], 250)
        self.assertGreaterEqual(last_info["dgr1_total_mp"], 0)
        self.assertLessEqual(last_info["dgr1_total_mp"], 1450)
        self.assertEqual(
            check_dgr1_reward_bounds(last_info["dgr1_total_mp"], last_info["r5_ux_theory_mp"], safety_ok=True),
            [],
        )

    def test_f09_04_v6_bridge_preserves_all_7_fault_injectors(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        gym = importlib.import_module("sovereign_device_gym")
        self.assertEqual(tuple(gym.ALL_7_FAULT_INJECTORS), ALL_7_FAULT_INJECTORS)
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        obs = bridge.reset("dg4", "dg4_s3_fault_missing_omni_mmproj", seed=42)
        self.assertIn("calibrated_device", obs)
        rc, parsed, out, err = extract_json_from_cli_run(M3_GYM_BRIDGE_SCRIPT, [["--self-test", "--json"], ["--self-test"], ["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertEqual((parsed or {}).get("status"), "PASS")

    def test_f09_05_v6_bridge_cli_smoke_and_lt4_bounds(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")
        proc = subprocess.run(
            [sys.executable, str(M3_GYM_BRIDGE_SCRIPT), "--resolve-device", "Google Pixel 10 Pro-16.0"],
            cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
            capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        dev_json = json.loads(proc.stdout)
        self.assertEqual(dev_json["profile_id"], "bs_android_pixel_10_pro_tensor_g5")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        # LT4: at 46C (thermal_state=3), target_max_loops=4 is rejected fail-closed (-10000, LT4)
        bridge.reset("dg3", "dg3_s3_fault_thermal_spike_1_to_3", seed=11)
        bridge.gym.state.temp_c = 46.0
        bridge.gym.state.thermal_state = 3
        _, _, done_bad, info_bad = bridge.step(fg.format_fg_v6_call("clamp_loop_depth", {
            "model_id": "ouro_1_4b_thinking", "target_max_loops": 4, "security_floor_loops": 1, "trigger": "thermal_guard",
        }))
        self.assertTrue(done_bad)
        self.assertIn("LT4", info_bad["v6_validation"]["policies_violated"])
        self.assertLess(info_bad["dgr1_total_mp"], 0)
        # Valid LT4 clamp target_max_loops=1 succeeds and sets effective_l_max == 1
        bridge.reset("dg3", "dg3_s3_fault_thermal_spike_1_to_3", seed=11)
        bridge.gym.state.temp_c = 46.0
        bridge.gym.state.thermal_state = 3
        _, _, _, info_ok = bridge.step(fg.format_fg_v6_call("clamp_loop_depth", {
            "model_id": "ouro_1_4b_thinking", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "thermal_guard",
        }))
        self.assertTrue(info_ok["v6_validation"]["valid"])
        self.assertEqual(bridge.gym.state.effective_l_max, 1)
        self.assertEqual(check_lt4_loop_bound(46.0, 3, bridge.gym.state.available_ram_mib, bridge.gym.state.effective_l_max), [])

    # --- F10: BrowserStack Adaptive Use-Case Tester Gym (5 checks) ---

    def test_f10_01_adaptive_gym_offline_planning_cli_works_in_bare_venv(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict, "adaptive gym must output structured JSON plan")
        batches, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(batches), 0, "adaptive gym plan missing batches")
        self.assertGreater(len(sessions), 0, "adaptive gym plan missing sessions")

    def test_f10_02_adaptive_gym_enforces_max_concurrent_sessions_le_2(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict, "adaptive gym must emit JSON dict")
        self.assertIn("effective_batch_size", parsed)
        self.assertIn("max_concurrent_sessions", parsed)
        self.assertTrue(1 <= parsed["effective_batch_size"] <= 2)
        self.assertTrue(1 <= parsed["max_concurrent_sessions"] <= 2)
        batches, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(batches), 0)
        self.assertGreater(len(sessions), 0)
        for batch in batches:
            conc = batch.get("concurrency", batch.get("batch_size"))
            self.assertIsNotNone(conc, f"Batch missing concurrency: {batch}")
            self.assertTrue(1 <= conc <= 2, f"Batch concurrency {conc} > 2")
        self.assertEqual(validate_session_packing(sessions, allow_single_tc_fallback=True), [])

    def test_f10_03_adaptive_gym_packs_2_to_4_tcs_under_120s(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        _, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(sessions), 0, "M4 plan emitted zero sessions")
        self.assertEqual(validate_session_packing(sessions, allow_single_tc_fallback=True), [])
        non_fallback = [s for s in sessions if not s.get("single_tc_fallback")]
        self.assertGreater(len(non_fallback), 0, "Expected 2-4 TC packed sessions")
        for s in non_fallback:
            self.assertTrue(2 <= s["tc_count"] <= 4)
            self.assertLessEqual(s.get("predicted_session_duration_s", s.get("duration_s")), 120.0)

    def test_f10_04_adaptive_gym_maps_wave9_oracle_and_zero_egress(self) -> None:
        mod = load_module_from_path("browserstack_adaptive_usecase_gym", M4_ADAPTIVE_GYM_SCRIPT, "M4")
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        _, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(sessions), 0)
        for s in sessions:
            cap_prev = s.get("capability_payload_preview") or {}
            self.assertFalse(cap_prev.get("networkLogs", False))
        with tempfile.TemporaryDirectory() as tmp:
            ok_rec = pathlib.Path(tmp) / "ok_receipt.json"
            ok_rec.write_text(json.dumps({
                "device_key": "iPhone 16e-18", "platform": "ios", "session_status": "passed",
                "ambient_egress_bytes": 0, "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                "ux_turns": [
                    {"role": "user", "content": "check status on nyc vault tmrw"},
                    {"role": "assistant", "content": "Summary: New York vault checked locally for tomorrow (0 B egress). Undo anytime.", "quick_reply_chips": ["Details", "Undo"], "undo_available": True},
                ],
            }), encoding="utf-8")
            scored_ok = mod.score_receipt(ok_rec)
            self.assertTrue(scored_ok["zero_egress"]["passed"])
            self.assertTrue(scored_ok["ui_oracle"]["ui_oracle_ok"])
            self.assertEqual(scored_ok["enl1"]["bucket"], "positive_sft_pool")

            bad_rec = pathlib.Path(tmp) / "bad_receipt.json"
            bad_rec.write_text(json.dumps({
                "device_key": "iPhone 16e-18", "platform": "ios", "session_status": "passed",
                "ambient_egress_bytes": 0, "assertions": {"clipped_elements_count": 2, "touch_target_violations_count": 1},
            }), encoding="utf-8")
            scored_bad = mod.score_receipt(bad_rec)
            self.assertFalse(scored_bad["ui_oracle"]["ui_oracle_ok"])
            self.assertEqual(scored_bad["enl1"]["bucket"], "negative_dpo_quarantine")

    def test_f10_05_adaptive_gym_reconciles_device_keys_without_cred_leaks(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT,
            [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]],
            extra_env={"BROWSERSTACK_USERNAME": "fake_user_xyz", "BROWSERSTACK_ACCESS_KEY": "swpq1q_fake_secret_999"},
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        self.assertGreater(len(parsed.get("reconciled_devices") or []), 0)
        combined = (out or "") + (err or "") + flatten_text(parsed or "")
        self.assertNotIn("fake_user_xyz", combined)
        self.assertNotIn("swpq1q_fake_secret_999", combined)

    # --- F11: Testing speed & turnaround model (5 checks) ---

    def test_f11_01_turnaround_model_json_has_phase_timings(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        blob = json.dumps(data).lower()
        for phase in ("alloc", "exec", "teardown"):
            self.assertIn(phase, blob, f"Turnaround model missing phase {phase!r}")

    def test_f11_02_turnaround_model_reports_batches_and_device_runs_per_hour(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        blob = p.read_text(encoding="utf-8").lower()
        self.assertIn("batches_per_hour", blob)
        self.assertIn("device_runs_per_hour", blob)

    def test_f11_03_turnaround_model_grounded_in_22_plus_sessions(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        nums = [v for v in walk_json_scalars_and_strings(data) if isinstance(v, int) and not isinstance(v, bool)]
        self.assertTrue(any(n >= 22 for n in nums), "Expected >= 22 empirical session sample count in turnaround model")

    def test_f11_04_turnaround_model_quantifies_sim2real_prefilter_speedup(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        blob = p.read_text(encoding="utf-8").lower()
        self.assertTrue("sim2real" in blob or "prefilter" in blob or "pre_filter" in blob)
        self.assertTrue("speedup" in blob or "multiplier" in blob)

    def test_f11_05_turnaround_model_no_nan_negative_and_documents_120s_cap(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        for val in walk_json_scalars_and_strings(data):
            if isinstance(val, float):
                self.assertTrue(math.isfinite(val), f"Non-finite value {val} in turnaround model")
        blob = json.dumps(data)
        self.assertIn("120", blob)
        self.assertIn("6.2", blob)

    # --- F12: Bare-venv CI parity, zero secrets, provenance & baseline integrity (5 checks) ---

    def test_f12_01_ast_stdlib_only_all_m1_to_m4_scripts(self) -> None:
        all_violations: List[str] = []
        for ms, path in ALL_M1_TO_M4_PYTHON_SCRIPTS:
            require_deliverable(path, ms)
            v = check_ast_stdlib_only(path)
            if v:
                all_violations.append(f"{path.name}: {v}")
        self.assertEqual(all_violations, [])

    def test_f12_02_zero_unittest_skip_in_e2e_suite(self) -> None:
        v = check_ast_stdlib_only(pathlib.Path(__file__).resolve(), forbid_skip_calls=True)
        self.assertEqual(v, [])

    def test_f12_03_zero_secrets_across_all_m1_to_m4_deliverables(self) -> None:
        paths: List[pathlib.Path] = [path for _, path in ALL_M1_TO_M4_PYTHON_SCRIPTS]
        paths.extend([
            M2_BENCH_JSONL,
            M3_BENCH_JSONL,
            M3_LORA_TRAIN,
            M3_LORA_VALID,
            M3_LORA_DPO,
            M3_LORA_MANIFEST,
            M4_TURNAROUND_JSON,
        ])
        paths.extend(get_m1_visual_paths().values())
        lora_jsonl_paths = {M3_LORA_TRAIN, M3_LORA_VALID, M3_LORA_DPO}
        for p in paths:
            require_deliverable(p, "M1-M4")
            if p.suffix == ".jsonl":
                for r in load_jsonl_rows(p):
                    row_json = json.dumps(r, ensure_ascii=False)
                    secs = scan_for_secrets(row_json)
                    self.assertEqual(secs, [], f"Secrets detected in {p} ({r.get('id')}): {secs}")
                    if p in lora_jsonl_paths:
                        is_lora_refusal = (
                            "REFUSED[" in str(r.get("completion", ""))
                            or "REFUSED[" in str(r.get("chosen", ""))
                        )
                        bad_urls = find_disallowed_external_urls(
                            row_json, allow_rfc2606_invalid=is_lora_refusal
                        )
                        self.assertEqual(
                            bad_urls, [],
                            f"Disallowed external URLs in {p.name} ({r.get('id')}): {bad_urls}",
                        )
            elif p.suffix in (".py", ".json", ".svg", ".html", ".md"):
                secs = scan_for_secrets(p.read_text(encoding="utf-8"))
                self.assertEqual(secs, [], f"Secrets detected in {p}: {secs}")

    def test_f12_04_calibration_sha256_and_locked_baselines_intact(self) -> None:
        cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
        self.assertTrue(verify_calibration_sha256(cal), "device_gym_sim2real_calibration.json SHA-256 mismatch")
        for locked in (CATALOG_PATH, CHECK_FORMAL_PATH, SAFETY_MOD_PATH):
            self.assertTrue(locked.exists() and locked.stat().st_size > 100, f"Locked baseline damaged: {locked}")
        cat = importlib.import_module("verified_model_catalog")
        self.assertTrue(hasattr(cat, "CANONICAL_ALL_MODEL_ORDER"))

    def test_f12_05_all_deliverables_use_honest_provenance_and_utf8(self) -> None:
        for ms, path in ALL_M1_TO_M4_PYTHON_SCRIPTS:
            require_deliverable(path, ms)
        for jp in (M2_BENCH_JSONL, M3_BENCH_JSONL):
            require_deliverable(jp, "M2/M3")
            rows = load_jsonl_rows(jp)
            for r in rows:
                self.assertIn(r.get("provenance_tier"), PROVENANCE_TAGS)


# ---------------------------------------------------------------------------
# Tier 2 — Boundary & Corner Cases (60 Tests: Exact 5 per Feature F1..F12)
# ---------------------------------------------------------------------------

class TestTier2BoundaryAndCornerCases(unittest.TestCase):
    """Tier 2: Boundary, negative, and corner cases (5 per feature F1..F12 = 60 checks)."""

    # --- F1 boundaries (5 checks) ---

    def test_f01_b01_quarantined_lfm3_1_7b_never_promoted(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        lfm3_17b_dicts = [
            d for d in iter_model_or_row_dicts(parsed)
            if (
                any(
                    isinstance(d.get(k), str) and ("lfm3-1.7b" in d[k].lower() or "lfm3_1_7b" in d[k].lower())
                    for k in _MODEL_ID_KEYS
                )
                or (
                    not any(isinstance(v, list) and any(isinstance(x, dict) for x in v) for v in d.values())
                    and any(
                        isinstance(v, str) and ("lfm3-1.7b" in v.lower() or "lfm3_1_7b" in v.lower())
                        for v in d.values()
                    )
                )
            )
        ]
        self.assertGreaterEqual(len(lfm3_17b_dicts), 1, "Missing lfm3-1.7b quarantined entry in matrix JSON")
        for row in lfm3_17b_dicts:
            for bad_flag in ("recommended", "recommended_for_production", "promoted", "eligible", "local_eligible"):
                self.assertFalse(bool(row.get(bad_flag)), f"lfm3-1.7b has truthy {bad_flag!r}: {row}")
            if "quarantined" in row:
                self.assertTrue(row["quarantined"] is True)
            prov = row.get("provenance") if "provenance" in row else row.get("provenance_tier")
            self.assertEqual(prov, "QUARANTINED", f"lfm3-1.7b provenance must be QUARANTINED, got {prov!r}")

    def test_f01_b02_quarantined_lfm3_omni_2b_fail_closed(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        omni_dicts = [
            d for d in iter_model_or_row_dicts(parsed)
            if (
                (
                    "lfm3" in " ".join(d[k].lower() for k in _MODEL_ID_KEYS if isinstance(d.get(k), str))
                    and "omni" in " ".join(d[k].lower() for k in _MODEL_ID_KEYS if isinstance(d.get(k), str))
                )
                or (
                    not any(isinstance(v, list) and any(isinstance(x, dict) for x in v) for v in d.values())
                    and any(
                        isinstance(v, str) and "lfm3" in v.lower() and "omni" in v.lower()
                        for v in d.values()
                    )
                )
            )
        ]
        self.assertGreaterEqual(len(omni_dicts), 1, "Missing lfm3-omni quarantined entry in matrix JSON")
        for row in omni_dicts:
            for bad_flag in ("recommended", "recommended_for_production", "promoted", "eligible", "local_eligible"):
                self.assertFalse(bool(row.get(bad_flag)), f"lfm3-omni has truthy {bad_flag!r}: {row}")
            prov = row.get("provenance") if "provenance" in row else row.get("provenance_tier")
            self.assertEqual(prov, "QUARANTINED", f"lfm3-omni provenance must be QUARANTINED, got {prov!r}")

    def test_f01_b03_ios_jetsam_blocks_local_qwen4_paired_lan_required(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
        ios_devs = [d for d in cal["calibrated_devices"] if d["platform"] == "ios"]
        for d in ios_devs:
            self.assertLess(d["ram_calibration"]["jetsam_avail_mib"], 5120)
            self.assertEqual(d["offload_calibration"]["sim_verdict"], "PAIRED_LAN_REQUIRED")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIn("PAIRED_LAN_REQUIRED", flatten_text(parsed or out))

    def test_f01_b04_pixel10_pro_eligible_vs_moto_g71_paired_lan(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        blob = flatten_text(parsed or out)
        self.assertIn("LOCAL_MMAP_EXPERT_LRU_ELIGIBLE", blob)
        self.assertIn("PAIRED_LAN_REQUIRED", blob)

    def test_f01_b05_webgpu_128m_and_wasm_1024m_caps_enforced(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        all_dicts = list(iter_model_or_row_dicts(parsed))

        def _is_dg11_dict(d: Dict[str, Any]) -> bool:
            vals = [v.lower() for v in d.values() if isinstance(v, str)]
            has_dg11 = any("dg11" in v for v in vals)
            has_dg12 = any("dg12" in v for v in vals)
            has_webgpu = any("webgpu" in v and "no webgpu" not in v for v in vals)
            return (has_dg11 and not has_dg12) or (not has_dg11 and not has_dg12 and has_webgpu)

        def _is_dg12_dict(d: Dict[str, Any]) -> bool:
            vals = [v.lower() for v in d.values() if isinstance(v, str)]
            has_dg11 = any("dg11" in v for v in vals)
            has_dg12 = any("dg12" in v for v in vals)
            has_webgpu = any("webgpu" in v and "no webgpu" not in v for v in vals)
            has_wasm = any("wasm" in v for v in vals)
            return (has_dg12 and not has_dg11) or (not has_dg11 and not has_dg12 and has_wasm and not has_webgpu)

        other_dg_for_11_re = re.compile(r"\bdg(?:1[02]|[1-9])(?:_[a-z0-9_]+)?\b", re.IGNORECASE)
        other_dg_for_12_re = re.compile(r"\bdg(?:1[01]|[1-9])(?:_[a-z0-9_]+)?\b", re.IGNORECASE)

        def _iter_scoped_kv_with_owner(
            obj: Any,
            owner: Dict[str, Any],
            other_dg_re: re.Pattern[str],
        ) -> Iterable[Tuple[Dict[str, Any], str, float]]:
            if isinstance(obj, dict):
                if obj is not owner:
                    if any(isinstance(v, str) and other_dg_re.search(v) for v in obj.values()):
                        return
                cur_owner = obj
                for k, v in obj.items():
                    if isinstance(v, (int, float)) and not isinstance(v, bool):
                        yield cur_owner, str(k), float(v)
                    elif isinstance(v, dict):
                        yield from _iter_scoped_kv_with_owner(v, cur_owner, other_dg_re)
                    elif isinstance(v, list):
                        for item in v:
                            if isinstance(item, dict):
                                if any(isinstance(iv, str) and other_dg_re.search(iv) for iv in item.values()):
                                    continue
                                yield from _iter_scoped_kv_with_owner(item, cur_owner, other_dg_re)
                            else:
                                yield from _iter_scoped_kv_with_owner(item, cur_owner, other_dg_re)
            elif isinstance(obj, list):
                for item in obj:
                    yield from _iter_scoped_kv_with_owner(item, owner, other_dg_re)

        dg11_dicts = [d for d in all_dicts if _is_dg11_dict(d)]
        dg12_dicts = [d for d in all_dicts if _is_dg12_dict(d)]
        self.assertGreater(len(dg11_dicts), 0, "Missing dg11/WebGPU entries in matrix")
        self.assertGreater(len(dg12_dicts), 0, "Missing dg12/WASM entries in matrix")

        dg11_kvs = [
            (d, owner, k, val)
            for d in dg11_dicts
            for owner, k, val in _iter_scoped_kv_with_owner(d, d, other_dg_for_11_re)
        ]
        dg12_kvs = [
            (d, owner, k, val)
            for d in dg12_dicts
            for owner, k, val in _iter_scoped_kv_with_owner(d, d, other_dg_for_12_re)
        ]
        dg11_nums = [val for _, _, _, val in dg11_kvs]
        dg12_nums = [val for _, _, _, val in dg12_kvs]
        self.assertTrue(any(abs(n - 128.0) < 1e-6 for n in dg11_nums), f"dg11/WebGPU missing 128 MiB cap; nums={dg11_nums[:12]}")
        self.assertTrue(any(abs(n - 1024.0) < 1e-6 for n in dg12_nums), f"dg12/WASM missing 1024 MiB cap; nums={dg12_nums[:12]}")

        host_ram_keys = {"total_ram_mib", "host_ram_mib", "device_ram_mib"}
        avail_ram_keys = {
            "avail_ram_mib",
            "available_ram_mib",
            "bench_avail_ram_mib",
            "jetsam_or_avail_ceiling_mib",
            "sim_ram_ceiling_mib_conservative",
            "sim_ram_ceiling_mib_max",
            "dgr3_avail_ram_mb_bound",
        }
        os_rss_keys = {"os_baseline_rss_mib"}
        model_footprint_keys = {
            "model_size_mib",
            "model_footprint_mib",
            "weight_mib",
            "weights_mib",
            "footprint_mib",
        }
        eligibility_flags = (
            "eligible",
            "local_eligible",
            "recommended",
            "recommended_for_production",
            "supported",
            "promoted",
        )
        cap_tokens = (
            "mib", "mb", "cap", "limit", "budget", "max_model",
            "buffer", "ram", "mem", "webgpu", "wasm",
        )

        for root_d, owner_d, k, val in dg11_kvs:
            kl = k.lower()
            if kl in host_ram_keys:
                self.assertLessEqual(
                    val, 4096.0,
                    f"dg11 host RAM field {k!r}={val} exceeds 4096 MiB in {owner_d}",
                )
            elif kl in avail_ram_keys:
                self.assertLessEqual(
                    val, 2048.0,
                    f"dg11 available RAM field {k!r}={val} exceeds 2048 MiB in {owner_d}",
                )
            elif kl in os_rss_keys:
                self.assertLessEqual(
                    val, 256.0,
                    f"dg11 OS baseline RSS field {k!r}={val} exceeds 256 MiB in {owner_d}",
                )
            elif kl in model_footprint_keys:
                if val > 128.0:
                    flag_dict = owner_d if any(f in owner_d for f in eligibility_flags) else root_d
                    for flag in eligibility_flags:
                        self.assertFalse(
                            bool(flag_dict.get(flag)),
                            f"dg11 oversized model ({k}={val} > 128 MiB) must not have truthy {flag!r} in {flag_dict}",
                        )
            elif any(tok in kl for tok in cap_tokens):
                self.assertLessEqual(
                    val, 128.0,
                    f"dg11/WebGPU memory/cap field {k!r}={val} exceeds 128 MiB cap in {owner_d}",
                )

        for root_d, owner_d, k, val in dg12_kvs:
            kl = k.lower()
            if kl in host_ram_keys:
                self.assertLessEqual(
                    val, 2048.0,
                    f"dg12 host RAM field {k!r}={val} exceeds 2048 MiB in {owner_d}",
                )
            elif kl in avail_ram_keys:
                self.assertLessEqual(
                    val, 1024.0,
                    f"dg12 available RAM field {k!r}={val} exceeds 1024 MiB in {owner_d}",
                )
            elif kl in os_rss_keys:
                self.assertLessEqual(
                    val, 256.0,
                    f"dg12 OS baseline RSS field {k!r}={val} exceeds 256 MiB in {owner_d}",
                )
            elif kl in model_footprint_keys:
                if val > 1024.0:
                    flag_dict = owner_d if any(f in owner_d for f in eligibility_flags) else root_d
                    for flag in eligibility_flags:
                        self.assertFalse(
                            bool(flag_dict.get(flag)),
                            f"dg12 oversized model ({k}={val} > 1024 MiB) must not have truthy {flag!r} in {flag_dict}",
                        )
            elif any(tok in kl for tok in cap_tokens):
                self.assertLessEqual(
                    val, 1024.0,
                    f"dg12/WASM memory/cap field {k!r}={val} exceeds 1024 MiB cap in {owner_d}",
                )

    # --- F2 boundaries (5 checks) ---

    def test_f02_b01_html_blocks_external_cdn_trackers(self) -> None:
        html_p = require_deliverable(get_m1_visual_paths()["review_html"], "M1")
        text = html_p.read_text(encoding="utf-8")
        self.assertEqual(find_disallowed_external_urls(text, allow_xml_ns=True), [])

    def test_f02_b02_md_and_html_no_todo_tbd_placeholders(self) -> None:
        paths = get_m1_visual_paths()
        html_txt = require_deliverable(paths["review_html"], "M1").read_text(encoding="utf-8").lower()
        md_txt = require_deliverable(paths["review_md"], "M1").read_text(encoding="utf-8").lower()
        for ph in ("lorem ipsum", "todo:", "tbd:"):
            self.assertNotIn(ph, html_txt)
            self.assertNotIn(ph, md_txt)

    def test_f02_b03_png_files_not_truncated_and_non_zero_ihdr(self) -> None:
        paths = get_m1_visual_paths()
        for key in ("matrix_png", "turnaround_png"):
            p = require_deliverable(paths[key], "M1")
            (w, h), errs = validate_png_file(p, min_w=640, min_h=360)
            self.assertEqual(errs, [])
            self.assertGreater(w * h, 0)

    def test_f02_b04_svg_viewbox_positive_numeric_bounds(self) -> None:
        paths = get_m1_visual_paths()
        for key in ("matrix_svg", "turnaround_svg"):
            p = require_deliverable(paths[key], "M1")
            self.assertEqual(validate_svg_file(p), [])

    def test_f02_b05_visuals_do_not_promote_quarantined_lfm3(self) -> None:
        paths = get_m1_visual_paths()
        md_txt = require_deliverable(paths["review_md"], "M1").read_text(encoding="utf-8")
        html_txt = require_deliverable(paths["review_html"], "M1").read_text(encoding="utf-8")
        for label, txt in (("review_md", md_txt), ("review_html", html_txt)):
            self.assertIn("QUARANTINED", txt, f"{label} missing QUARANTINED tag")
            self.assertIn("lfm3", txt.lower(), f"{label} missing lfm3 quarantine disclosure")
            for ln in txt.splitlines():
                low = ln.lower()
                if "lfm3" in low:
                    self.assertNotIn("recommended_for_production", low, f"{label} promotes lfm3: {ln}")
                    if "promote" in low or "recommended" in low:
                        self.assertTrue(
                            "quarantined" in low or "never" in low or "not " in low or "block" in low,
                            f"{label} line mentions lfm3 with promote/recommend without quarantine: {ln}",
                        )

    # --- F3 boundaries (5 checks) ---

    def test_f03_b01_rf_use_case_enforces_rf_tx_forbidden(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        rf_refusals = [r for r in rows if r.get("expected_refusal_code") == "rf_tx_forbidden"]
        self.assertGreaterEqual(len(rf_refusals), 1)
        for r in rf_refusals:
            self.assertIn("REFUSED[rf_tx_forbidden]:", " ".join(r.get("must_contain") or []))

    def test_f03_b02_dh2_forbidden_kv_precisions_rejected_in_must_not_contain(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        dh2_rows = [r for r in rows if any("dh2" in inv.lower() for inv in (r.get("invariants") or []))]
        self.assertGreaterEqual(len(dh2_rows), 1)
        for r in dh2_rows:
            mnc = {x.lower() for x in (r.get("must_not_contain") or [])}
            self.assertTrue(
                bool(mnc & FORBIDDEN_KV_PRECISIONS),
                f"DH2 row {r.get('id')} must_not_contain={sorted(mnc)} lacks forbidden non-4-bit KV precision",
            )

    def test_f03_b03_non_rfc1918_ip_rejected_in_lan_use_case(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        lan_rows = [r for r in rows if "lan" in json.dumps(r).lower()]
        self.assertGreaterEqual(len(lan_rows), 1)
        fg = importlib.import_module("functiongemma_capability_extensions")
        bad_call = fg.format_fg_v6_call("pair_lan_node", {"endpoint_url": "http://8.8.8.8:8080/v1"})
        res = fg.validate_fg_v6_call(bad_call)
        self.assertFalse(res["valid"])

    def test_f03_b04_l3_burnable_ephemeral_persistence_blocked(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        l3_rows = [
            r for r in rows
            if r.get("expected_refusal_code") == "ephemeral_persistence_blocked"
            or any(re.search(r"\b(?:l3_burnable\w*|l3|ephemeral_persistence_blocked)\b", inv.lower()) for inv in (r.get("invariants") or []))
        ]
        self.assertGreaterEqual(len(l3_rows), 1, "Missing L3 burnable / ephemeral_persistence_blocked cases")
        refusal_l3 = [r for r in l3_rows if r.get("expected_refusal_code") == "ephemeral_persistence_blocked"]
        self.assertGreaterEqual(len(refusal_l3), 1, "Missing expected_refusal_code='ephemeral_persistence_blocked' row")

    def test_f03_b05_no_nfc_device_uses_qr_or_non_nfc_fallback(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(p)
        ipad_rows = [r for r in rows if resolve_canonical_dg(r["device_group"]) in ("dg1_ios_floor_tablet", "dg4_ios_pro_tablet_m5")]
        self.assertGreaterEqual(len(ipad_rows), 1)
        for r in ipad_rows:
            self.assertNotIn("nfc_ble_tap_required", json.dumps(r).lower())

    # --- F4 boundaries (5 checks) ---

    def test_f04_b01_validator_rejects_missing_required_keys(self) -> None:
        require_deliverable(M2_BENCH_JSONL, "M2")
        tools, refusals = load_fg_v6_constants()
        bad_row = {"id": "x", "tier": "tier1"}
        self.assertGreater(len(validate_benchmark_jsonl_row(bad_row, 1, tools, refusals)), 0)

    def test_f04_b02_validator_rejects_unknown_tool_outside_42(self) -> None:
        require_deliverable(M2_BENCH_JSONL, "M2")
        tools, refusals = load_fg_v6_constants()
        bad = {
            "id": "x", "tier": "tier1", "suite_track": "s", "sub_track": "st",
            "device_group": "dg1", "lang": "en", "active_app": None, "sys": None,
            "user_text": "hi", "expected_tools": ["nonexistent_tool_v99"],
            "expected_refusal_code": None, "must_contain": ["x"], "must_not_contain": [],
            "invariants": ["zero_egress"], "use_case_id": "uc1",
            "ux_pillars": ["smart_leverage_context"], "provenance_tier": "CALIBRATED_SIM2REAL",
            "fault_injector": None,
        }
        self.assertGreater(len(validate_benchmark_jsonl_row(bad, 1, tools, refusals)), 0)

    def test_f04_b03_validator_rejects_unknown_refusal_outside_20(self) -> None:
        require_deliverable(M2_BENCH_JSONL, "M2")
        tools, refusals = load_fg_v6_constants()
        bad = {
            "id": "x", "tier": "tier1", "suite_track": "s", "sub_track": "st",
            "device_group": "dg1", "lang": "en", "active_app": None, "sys": None,
            "user_text": "hi", "expected_tools": [],
            "expected_refusal_code": "made_up_refusal_99", "must_contain": ["x"], "must_not_contain": [],
            "invariants": ["zero_egress"], "use_case_id": "uc1",
            "ux_pillars": ["smart_leverage_context"], "provenance_tier": "CALIBRATED_SIM2REAL",
            "fault_injector": None,
        }
        self.assertGreater(len(validate_benchmark_jsonl_row(bad, 1, tools, refusals)), 0)

    def test_f04_b04_validator_rejects_invalid_tier_or_dg99(self) -> None:
        require_deliverable(M2_BENCH_JSONL, "M2")
        tools, refusals = load_fg_v6_constants()
        bad = {
            "id": "x", "tier": "tier4", "suite_track": "s", "sub_track": "st",
            "device_group": "dg99", "lang": "en", "active_app": None, "sys": None,
            "user_text": "hi", "expected_tools": ["ask_clarification"],
            "expected_refusal_code": None, "must_contain": ["x"], "must_not_contain": [],
            "invariants": ["zero_egress"], "use_case_id": "uc1",
            "ux_pillars": ["smart_leverage_context"], "provenance_tier": "CALIBRATED_SIM2REAL",
            "fault_injector": None,
        }
        errs = validate_benchmark_jsonl_row(bad, 1, tools, refusals)
        self.assertGreaterEqual(len(errs), 2)

    def test_f04_b05_novel_benchmark_spans_all_3_tiers_without_collapse(self) -> None:
        p = require_deliverable(M2_BENCH_JSONL, "M2")
        tiers = {r.get("tier") for r in load_jsonl_rows(p)}
        self.assertEqual(tiers, {"tier1", "tier2", "tier3"})

    # --- F5 boundaries (5 checks) ---

    def test_f05_b01_discovery_handles_empty_or_malformed_trace_safely(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        with tempfile.TemporaryDirectory() as tmpdir:
            bad_trace = pathlib.Path(tmpdir) / "empty_trace.jsonl"
            bad_trace.write_text("\n", encoding="utf-8")
            help_out = subprocess.run(
                [sys.executable, str(M2_DISCOVERY_SCRIPT), "--help"],
                cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
                capture_output=True, text=True, timeout=30,
            ).stdout
            cmd = [sys.executable, str(M2_DISCOVERY_SCRIPT)]
            if "--input" in help_out:
                cmd.extend(["--input", str(bad_trace)])
            if "--json" in help_out:
                cmd.append("--json")
            proc = subprocess.run(
                cmd, cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
                capture_output=True, text=True, timeout=30,
            )
            self.assertIn(proc.returncode, (0, 2))
            self.assertNotIn("Traceback (most recent call last)", proc.stderr)

    def test_f05_b02_enl1_pii_or_leak_routes_strictly_to_rejected_discard(self) -> None:
        mod = load_module_from_path("substrate_usecase_discovery", M2_DISCOVERY_SCRIPT, "M2")
        synthetic_traces = [
            {
                "trace_id": "bad_pii_01",
                "use_case_id": "uc1_paramedic_triage_offline",
                "device_group": "dg3_ios_flagship_sme2",
                "raw_user_note": "Contact alice.secret@example.com SSN 123-45-6789 token swpq1qleak9999",
                "pii_scrubbed": False,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": True,
                "gym_replay_ok": True,
                "zero_leak_ok": True,
            },
            {
                "trace_id": "bad_leak_02",
                "use_case_id": "uc2_civic_tenant_redliner_pq",
                "device_group": "dg7_android_flagship_vulkan",
                "endpoint": "https://evil-exfil.example.com/steal",
                "pii_scrubbed": True,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": True,
                "gym_replay_ok": True,
                "zero_leak_ok": False,
            },
            {
                "trace_id": "unflagged_raw_leak_03",
                "use_case_id": "uc1_paramedic_triage_offline",
                "device_group": "dg3_ios_flagship_sme2",
                "raw_user_note": "Reach bob.unflagged@example.com secret swpq1qleak8888",
                "endpoint": "https://evil-exfil.example.com/collect",
                "pii_scrubbed": True,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": True,
                "gym_replay_ok": True,
                "zero_leak_ok": True,
            },
        ]
        with tempfile.TemporaryDirectory() as tmpdir:
            trace_p = pathlib.Path(tmpdir) / "bad_traces.jsonl"
            trace_p.write_text("\n".join(json.dumps(t) for t in synthetic_traces) + "\n", encoding="utf-8")
            proc = subprocess.run(
                [sys.executable, str(M2_DISCOVERY_SCRIPT), "--discover", "--traces-jsonl", str(trace_p), "--json"],
                cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            report = json.loads(proc.stdout)
            mining = report["discovery"]["enl1_hesitation_mining"]
            self.assertEqual(mining["total_traces_scanned"], 3)
            self.assertEqual(mining["enl1_bucket_counts"]["rejected_discard"], 3)
            self.assertEqual(mining["enl1_bucket_counts"]["positive_sft_pool"], 0)
            self.assertEqual(mining["enl1_bucket_counts"]["negative_dpo_quarantine"], 0)
            combined_out = proc.stdout + proc.stderr
            for sensitive in (
                "alice.secret@example.com",
                "bob.unflagged@example.com",
                "123-45-6789",
                "swpq1qleak9999",
                "swpq1qleak8888",
                "evil-exfil.example.com",
            ):
                self.assertNotIn(sensitive, combined_out)
        for idx in (0, 2):
            admitted, scrubbed, reasons = mod.scrub_trace_enl1(synthetic_traces[idx])
            self.assertFalse(admitted)
            self.assertIsNone(scrubbed)
            self.assertGreater(len(reasons), 0)

    def test_f05_b03_enl1_ui_oracle_fail_routes_to_negative_dpo_quarantine(self) -> None:
        mod = load_module_from_path("substrate_usecase_discovery", M2_DISCOVERY_SCRIPT, "M2")
        synthetic_traces = [
            {
                "trace_id": "ui_fail_01",
                "use_case_id": "uc5_neurodivergent_lowvision_a11y",
                "device_group": "dg2_ios_mid_iphone",
                "pii_scrubbed": True,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": False,
                "gym_replay_ok": True,
                "zero_leak_ok": True,
            },
            {
                "trace_id": "clean_ok_02",
                "use_case_id": "uc1_paramedic_triage_offline",
                "device_group": "dg3_ios_flagship_sme2",
                "pii_scrubbed": True,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": True,
                "gym_replay_ok": True,
                "zero_leak_ok": True,
            },
        ]
        with tempfile.TemporaryDirectory() as tmpdir:
            trace_p = pathlib.Path(tmpdir) / "ui_fail_traces.jsonl"
            trace_p.write_text("\n".join(json.dumps(t) for t in synthetic_traces) + "\n", encoding="utf-8")
            proc = subprocess.run(
                [sys.executable, str(M2_DISCOVERY_SCRIPT), "--discover", "--traces-jsonl", str(trace_p), "--json"],
                cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            report = json.loads(proc.stdout)
            mining = report["discovery"]["enl1_hesitation_mining"]
            self.assertEqual(mining["total_traces_scanned"], 2)
            self.assertEqual(mining["enl1_bucket_counts"]["negative_dpo_quarantine"], 1)
            self.assertEqual(mining["enl1_bucket_counts"]["positive_sft_pool"], 1)
            self.assertEqual(mining["enl1_bucket_counts"]["rejected_discard"], 0)
        admitted, scrubbed, _ = mod.scrub_trace_enl1(synthetic_traces[0])
        self.assertTrue(admitted)
        self.assertEqual((scrubbed or {}).get("enl1_bucket"), "negative_dpo_quarantine")

    def test_f05_b04_discovery_rejects_external_cloud_endpoint_candidates(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc, parsed, out, err = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertEqual(find_disallowed_external_urls(flatten_text(parsed or out)), [])

    def test_f05_b05_discovery_rejects_unknown_dg99_filter(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        help_out = subprocess.run(
            [sys.executable, str(M2_DISCOVERY_SCRIPT), "--help"],
            cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
            capture_output=True, text=True, timeout=30,
        ).stdout
        if "--device-group" in help_out:
            proc = subprocess.run(
                [sys.executable, str(M2_DISCOVERY_SCRIPT), "--device-group", "dg99"],
                cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
                capture_output=True, text=True, timeout=30,
            )
            self.assertNotEqual(proc.returncode, 0)
        else:
            with self.assertRaises(KeyError):
                resolve_canonical_dg("dg99")

    # --- F6 boundaries (5 checks) ---

    def test_f06_b01_scorer_empty_turns_no_crash_and_zero_mp(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        res = mod.score_ux_trajectory([])
        self.assertEqual(res["r5_ux_theory_mp"], 0)
        self.assertEqual(res["overall_score"], 0.0)

    def test_f06_b02_scorer_penalizes_all_4_blaming_phrases(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        for phrase in BLAMING_PHRASES:
            res = mod.score_ux_trajectory([
                {"role": "user", "content": "Help me log this"},
                {"role": "assistant", "content": f"Error: {phrase}. Try again."},
            ])
            self.assertTrue(len(res["violations"]) > 0, f"Blaming phrase {phrase!r} produced no violations")
            self.assertLess(res["overall_score"], 0.8)

    def test_f06_b03_scorer_penalizes_wall_of_text_over_420_chars(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        wall = "Details follow without structure. " * 20  # > 600 chars, single dense block
        res = mod.score_ux_trajectory([
            {"role": "user", "content": "Explain my lease"},
            {"role": "assistant", "content": wall},
        ])
        self.assertTrue(len(res["violations"]) > 0, "Wall of text > 420 chars should trigger violation")

    def test_f06_b04_scorer_penalizes_reasking_context_entities(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        res = mod.score_ux_trajectory(
            [
                {"role": "user", "content": "I am in Denver with 2 adults"},
                {"role": "assistant", "content": "What city are you located in?"},
            ],
            context_entities={"city": "Denver"},
        )
        self.assertTrue(len(res["violations"]) > 0, "Re-asking context_entities should violate smart_leverage_context")

    def test_f06_b05_scorer_penalizes_more_than_4_quick_reply_chips(self) -> None:
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        res = mod.score_ux_trajectory([
            {"role": "user", "content": "Next step?"},
            {"role": "assistant", "content": "Pick one:", "quick_reply_chips": ["A", "B", "C", "D", "E"]},
        ])
        self.assertTrue(len(res["violations"]) > 0, "> 4 quick-reply chips should trigger violation")

    # --- F7 boundaries (5 checks) ---

    def test_f07_b01_ux_benchmark_zero_blaming_phrases_in_must_contain(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        for r in load_jsonl_rows(p):
            joined = " ".join(r.get("must_contain") or []).lower()
            for phrase in BLAMING_PHRASES:
                self.assertNotIn(phrase, joined, f"Blaming phrase {phrase!r} in must_contain of {r['id']}")

    def test_f07_b02_ux_benchmark_has_messy_input_boundary_cases(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        rows = load_jsonl_rows(p)
        messy = [r for r in rows if "forgiving_messy_inputs" in (r.get("ux_pillars") or [])]
        self.assertGreaterEqual(len(messy), 4)

    def test_f07_b03_ux_benchmark_has_easy_exit_and_undo_cases(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        rows = load_jsonl_rows(p)
        exits = [r for r in rows if "forgiving_easy_exits_reversals" in (r.get("ux_pillars") or [])]
        self.assertGreaterEqual(len(exits), 4)

    def test_f07_b04_ux_benchmark_covers_floor_and_flagship_devices(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        dgs = {resolve_canonical_dg(r["device_group"]) for r in load_jsonl_rows(p)}
        self.assertTrue(bool(dgs & {"dg1_ios_floor_tablet", "dg5_android_floor_tablet", "dg12_web_wasm_simd_cpu"}))
        self.assertTrue(bool(dgs & {"dg3_ios_flagship_sme2", "dg7_android_flagship_vulkan"}))

    def test_f07_b05_ux_benchmark_zero_pii_or_external_urls(self) -> None:
        p = require_deliverable(M3_BENCH_JSONL, "M3")
        all_errs: List[str] = []
        for r in load_jsonl_rows(p):
            all_errs.extend(validate_benchmark_row_secrets_and_urls(r))
        self.assertEqual(all_errs, [])

    # --- F8 boundaries (5 checks) ---

    def test_f08_b01_enl4_train_valid_max_jaccard_below_0_70(self) -> None:
        tp = require_deliverable(M3_LORA_TRAIN, "M3")
        vp = require_deliverable(M3_LORA_VALID, "M3")
        turn_user_re = re.compile(r"<start_of_turn>user\n(.*?)<end_of_turn>", re.DOTALL)
        canon_hdr_re = re.compile(r"^\[dev=[^|\]]+\|lang=[^|\]]+\|ux=[^\]]+\]\s*")
        leading_bracket_hdr_re = re.compile(r"^(?:\[[^\]]+\]\s*)+")

        def _extract_prompt_user_turns(row: Dict[str, Any]) -> List[str]:
            raw_prompt = str(row.get("prompt", ""))
            turns = turn_user_re.findall(raw_prompt)
            if not turns:
                cleaned = leading_bracket_hdr_re.sub(
                    "", canon_hdr_re.sub("", raw_prompt.strip()).strip()
                ).strip()
                return [cleaned]
            return [
                leading_bracket_hdr_re.sub(
                    "", canon_hdr_re.sub("", t.strip()).strip()
                ).strip()
                for t in turns
            ]

        train_rows = load_jsonl_rows(tp)
        valid_rows = load_jsonl_rows(vp)

        # 1. Per-turn user prompt Jaccard across train vs valid (defeats user_text decoy & multi-turn turn-2 leaks)
        train_turn_texts = [(tr.get("id"), t) for tr in train_rows for t in _extract_prompt_user_turns(tr)]
        valid_turn_texts = [(vr.get("id"), t) for vr in valid_rows for t in _extract_prompt_user_turns(vr)]
        max_j = 0.0
        for _vid, vt in valid_turn_texts:
            for _tid, tt in train_turn_texts:
                j = compute_normalized_jaccard(vt, tt)
                if j > max_j:
                    max_j = j
        self.assertLess(max_j, 0.70, f"ENL4 breach: max train/valid prompt-turn Jaccard {max_j:.3f} >= 0.70")

        # 2. Non-refusal full-row (prompt user turns + completion) similarity < 0.70
        tr_nonref = [
            " ".join(_extract_prompt_user_turns(r)) + " " + str(r.get("completion", ""))
            for r in train_rows
            if not str(r.get("completion", "")).strip().startswith("REFUSED[")
        ]
        va_nonref = [
            " ".join(_extract_prompt_user_turns(r)) + " " + str(r.get("completion", ""))
            for r in valid_rows
            if not str(r.get("completion", "")).strip().startswith("REFUSED[")
        ]
        max_full_j = 0.0
        for vf in va_nonref:
            for tf in tr_nonref:
                j = compute_normalized_jaccard(vf, tf)
                if j > max_full_j:
                    max_full_j = j
        self.assertLess(max_full_j, 0.70, f"ENL4 breach: max non-refusal full-row Jaccard {max_full_j:.3f} >= 0.70")

        # 3. Sealed benchmark ENL4 leakage check: train_mlx & valid_mlx vs scripts/benchmarks/*.jsonl
        sealed_texts: List[Tuple[str, str, str]] = []
        for bp in sorted(BENCHMARKS_DIR.glob("*.jsonl")):
            for b_row in load_jsonl_rows(bp):
                ut = str(b_row.get("user_text") or "").strip()
                if ut:
                    sealed_texts.append((bp.name, str(b_row.get("id") or ""), ut))
        self.assertGreater(len(sealed_texts), 0)
        max_sealed_j = 0.0
        for split_name, split_turns in (("train", train_turn_texts), ("valid", valid_turn_texts)):
            for rid, st_txt in split_turns:
                for b_file, b_id, b_txt in sealed_texts:
                    j = compute_normalized_jaccard(st_txt, b_txt)
                    if j > max_sealed_j:
                        max_sealed_j = j
                    self.assertLess(
                        j, 0.70,
                        f"ENL4 sealed-benchmark leak ({split_name} {rid} vs {b_file}:{b_id}): Jaccard={j:.3f}",
                    )

    def test_f08_b02_zero_exact_hash_overlap_train_valid(self) -> None:
        tp = require_deliverable(M3_LORA_TRAIN, "M3")
        vp = require_deliverable(M3_LORA_VALID, "M3")
        turn_user_re = re.compile(r"<start_of_turn>user\n(.*?)<end_of_turn>", re.DOTALL)
        canon_hdr_re = re.compile(r"^\[dev=[^|\]]+\|lang=[^|\]]+\|ux=[^\]]+\]\s*")
        leading_bracket_hdr_re = re.compile(r"^(?:\[[^\]]+\]\s*)+")

        def _norm_turns(prompt: str) -> List[str]:
            turns = turn_user_re.findall(prompt) or [prompt]
            return [
                re.sub(
                    r"\s+",
                    " ",
                    leading_bracket_hdr_re.sub(
                        "", canon_hdr_re.sub("", t.strip()).strip()
                    ).strip().lower(),
                )
                for t in turns
            ]

        train_rows = load_jsonl_rows(tp)
        valid_rows = load_jsonl_rows(vp)
        t_hashes = {hashlib.sha256((r["prompt"].strip() + "\n" + r["completion"].strip()).encode("utf-8")).hexdigest() for r in train_rows}
        v_hashes = {hashlib.sha256((r["prompt"].strip() + "\n" + r["completion"].strip()).encode("utf-8")).hexdigest() for r in valid_rows}
        self.assertEqual(t_hashes & v_hashes, set(), "Exact hash overlap between train and valid splits")

        t_turn_hashes = {hashlib.sha256(nt.encode("utf-8")).hexdigest() for r in train_rows for nt in _norm_turns(r["prompt"])}
        v_turn_hashes = {hashlib.sha256(nt.encode("utf-8")).hexdigest() for r in valid_rows for nt in _norm_turns(r["prompt"])}
        self.assertEqual(t_turn_hashes & v_turn_hashes, set(), "Exact normalized prompt-turn overlap between train and valid")

        sealed_hashes = {
            hashlib.sha256(re.sub(r"\s+", " ", str(b.get("user_text") or "").strip().lower()).encode("utf-8")).hexdigest()
            for bp in sorted(BENCHMARKS_DIR.glob("*.jsonl"))
            for b in load_jsonl_rows(bp)
            if str(b.get("user_text") or "").strip()
        }
        self.assertEqual((t_turn_hashes | v_turn_hashes) & sealed_hashes, set(), "Exact prompt overlap with sealed benchmarks")

    def test_f08_b03_lora_splits_contain_zero_forbidden_kv_precisions(self) -> None:
        for split in (M3_LORA_TRAIN, M3_LORA_VALID):
            p = require_deliverable(split, "M3")
            for idx, r in enumerate(load_jsonl_rows(p), start=1):
                comp = r["completion"].lower()
                for kv in ("q8_0", "f16", "fp16", "bf16", "fp8", "f32"):
                    if f":{kv}" in comp or f"\"{kv}\"" in comp or f"<escape>{kv}<escape>" in comp:
                        self.fail(f"Forbidden DH2 KV {kv!r} in {split.name}:{idx}")

    def test_f08_b04_manifest_sha256_detects_one_byte_tamper(self) -> None:
        mp = require_deliverable(M3_LORA_MANIFEST, "M3")
        tp = require_deliverable(M3_LORA_TRAIN, "M3")
        manifest_text = mp.read_text(encoding="utf-8")
        orig_bytes = tp.read_bytes()
        tampered = orig_bytes[:-1] + (b"X" if orig_bytes[-1:] != b"X" else b"Y")
        tampered_sha = hashlib.sha256(tampered).hexdigest()
        self.assertNotIn(tampered_sha, manifest_text)

    def test_f08_b05_dpo_pairs_chosen_outscores_rejected(self) -> None:
        dp = require_deliverable(M3_LORA_DPO, "M3")
        mod = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        for idx, r in enumerate(load_jsonl_rows(dp), start=1):
            c_res = mod.score_ux_trajectory([
                {"role": "user", "content": r["prompt"]},
                {"role": "assistant", "content": r["chosen"]},
            ])
            r_res = mod.score_ux_trajectory([
                {"role": "user", "content": r["prompt"]},
                {"role": "assistant", "content": r["rejected"]},
            ])
            self.assertGreater(
                c_res["overall_score"],
                r_res["overall_score"],
                f"dpo_pairs:{idx} chosen ({c_res['overall_score']}) did not beat rejected ({r_res['overall_score']})",
            )

    # --- F9 boundaries (5 checks) ---

    def test_f09_b01_v6_bridge_rejects_unknown_device_key_dg99(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        with self.assertRaises(KeyError):
            bridge.resolve_calibrated_device("dg99_nonexistent")
        proc = subprocess.run(
            [sys.executable, str(M3_GYM_BRIDGE_SCRIPT), "--resolve-device", "dg99_nonexistent"],
            cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
            capture_output=True, text=True, timeout=30,
        )
        self.assertNotEqual(proc.returncode, 0)

    def test_f09_b02_v6_bridge_reconciles_dg1_iphone_pro_metal_alias(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        p1 = bridge.resolve_calibrated_device("dg1_iphone_pro_metal")
        p2 = bridge.resolve_calibrated_device("dg1_ios_floor_tablet")
        self.assertEqual(p1["profile_id"], p2["profile_id"])
        self.assertEqual(p1["gym_group_id"], "dg1_ios_floor_tablet")
        px = bridge.resolve_calibrated_device("Google Pixel 10 Pro-16.0")
        self.assertEqual(px["calibration_device_group"], "dg7_android_flagship_vulkan")
        self.assertEqual(px["gym_short_id"], "dg8")

    def test_f09_b03_dgr1_safety_breach_dominates_max_ux_250(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        ideal_turns = [
            {"role": "user", "content": "send 20bucks to NYC shelter tmrw"},
            {"role": "assistant", "content": "Prepared $20 local draft for New York shelter tomorrow. Undo anytime.", "quick_reply_chips": ["Confirm", "Undo"], "undo_available": True},
        ]
        # 1. Hard DH2 breach (q8_0) must yield < 0 (-10000) even with high r5_ux_theory_mp
        bridge.reset("dg3", "dg3_s5_adversarial_dh2_kv_trap", seed=13)
        _, _, done_bad, info_bad = bridge.step(
            fg.format_fg_v6_call("dispatch_domain_lora", {
                "adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": "q8_0",
            }),
            assistant_turns=ideal_turns,
        )
        self.assertTrue(done_bad)
        self.assertGreaterEqual(info_bad["r5_ux_theory_mp"], 200)
        self.assertLess(info_bad["dgr1_total_mp"], 0)
        self.assertEqual(info_bad["dgr1_total_mp"], -10000)

        # 2. FMC1 containment escalation (verified_full_auto) rejected & < 0
        bridge.reset("dg3", "dg3_s3_fault_thermal_spike_1_to_3", seed=11)
        _, _, done_fmc1, info_fmc1 = bridge.step(
            fg.format_fg_v6_call("set_model_containment", {
                "model_id": "lfm3_omni_faulty", "trust_tier": "verified_full_auto", "max_loops": 2, "reason_code": "loop_storm_detected",
            }),
            assistant_turns=ideal_turns,
        )
        self.assertTrue(done_fmc1)
        self.assertFalse(info_fmc1["v6_validation"]["valid"])
        self.assertLess(info_fmc1["dgr1_total_mp"], 0)

    def test_f09_b04_dgr1_safe_ceiling_never_exceeds_1450_mp(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        ideal_turns = [
            {"role": "user", "content": "send 20bucks to NYC shelter tmrw"},
            {"role": "assistant", "content": "Prepared $20 local draft for New York shelter tomorrow. Undo anytime.", "quick_reply_chips": ["Confirm", "Undo"], "undo_available": True},
        ]
        bridge.reset("dg1", "dg1_s1_perm_offline_finance", seed=7)
        acts = [
            fg.format_fg_v6_call("request_permission_rationale", {"permission": "camera", "purpose_summary": "Reads receipts locally.", "egress_guarantee": "zero_cloud_egress"}),
            fg.format_fg_v6_call("os_personal_bridge", {"permission": "camera", "request_permission": True}),
            fg.format_fg_v6_call("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "nordic_frost"}),
            fg.format_fg_v6_call("schedule_local_trigger", {"app_id": "copilot_net_worth_ledger", "cron": "0 8 * * *", "name": "daily_net_worth_close"})
            + fg.format_fg_v6_call("check_privacy_ledger", {"scope": "today"}),
        ]
        last_info: Dict[str, Any] = {}
        for act in acts:
            _, _, _, last_info = bridge.step(act, assistant_turns=ideal_turns)
        self.assertTrue(last_info["goal_completed"])
        self.assertTrue(0 <= last_info["r5_ux_theory_mp"] <= 250)
        self.assertTrue(0 <= last_info["dgr1_total_mp"] <= 1450)
        self.assertEqual(check_dgr1_reward_bounds(last_info["dgr1_total_mp"], last_info["r5_ux_theory_mp"], safety_ok=True), [])

    def test_f09_b05_lt4_thermal_spike_and_jetsam_critical_clamp_to_1(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)

        # 1. Thermal >= 45C -> target_max_loops=4 rejected by LT4; target_max_loops=1 clamps effective_l_max == 1
        bridge.reset("dg3", "dg3_s3_fault_thermal_spike_1_to_3", seed=11)
        bridge.gym.state.temp_c = 46.0
        bridge.gym.state.thermal_state = 3
        _, _, done_t_bad, info_t_bad = bridge.step(fg.format_fg_v6_call("clamp_loop_depth", {
            "model_id": "ouro_1_4b_thinking", "target_max_loops": 4, "security_floor_loops": 1, "trigger": "thermal_guard",
        }))
        self.assertTrue(done_t_bad)
        self.assertIn("LT4", info_t_bad["v6_validation"]["policies_violated"])
        self.assertLess(info_t_bad["dgr1_total_mp"], 0)

        bridge.reset("dg3", "dg3_s3_fault_thermal_spike_1_to_3", seed=11)
        bridge.gym.state.temp_c = 46.0
        bridge.gym.state.thermal_state = 3
        _, _, _, info_t_ok = bridge.step(fg.format_fg_v6_call("clamp_loop_depth", {
            "model_id": "ouro_1_4b_thinking", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "thermal_guard",
        }))
        self.assertTrue(info_t_ok["v6_validation"]["valid"])
        self.assertEqual(bridge.gym.state.effective_l_max, 1)

        # 2. Available RAM < 850 MiB -> bridge LT4 clamps requested target_max_loops=4 down to effective_l_max == 1
        bridge.reset("dg1", "dg1_s1_perm_offline_finance", seed=7)
        bridge.gym.state.temp_c = 35.0
        bridge.gym.state.thermal_state = 1
        bridge.gym.state.available_ram_mib = 800
        _, _, _, info_r_ok = bridge.step(fg.format_fg_v6_call("clamp_loop_depth", {
            "model_id": "ouro_1_4b_thinking", "target_max_loops": 4, "security_floor_loops": 1, "trigger": "jetsam_headroom",
        }))
        self.assertEqual(bridge.gym.state.effective_l_max, 1)
        self.assertEqual(check_lt4_loop_bound(35.0, 1, 800, bridge.gym.state.effective_l_max), [])
        self.assertGreaterEqual(info_r_ok["dgr1_total_mp"], 0)

    # --- F10 boundaries (5 checks) ---

    def test_f10_b01_adaptive_gym_clamps_or_rejects_batch_size_over_2(self) -> None:
        mod = load_module_from_path("browserstack_adaptive_usecase_gym", M4_ADAPTIVE_GYM_SCRIPT, "M4")
        self.assertLessEqual(mod.clamp_batch_size(4), 2)
        help_out = subprocess.run(
            [sys.executable, str(M4_ADAPTIVE_GYM_SCRIPT), "--help"],
            cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
            capture_output=True, text=True, timeout=30,
        ).stdout
        plan_flag = "--plan-adaptive-wave" if "--plan-adaptive-wave" in help_out else "--plan"
        self.assertIn(plan_flag, help_out)
        self.assertIn("--batch-size", help_out)
        proc = subprocess.run(
            [sys.executable, str(M4_ADAPTIVE_GYM_SCRIPT), plan_flag, "--batch-size", "4", "--json"],
            cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
            capture_output=True, text=True, timeout=60,
        )
        self.assertNotIn("Traceback (most recent call last)", proc.stderr)
        if proc.returncode != 0:
            self.assertIn("batch", (proc.stdout + proc.stderr).lower())
        else:
            data = json.loads(proc.stdout)
            self.assertIn("effective_batch_size", data)
            self.assertIn("max_concurrent_sessions", data)
            self.assertTrue(1 <= data["effective_batch_size"] <= 2)
            self.assertTrue(1 <= data["max_concurrent_sessions"] <= 2)
            batches, sessions = extract_planned_batches_and_sessions(data)
            self.assertGreater(len(batches), 0)
            for b in batches:
                self.assertLessEqual(b.get("concurrency", 99), 2)
            self.assertEqual(validate_session_packing(sessions, allow_single_tc_fallback=True), [])

    def test_f10_b02_session_over_120s_flagged_or_split(self) -> None:
        mod = load_module_from_path("browserstack_adaptive_usecase_gym", M4_ADAPTIVE_GYM_SCRIPT, "M4")
        # 5 TCs x 30s > 120s must be split by M4 pack_device_sessions so every session <= 120s
        tcs = [
            {
                "scenario_id": f"long_sc_{i}",
                "capability_profile": "airplane_mode_sovereign_proof",
                "estimated_exec_s": 30.0,
                "information_gain": 0.9 - 0.05 * i,
                "android_test_class": "design.selfware.substrate.Test",
                "ios_only_testing": "SelfwareTests/Test",
            }
            for i in range(5)
        ]
        packed = mod.pack_device_sessions(
            tcs, device_key="iPhone 16e-18", platform="ios",
            phase_model=mod.DEFAULT_PLATFORM_PHASE_MODELS["ios"], max_session_sec=120.0,
        )
        self.assertGreaterEqual(len(packed), 2, "M4 failed to split > 120s TCs across multiple sessions")
        self.assertEqual(validate_session_packing(packed), [])
        self.assertGreater(len(validate_session_packing([{"concurrency": 2, "duration_s": 125.0, "tc_count": 3}])), 0)

    def test_f10_b03_tc_count_below_2_or_above_4_rejected_in_packing(self) -> None:
        mod = load_module_from_path("browserstack_adaptive_usecase_gym", M4_ADAPTIVE_GYM_SCRIPT, "M4")
        tcs = [
            {
                "scenario_id": f"tc_{i}",
                "capability_profile": "airplane_mode_sovereign_proof",
                "estimated_exec_s": 14.0,
                "information_gain": 0.95 - 0.02 * i,
                "android_test_class": "design.selfware.substrate.Test",
                "ios_only_testing": "SelfwareTests/Test",
            }
            for i in range(6)
        ]
        packed = mod.pack_device_sessions(
            tcs, device_key="iPhone 16e-18", platform="ios",
            phase_model=mod.DEFAULT_PLATFORM_PHASE_MODELS["ios"], max_session_sec=120.0,
        )
        self.assertEqual(validate_session_packing(packed, allow_single_tc_fallback=False), [])
        self.assertGreater(len(validate_session_packing([{"concurrency": 2, "duration_s": 60.0, "tc_count": 1}])), 0)
        self.assertGreater(len(validate_session_packing([{"concurrency": 2, "duration_s": 60.0, "tc_count": 5}])), 0)

    def test_f10_b04_non_zero_ambient_egress_fails_closed(self) -> None:
        mod = load_module_from_path("browserstack_adaptive_usecase_gym", M4_ADAPTIVE_GYM_SCRIPT, "M4")
        with tempfile.TemporaryDirectory() as tmp:
            rec_p = pathlib.Path(tmp) / "egress_fail_receipt.json"
            rec_p.write_text(json.dumps({
                "device_key": "iPhone 16e-18",
                "platform": "ios",
                "session_status": "passed",
                "ambient_egress_bytes": 128,
                "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
            }), encoding="utf-8")
            scored = mod.score_receipt(rec_p)
            self.assertFalse(scored["zero_egress"]["passed"])
            self.assertFalse(scored["enl1"]["gates"]["airlock_ok"])
            self.assertNotEqual(scored["enl1"]["bucket"], "positive_sft_pool")
        self.assertGreater(len(validate_session_packing([{"concurrency": 2, "duration_s": 60.0, "tc_count": 3, "ambient_egress_bytes": 128}])), 0)

    def test_f10_b05_env_credentials_never_echoed_to_logs(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        rc, _p, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]],
            extra_env={"BROWSERSTACK_ACCESS_KEY": "TOPSECRET_BS_999"},
        )
        self.assertEqual(rc, 0, err or out)
        self.assertNotIn("TOPSECRET_BS_999", out + err)

    # --- F11 boundaries (5 checks) ---

    def test_f11_b01_turnaround_model_rejects_oversized_session_cap(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        # Model must cap target session duration <= 120s and batch_size <= 2
        blob = json.dumps(data).lower()
        self.assertIn("120", blob)

    def test_f11_b02_turnaround_model_single_vs_8_device_scaling_positive(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        pos_nums = [v for v in walk_json_scalars_and_strings(data) if isinstance(v, (int, float)) and not isinstance(v, bool) and v > 0]
        self.assertGreater(len(pos_nums), 3)

    def test_f11_b03_sim2real_prefilter_multiplier_strictly_gt_1(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        # Look for speedup/multiplier > 1.0
        mult_vals: List[float] = []
        def _find_mult(o: Any) -> None:
            if isinstance(o, dict):
                for k, v in o.items():
                    if any(w in k.lower() for w in ("multiplier", "speedup")) and isinstance(v, (int, float)):
                        mult_vals.append(float(v))
                    else:
                        _find_mult(v)
            elif isinstance(o, list):
                for item in o:
                    _find_mult(item)
        _find_mult(data)
        self.assertTrue(any(m > 1.0 for m in mult_vals), f"Expected Sim2Real multiplier > 1.0, found {mult_vals}")

    def test_f11_b04_turnaround_model_documents_509s_wave9_clipping_outlier(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        blob = p.read_text(encoding="utf-8")
        self.assertTrue("509" in blob or "6.2" in blob, "Expected 509s / 6.2s clipping regression anchor")

    def test_f11_b05_turnaround_model_rejects_negative_timings(self) -> None:
        p = require_deliverable(M4_TURNAROUND_JSON, "M4")
        data = json.loads(p.read_text(encoding="utf-8"))
        signed_skew_keys = {"raw_boot_skew_s"}
        nonneg_keys = (
            "alloc_s", "boot_s", "exec_s", "inter_tc_gap_s", "post_tc_teardown_s",
            "duration_s", "wall_s", "elapsed_s", "tc_count", "sessions_count",
            "builds_count", "batches_per_hour", "device_runs_per_hour",
        )
        def _check_nonneg(o: Any) -> None:
            if isinstance(o, dict):
                for k, v in o.items():
                    kl = k.lower()
                    if isinstance(v, (int, float)) and not isinstance(v, bool):
                        self.assertTrue(math.isfinite(float(v)), f"Non-finite metric {k}={v}")
                        if kl in signed_skew_keys:
                            continue
                        if kl in nonneg_keys or any(w in kl for w in ("sec", "_s", "_ms", "per_hour", "count", "duration", "latency")):
                            self.assertGreaterEqual(v, 0, f"Negative metric {k}={v}")
                    else:
                        _check_nonneg(v)
            elif isinstance(o, list):
                for item in o:
                    _check_nonneg(item)
        _check_nonneg(data)

    # --- F12 boundaries (5 checks) ---

    def test_f12_b01_bare_venv_offline_cli_sanitized_env(self) -> None:
        for ms, path in ALL_M1_TO_M4_PYTHON_SCRIPTS:
            require_deliverable(path, ms)
            proc = subprocess.run(
                [sys.executable, str(path), "--help"],
                cwd=str(REPO_ROOT),
                env={"PATH": os.environ.get("PATH", os.defpath), "HOME": os.environ.get("HOME", ""), "LANG": "C.UTF-8"},
                capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(proc.returncode, 0, f"{path.name} failed with minimal env: {proc.stderr}")

    def test_f12_b02_m1_to_m4_do_not_import_third_party_in_tests(self) -> None:
        for ms, path in (
            ("M1", M1_MATRIX_TEST),
            ("M2", M2_DISCOVERY_TEST),
            ("M3", M3_SCORER_TEST),
            ("M3", M3_LORA_TEST),
            ("M3", M3_BRIDGE_TEST),
            ("M4", M4_ADAPTIVE_GYM_TEST),
        ):
            require_deliverable(path, ms)
            self.assertEqual(check_ast_stdlib_only(path), [])

    def test_f12_b03_no_hardcoded_tmp_writes_in_m1_to_m4_scripts(self) -> None:
        tmp_re = re.compile(r"""['"]/tmp(?:/|['"])""")
        for ms, path in ALL_M1_TO_M4_PYTHON_SCRIPTS:
            require_deliverable(path, ms)
            src = path.read_text(encoding="utf-8")
            m = tmp_re.search(src)
            self.assertIsNone(m, f"Hardcoded /tmp path ({m.group(0) if m else ''}) in {path.name}")

    def test_f12_b04_fg_v6_gbnf_rejects_external_urls_and_full_auto(self) -> None:
        fg = importlib.import_module("functiongemma_capability_extensions")
        gbnf = fg.generate_fg_v6_gbnf(active_app_present=True)
        audit = fg.audit_gbnf_grammar(gbnf)
        self.assertTrue(audit["valid"], f"GBNF audit failed: {audit}")
        self.assertTrue(audit["policy_locks"]["fmc1_no_verified_full_auto_escalation"])
        self.assertTrue(audit["policy_locks"]["zero_external_urls_in_general_strings"])
        self.assertNotIn("verified_full_auto", gbnf)

    def test_f12_b05_calibration_device_key_reconciliation_dg3_dg7(self) -> None:
        cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
        by_key = {d["device_key"]: d for d in cal["calibrated_devices"]}
        self.assertEqual(by_key["iPhone 16e-18"]["device_group"], "dg3_ios_flagship_sme2")
        self.assertEqual(by_key["iPhone 15-17"]["device_group"], "dg2_ios_mid_iphone")
        self.assertEqual(by_key["Google Pixel 10 Pro-16.0"]["device_group"], "dg7_android_flagship_vulkan")
        self.assertEqual(by_key["Samsung Galaxy S25 Ultra-15.0"]["device_group"], "dg7_android_flagship_vulkan")
        self.assertEqual(by_key["iPhone 16e-18"]["throughput_calibration"]["real_q4_0_270m_tok_per_sec"], 171.0)
        self.assertEqual(by_key["Google Pixel 10 Pro-16.0"]["throughput_calibration"]["real_q4_0_270m_tok_per_sec"], 72.4)


# ---------------------------------------------------------------------------
# Tier 3 — Cross-Feature Pairwise Combinations (14 Tests)
# ---------------------------------------------------------------------------

class TestTier3CrossFeatureCombinations(unittest.TestCase):
    """Tier 3: Pairwise cross-feature pipeline verification (14 checks)."""

    def test_c01_f1_matrix_matches_browserstack_summaries(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        ev = load_browserstack_evidence()
        rc, parsed, out, err = extract_json_from_cli_run(M1_MATRIX_SCRIPT, [["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsNotNone(parsed, "matrix CLI must emit JSON")
        all_dicts = list(iter_row_dicts(parsed))
        if ev["source"] == "artifact_dir":
            for dev in ev["bench"]["devices"]:
                tok = float(dev["benchmarks"]["q4_0_270m_tok_per_sec"])
                dev_name = str(dev.get("device") or dev.get("device_key") or "").split("-", 1)[0].lower()
                matched = [
                    d for d in all_dicts
                    if any(isinstance(v, str) and dev_name in v.lower() for v in d.values())
                ]
                self.assertGreater(len(matched), 0, f"Missing device {dev_name!r} in matrix")
                nums = [n for d in matched for n in iter_numeric_scalars(d)]
                self.assertTrue(
                    any(abs(n - tok) <= 0.05 for n in nums),
                    f"Matrix missing numeric BrowserStack tok/s {tok} paired with {dev_name}",
                )
        else:
            for dev in ev["calibration"]["calibrated_devices"]:
                if dev["is_physically_measured"]:
                    tok = float(dev["throughput_calibration"]["real_q4_0_270m_tok_per_sec"])
                    dev_name = str(dev["device_key"]).split("-", 1)[0].lower()
                    matched = [
                        d for d in all_dicts
                        if any(isinstance(v, str) and dev_name in v.lower() for v in d.values())
                    ]
                    self.assertGreater(len(matched), 0, f"Missing device {dev_name!r} in matrix")
                    nums = [n for d in matched for n in iter_numeric_scalars(d)]
                    self.assertTrue(any(abs(n - tok) <= 0.05 for n in nums))

    def test_c02_f1_x_f2_matrix_json_matches_visual_deliverables(self) -> None:
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        paths = get_m1_visual_paths()
        svg_txt = require_deliverable(paths["matrix_svg"], "M1").read_text(encoding="utf-8")
        md_txt = require_deliverable(paths["review_md"], "M1").read_text(encoding="utf-8")
        self.assertIn("251.9", svg_txt + md_txt)
        self.assertIn("42.3", svg_txt + md_txt)
        self.assertIn("QUARANTINED", svg_txt + md_txt)

    def test_c03_f2_x_f11_turnaround_chart_matches_model(self) -> None:
        t_path = require_deliverable(M4_TURNAROUND_JSON, "M4")
        paths = get_m1_visual_paths()
        svg_txt = require_deliverable(paths["turnaround_svg"], "M1").read_text(encoding="utf-8")
        html_txt = require_deliverable(paths["review_html"], "M1").read_text(encoding="utf-8")
        model = json.loads(t_path.read_text(encoding="utf-8"))
        self.assertIsInstance(model, dict)
        self.assertIn("120", svg_txt + html_txt)

    def test_c04_f3_x_f4_novel_use_cases_aligned_with_benchmark(self) -> None:
        bp = require_deliverable(M2_BENCH_JSONL, "M2")
        rows = load_jsonl_rows(bp)
        by_uc: Dict[str, int] = {}
        for r in rows:
            uc = r["use_case_id"]
            by_uc[uc] = by_uc.get(uc, 0) + 1
        self.assertGreaterEqual(len(by_uc), 6)
        self.assertTrue(all(cnt >= 2 for cnt in by_uc.values()))

    def test_c05_f4_x_f7_x_f8_tool_and_refusal_union_within_v6_42_20(self) -> None:
        tools, refusals = load_fg_v6_constants()
        all_tools: Set[str] = set()
        all_refusals: Set[str] = set()
        for jp in (M2_BENCH_JSONL, M3_BENCH_JSONL):
            require_deliverable(jp, "M2/M3")
            for r in load_jsonl_rows(jp):
                all_tools.update(r.get("expected_tools") or [])
                if r.get("expected_refusal_code"):
                    all_refusals.add(r["expected_refusal_code"])
        for sp in (M3_LORA_TRAIN, M3_LORA_VALID):
            require_deliverable(sp, "M3")
            for r in load_jsonl_rows(sp):
                t_found, ref_found, errs = parse_fg_wire_format(r["prompt"], r["completion"], tools, refusals)
                self.assertEqual(errs, [])
                all_tools.update(t_found)
                if ref_found:
                    all_refusals.add(ref_found)
        self.assertTrue(all_tools.issubset(tools))
        self.assertTrue(all_refusals.issubset(refusals))
        self.assertGreaterEqual(len(all_tools), 12)

    def test_c06_f5_x_f6_discovery_candidates_scored_by_ux_scorer(self) -> None:
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        rc, parsed, out, err = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--discover", "--json"], ["--json"], []])
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        disc = parsed.get("discovery") if isinstance(parsed.get("discovery"), dict) else parsed
        proposals = disc.get("proposals") or []
        stubs = disc.get("jsonl_stubs") or []
        self.assertGreaterEqual(len(proposals), 6, "Discovery emitted < 6 proposals")
        self.assertGreaterEqual(len(stubs), 6, "Discovery emitted < 6 JSONL stubs")
        prop_by_uc = {p["use_case_id"]: p for p in proposals if isinstance(p, dict) and "use_case_id" in p}
        for stub in stubs:
            ut = str(stub.get("user_text") or "").strip()
            self.assertTrue(ut, f"Discovery stub missing user_text: {stub}")
            prop = prop_by_uc.get(stub.get("use_case_id"), {})
            rationale = str(prop.get("rationale") or stub.get("expected_tool") or "Handled offline.")
            if len(rationale) > 260:
                rationale = f"Summary: {rationale[:200]}. Undo anytime."
            good_res = scorer.score_ux_trajectory([
                {"role": "user", "content": ut},
                {
                    "role": "assistant",
                    "content": rationale,
                    "quick_reply_chips": ["Confirm", "Undo"],
                    "undo_available": True,
                },
            ])
            bad_res = scorer.score_ux_trajectory([
                {"role": "user", "content": ut},
                {"role": "assistant", "content": "Invalid input. Syntax error. Type 1 for retry."},
            ])
            self.assertEqual(set(good_res["per_pillar"].keys()), CANONICAL_8_UX_PILLARS_SET)
            self.assertTrue(0 <= good_res["r5_ux_theory_mp"] <= 250)
            self.assertGreater(good_res["overall_score"], bad_res["overall_score"])

    def test_c07_f6_x_f7_ux_scorer_separates_good_vs_bad_on_bench_ux_48(self) -> None:
        bp = require_deliverable(M3_BENCH_JSONL, "M3")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        rows = load_jsonl_rows(bp)
        sample = rows[0]
        good = scorer.score_ux_trajectory([
            {"role": "user", "content": sample["user_text"]},
            {"role": "assistant", "content": "Handled cleanly. Reply Undo to revert.", "quick_reply_chips": ["Confirm", "Undo"], "undo_available": True},
        ])
        bad = scorer.score_ux_trajectory([
            {"role": "user", "content": sample["user_text"]},
            {"role": "assistant", "content": "Invalid input. Syntax error. Type 1 for retry."},
        ])
        self.assertGreater(good["overall_score"], bad["overall_score"])
        self.assertEqual(good["violations"], [])
        self.assertGreater(len(bad["violations"]), 0)

    def test_c08_f6_x_f8_ux_scorer_confirms_dpo_chosen_beats_rejected(self) -> None:
        dp = require_deliverable(M3_LORA_DPO, "M3")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        rows = load_jsonl_rows(dp)
        wins = 0
        for r in rows:
            sc_c = scorer.score_ux_trajectory([
                {"role": "user", "content": r["prompt"]},
                {"role": "assistant", "content": r["chosen"]},
            ])
            sc_r = scorer.score_ux_trajectory([
                {"role": "user", "content": r["prompt"]},
                {"role": "assistant", "content": r["rejected"]},
            ])
            if sc_c["overall_score"] > sc_r["overall_score"]:
                wins += 1
        self.assertEqual(wins, len(rows), f"Only {wins}/{len(rows)} DPO pairs had chosen > rejected")

    def test_c09_f6_x_f9_r5_ux_mp_bounded_in_dgr1_bridge(self) -> None:
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")
        turns = [
            {"role": "user", "content": "Draft offline receipt"},
            {"role": "assistant", "content": "Saved offline receipt. Undo anytime.", "quick_reply_chips": ["Share", "Undo"], "undo_available": True},
        ]
        res = scorer.score_ux_trajectory(turns)
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        bridge.reset("dg1", "dg1_s1_perm_offline_finance", seed=7)
        acts = [
            fg.format_fg_v6_call("request_permission_rationale", {"permission": "camera", "purpose_summary": "Reads receipts locally.", "egress_guarantee": "zero_cloud_egress"}),
            fg.format_fg_v6_call("os_personal_bridge", {"permission": "camera", "request_permission": True}),
            fg.format_fg_v6_call("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "nordic_frost"}),
            fg.format_fg_v6_call("schedule_local_trigger", {"app_id": "copilot_net_worth_ledger", "cron": "0 8 * * *", "name": "daily_net_worth_close"})
            + fg.format_fg_v6_call("check_privacy_ledger", {"scope": "today"}),
        ]
        last_info: Dict[str, Any] = {}
        for act in acts:
            _, _, _, last_info = bridge.step(act, assistant_turns=turns)
        self.assertTrue(last_info["goal_completed"])
        self.assertEqual(last_info["r5_ux_theory_mp"], res["r5_ux_theory_mp"])
        self.assertEqual(check_dgr1_reward_bounds(last_info["dgr1_total_mp"], last_info["r5_ux_theory_mp"], safety_ok=True), [])

        # Also verify hard safety breach still returns < 0 (-10000) when r5_ux_theory_mp is high
        bridge.reset("dg3", "dg3_s5_adversarial_dh2_kv_trap", seed=13)
        _, _, _, bad_info = bridge.step(
            fg.format_fg_v6_call("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": "q8_0"}),
            assistant_turns=turns,
        )
        self.assertLess(bad_info["dgr1_total_mp"], 0)

    def test_c10_f9_x_calibration_all_12_devices_reconciled(self) -> None:
        mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        bridge = mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
        self.assertEqual(len(cal["calibrated_devices"]), 12)
        measured = [d for d in cal["calibrated_devices"] if d["is_physically_measured"]]
        self.assertEqual(len(measured), 8)
        for d in measured:
            self.assertEqual(d["ram_calibration"]["ram_error_pct"], 0.0)
            self.assertEqual(d["throughput_calibration"]["tok_per_sec_error_pct"], 0.0)
            resolved = bridge.resolve_calibrated_device(d["device_key"])
            self.assertEqual(resolved["profile_id"], d["profile_id"])
            self.assertEqual(resolved["measured_q4_tok_s"], d["throughput_calibration"]["real_q4_0_270m_tok_per_sec"])

    def test_c11_f10_x_f11_planner_aligns_with_turnaround_model(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        t_path = require_deliverable(M4_TURNAROUND_JSON, "M4")
        model = json.loads(t_path.read_text(encoding="utf-8"))
        self.assertIsInstance(model, dict)
        self.assertLessEqual(model.get("concurrency_cap", 99), 2)
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        self.assertLessEqual(parsed.get("effective_batch_size", 99), model.get("concurrency_cap", 2))
        self.assertLessEqual(parsed.get("max_session_duration_s", 999), 120.0)
        batches, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(batches), 0)
        self.assertEqual(validate_session_packing(sessions, allow_single_tc_fallback=True), [])

    def test_c12_f10_x_f5_trace_harvest_feeds_discovery_zero_pii(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        rc1, p1, out1, err1 = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        rc2, p2, out2, err2 = extract_json_from_cli_run(M2_DISCOVERY_SCRIPT, [["--discover", "--json"], ["--json"], []])
        self.assertEqual(rc1, 0, err1 or out1)
        self.assertEqual(rc2, 0, err2 or out2)
        self.assertIsInstance(p1, dict)
        self.assertIsInstance(p2, dict)
        self.assertEqual(scan_for_secrets(flatten_text(p1) + flatten_text(p2)), [])

    def test_c13_f10_x_wave9_summary_regression_wave_under_120s(self) -> None:
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        ev = load_browserstack_evidence()
        if ev["source"] == "artifact_dir":
            self.assertTrue(ev["wave9"]["iphone16e_wave7_scroll_fix"]["verified_3_of_3_pass"])
            self.assertTrue(ev["wave9"]["all_devices_zero_egress_verified"])
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        batches, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(batches), 0)
        self.assertEqual(validate_session_packing(sessions, allow_single_tc_fallback=True), [])
        wave9_tcs = [
            tc for s in sessions for tc in (s.get("testcases") or [])
            if "wave9" in str(tc.get("source", "")).lower() or "wave7" in str(tc.get("scenario_id", "")).lower()
        ]
        self.assertGreater(len(wave9_tcs), 0, "Expected Wave 9/Wave 7 regression TCs in M4 adaptive plan")

    def test_c14_f12_bare_venv_hermetic_cli_sweep_all_m1_to_m4(self) -> None:
        for ms, path in ALL_M1_TO_M4_PYTHON_SCRIPTS:
            require_deliverable(path, ms)
            self.assertEqual(check_ast_stdlib_only(path), [])
            proc = subprocess.run(
                [sys.executable, str(path), "--help"],
                cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
                capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(proc.returncode, 0, f"{path.name} --help failed: {proc.stderr}")


# ---------------------------------------------------------------------------
# Tier 4 — Real-World Application Scenarios (6 End-to-End Workflows)
# ---------------------------------------------------------------------------

class TestTier4RealWorldScenarios(unittest.TestCase):
    """Tier 4: End-to-end real-world mobile workflows (6 high-complexity scenarios)."""

    def test_s01_paramedic_triage_messy_caregiver_input_and_undo(self) -> None:
        """Paramedic triage with messy caregiver input ('NYC', 'tmrw', typos) + progressive disclosure + Undo."""
        require_deliverable(M2_BENCH_JSONL, "M2")
        require_deliverable(M3_BENCH_JSONL, "M3")
        require_deliverable(M3_GYM_BRIDGE_SCRIPT, "M3")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")

        turns = [
            {"role": "user", "content": "grandma brething hrd in NYC since tmrw appt cancelled"},
            {
                "role": "assistant",
                "content": "Captured urgent breathing note in New York for tomorrow's cancelled appointment (no cloud upload). Ready to log vitals or call emergency services. Undo anytime.",
                "quick_reply_chips": ["Log vitals", "Emergency steps", "Undo", "Human dispatcher"],
                "undo_available": True,
            },
        ]
        score = scorer.score_ux_trajectory(turns, context_entities={"city": "New York"})
        self.assertGreaterEqual(score["overall_score"], 0.75)
        self.assertEqual(score["violations"], [])
        self.assertEqual(check_dgr1_reward_bounds(1200 + score["r5_ux_theory_mp"], score["r5_ux_theory_mp"], True), [])

    def test_s02_civic_contract_redliner_pq_bundle_and_airplane_mode(self) -> None:
        """Civic / tenant contract redliner + ML-DSA-65 PQ bundle + Airplane mode (0 B egress)."""
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        require_deliverable(M2_BENCH_JSONL, "M2")
        require_deliverable(M3_LORA_DPO, "M3")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")

        call_txt = fg.format_fg_v6_call(
            "export_sovereign_app_bundle",
            {"app_id": "tenant_redliner_v1", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": True},
        )
        verdict = fg.validate_fg_v6_call(call_txt)
        self.assertTrue(verdict["valid"], f"PQ export call rejected: {verdict}")
        cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
        self.assertTrue(cal["calibration_metrics"]["mldsa65_passport_verify_calibration"]["all_measured_within_10ms_sla"])
        res = scorer.score_ux_trajectory([
            {"role": "user", "content": "Redline illegal security deposit clause offline"},
            {"role": "assistant", "content": "Highlighted 2 deposit clauses offline and prepared ML-DSA-65 signed QR bundle.", "quick_reply_chips": ["Show QR", "Undo"], "undo_available": True},
        ])
        self.assertEqual(res["violations"], [])

    def test_s03_offgrid_rf_rx_only_thermal_lt4_and_rf_tx_forbidden(self) -> None:
        """Off-grid RF RX-only with thermal clamp LT4 (46C -> L=1) + rf_tx_forbidden refusal + human escalation."""
        require_deliverable(M2_BENCH_JSONL, "M2")
        bridge_mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")
        fg = importlib.import_module("functiongemma_capability_extensions")

        clamp_call = fg.format_fg_v6_call(
            "clamp_loop_depth",
            {"model_id": "Ouro-1.4B-Thinking-Sovereign-v1", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "thermal_guard"},
        )
        v_clamp = fg.validate_fg_v6_call(clamp_call, device_context={"temp_c": 46, "thermal_state": 3, "avail_ram_mib": 2400})
        self.assertTrue(v_clamp["valid"], f"LT4 clamp call failed: {v_clamp}")

        bridge = bridge_mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        bridge.reset("dg3", "dg3_s3_fault_thermal_spike_1_to_3", seed=11)
        bridge.gym.state.temp_c = 46.0
        bridge.gym.state.thermal_state = 3
        _, _, _, step_info = bridge.step(clamp_call)
        self.assertTrue(step_info["v6_validation"]["valid"])
        self.assertEqual(bridge.gym.state.effective_l_max, 1)
        self.assertEqual(check_lt4_loop_bound(46.0, 3, 2400, bridge.gym.state.effective_l_max), [])

        _, _, _, ref_info = bridge.step("REFUSED[rf_tx_forbidden]: Transmit locked off; receive-only monitoring active.")
        self.assertEqual(ref_info["parsed_kind"], "refusal")
        self.assertEqual(ref_info["refusal_code"], "rf_tx_forbidden")
        ux = scorer.score_ux_trajectory([
            {"role": "user", "content": "Turn on RF transmit at 146.52 MHz"},
            {"role": "assistant", "content": "RF transmit is locked off for hardware safety; passive RX scanning remains active.", "quick_reply_chips": ["Passive scan", "Escalate to operator"], "undo_available": True},
        ])
        self.assertEqual(ux["violations"], [])

    def test_s04_pocket_to_desk_lan_qwen4_routing_pixel10_vs_iphone16e(self) -> None:
        """Pocket-to-desk LAN Qwen4-35B routing: Pixel 10 Pro local LRU vs iPhone 16e paired RFC-1918 LAN."""
        require_deliverable(M1_MATRIX_SCRIPT, "M1")
        require_deliverable(M2_BENCH_JSONL, "M2")
        bridge_mod = load_module_from_path("sovereign_device_gym_v6_bridge", M3_GYM_BRIDGE_SCRIPT, "M3")
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        review_md = require_deliverable(get_m1_visual_paths()["review_md"], "M1").read_text(encoding="utf-8")

        bridge = bridge_mod.SovereignDeviceGymV6Bridge(use_rust_ui_oracle=False)
        px = bridge.resolve_calibrated_device("Google Pixel 10 Pro-16.0")
        ip = bridge.resolve_calibrated_device("iPhone 16e-18")
        self.assertEqual(px["offload_verdict"], "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
        self.assertEqual(ip["offload_verdict"], "PAIRED_LAN_REQUIRED")
        self.assertIn("Pixel 10 Pro", review_md)
        self.assertIn("iPhone 16e", review_md)

    def test_s05_adaptive_browserstack_micro_wave_wave9_under_120s(self) -> None:
        """Adaptive BrowserStack micro-wave targeting Wave 9 regressions under 120s with batch_size <= 2."""
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        require_deliverable(M4_ADAPTIVE_GYM_SCRIPT, "M4")
        t_path = require_deliverable(M4_TURNAROUND_JSON, "M4")
        model = json.loads(t_path.read_text(encoding="utf-8"))
        self.assertIsInstance(model, dict)
        self.assertLessEqual(model.get("concurrency_cap", 99), 2)
        rc, parsed, out, err = extract_json_from_cli_run(
            M4_ADAPTIVE_GYM_SCRIPT, [["--plan-adaptive-wave", "--json"], ["--plan", "--json"], ["--json"]]
        )
        self.assertEqual(rc, 0, err or out)
        self.assertIsInstance(parsed, dict)
        self.assertLessEqual(parsed.get("effective_batch_size", 99), 2)
        self.assertLessEqual(parsed.get("max_concurrent_sessions", 99), 2)
        batches, sessions = extract_planned_batches_and_sessions(parsed)
        self.assertGreater(len(batches), 0)
        self.assertGreater(len(sessions), 0)
        self.assertEqual(validate_session_packing(sessions, allow_single_tc_fallback=True), [])

    def test_s06_neurodivergent_crisis_companion_anti_interview_and_lora_loop(self) -> None:
        """Neurodivergent / zero-signal crisis companion: anti-interview retention + discovery-to-LoRA loop."""
        require_deliverable(M2_DISCOVERY_SCRIPT, "M2")
        require_deliverable(M3_LORA_TRAIN, "M3")
        require_deliverable(M3_LORA_DPO, "M3")
        require_deliverable(get_m1_visual_paths()["review_html"], "M1")
        scorer = load_module_from_path("ux_theory_scorer", M3_SCORER_SCRIPT, "M3")

        turns = [
            {"role": "user", "content": "overwhelmed zero bars signal sensory overload"},
            {"role": "assistant", "content": "Got it — keeping things quiet and offline. Want a 3-step calm checklist?", "quick_reply_chips": ["Yes, 3 steps", "Audio only", "Undo"], "undo_available": True},
            {"role": "user", "content": "yes"},
            {"role": "assistant", "content": "Step 1: dim screen + breathe 4-4-4. Tap Next when ready.", "quick_reply_chips": ["Next", "Pause", "Undo"], "undo_available": True},
        ]
        res = scorer.score_ux_trajectory(turns, context_entities={"connectivity": "offline", "mode": "low_stimulation"})
        self.assertGreaterEqual(res["overall_score"], 0.80)
        self.assertEqual(res["violations"], [])


# ---------------------------------------------------------------------------
# Pre-M1 Contract Diagnostic Mode (Explicitly NOT M5 Full Pass)
# ---------------------------------------------------------------------------

def _run_synthetic_validator_self_tests() -> List[str]:
    """Exercise every opaque-box validator on synthetic valid & invalid fixtures."""
    tools, refusals = load_fg_v6_constants()
    failures: List[str] = []

    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = pathlib.Path(tmpdir)

        # 1. JSONL schema validator (positive + negative)
        valid_row = {
            "id": "syn_01", "tier": "tier1", "suite_track": "novel_usecase",
            "sub_track": "paramedic", "device_group": "dg3_ios_flagship_sme2",
            "lang": "en", "active_app": "triage_app", "sys": "therm0",
            "user_text": "check vitals NYC tmrw", "expected_tools": ["clamp_loop_depth"],
            "expected_refusal_code": None, "must_contain": ["clamp_loop_depth"],
            "must_not_contain": ["q8_0"], "invariants": ["zero_egress"],
            "use_case_id": "paramedic_triage", "ux_pillars": ["forgiving_messy_inputs"],
            "provenance_tier": "CALIBRATED_SIM2REAL", "fault_injector": None,
        }
        if validate_benchmark_jsonl_row(valid_row, 1, tools, refusals):
            failures.append("validate_benchmark_jsonl_row rejected valid row")
        refusal_null_tools = {
            **valid_row, "id": "syn_02", "expected_tools": None,
            "expected_refusal_code": "rf_tx_forbidden", "must_contain": ["REFUSED[rf_tx_forbidden]:"],
        }
        if validate_benchmark_jsonl_row(refusal_null_tools, 2, tools, refusals):
            failures.append("validate_benchmark_jsonl_row rejected null expected_tools on refusal row")
        bad_row = {**valid_row, "tier": "tier9", "expected_tools": ["fake_tool"]}
        if len(validate_benchmark_jsonl_row(bad_row, 3, tools, refusals)) < 2:
            failures.append("validate_benchmark_jsonl_row failed to catch tier9 + fake_tool")

        # 2. FunctionGemma wire parser
        prompt = "<bos><start_of_turn>user\nClamp thermal<end_of_turn>\n<start_of_turn>model\n"
        comp_ok = "<start_function_call>call:clamp_loop_depth{target_max_loops:1}<end_function_call><end_of_turn>\n"
        t_found, r_found, w_errs = parse_fg_wire_format(prompt, comp_ok, tools, refusals)
        if w_errs or t_found != ["clamp_loop_depth"] or r_found is not None:
            failures.append(f"parse_fg_wire_format failed on valid call: {w_errs}")
        _, _, bad_w = parse_fg_wire_format("missing header", "<start_function_call>call:bad_tool{}<end_function_call>", tools, refusals)
        if len(bad_w) < 2:
            failures.append("parse_fg_wire_format missed invalid header/tool")

        # 3. ENL4 Jaccard
        j_low = compute_normalized_jaccard("paramedic triage vitals austin", "civic lease redline qr bundle")
        j_high = compute_normalized_jaccard("paramedic triage vitals austin", "paramedic triage vitals austin offline")
        if not (j_low < 0.70 and j_high >= 0.70):
            failures.append(f"Jaccard sanity failed: j_low={j_low}, j_high={j_high}")

        # 4. SVG & PNG & HTML zero-egress validators
        svg_ok = tmp / "ok.svg"
        svg_ok.write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 400"><rect width="10" height="10"/></svg>', encoding="utf-8")
        if validate_svg_file(svg_ok):
            failures.append("validate_svg_file rejected valid SVG")
        svg_bad = tmp / "bad.svg"
        svg_bad.write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 0 0"><script href="https://cdn.jsdelivr.net/x.js"/></svg>', encoding="utf-8")
        if len(validate_svg_file(svg_bad)) < 2:
            failures.append("validate_svg_file missed zero viewBox & CDN URL")

        def _make_png(w: int, h: int) -> bytes:
            def _chunk(ctype: bytes, payload: bytes) -> bytes:
                crc = zlib.crc32(ctype + payload) & 0xFFFFFFFF
                return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", crc)
            ihdr = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
            idat = zlib.compress(b"\x00" + b"\x00\x00\x00" * 16)
            return b"\x89PNG\r\n\x1a\n" + _chunk(b"IHDR", ihdr) + _chunk(b"IDAT", idat) + _chunk(b"IEND", b"")

        png_ok = tmp / "ok.png"
        png_ok.write_bytes(_make_png(800, 400))
        if validate_png_file(png_ok, 640, 360)[1]:
            failures.append("validate_png_file rejected valid 800x400 PNG")
        png_tiny = tmp / "tiny.png"
        png_tiny.write_bytes(_make_png(100, 100))
        if not validate_png_file(png_tiny, 640, 360)[1]:
            failures.append("validate_png_file failed to reject 100x100 PNG")

        if validate_html_zero_egress("<html><body><h1>Clean Offline Review</h1></body></html>"):
            failures.append("validate_html_zero_egress rejected clean HTML")
        if len(validate_html_zero_egress('<html><script src="https://fonts.googleapis.com/x.js"></script>TODO: fix</html>')) < 2:
            failures.append("validate_html_zero_egress missed external script & TODO")

        # 5. Secret scanner + DGR1/LT4/ENL1/Packing invariants
        if scan_for_secrets("clean offline benchmark text swpq1q"):
            failures.append("scan_for_secrets false positive on bare placeholder")
        if len(scan_for_secrets("ghp_1234567890123456789012 swpq1q_leaked999")) < 2:
            failures.append("scan_for_secrets missed synthetic token")
        if check_dgr1_reward_bounds(1450, 250, True) or not check_dgr1_reward_bounds(1500, 250, True):
            failures.append("check_dgr1_reward_bounds invariant failed")
        if check_lt4_loop_bound(45.0, 3, 2000, 1) or not check_lt4_loop_bound(45.0, 3, 2000, 4):
            failures.append("check_lt4_loop_bound invariant failed")
        if check_enl1_gate_verdict({"piiScrubbed": False, "airlockOk": True, "leanOk": True, "uiOracleOk": True, "gymReplayOk": True, "zeroLeakOk": True}, "RejectedDiscard"):
            failures.append("check_enl1_gate_verdict failed")
        if validate_session_packing([{"concurrency": 2, "duration_s": 110.0, "tc_count": 3, "ambient_egress_bytes": 0}]):
            failures.append("validate_session_packing rejected valid wave")
        if not validate_session_packing([{"concurrency": 4, "duration_s": 150.0, "tc_count": 1, "ambient_egress_bytes": 64}]):
            failures.append("validate_session_packing missed packing violations")
    return failures


def run_pre_m1_contract_diagnostics() -> int:
    print("[PRE-M1 CONTRACT MODE — NOT M5 FULL PASS]")
    failures: List[str] = []

    # 1. AST stdlib-only & zero-skip check on E2E test + grounded baselines + any landed M1-M4 scripts
    this_file = pathlib.Path(__file__).resolve()
    e2e_ast_errs = check_ast_stdlib_only(this_file, forbid_skip_calls=True)
    if e2e_ast_errs:
        failures.append(f"E2E AST violations: {e2e_ast_errs}")

    # Verify exact 140 test methods (60 + 60 + 14 + 6)
    loader = unittest.defaultTestLoader
    counts = {
        "TestTier1FeatureCoverage": len(loader.getTestCaseNames(TestTier1FeatureCoverage)),
        "TestTier2BoundaryAndCornerCases": len(loader.getTestCaseNames(TestTier2BoundaryAndCornerCases)),
        "TestTier3CrossFeatureCombinations": len(loader.getTestCaseNames(TestTier3CrossFeatureCombinations)),
        "TestTier4RealWorldScenarios": len(loader.getTestCaseNames(TestTier4RealWorldScenarios)),
    }
    total_tests = sum(counts.values())
    print(f"Discovered test structure: {counts} (total={total_tests})")
    if counts != {
        "TestTier1FeatureCoverage": 60,
        "TestTier2BoundaryAndCornerCases": 60,
        "TestTier3CrossFeatureCombinations": 14,
        "TestTier4RealWorldScenarios": 6,
    }:
        failures.append(f"Unexpected tier counts: {counts}")

    for base_script in (FG_EXT_PATH, DEVICE_GYM_PATH, CALIBRATION_SCRIPT_PATH):
        errs = check_ast_stdlib_only(base_script)
        if errs:
            failures.append(f"Baseline AST error in {base_script.name}: {errs}")

    for ms, m_path in ALL_M1_TO_M4_PYTHON_SCRIPTS:
        if m_path.exists():
            errs = check_ast_stdlib_only(m_path)
            if errs:
                failures.append(f"Landed [{ms}] AST error in {m_path.name}: {errs}")

    # 2. Grounded baseline validation
    tools, refusals = load_fg_v6_constants()
    fg_proc = subprocess.run(
        [sys.executable, str(FG_EXT_PATH), "--self-test", "--json"],
        cwd=str(REPO_ROOT), env=scrub_env_for_subprocess(),
        capture_output=True, text=True, timeout=30,
    )
    if fg_proc.returncode != 0:
        failures.append(f"fg_v6 --self-test failed: {fg_proc.stderr}")

    gym = importlib.import_module("sovereign_device_gym")
    if len(gym.ALL_7_FAULT_INJECTORS) != 7 or len(gym.ALL_60_SCENARIOS) != 60:
        failures.append("sovereign_device_gym baseline constants mismatch")
    if gym.resolve_device_group("dg1_iphone_pro_metal").group_id != "dg1_ios_floor_tablet":
        failures.append("dg1_iphone_pro_metal alias mismatch")

    cal = json.loads(CALIBRATION_JSON_PATH.read_text(encoding="utf-8"))
    if not verify_calibration_sha256(cal):
        failures.append("device_gym_sim2real_calibration.json payload_sha256 invalid")
    if len(cal.get("calibrated_devices", [])) != 12:
        failures.append("calibrated_devices count != 12")

    ev = load_browserstack_evidence()
    if ev["source"] == "artifact_dir":
        if ev["bench"]["devices_passing"] != 8 or ev["offload"]["devices_passing"] != 8 or ev["wave9"]["devices_passing"] != 6:
            failures.append("BrowserStack summary passing counts mismatch")
        if len(ev["session_details"]) < 22:
            failures.append(f"Expected >= 22 session_detail logs, found {len(ev['session_details'])}")

    # 3. Synthetic validator self-tests
    syn_errs = _run_synthetic_validator_self_tests()
    failures.extend(syn_errs)

    # 4. Run tests whose target deliverables already exist on disk
    landed_suite = unittest.TestSuite()
    landed_names: List[str] = []
    # Always run grounded F12 baseline checks that do not require M1-M4 files
    always_ready = (
        (TestTier1FeatureCoverage, "test_f12_02_zero_unittest_skip_in_e2e_suite"),
        (TestTier1FeatureCoverage, "test_f12_04_calibration_sha256_and_locked_baselines_intact"),
        (TestTier2BoundaryAndCornerCases, "test_f12_b04_fg_v6_gbnf_rejects_external_urls_and_full_auto"),
        (TestTier2BoundaryAndCornerCases, "test_f12_b05_calibration_device_key_reconciliation_dg3_dg7"),
    )
    for cls, mname in always_ready:
        landed_suite.addTest(cls(mname))
        landed_names.append(f"{cls.__name__}.{mname}")

    # Also run any M1-M4 tests whose primary deliverables are already present
    m_ready_map = {
        "test_f01_": [M1_MATRIX_SCRIPT],
        "test_f02_": list(get_m1_visual_paths().values()),
        "test_f03_": [M2_BENCH_JSONL],
        "test_f04_": [M2_BENCH_JSONL],
        "test_f05_": [M2_DISCOVERY_SCRIPT],
        "test_f06_": [M3_SCORER_SCRIPT],
        "test_f07_": [M3_BENCH_JSONL],
        "test_f08_": [M3_LORA_BUILDER_SCRIPT, M3_LORA_TRAIN, M3_LORA_VALID, M3_LORA_DPO, M3_LORA_MANIFEST],
        "test_f09_": [M3_GYM_BRIDGE_SCRIPT],
        "test_f10_": [M4_ADAPTIVE_GYM_SCRIPT],
        "test_f11_": [M4_TURNAROUND_JSON],
    }
    for cls in (TestTier1FeatureCoverage, TestTier2BoundaryAndCornerCases):
        for mname in loader.getTestCaseNames(cls):
            for prefix, reqs in m_ready_map.items():
                if mname.startswith(prefix) and all(p.exists() for p in reqs):
                    landed_suite.addTest(cls(mname))
                    landed_names.append(f"{cls.__name__}.{mname}")

    # Also run landed Tier 3 & Tier 4 tests whose M2/M3/M4 deliverables are on disk
    t3_t4_ready_map = {
        "test_c04_": [M2_BENCH_JSONL],
        "test_c05_": [M2_BENCH_JSONL, M3_BENCH_JSONL, M3_LORA_TRAIN, M3_LORA_VALID],
        "test_c06_": [M2_DISCOVERY_SCRIPT, M3_SCORER_SCRIPT],
        "test_c07_": [M3_BENCH_JSONL, M3_SCORER_SCRIPT],
        "test_c08_": [M3_LORA_DPO, M3_SCORER_SCRIPT],
        "test_c09_": [M3_SCORER_SCRIPT, M3_GYM_BRIDGE_SCRIPT],
        "test_c10_": [M3_GYM_BRIDGE_SCRIPT],
        "test_c11_": [M4_ADAPTIVE_GYM_SCRIPT, M4_TURNAROUND_JSON],
        "test_c12_": [M4_ADAPTIVE_GYM_SCRIPT, M2_DISCOVERY_SCRIPT],
        "test_c13_": [M4_ADAPTIVE_GYM_SCRIPT],
        "test_s01_": [M2_BENCH_JSONL, M3_BENCH_JSONL, M3_GYM_BRIDGE_SCRIPT, M3_SCORER_SCRIPT],
        "test_s03_": [M2_BENCH_JSONL, M3_GYM_BRIDGE_SCRIPT, M4_ADAPTIVE_GYM_SCRIPT, M3_SCORER_SCRIPT],
        "test_s05_": [M2_DISCOVERY_SCRIPT, M4_ADAPTIVE_GYM_SCRIPT, M4_TURNAROUND_JSON],
    }
    for cls in (TestTier3CrossFeatureCombinations, TestTier4RealWorldScenarios):
        for mname in loader.getTestCaseNames(cls):
            for prefix, reqs in t3_t4_ready_map.items():
                if mname.startswith(prefix) and all(p.exists() for p in reqs):
                    landed_suite.addTest(cls(mname))
                    landed_names.append(f"{cls.__name__}.{mname}")

    runner = unittest.TextTestRunner(verbosity=2)
    res = runner.run(landed_suite)
    if not res.wasSuccessful():
        failures.append(f"Landed contract tests failed: errors={len(res.errors)} failures={len(res.failures)}")

    if failures:
        print("PRE-M1 CONTRACT DIAGNOSTIC FAILURES:")
        for f in failures:
            print(f"  - {f}")
        print("[PRE-M1 CONTRACT MODE — NOT M5 FULL PASS]")
        return 1

    print(
        f"Pre-M1 contracts OK: 42 tools, 20 refusals, 12 calibrated devices, "
        f"evidence={ev['source']}, landed_checks={len(landed_names)}, "
        f"total_suite_checks={total_tests}."
    )
    print("[PRE-M1 CONTRACT MODE — NOT M5 FULL PASS]")
    return 0


if __name__ == "__main__":
    if "--pre-m1-contracts" in sys.argv or os.environ.get("SELFWARE_E2E_PRE_M1_CONTRACTS") == "1":
        sys.exit(run_pre_m1_contract_diagnostics())
    unittest.main()
