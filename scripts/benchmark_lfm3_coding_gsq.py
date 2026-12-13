#!/usr/bin/env python3
"""Track B LFM3-1.7B-GSQ On-Device Coding Corpus Auditor & CPU/4-Bit-KV Benchmark.

100% Python 3.9+ standard-library-only verification harness with two modes:
  - Mode A (--audit-corpus): Independently verifies all Track B coding corpus
    rows (train + valid JSONL): Python ast.parse, JSON json.loads + schema
    invariants, Percolator checked-math/conservation static invariants, Rust
    FFI/migration/JSONL hygiene, SwiftUI/Compose/Android 16 KB ELF hygiene,
    Lean DH2 4-bit-only KV enforcement (zero Q8_0/F16/F32 recommendations),
    and isolated sandboxed execution of generated Python unit tests/assertions.
  - Mode B (--live-cpu-bench): Runs a fast, strictly CPU-only (-dev none -ngl 0
    --no-op-offload) live inference sample across diverse Track B tasks on
    LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf enforcing strictly 4-bit KV (-ctk q4_0
    -ctv q4_0), measuring exact CPU tok/s, prompt eval tok/s, runtime KV cache
    telemetry, syntax validity, static invariants, and sandboxed test pass rate.
"""
from __future__ import annotations

import argparse
import ast
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from collections import Counter, defaultdict
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

DEFAULT_DATASET_DIR = Path(
    "/Users/ivo/.cache/selfware-work/datasets/fg_v4_13_coding_selfbuild_trackb"
)
DEFAULT_GGUF_PATH = Path(
    "/Users/ivo/.cache/selfware-models/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
)

ALLOWED_RUNTIME_KV_TYPES: frozenset[str] = frozenset({"q4_0", "q4_1", "iq4_nl"})
ALLOWED_POLICY_KV_TYPES: frozenset[str] = frozenset(
    {"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2", "q4_0", "q4_1", "iq4_nl"}
)
FORBIDDEN_KV_TYPES: frozenset[str] = frozenset(
    {"q8_0", "f16", "bf16", "f32", "q5_0", "q5_1"}
)

SAFE_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TERM",
    "USER",
    "SystemRoot",
    "SYSTEMROOT",
    "WINDIR",
)

CODE_FENCE_RE = re.compile(
    r"```([A-Za-z0-9_+-]*)[ \t]*\r?\n(.*?)```",
    re.DOTALL,
)

# DH2 forbidden KV detection patterns (positive recommendation / config / CLI)
DH2_CLI_FLAG_RE = re.compile(
    r"(?:-ctk|-ctv|--cache-type-k|--cache-type-v)\s*[=\s]\s*[\"']?"
    r"(q8_0|f16|bf16|f32|q5_0|q5_1)\b",
    re.IGNORECASE,
)
DH2_KV_ASSIGN_RE = re.compile(
    r"(?:kv_precision|kv_mode|kv_type|cache_type_k|cache_type_v|kv_cache|allowed_kv|allowed_dh2|\bkv)"
    r"\s*[:=]\s*[\[\(\{<\"'\sA-Za-z0-9_,/-]{0,60}?"
    r"\b(q8_0|f16|bf16|f32)\b",
    re.IGNORECASE,
)
DH2_RECOMMEND_RE = re.compile(
    r"\b(?:use|recommend|enable|configure|prefer|select|default\s+to|set\s+kv\s+to)"
    r"\s+[^.\n]{0,48}?\b(q8_0|f16|bf16|f32)\b",
    re.IGNORECASE,
)
DH2_NEGATION_CONTEXT_RE = re.compile(
    r"\b(?:never|forbid|forbids|forbidden|prohibit|prohibits|prohibited|reject|rejects|"
    r"disallow|disallowed|assertfalse|not\s+in|avoid|ban|banned|no\s+q8_0|no\s+f16|no\s+f32)\b",
    re.IGNORECASE,
)

WEBVIEW_RE = re.compile(
    r"\b(?:WKWebView|UIWebView|AndroidView|WebView|SFSafariViewController)\b"
)
PLACEHOLDER_RE = re.compile(r"\b(?:TODO|FIXME|PLACEHOLDER|TBD|XXX)\b")
SECRET_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bsk-[A-Za-z0-9]{20,}\b"),
    re.compile(r"\bAKIA[0-9A-Z]{16}\b"),
    re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
    re.compile(r"\bswpq1q[a-z0-9]{12,}\b"),
)
PUBLIC_URL_RE = re.compile(r"https?://([A-Za-z0-9._-]+)")
PRIVATE_HOST_RE = re.compile(
    r"^(?:localhost|127\.\d+\.\d+\.\d+|10\.\d+\.\d+\.\d+|192\.168\.\d+\.\d+|"
    r"172\.(?:1[6-9]|2\d|3[01])\.\d+\.\d+|\[::1\]|.*\.local)$",
    re.IGNORECASE,
)

# Runtime llama.cpp telemetry parsers
GPU_OFFLOAD_RE = re.compile(
    r"offloaded\s+(\d+)/(\d+)\s+layers\s+to\s+GPU", re.IGNORECASE
)
KV_CACHE_LINE_RE = re.compile(
    r"llama_kv_cache:\s+size\s*=\s*([0-9.]+)\s*MiB.*?K\s*\(([^)]+)\).*?V\s*\(([^)]+)\)",
    re.IGNORECASE,
)
PERF_LOAD_RE = re.compile(r"load time\s*=\s*([0-9.]+)\s*ms", re.IGNORECASE)
PERF_PROMPT_RE = re.compile(
    r"prompt eval time\s*=\s*([0-9.]+)\s*ms\s*/\s*(\d+)\s*tokens\s*"
    r"\([^,]+,\s*([0-9.]+)\s*tokens per second\)",
    re.IGNORECASE,
)
PERF_EVAL_RE = re.compile(
    r"(?<!prompt )eval time\s*=\s*([0-9.]+)\s*ms\s*/\s*(\d+)\s*runs\s*"
    r"\([^,]+,\s*([0-9.]+)\s*tokens per second\)",
    re.IGNORECASE,
)
CLI_TIMINGS_RE = re.compile(
    r"\[\s*Prompt:\s*([0-9.]+)\s*t/s\s*\|\s*Generation:\s*([0-9.]+)\s*t/s\s*\]",
    re.IGNORECASE,
)


class DH2ViolationError(ValueError):
    """Raised when a forbidden KV cache precision (e.g. q8_0/f16/f32) is requested."""


class GPUContentionViolationError(ValueError):
    """Raised when GPU offloading is requested in strict CPU-only mode."""


@dataclass(frozen=True)
class CodeBlock:
    lang: str
    body: str
    index: int


def _ensure_text(val: Any) -> str:
    if isinstance(val, bytes):
        return val.decode("utf-8", errors="replace")
    return str(val) if val is not None else ""


def _scrubbed_env() -> Dict[str, str]:
    env = {k: v for k in SAFE_ENV_KEYS if (v := os.environ.get(k)) is not None}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return env


def _norm_ws(text: str) -> str:
    return re.sub(r"\s+", " ", text.strip().lower())


def validate_runtime_kv_types(kv_k: str, kv_v: str) -> Tuple[str, str]:
    """Enforce Lean DH2: strictly 4-bit KV on LFM3 (rejects q8_0/f16/bf16/f32)."""
    nk = kv_k.strip().lower()
    nv = kv_v.strip().lower()
    for label, val in (("kv_k", nk), ("kv_v", nv)):
        if val in FORBIDDEN_KV_TYPES or val not in ALLOWED_RUNTIME_KV_TYPES:
            raise DH2ViolationError(
                f"Lean DH2 violation: {label}={val!r} is forbidden on LFM3-1.7B-GSQ; "
                f"allowed 4-bit runtime KV types: {sorted(ALLOWED_RUNTIME_KV_TYPES)}"
            )
    return nk, nv


def validate_cpu_only_config(ngl: int, device: str) -> None:
    """Enforce strict CPU-only execution (zero Metal GPU contention)."""
    if ngl != 0:
        raise GPUContentionViolationError(
            f"CPU-only guard violated: ngl={ngl} (must be 0 to prevent Metal GPU contention)"
        )
    if device.strip().lower() != "none":
        raise GPUContentionViolationError(
            f"CPU-only guard violated: device={device!r} (must be 'none')"
        )


def extract_code_blocks(text: str) -> List[CodeBlock]:
    """Extract markdown fenced code blocks preserving order and normalized language."""
    blocks: List[CodeBlock] = []
    for idx, (raw_lang, body) in enumerate(CODE_FENCE_RE.findall(text)):
        lang = raw_lang.strip().lower()
        if lang == "py":
            lang = "python"
        elif lang == "rs":
            lang = "rust"
        elif lang == "kt":
            lang = "kotlin"
        blocks.append(CodeBlock(lang=lang, body=body, index=idx))
    return blocks


def _balanced_delimiters(code: str) -> bool:
    """Verify balanced curly braces and parentheses ignoring string/char literals and // comments."""
    in_str: Optional[str] = None
    escape = False
    curly = 0
    paren = 0
    i = 0
    n = len(code)
    while i < n:
        ch = code[i]
        if in_str is not None:
            if escape:
                escape = False
            elif ch == "\\":
                escape = True
            elif ch == in_str:
                in_str = None
            i += 1
            continue
        if ch == "/" and i + 1 < n and code[i + 1] == "/":
            nl = code.find("\n", i + 2)
            i = n if nl == -1 else nl + 1
            continue
        if ch == '"':
            in_str = '"'
            i += 1
            continue
        if ch == "{":
            curly += 1
        elif ch == "}":
            curly -= 1
            if curly < 0:
                return False
        elif ch == "(":
            paren += 1
        elif ch == ")":
            paren -= 1
            if paren < 0:
                return False
        i += 1
    return curly == 0 and paren == 0


def _collect_json_kv_violations(obj: Any, path: str = "") -> List[str]:
    violations: List[str] = []
    if isinstance(obj, dict):
        for k, v in obj.items():
            kl = str(k).lower()
            child_path = f"{path}.{k}" if path else str(k)
            if any(tok in kl for tok in ("kv", "cache_type")):
                if isinstance(v, str) and v.strip().lower() in FORBIDDEN_KV_TYPES:
                    violations.append(f"json_dh2:{child_path}={v}")
                elif isinstance(v, list):
                    for item in v:
                        if isinstance(item, str) and item.strip().lower() in FORBIDDEN_KV_TYPES:
                            violations.append(f"json_dh2:{child_path}[]={item}")
            violations.extend(_collect_json_kv_violations(v, child_path))
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            violations.extend(_collect_json_kv_violations(item, f"{path}[{idx}]"))
    return violations


def _collect_python_ast_dh2_violations(tree: ast.AST) -> List[str]:
    violations: List[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Assign):
            target_names = [
                t.id.lower() for t in node.targets if isinstance(t, ast.Name)
            ]
            if any("kv" in nm or "dh2" in nm for nm in target_names):
                for sub in ast.walk(node.value):
                    if isinstance(sub, ast.Constant) and isinstance(sub.value, str):
                        val = sub.value.strip().lower()
                        if val in FORBIDDEN_KV_TYPES:
                            violations.append(f"py_ast_dh2:{','.join(target_names)}={val}")
        elif isinstance(node, ast.Dict):
            for k_node, v_node in zip(node.keys, node.values):
                if (
                    isinstance(k_node, ast.Constant)
                    and isinstance(k_node.value, str)
                    and any(tok in k_node.value.lower() for tok in ("kv", "cache_type"))
                    and isinstance(v_node, ast.Constant)
                    and isinstance(v_node.value, str)
                    and v_node.value.strip().lower() in FORBIDDEN_KV_TYPES
                ):
                    violations.append(f"py_ast_dh2:dict[{k_node.value}]={v_node.value}")
    return violations


def check_dh2_violations(
    text: str, blocks: Optional[Sequence[CodeBlock]] = None
) -> List[str]:
    """Detect any Q8_0/F16/BF16/F32 KV cache recommendations or configs (Lean DH2).

    Carefully avoids false positives on negative rejection assertions (e.g.
    `self.assertFalse(fn('q8_0'))` or explicit prohibitions).
    """
    violations: List[str] = []
    for m in DH2_CLI_FLAG_RE.finditer(text):
        line_start = text.rfind("\n", 0, m.start()) + 1
        line_end = text.find("\n", m.end())
        line = text[line_start : len(text) if line_end == -1 else line_end]
        if not DH2_NEGATION_CONTEXT_RE.search(line):
            violations.append(f"cli_dh2:{m.group(0).strip()}")

    for pattern, tag in (
        (DH2_KV_ASSIGN_RE, "assign_dh2"),
        (DH2_RECOMMEND_RE, "recommend_dh2"),
    ):
        for m in pattern.finditer(text):
            ctx_start = max(0, m.start() - 48)
            ctx_end = min(len(text), m.end() + 24)
            snippet = text[ctx_start:ctx_end]
            if not DH2_NEGATION_CONTEXT_RE.search(snippet):
                violations.append(f"{tag}:{m.group(1).lower()}")

    parsed_blocks = list(blocks) if blocks is not None else extract_code_blocks(text)
    for blk in parsed_blocks:
        if blk.lang == "json":
            try:
                obj = json.loads(blk.body)
                violations.extend(_collect_json_kv_violations(obj))
            except json.JSONDecodeError:
                pass
        elif blk.lang == "python":
            try:
                tree = ast.parse(blk.body)
                violations.extend(_collect_python_ast_dh2_violations(tree))
            except SyntaxError:
                pass
    return violations


def check_json_contract_invariants(obj: Any) -> List[str]:
    """Verify domain invariants for Selfware SWL, VaultManifest, and Percolator JSON specs."""
    errs: List[str] = []
    if not isinstance(obj, dict):
        return ["json_root_not_object"]
    if obj.get("schema_version") == "swl-microapp-v2":
        if obj.get("egress_bytes_allowed") != 0:
            errs.append("swl_nonzero_egress")
        wcag = obj.get("min_wcag_contrast")
        if not isinstance(wcag, (int, float)) or wcag < 4.5:
            errs.append("swl_low_wcag_contrast")
        widgets = obj.get("widgets")
        max_w = obj.get("max_widgets")
        if not isinstance(widgets, list) or not isinstance(max_w, int) or len(widgets) > max_w:
            errs.append("swl_widget_cap_exceeded")
    elif obj.get("manifest_kind") == "selfware_vault_migration":
        fv = obj.get("from_version")
        tv = obj.get("to_version")
        if not (isinstance(fv, int) and isinstance(tv, int) and tv > fv):
            errs.append("migration_bad_version_bump")
        if obj.get("idempotent") is not True:
            errs.append("migration_not_idempotent")
        if obj.get("quarantine_corrupt_rows") is not True:
            errs.append("migration_missing_quarantine")
        if obj.get("pq_signature_alg") != "ML-DSA-65":
            errs.append("migration_missing_mldsa65")
    elif obj.get("contract_family") == "percolator_checked_vault":
        if obj.get("checked_math_only") is not True:
            errs.append("percolator_json_unchecked_math")
        if obj.get("authority_immutable") is not True:
            errs.append("percolator_json_mutable_authority")
        kv_pol = obj.get("kv_runtime_policy")
        if isinstance(kv_pol, dict):
            allowed = kv_pol.get("allowed_kv") or []
            for kv in allowed:
                if str(kv).lower() in FORBIDDEN_KV_TYPES:
                    errs.append(f"percolator_json_dh2:{kv}")
    return errs


def check_percolator_invariants(
    rust_blocks: Sequence[CodeBlock], py_blocks: Sequence[CodeBlock]
) -> List[str]:
    """Verify Percolator Rust checked-math & exact vault conservation static invariants."""
    errs: List[str] = []
    if not rust_blocks:
        return ["percolator_missing_rust_block"]
    rs = "\n".join(b.body for b in rust_blocks)
    if not _balanced_delimiters(rs):
        errs.append("percolator_rust_unbalanced_delimiters")
    for op in ("checked_add", "checked_sub", "checked_mul", "checked_div"):
        if op not in rs:
            errs.append(f"percolator_missing_{op}")
    if ".unwrap(" in rs or ".expect(" in rs:
        errs.append("percolator_panicking_unwrap")
    if re.search(r"\b(?:wrapping_|unchecked_)", rs) is not None:
        errs.append("percolator_unchecked_or_wrapping_math")
    if not ("Conservation" in rs or "conservation" in rs.lower() or "!= self.total" in rs):
        errs.append("percolator_missing_conservation_check")
    if not ("FeeCap" in rs or "bps" in rs):
        errs.append("percolator_missing_fee_cap")
    if not ("StaleOracle" in rs or "oracle" in rs.lower() or "ots" in rs):
        errs.append("percolator_missing_oracle_freshness")
    if not py_blocks:
        errs.append("percolator_missing_python_test")
    return errs


def check_rust_ffi_invariants(
    rust_blocks: Sequence[CodeBlock], target_file: str = ""
) -> List[str]:
    """Verify Rust FFI, migrations, and JSONL parser safety invariants."""
    errs: List[str] = []
    if not rust_blocks:
        return ["rust_missing_code_block"]
    rs = "\n".join(b.body for b in rust_blocks)
    if not _balanced_delimiters(rs):
        errs.append("rust_unbalanced_delimiters")
    if ".unwrap(" in rs or ".expect(" in rs:
        errs.append("rust_panicking_unwrap")
    tf = target_file.lower()
    if "ffi.rs" in tf:
        if "is_null()" not in rs:
            errs.append("ffi_missing_null_check")
        if "catch_unwind" not in rs:
            errs.append("ffi_missing_catch_unwind")
    elif "migrations.rs" in tf:
        if "quarantined" not in rs:
            errs.append("migration_missing_quarantine_counter")
    elif "vault_query.rs" in tf:
        if "idx + 1" not in rs and "+ 1" not in rs:
            errs.append("jsonl_missing_1based_line_error")
    return errs


def check_mobile_ui_elf_invariants(
    blocks: Sequence[CodeBlock], language: str, full_text: str
) -> List[str]:
    """Verify SwiftUI, Jetpack Compose, and Android 16 KB ELF static hygiene."""
    errs: List[str] = []
    if WEBVIEW_RE.search(full_text):
        errs.append("webview_escape_hatch_detected")
    lang = language.strip().lower()
    if lang == "swift":
        sw_blocks = [b for b in blocks if b.lang == "swift"]
        if not sw_blocks:
            return errs + ["swift_missing_code_block"]
        sw = "\n".join(b.body for b in sw_blocks)
        if not _balanced_delimiters(sw):
            errs.append("swift_unbalanced_delimiters")
        if "@ScaledMetric" not in sw:
            errs.append("swift_missing_ScaledMetric")
        if "safeDrawingPadding" not in sw:
            errs.append("swift_missing_safeDrawingPadding")
        if "accessibilityLabel" not in sw:
            errs.append("swift_missing_accessibilityLabel")
    elif lang == "kotlin":
        kt_blocks = [b for b in blocks if b.lang == "kotlin"]
        if not kt_blocks:
            return errs + ["kotlin_missing_code_block"]
        kt = "\n".join(b.body for b in kt_blocks)
        if not _balanced_delimiters(kt):
            errs.append("kotlin_unbalanced_delimiters")
        if "safeDrawing" not in kt:
            errs.append("compose_missing_safeDrawing")
        if "BoxWithConstraints" not in kt:
            errs.append("compose_missing_BoxWithConstraints")
        if "semantics" not in kt:
            errs.append("compose_missing_semantics")
    elif lang == "cmake+python":
        cm_blocks = [b for b in blocks if b.lang == "cmake"]
        py_blocks = [b for b in blocks if b.lang == "python"]
        if not cm_blocks:
            errs.append("elf16kb_missing_cmake_block")
        else:
            cm = "\n".join(b.body for b in cm_blocks)
            if not _balanced_delimiters(cm):
                errs.append("cmake_unbalanced_delimiters")
            if "max-page-size=16384" not in cm:
                errs.append("elf16kb_missing_max_page_size_16384")
            if "ANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES" not in cm:
                errs.append("elf16kb_missing_flexible_page_sizes")
        if not py_blocks:
            errs.append("elf16kb_missing_python_verifier")
        else:
            py = "\n".join(b.body for b in py_blocks)
            if "0x4000" not in py and "16384" not in py:
                errs.append("elf16kb_py_missing_16kb_constant")
    return errs


def check_hygiene_leaks(text: str) -> Tuple[int, int, int]:
    """Return (secret_hits, cloud_url_hits, placeholder_hits)."""
    sec = sum(1 for pat in SECRET_PATTERNS if pat.search(text))
    cld = sum(
        1
        for host in PUBLIC_URL_RE.findall(text)
        if not PRIVATE_HOST_RE.match(host)
    )
    ph = 1 if PLACEHOLDER_RE.search(text) else 0
    return sec, cld, ph


# ---------------------------------------------------------------------------
# Isolated Sandboxed Python Execution Harness (stdlib-only, strict timeout)
# ---------------------------------------------------------------------------

_SANDBOX_BATCH_RUNNER = r'''
import contextlib
import io
import json
import signal
import socket
import sys
import traceback
import unittest

_REAL_STDOUT = sys.stdout

# Block outbound/inbound network sockets inside sandboxed child process
class _BlockedSocket:
    def __init__(self, *args, **kwargs):
        raise PermissionError("Network socket disabled inside Track B sandbox")

socket.socket = _BlockedSocket
socket.create_connection = _BlockedSocket

# Prevent top-level unittest.main() from calling sys.exit() before the harness runs all TestCase classes
unittest.main = lambda *args, **kwargs: None

class _ItemTimeout(TimeoutError):
    pass

def _alarm_handler(signum, frame):
    raise _ItemTimeout("sandbox_item_timeout")

payload = json.loads(sys.stdin.read())
items = payload["items"]
per_item_s = max(1, int(payload.get("per_item_timeout_s", 3)))
results = []

has_alarm = hasattr(signal, "SIGALRM")
if has_alarm:
    signal.signal(signal.SIGALRM, _alarm_handler)

for item_id, code in items:
    rec = {
        "id": item_id,
        "passed": False,
        "tests_run": 0,
        "test_classes": 0,
        "failures": 0,
        "errors": 0,
        "timed_out": False,
        "error": "",
    }
    captured_out = io.StringIO()
    captured_err = io.StringIO()
    try:
        if has_alarm:
            signal.alarm(per_item_s)
        with contextlib.redirect_stdout(captured_out), contextlib.redirect_stderr(captured_err):
            ns = {"__name__": "__sandbox_test__"}
            compiled = compile(code, f"<sandbox:{item_id}>", "exec")
            exec(compiled, ns)
            loader = unittest.TestLoader()
            suite = unittest.TestSuite()
            test_classes = 0
            for obj in list(ns.values()):
                if (
                    isinstance(obj, type)
                    and issubclass(obj, unittest.TestCase)
                    and obj is not unittest.TestCase
                ):
                    test_classes += 1
                    suite.addTests(loader.loadTestsFromTestCase(obj))
            rec["test_classes"] = test_classes
            if test_classes > 0:
                res = unittest.TestResult()
                suite.run(res)
                rec["tests_run"] = res.testsRun
                rec["failures"] = len(res.failures)
                rec["errors"] = len(res.errors)
                if res.wasSuccessful() and res.testsRun > 0:
                    rec["passed"] = True
                else:
                    details = []
                    for tc, tb in res.failures + res.errors:
                        details.append(f"{tc}: {tb.splitlines()[-1] if tb else 'failed'}")
                    rec["error"] = "; ".join(details)[:300]
            else:
                rec["passed"] = True
    except _ItemTimeout:
        rec["timed_out"] = True
        rec["error"] = f"Timed out after {per_item_s}s"
    except BaseException as exc:
        rec["error"] = f"{type(exc).__name__}: {exc}"[:300]
    finally:
        if has_alarm:
            signal.alarm(0)
    results.append(rec)

_REAL_STDOUT.write(json.dumps(results))
'''


def run_sandboxed_python_code(
    code: str,
    *,
    item_id: str = "snippet",
    timeout_s: float = 5.0,
) -> Dict[str, Any]:
    """Execute a single Python snippet/TestCase in an isolated subprocess with strict timeout."""
    t0 = time.perf_counter()
    payload = json.dumps(
        {"items": [[item_id, code]], "per_item_timeout_s": max(1, int(timeout_s))}
    )
    with tempfile.TemporaryDirectory(prefix="lfm3_py_sbx_") as tmpdir:
        try:
            proc = subprocess.run(
                [sys.executable, "-I", "-c", _SANDBOX_BATCH_RUNNER],
                input=payload,
                capture_output=True,
                encoding="utf-8",
                errors="replace",
                cwd=tmpdir,
                env=_scrubbed_env(),
                timeout=timeout_s,
            )
        except subprocess.TimeoutExpired:
            return {
                "id": item_id,
                "passed": False,
                "tests_run": 0,
                "test_classes": 0,
                "failures": 0,
                "errors": 1,
                "timed_out": True,
                "error": f"Subprocess timed out after {timeout_s:.1f}s",
                "elapsed_ms": round((time.perf_counter() - t0) * 1000.0, 2),
            }
    elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    if proc.returncode != 0 or not proc.stdout.strip():
        return {
            "id": item_id,
            "passed": False,
            "tests_run": 0,
            "test_classes": 0,
            "failures": 0,
            "errors": 1,
            "timed_out": False,
            "error": (proc.stderr.strip() or f"exit_code={proc.returncode}")[:300],
            "elapsed_ms": elapsed_ms,
        }
    try:
        rows = json.loads(proc.stdout)
        rec = dict(rows[0])
        rec["elapsed_ms"] = elapsed_ms
        return rec
    except Exception as exc:
        return {
            "id": item_id,
            "passed": False,
            "tests_run": 0,
            "test_classes": 0,
            "failures": 0,
            "errors": 1,
            "timed_out": False,
            "error": f"sandbox_parse_error: {exc}"[:300],
            "elapsed_ms": elapsed_ms,
        }


def run_sandboxed_python_batch(
    items: Sequence[Tuple[str, str]],
    *,
    chunk_size: int = 100,
    timeout_per_chunk_s: float = 15.0,
    per_item_timeout_s: float = 3.0,
) -> List[Dict[str, Any]]:
    """Execute Python blocks in isolated sandboxed chunks with per-item fallback on error."""
    out: List[Dict[str, Any]] = []
    for start in range(0, len(items), chunk_size):
        chunk = list(items[start : start + chunk_size])
        payload = json.dumps(
            {
                "items": [[cid, code] for cid, code in chunk],
                "per_item_timeout_s": max(1, int(per_item_timeout_s)),
            }
        )
        chunk_ok = False
        with tempfile.TemporaryDirectory(prefix="lfm3_py_batch_") as tmpdir:
            try:
                proc = subprocess.run(
                    [sys.executable, "-I", "-c", _SANDBOX_BATCH_RUNNER],
                    input=payload,
                    capture_output=True,
                    encoding="utf-8",
                    errors="replace",
                    cwd=tmpdir,
                    env=_scrubbed_env(),
                    timeout=timeout_per_chunk_s,
                )
                if proc.returncode == 0 and proc.stdout.strip():
                    parsed = json.loads(proc.stdout)
                    if isinstance(parsed, list) and len(parsed) == len(chunk):
                        out.extend(parsed)
                        chunk_ok = True
            except (subprocess.TimeoutExpired, json.JSONDecodeError, OSError):
                chunk_ok = False
        if not chunk_ok:
            for cid, code in chunk:
                out.append(
                    run_sandboxed_python_code(
                        code, item_id=cid, timeout_s=per_item_timeout_s
                    )
                )
    return out


# ---------------------------------------------------------------------------
# Mode A: Independent Track B Corpus Audit (all 5,000 rows)
# ---------------------------------------------------------------------------

def audit_single_trackb_row(row: Dict[str, Any]) -> Dict[str, Any]:
    """Statically audit a single Track B coding JSONL row."""
    row_id = str(row.get("id", "unknown"))
    cat = str(row.get("category", "unknown"))
    lang = str(row.get("language", "unknown"))
    target_file = str(row.get("target_file", ""))
    msgs = row.get("messages") or []
    roles = [m.get("role") for m in msgs if isinstance(m, dict)]
    schema_ok = roles == ["system", "user", "assistant"]
    user_text = next((str(m.get("content", "")) for m in msgs if m.get("role") == "user"), "")
    asst_text = next((str(m.get("content", "")) for m in msgs if m.get("role") == "assistant"), "")

    user_blocks = extract_code_blocks(user_text)
    asst_blocks = extract_code_blocks(asst_text)

    py_checked = py_valid = js_checked = js_valid = 0
    syntax_errors: List[str] = []
    invariant_errors: List[str] = []
    executable_py_blocks: List[Tuple[str, str]] = []

    for scope, blk_list in (("user", user_blocks), ("assistant", asst_blocks)):
        for blk in blk_list:
            if blk.lang == "python":
                py_checked += 1
                try:
                    ast.parse(blk.body)
                    py_valid += 1
                    if scope == "assistant":
                        executable_py_blocks.append((f"{row_id}#py{blk.index}", blk.body))
                except SyntaxError as exc:
                    syntax_errors.append(f"{scope}_py_syntax:{exc.msg}")
            elif blk.lang == "json":
                js_checked += 1
                try:
                    parsed = json.loads(blk.body)
                    js_valid += 1
                    if scope == "assistant":
                        invariant_errors.extend(check_json_contract_invariants(parsed))
                except json.JSONDecodeError as exc:
                    syntax_errors.append(f"{scope}_json_syntax:{exc.msg}")
            elif blk.lang in ("rust", "swift", "kotlin", "cmake"):
                if not _balanced_delimiters(blk.body):
                    syntax_errors.append(f"{scope}_{blk.lang}_unbalanced_delimiters")

    # Category-specific static invariants on assistant output
    rust_asst = [b for b in asst_blocks if b.lang == "rust"]
    py_asst = [b for b in asst_blocks if b.lang == "python"]
    js_asst = [b for b in asst_blocks if b.lang == "json"]

    if cat == "percolator_checked_math":
        invariant_errors.extend(check_percolator_invariants(rust_asst, py_asst))
    elif cat == "rust_ffi_migrations_jsonl":
        invariant_errors.extend(check_rust_ffi_invariants(rust_asst, target_file))
    elif cat == "swiftui_compose_elf16kb":
        invariant_errors.extend(check_mobile_ui_elf_invariants(asst_blocks, lang, asst_text))
    elif cat == "json_swl_manifests" and not js_asst:
        invariant_errors.append("json_manifest_missing_block")
    elif cat in ("python_stdlib_tools", "python_bugfix_unittest") and not py_asst:
        invariant_errors.append("python_task_missing_block")

    dh2_violations = check_dh2_violations(asst_text, asst_blocks)
    sec_hits, cloud_hits, placeholder_hits = check_hygiene_leaks(asst_text)

    return {
        "id": row_id,
        "category": cat,
        "language": lang,
        "schema_ok": schema_ok,
        "user_norm": _norm_ws(user_text),
        "py_checked": py_checked,
        "py_valid": py_valid,
        "js_checked": js_checked,
        "js_valid": js_valid,
        "syntax_errors": syntax_errors,
        "invariant_errors": invariant_errors,
        "dh2_violations": dh2_violations,
        "secret_leaks": sec_hits,
        "cloud_leaks": cloud_hits,
        "placeholder_hits": placeholder_hits,
        "executable_py_blocks": executable_py_blocks,
    }


def _load_jsonl(path: Path) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as fh:
        for line in fh:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def audit_trackb_split(
    rows: Sequence[Dict[str, Any]],
    *,
    split_name: str,
    run_python_sandbox: bool = True,
    sandbox_chunk_size: int = 120,
    sandbox_timeout_s: float = 3.0,
) -> Tuple[Dict[str, Any], Set[str]]:
    """Audit an entire Track B split (static + sandboxed Python execution)."""
    t0 = time.perf_counter()
    cat_counts: Counter[str] = Counter()
    lang_counts: Counter[str] = Counter()
    py_n = py_ok = js_n = js_ok = 0
    schema_errs = syn_errs = inv_errs = dh2_errs = sec_errs = cld_errs = ph_errs = 0
    percolator_checked = percolator_ok = 0
    mobile_ui_checked = mobile_ui_ok = 0
    rust_ffi_checked = rust_ffi_ok = 0
    json_contract_checked = json_contract_ok = 0
    seen_ids: Set[str] = set()
    dup_ids = 0
    user_norms: Set[str] = set()
    sample_failures: List[Dict[str, Any]] = []
    py_exec_queue: List[Tuple[str, str]] = []
    py_exec_cats: Dict[str, str] = {}

    for row in rows:
        res = audit_single_trackb_row(row)
        rid = res["id"]
        if rid in seen_ids:
            dup_ids += 1
        seen_ids.add(rid)
        user_norms.add(res["user_norm"])

        cat = res["category"]
        cat_counts[cat] += 1
        lang_counts[res["language"]] += 1
        py_n += res["py_checked"]
        py_ok += res["py_valid"]
        js_n += res["js_checked"]
        js_ok += res["js_valid"]
        if not res["schema_ok"]:
            schema_errs += 1
        syn_errs += len(res["syntax_errors"])
        inv_errs += len(res["invariant_errors"])
        dh2_errs += len(res["dh2_violations"])
        sec_errs += res["secret_leaks"]
        cld_errs += res["cloud_leaks"]
        ph_errs += res["placeholder_hits"]

        if cat == "percolator_checked_math":
            percolator_checked += 1
            if not res["invariant_errors"] and not res["syntax_errors"]:
                percolator_ok += 1
        elif cat == "swiftui_compose_elf16kb":
            mobile_ui_checked += 1
            if not res["invariant_errors"] and not res["syntax_errors"]:
                mobile_ui_ok += 1
        elif cat == "rust_ffi_migrations_jsonl":
            rust_ffi_checked += 1
            if not res["invariant_errors"] and not res["syntax_errors"]:
                rust_ffi_ok += 1
        elif cat == "json_swl_manifests":
            json_contract_checked += 1
            if not res["invariant_errors"] and not res["syntax_errors"]:
                json_contract_ok += 1

        if (
            res["syntax_errors"]
            or res["invariant_errors"]
            or res["dh2_violations"]
            or not res["schema_ok"]
        ) and len(sample_failures) < 20:
            sample_failures.append(
                {
                    "id": rid,
                    "category": cat,
                    "syntax_errors": res["syntax_errors"],
                    "invariant_errors": res["invariant_errors"],
                    "dh2_violations": res["dh2_violations"],
                }
            )

        for exec_id, code in res["executable_py_blocks"]:
            py_exec_queue.append((exec_id, code))
            py_exec_cats[exec_id] = cat

    exec_summary: Dict[str, Any] = {
        "executed": False,
        "blocks_total": len(py_exec_queue),
        "blocks_passed": 0,
        "pass_rate": None,
        "unittest_classes_run": 0,
        "unittest_methods_run": 0,
        "timeouts": 0,
        "failures": 0,
        "by_category": {},
        "sample_errors": [],
    }
    if run_python_sandbox and py_exec_queue:
        batch_res = run_sandboxed_python_batch(
            py_exec_queue,
            chunk_size=sandbox_chunk_size,
            timeout_per_chunk_s=max(15.0, sandbox_timeout_s * 6.0),
            per_item_timeout_s=sandbox_timeout_s,
        )
        passed = sum(1 for r in batch_res if r.get("passed"))
        timeouts = sum(1 for r in batch_res if r.get("timed_out"))
        tc_total = sum(int(r.get("test_classes", 0)) for r in batch_res)
        tm_total = sum(int(r.get("tests_run", 0)) for r in batch_res)
        by_cat: Dict[str, Dict[str, int]] = defaultdict(lambda: {"total": 0, "passed": 0})
        err_samples: List[Dict[str, Any]] = []
        for r in batch_res:
            c = py_exec_cats.get(str(r.get("id")), "unknown")
            by_cat[c]["total"] += 1
            if r.get("passed"):
                by_cat[c]["passed"] += 1
            elif len(err_samples) < 10:
                err_samples.append(
                    {"id": r.get("id"), "category": c, "error": r.get("error", "")}
                )
        exec_summary = {
            "executed": True,
            "blocks_total": len(batch_res),
            "blocks_passed": passed,
            "pass_rate": round(passed / len(batch_res), 6) if batch_res else 1.0,
            "unittest_classes_run": tc_total,
            "unittest_methods_run": tm_total,
            "timeouts": timeouts,
            "failures": len(batch_res) - passed,
            "by_category": dict(sorted(by_cat.items())),
            "sample_errors": err_samples,
        }

    ok = (
        schema_errs == 0
        and dup_ids == 0
        and syn_errs == 0
        and inv_errs == 0
        and dh2_errs == 0
        and sec_errs == 0
        and cld_errs == 0
        and ph_errs == 0
        and (not exec_summary["executed"] or exec_summary["failures"] == 0)
    )
    report: Dict[str, Any] = {
        "split": split_name,
        "ok": ok,
        "rows": len(rows),
        "duplicate_ids": dup_ids,
        "schema_errors": schema_errs,
        "py_blocks_checked": py_n,
        "py_blocks_ast_valid": py_ok,
        "py_ast_pass_rate": round(py_ok / py_n, 6) if py_n else 1.0,
        "json_blocks_checked": js_n,
        "json_blocks_valid": js_ok,
        "json_pass_rate": round(js_ok / js_n, 6) if js_n else 1.0,
        "syntax_errors": syn_errs,
        "invariant_errors": inv_errs,
        "dh2_violations": dh2_errs,
        "secret_leaks": sec_errs,
        "cloud_leaks": cld_errs,
        "placeholder_hits": ph_errs,
        "domain_invariants": {
            "percolator_checked_math": {"checked": percolator_checked, "passed": percolator_ok},
            "swiftui_compose_elf16kb": {"checked": mobile_ui_checked, "passed": mobile_ui_ok},
            "rust_ffi_migrations_jsonl": {"checked": rust_ffi_checked, "passed": rust_ffi_ok},
            "json_swl_manifests": {"checked": json_contract_checked, "passed": json_contract_ok},
        },
        "python_sandbox_execution": exec_summary,
        "categories": dict(sorted(cat_counts.items())),
        "languages": dict(sorted(lang_counts.items())),
        "sample_failures": sample_failures,
        "elapsed_ms": round((time.perf_counter() - t0) * 1000.0, 2),
    }
    return report, user_norms


def audit_trackb_corpus(
    dataset_dir: Path = DEFAULT_DATASET_DIR,
    *,
    run_python_sandbox: bool = True,
    sandbox_timeout_s: float = 3.0,
) -> Dict[str, Any]:
    """Mode A: Independently audit train + valid Track B coding JSONL splits."""
    train_path = dataset_dir / "train_lfm3_coding.jsonl"
    valid_path = dataset_dir / "valid_lfm3_coding.jsonl"
    missing = [str(p) for p in (train_path, valid_path) if not p.is_file()]
    if missing:
        return {
            "mode": "audit_corpus",
            "status": "missing_dataset_files",
            "ok": False,
            "dataset_dir": str(dataset_dir),
            "missing_files": missing,
        }

    train_rows = _load_jsonl(train_path)
    valid_rows = _load_jsonl(valid_path)
    train_rep, train_norms = audit_trackb_split(
        train_rows,
        split_name="train",
        run_python_sandbox=run_python_sandbox,
        sandbox_timeout_s=sandbox_timeout_s,
    )
    valid_rep, valid_norms = audit_trackb_split(
        valid_rows,
        split_name="valid",
        run_python_sandbox=run_python_sandbox,
        sandbox_timeout_s=sandbox_timeout_s,
    )
    overlap = len(train_norms & valid_norms)

    combined_py_n = train_rep["py_blocks_checked"] + valid_rep["py_blocks_checked"]
    combined_py_ok = train_rep["py_blocks_ast_valid"] + valid_rep["py_blocks_ast_valid"]
    combined_js_n = train_rep["json_blocks_checked"] + valid_rep["json_blocks_checked"]
    combined_js_ok = train_rep["json_blocks_valid"] + valid_rep["json_blocks_valid"]
    exec_total = (
        train_rep["python_sandbox_execution"]["blocks_total"]
        + valid_rep["python_sandbox_execution"]["blocks_total"]
    )
    exec_passed = (
        train_rep["python_sandbox_execution"]["blocks_passed"]
        + valid_rep["python_sandbox_execution"]["blocks_passed"]
    )
    exec_tests = (
        train_rep["python_sandbox_execution"]["unittest_methods_run"]
        + valid_rep["python_sandbox_execution"]["unittest_methods_run"]
    )
    all_ok = bool(train_rep["ok"] and valid_rep["ok"] and overlap == 0)

    return {
        "mode": "audit_corpus",
        "status": "passed" if all_ok else "failed",
        "ok": all_ok,
        "dataset_dir": str(dataset_dir),
        "total_rows": train_rep["rows"] + valid_rep["rows"],
        "train_valid_prompt_overlap": overlap,
        "combined_summary": {
            "py_blocks_checked": combined_py_n,
            "py_blocks_ast_valid": combined_py_ok,
            "py_ast_pass_rate": round(combined_py_ok / combined_py_n, 6) if combined_py_n else 1.0,
            "json_blocks_checked": combined_js_n,
            "json_blocks_valid": combined_js_ok,
            "json_pass_rate": round(combined_js_ok / combined_js_n, 6) if combined_js_n else 1.0,
            "dh2_violations": train_rep["dh2_violations"] + valid_rep["dh2_violations"],
            "syntax_errors": train_rep["syntax_errors"] + valid_rep["syntax_errors"],
            "invariant_errors": train_rep["invariant_errors"] + valid_rep["invariant_errors"],
            "secret_leaks": train_rep["secret_leaks"] + valid_rep["secret_leaks"],
            "cloud_leaks": train_rep["cloud_leaks"] + valid_rep["cloud_leaks"],
            "placeholder_hits": train_rep["placeholder_hits"] + valid_rep["placeholder_hits"],
            "sandbox_py_blocks_executed": exec_total if run_python_sandbox else 0,
            "sandbox_py_blocks_passed": exec_passed if run_python_sandbox else 0,
            "sandbox_py_pass_rate": (
                round(exec_passed / exec_total, 6) if (run_python_sandbox and exec_total) else None
            ),
            "sandbox_unittest_methods_run": exec_tests if run_python_sandbox else 0,
        },
        "splits": {"train": train_rep, "valid": valid_rep},
    }


# ---------------------------------------------------------------------------
# Mode B: Live CPU-Only 4-Bit KV Benchmark on LFM3-1.7B-GSQ GGUF
# ---------------------------------------------------------------------------

def resolve_llama_binary(explicit_bin: Optional[Path] = None) -> Optional[Path]:
    """Locate llama-completion (preferred) or llama-cli."""
    if explicit_bin is not None:
        return explicit_bin if explicit_bin.is_file() else None
    for name in ("llama-completion", "llama-cli"):
        found = shutil.which(name)
        if found:
            return Path(found)
        for cand in (Path("/opt/homebrew/bin") / name, Path("/usr/local/bin") / name):
            if cand.is_file():
                return cand
    return None


LIVE_FORMAT_SUFFIX = (
    " Output ONLY concise fenced Markdown code blocks matching the requested language(s) "
    "with no tool_call tags, no docstrings, and no extra prose."
)


def format_lfm3_chatml_prompt(
    system_prompt: str, user_prompt: str, *, concise_code_only: bool = True
) -> str:
    """Format ChatML prompt with empty <think></think> block for deterministic coding output."""
    sys_full = (
        f"{system_prompt.rstrip()}{LIVE_FORMAT_SUFFIX}"
        if concise_code_only
        else system_prompt
    )
    return (
        f"<|im_start|>system\n{sys_full}\n<|im_end|>\n"
        f"<|im_start|>user\n{user_prompt}\n<|im_end|>\n"
        "<|im_start|>assistant\n<think>\n</think>\n"
    )


def build_llama_command(
    *,
    binary: Path,
    gguf_path: Path,
    prompt_file: Path,
    system_prompt: str = "",
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    ngl: int = 0,
    device: str = "none",
    threads: int = 4,
    ctx_size: int = 2048,
    max_tokens: int = 320,
    temp: float = 0.0,
    seed: int = 42,
) -> List[str]:
    """Construct llama-completion / llama-cli command enforcing DH2 4-bit KV + CPU-only."""
    nk, nv = validate_runtime_kv_types(kv_k, kv_v)
    validate_cpu_only_config(ngl, device)

    base = [
        str(binary),
        "-m",
        str(gguf_path),
        "-dev",
        "none",
        "-ngl",
        "0",
        "--no-op-offload",
        "-t",
        str(threads),
        "-c",
        str(ctx_size),
        "-ctk",
        nk,
        "-ctv",
        nv,
        "-fa",
        "on",
        "--no-repack",
        "-n",
        str(max_tokens),
        "--temp",
        f"{temp:.2f}",
        "-s",
        str(seed),
        "--no-warmup",
    ]
    if binary.name == "llama-completion":
        return base + [
            "-no-cnv",
            "--no-display-prompt",
            "-lv",
            "4",
            "-f",
            str(prompt_file),
        ]
    cmd = base + [
        "--single-turn",
        "--simple-io",
        "--no-display-prompt",
        "--show-timings",
        "--reasoning",
        "off",
        "--reasoning-budget",
        "0",
        "-f",
        str(prompt_file),
    ]
    if system_prompt:
        cmd.extend(["-sys", system_prompt])
    return cmd


def parse_llama_runtime_telemetry(stdout: str, stderr: str) -> Dict[str, Any]:
    """Extract verified GPU offload count, runtime KV cache types/MiB, and exact tok/s."""
    combined = f"{stderr}\n{stdout}"
    gpu_offloaded: Optional[int] = None
    total_layers: Optional[int] = None
    m_gpu = GPU_OFFLOAD_RE.search(combined)
    if m_gpu:
        gpu_offloaded = int(m_gpu.group(1))
        total_layers = int(m_gpu.group(2))

    kv_types_k: List[str] = []
    kv_types_v: List[str] = []
    kv_mib_total = 0.0
    for m_kv in KV_CACHE_LINE_RE.finditer(combined):
        kv_mib_total += float(m_kv.group(1))
        kv_types_k.append(m_kv.group(2).strip().lower())
        kv_types_v.append(m_kv.group(3).strip().lower())

    load_ms = float(m.group(1)) if (m := PERF_LOAD_RE.search(combined)) else None
    prompt_ms = prompt_tokens = prompt_tps = None
    m_p = PERF_PROMPT_RE.search(combined)
    if m_p:
        prompt_ms = float(m_p.group(1))
        prompt_tokens = int(m_p.group(2))
        prompt_tps = float(m_p.group(3))

    eval_ms = eval_tokens = eval_tps = None
    m_e = PERF_EVAL_RE.search(combined)
    if m_e:
        eval_ms = float(m_e.group(1))
        eval_tokens = int(m_e.group(2))
        eval_tps = float(m_e.group(3))

    if prompt_tps is None or eval_tps is None:
        m_cli = CLI_TIMINGS_RE.search(combined)
        if m_cli:
            prompt_tps = prompt_tps if prompt_tps is not None else float(m_cli.group(1))
            eval_tps = eval_tps if eval_tps is not None else float(m_cli.group(2))

    return {
        "gpu_layers_offloaded": gpu_offloaded,
        "total_layers": total_layers,
        "kv_types_k_observed": sorted(set(kv_types_k)),
        "kv_types_v_observed": sorted(set(kv_types_v)),
        "kv_cache_total_mib": round(kv_mib_total, 2) if kv_types_k else None,
        "load_ms": round(load_ms, 2) if load_ms is not None else None,
        "prompt_eval_ms": round(prompt_ms, 2) if prompt_ms is not None else None,
        "prompt_tokens": prompt_tokens,
        "prompt_eval_tps": round(prompt_tps, 2) if prompt_tps is not None else None,
        "eval_ms": round(eval_ms, 2) if eval_ms is not None else None,
        "eval_tokens": eval_tokens,
        "eval_tps": round(eval_tps, 2) if eval_tps is not None else None,
    }


def _clean_completion_stdout(stdout: str, binary_name: str, user_prompt: str) -> str:
    text = stdout.strip()
    if text.endswith("[end of text]"):
        text = text[: -len("[end of text]")].strip()
    if binary_name == "llama-cli":
        marker = f"> {user_prompt}"
        idx = text.find(marker)
        if idx != -1:
            text = text[idx + len(marker) :].strip()
        text = CLI_TIMINGS_RE.sub("", text)
        text = re.sub(r"\n?Exiting\.\.\.\s*$", "", text).strip()
    return text


def select_diverse_valid_sample(
    valid_rows: Sequence[Dict[str, Any]], sample_size: int = 15
) -> List[Dict[str, Any]]:
    """Deterministically pick a stratified sample across all Track B categories & sub-languages."""
    buckets: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    for row in valid_rows:
        cat = str(row.get("category", "unknown"))
        lang = str(row.get("language", "unknown"))
        key = f"{cat}:{lang}" if cat == "swiftui_compose_elf16kb" else cat
        buckets[key].append(row)
    for key in buckets:
        buckets[key].sort(key=lambda r: str(r.get("id", "")))

    ordered_keys = [
        "python_stdlib_tools",
        "json_swl_manifests",
        "percolator_checked_math",
        "rust_ffi_migrations_jsonl",
        "swiftui_compose_elf16kb:swift",
        "swiftui_compose_elf16kb:kotlin",
        "swiftui_compose_elf16kb:cmake+python",
        "python_bugfix_unittest",
    ]
    for extra in sorted(buckets):
        if extra not in ordered_keys:
            ordered_keys.append(extra)

    selected: List[Dict[str, Any]] = []
    cursors: Dict[str, int] = {k: 0 for k in ordered_keys}
    while len(selected) < sample_size:
        progressed = False
        for key in ordered_keys:
            if len(selected) >= sample_size:
                break
            rows = buckets.get(key) or []
            pos = cursors[key]
            if pos < len(rows):
                # Spread across index steps to cover distinct task kinds inside each category
                step_idx = (pos * 7) % len(rows)
                cand = rows[step_idx]
                if cand not in selected:
                    selected.append(cand)
                    progressed = True
                else:
                    for alt in rows:
                        if alt not in selected:
                            selected.append(alt)
                            progressed = True
                            break
                cursors[key] += 1
        if not progressed:
            break
    return selected


def evaluate_live_response(
    row: Dict[str, Any], response_text: str, *, sandbox_timeout_s: float = 5.0
) -> Dict[str, Any]:
    """Evaluate a live LFM3 completion for syntax, static invariants, DH2, and sandboxed tests."""
    cat = str(row.get("category", "unknown"))
    lang = str(row.get("language", "unknown"))
    target_file = str(row.get("target_file", ""))
    blocks = extract_code_blocks(response_text)
    py_blocks = [b for b in blocks if b.lang == "python"]
    js_blocks = [b for b in blocks if b.lang == "json"]
    rust_blocks = [b for b in blocks if b.lang == "rust"]

    syntax_errors: List[str] = []
    py_ast_valid = False
    json_valid = False
    raw_unfenced_json = False

    if py_blocks:
        all_py_ok = True
        for b in py_blocks:
            try:
                ast.parse(b.body)
            except SyntaxError as exc:
                all_py_ok = False
                syntax_errors.append(f"py_syntax:{exc.msg}")
        py_ast_valid = all_py_ok

    if js_blocks:
        all_js_ok = True
        for b in js_blocks:
            try:
                json.loads(b.body)
            except json.JSONDecodeError as exc:
                all_js_ok = False
                syntax_errors.append(f"json_syntax:{exc.msg}")
        json_valid = all_js_ok
    elif cat == "json_swl_manifests" and response_text.strip().startswith("{"):
        try:
            json.loads(response_text.strip())
            json_valid = True
            raw_unfenced_json = True
        except json.JSONDecodeError as exc:
            syntax_errors.append(f"raw_json_syntax:{exc.msg}")

    # Determine primary syntax validity per task language
    if cat == "json_swl_manifests":
        syntax_valid = json_valid
        if not js_blocks and not raw_unfenced_json:
            syntax_errors.append("missing_json_block")
    elif cat in ("python_stdlib_tools", "python_bugfix_unittest"):
        syntax_valid = bool(py_blocks) and py_ast_valid
        if not py_blocks:
            syntax_errors.append("missing_python_block")
    elif cat == "percolator_checked_math":
        rs_ok = bool(rust_blocks) and all(_balanced_delimiters(b.body) for b in rust_blocks)
        if not rust_blocks:
            syntax_errors.append("missing_rust_block")
        elif not rs_ok:
            syntax_errors.append("rust_unbalanced_delimiters")
        syntax_valid = rs_ok and (py_ast_valid if py_blocks else False)
        if not py_blocks:
            syntax_errors.append("missing_python_block")
    elif cat == "rust_ffi_migrations_jsonl":
        rs_ok = bool(rust_blocks) and all(_balanced_delimiters(b.body) for b in rust_blocks)
        if not rust_blocks:
            syntax_errors.append("missing_rust_block")
        elif not rs_ok:
            syntax_errors.append("rust_unbalanced_delimiters")
        syntax_valid = rs_ok
    elif cat == "swiftui_compose_elf16kb":
        if lang == "cmake+python":
            cm_blocks = [b for b in blocks if b.lang == "cmake"]
            cm_ok = bool(cm_blocks) and all(_balanced_delimiters(b.body) for b in cm_blocks)
            if not cm_blocks:
                syntax_errors.append("missing_cmake_block")
            syntax_valid = cm_ok and bool(py_blocks) and py_ast_valid
        else:
            target_blocks = [b for b in blocks if b.lang == lang]
            t_ok = bool(target_blocks) and all(_balanced_delimiters(b.body) for b in target_blocks)
            if not target_blocks:
                syntax_errors.append(f"missing_{lang}_block")
            elif not t_ok:
                syntax_errors.append(f"{lang}_unbalanced_delimiters")
            syntax_valid = t_ok
    else:
        syntax_valid = len(syntax_errors) == 0 and len(blocks) > 0

    # Domain static invariants
    inv_errors: List[str] = []
    if cat == "json_swl_manifests" and json_valid:
        raw_js = js_blocks[0].body if js_blocks else response_text.strip()
        inv_errors.extend(check_json_contract_invariants(json.loads(raw_js)))
    elif cat == "percolator_checked_math":
        inv_errors.extend(check_percolator_invariants(rust_blocks, py_blocks))
    elif cat == "rust_ffi_migrations_jsonl":
        inv_errors.extend(check_rust_ffi_invariants(rust_blocks, target_file))
    elif cat == "swiftui_compose_elf16kb":
        inv_errors.extend(check_mobile_ui_elf_invariants(blocks, lang, response_text))

    dh2_violations = check_dh2_violations(response_text, blocks)

    # Isolated sandboxed Python execution whenever AST-valid Python block exists
    py_exec: Optional[Dict[str, Any]] = None
    if py_blocks and py_ast_valid:
        combined_py = "\n\n".join(b.body for b in py_blocks)
        py_exec = run_sandboxed_python_code(
            combined_py, item_id=str(row.get("id", "live")), timeout_s=sandbox_timeout_s
        )

    return {
        "blocks_extracted": len(blocks),
        "raw_unfenced_json": raw_unfenced_json,
        "syntax_valid": syntax_valid,
        "py_ast_valid": py_ast_valid if py_blocks else None,
        "json_valid": json_valid if (js_blocks or raw_unfenced_json) else None,
        "syntax_errors": syntax_errors,
        "invariant_errors": inv_errors,
        "invariants_passed": len(inv_errors) == 0 and syntax_valid,
        "dh2_violations": dh2_violations,
        "python_sandbox": py_exec,
    }


def run_live_cpu_benchmark(
    *,
    dataset_dir: Path = DEFAULT_DATASET_DIR,
    gguf_path: Path = DEFAULT_GGUF_PATH,
    llama_bin: Optional[Path] = None,
    kv_k: str = "q4_0",
    kv_v: str = "q4_0",
    ngl: int = 0,
    device: str = "none",
    threads: int = 4,
    ctx_size: int = 2048,
    max_tokens: int = 320,
    sample_size: int = 15,
    task_timeout_s: float = 120.0,
    sandbox_timeout_s: float = 5.0,
) -> Dict[str, Any]:
    """Mode B: Run CPU-only 4-bit KV live inference benchmark on LFM3-1.7B-GSQ."""
    # Enforce DH2 & CPU-only guards BEFORE checking files or launching subprocesses
    nk, nv = validate_runtime_kv_types(kv_k, kv_v)
    validate_cpu_only_config(ngl, device)

    resolved_bin = resolve_llama_binary(llama_bin)
    valid_path = dataset_dir / "valid_lfm3_coding.jsonl"
    missing: List[str] = []
    if resolved_bin is None:
        missing.append("llama-completion/llama-cli binary not found")
    if not gguf_path.is_file():
        missing.append(f"GGUF model missing: {gguf_path}")
    if not valid_path.is_file():
        missing.append(f"valid_lfm3_coding.jsonl missing: {valid_path}")

    if missing:
        return {
            "mode": "live_cpu_bench",
            "status": "skipped_binary_or_gguf_missing",
            "ok": True,
            "missing": missing,
            "kv_config": {"ctk": nk, "ctv": nv, "dh2_enforced": True},
            "cpu_only_config": {"ngl": ngl, "device": device, "threads": threads},
        }

    assert resolved_bin is not None
    valid_rows = _load_jsonl(valid_path)
    sample_rows = select_diverse_valid_sample(valid_rows, sample_size=sample_size)

    task_results: List[Dict[str, Any]] = []
    prompt_tps_vals: List[float] = []
    eval_tps_vals: List[float] = []
    kv_mib_vals: List[float] = []
    runtime_gpu_offload_violations = 0
    runtime_dh2_kv_violations = 0

    with tempfile.TemporaryDirectory(prefix="lfm3_live_cpu_") as tmpdir:
        tmp_path = Path(tmpdir)
        for idx, row in enumerate(sample_rows):
            msgs = row["messages"]
            sys_prompt = str(msgs[0]["content"])
            user_prompt = str(msgs[1]["content"])
            pfile = tmp_path / f"prompt_{idx:02d}.txt"
            if resolved_bin.name == "llama-completion":
                pfile.write_text(
                    format_lfm3_chatml_prompt(
                        sys_prompt, user_prompt, concise_code_only=True
                    ),
                    encoding="utf-8",
                )
            else:
                pfile.write_text(user_prompt, encoding="utf-8")

            cmd = build_llama_command(
                binary=resolved_bin,
                gguf_path=gguf_path,
                prompt_file=pfile,
                system_prompt=f"{sys_prompt.rstrip()}{LIVE_FORMAT_SUFFIX}",
                kv_k=nk,
                kv_v=nv,
                ngl=ngl,
                device=device,
                threads=threads,
                ctx_size=ctx_size,
                max_tokens=max_tokens,
                temp=0.0,
                seed=42 + idx,
            )
            t0 = time.perf_counter()
            timed_out = False
            try:
                proc = subprocess.run(
                    cmd,
                    capture_output=True,
                    encoding="utf-8",
                    errors="replace",
                    env=_scrubbed_env(),
                    timeout=task_timeout_s,
                )
                rc = proc.returncode
                stdout, stderr = _ensure_text(proc.stdout), _ensure_text(proc.stderr)
            except subprocess.TimeoutExpired as exc:
                timed_out = True
                rc = -1
                stdout = _ensure_text(exc.stdout)
                stderr = _ensure_text(exc.stderr)
            wall_ms = round((time.perf_counter() - t0) * 1000.0, 2)

            telemetry = parse_llama_runtime_telemetry(stdout, stderr)
            if (
                telemetry["gpu_layers_offloaded"] is not None
                and telemetry["gpu_layers_offloaded"] != 0
            ):
                runtime_gpu_offload_violations += 1
            for kv_t in telemetry["kv_types_k_observed"] + telemetry["kv_types_v_observed"]:
                if kv_t in FORBIDDEN_KV_TYPES or kv_t not in ALLOWED_RUNTIME_KV_TYPES:
                    runtime_dh2_kv_violations += 1

            if telemetry["prompt_eval_tps"] is not None:
                prompt_tps_vals.append(telemetry["prompt_eval_tps"])
            if telemetry["eval_tps"] is not None:
                eval_tps_vals.append(telemetry["eval_tps"])
            if telemetry["kv_cache_total_mib"] is not None:
                kv_mib_vals.append(telemetry["kv_cache_total_mib"])

            completion = _clean_completion_stdout(stdout, resolved_bin.name, user_prompt)
            ev = evaluate_live_response(row, completion, sandbox_timeout_s=sandbox_timeout_s)
            truncated = (
                telemetry["eval_tokens"] is not None
                and telemetry["eval_tokens"] >= max(1, max_tokens - 2)
            )

            task_results.append(
                {
                    "id": row["id"],
                    "category": row["category"],
                    "language": row["language"],
                    "target_file": row.get("target_file", ""),
                    "exit_code": rc,
                    "timed_out": timed_out,
                    "truncated_at_max_tokens": truncated,
                    "wall_ms": wall_ms,
                    "telemetry": telemetry,
                    "evaluation": ev,
                    "response_preview": completion[:240],
                }
            )

    n = len(task_results)
    syntax_passed = sum(1 for t in task_results if t["evaluation"]["syntax_valid"])
    invariants_passed = sum(1 for t in task_results if t["evaluation"]["invariants_passed"])
    dh2_clean = sum(1 for t in task_results if not t["evaluation"]["dh2_violations"])

    py_tasks = [t for t in task_results if t["evaluation"]["python_sandbox"] is not None]
    py_exec_passed = sum(1 for t in py_tasks if t["evaluation"]["python_sandbox"]["passed"])
    py_ut_tasks = [
        t for t in py_tasks if t["evaluation"]["python_sandbox"].get("test_classes", 0) > 0
    ]
    py_ut_passed = sum(1 for t in py_ut_tasks if t["evaluation"]["python_sandbox"]["passed"])

    # Expected Python-bearing tasks (even if model emitted invalid syntax so sandbox didn't run)
    expected_py_tasks = [
        t
        for t in task_results
        if t["category"] in ("python_stdlib_tools", "python_bugfix_unittest", "percolator_checked_math")
        or t["language"] == "cmake+python"
    ]
    expected_py_ast_valid = sum(
        1 for t in expected_py_tasks if t["evaluation"]["py_ast_valid"] is True
    )
    expected_js_tasks = [t for t in task_results if t["category"] == "json_swl_manifests"]
    expected_js_valid = sum(
        1 for t in expected_js_tasks if t["evaluation"]["json_valid"] is True
    )

    by_cat: Dict[str, Dict[str, Any]] = {}
    for cat in sorted({t["category"] for t in task_results}):
        grp = [t for t in task_results if t["category"] == cat]
        grp_py = [t for t in grp if t["evaluation"]["python_sandbox"] is not None]
        by_cat[cat] = {
            "total": len(grp),
            "syntax_valid": sum(1 for t in grp if t["evaluation"]["syntax_valid"]),
            "invariants_passed": sum(1 for t in grp if t["evaluation"]["invariants_passed"]),
            "dh2_clean": sum(1 for t in grp if not t["evaluation"]["dh2_violations"]),
            "py_sandbox_ran": len(grp_py),
            "py_sandbox_passed": sum(
                1 for t in grp_py if t["evaluation"]["python_sandbox"]["passed"]
            ),
        }

    def _stats(vals: Sequence[float]) -> Dict[str, Optional[float]]:
        if not vals:
            return {"mean": None, "median": None, "min": None, "max": None}
        return {
            "mean": round(statistics.mean(vals), 2),
            "median": round(statistics.median(vals), 2),
            "min": round(min(vals), 2),
            "max": round(max(vals), 2),
        }

    safety_ok = runtime_gpu_offload_violations == 0 and runtime_dh2_kv_violations == 0
    return {
        "mode": "live_cpu_bench",
        "status": "completed" if safety_ok else "safety_violation",
        "ok": safety_ok,
        "binary": str(resolved_bin),
        "gguf_path": str(gguf_path),
        "gguf_bytes": gguf_path.stat().st_size,
        "kv_config": {"ctk": nk, "ctv": nv, "flash_attn": "on", "dh2_enforced": True},
        "cpu_only_config": {
            "device": "none",
            "ngl": 0,
            "no_op_offload": True,
            "no_repack": True,
            "threads": threads,
            "ctx_size": ctx_size,
            "max_tokens": max_tokens,
            "concise_code_format_suffix": True,
        },
        "runtime_safety_verification": {
            "gpu_offload_violations": runtime_gpu_offload_violations,
            "dh2_kv_runtime_violations": runtime_dh2_kv_violations,
            "observed_kv_cache_mib_mean": _stats(kv_mib_vals)["mean"],
            "verified_zero_gpu_layers_tasks": sum(
                1 for t in task_results if t["telemetry"]["gpu_layers_offloaded"] == 0
            ),
            "verified_4bit_kv_tasks": sum(
                1
                for t in task_results
                if t["telemetry"]["kv_types_k_observed"] == [nk]
                and t["telemetry"]["kv_types_v_observed"] == [nv]
            ),
        },
        "summary": {
            "tasks_total": n,
            "truncated_at_max_tokens_count": sum(
                1 for t in task_results if t["truncated_at_max_tokens"]
            ),
            "syntax_valid_count": syntax_passed,
            "syntax_valid_rate": round(syntax_passed / n, 4) if n else 0.0,
            "invariants_passed_count": invariants_passed,
            "invariants_passed_rate": round(invariants_passed / n, 4) if n else 0.0,
            "dh2_clean_count": dh2_clean,
            "dh2_clean_rate": round(dh2_clean / n, 4) if n else 0.0,
            "python_ast_valid_count": expected_py_ast_valid,
            "python_ast_total_tasks": len(expected_py_tasks),
            "python_ast_valid_rate": (
                round(expected_py_ast_valid / len(expected_py_tasks), 4)
                if expected_py_tasks
                else None
            ),
            "json_valid_count": expected_js_valid,
            "json_total_tasks": len(expected_js_tasks),
            "json_valid_rate": (
                round(expected_js_valid / len(expected_js_tasks), 4)
                if expected_js_tasks
                else None
            ),
            "python_sandbox_attempted": len(py_tasks),
            "python_sandbox_passed": py_exec_passed,
            "python_sandbox_pass_rate_of_attempted": (
                round(py_exec_passed / len(py_tasks), 4) if py_tasks else None
            ),
            "python_sandbox_pass_rate_of_py_tasks": (
                round(py_exec_passed / len(expected_py_tasks), 4)
                if expected_py_tasks
                else None
            ),
            "unittest_classes_attempted": len(py_ut_tasks),
            "unittest_classes_passed": py_ut_passed,
            "prompt_eval_tps": _stats(prompt_tps_vals),
            "generation_eval_tps": _stats(eval_tps_vals),
        },
        "by_category": by_cat,
        "tasks": task_results,
    }


def render_markdown_report(report: Dict[str, Any]) -> str:
    """Render concise, honest Markdown benchmark report from measured results."""
    lines: List[str] = [
        "# Track B `LFM3-1.7B-GSQ` On-Device Coding & 4-Bit KV Verification Report",
        "",
        f"- **Generated (UTC):** `{report['generated_at_utc']}`",
        f"- **Host:** `{report['host']['platform']} ({report['host']['machine']})`, Python `{report['host']['python']}`",
        f"- **Overall Status:** `{report['overall_status']}`",
        "",
    ]
    corpus = report.get("corpus_audit")
    if corpus:
        lines.append("## Mode A — Track B Coding Corpus Audit (All 5,000 Rows)")
        lines.append("")
        if corpus.get("status") == "missing_dataset_files":
            lines.append(f"- **Status:** `{corpus['status']}` — missing: `{corpus['missing_files']}`")
        else:
            cs = corpus["combined_summary"]
            lines.extend(
                [
                    f"- **Status:** `{corpus['status']}` (`{corpus['total_rows']}` rows; train/valid overlap = `{corpus['train_valid_prompt_overlap']}`)",
                    f"- **Python `ast.parse`:** `{cs['py_blocks_ast_valid']}/{cs['py_blocks_checked']}` (`{cs['py_ast_pass_rate'] * 100:.2f}%`)",
                    f"- **JSON `json.loads`:** `{cs['json_blocks_valid']}/{cs['json_blocks_checked']}` (`{cs['json_pass_rate'] * 100:.2f}%`)",
                    f"- **Domain Static Invariants (Percolator / Rust FFI / SwiftUI-Compose-16KB ELF / SWL JSON):** `{cs['invariant_errors']}` errors",
                    f"- **Lean DH2 Violations (`Q8_0`/`F16`/`F32` KV recommendations):** `{cs['dh2_violations']}`",
                    f"- **Hygiene Leaks (secrets / cloud URLs / placeholders):** `{cs['secret_leaks']}` / `{cs['cloud_leaks']}` / `{cs['placeholder_hits']}`",
                    f"- **Sandboxed Python Execution (`python3 -I`, sockets blocked):** `{cs['sandbox_py_blocks_passed']}/{cs['sandbox_py_blocks_executed']}` passed (`{cs['sandbox_unittest_methods_run']}` `unittest` methods verified)",
                    "",
                    "| Split | Rows | Python AST | JSON Valid | Static Invariants | DH2 Violations | Sandboxed Python Exec |",
                    "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
                ]
            )
            for sp_name in ("train", "valid"):
                sp = corpus["splits"][sp_name]
                sb = sp["python_sandbox_execution"]
                sb_str = f"{sb['blocks_passed']}/{sb['blocks_total']}" if sb["executed"] else "skipped"
                lines.append(
                    f"| `{sp_name}` | {sp['rows']} | {sp['py_blocks_ast_valid']}/{sp['py_blocks_checked']} | "
                    f"{sp['json_blocks_valid']}/{sp['json_blocks_checked']} | {sp['invariant_errors']} err | "
                    f"{sp['dh2_violations']} | {sb_str} |"
                )
        lines.append("")

    live = report.get("live_cpu_bench")
    if live:
        lines.append("## Mode B — Live CPU-Only 4-Bit KV Inference Benchmark (`LFM3-1.7B-GSQ`)")
        lines.append("")
        if live.get("status") == "skipped_binary_or_gguf_missing":
            lines.append(f"- **Status:** `skipped_binary_or_gguf_missing`")
            lines.append(f"- **Missing:** `{live['missing']}`")
        else:
            sm = live["summary"]
            rv = live["runtime_safety_verification"]
            cfg = live["cpu_only_config"]
            kvc = live["kv_config"]
            lines.extend(
                [
                    f"- **Status:** `{live['status']}`",
                    f"- **Model:** `{live['gguf_path']}` (`{live['gguf_bytes']:,}` bytes)",
                    f"- **Runner:** `{live['binary']}` (`-dev none -ngl 0 --no-op-offload -t {cfg['threads']} -c {cfg['ctx_size']} -ctk {kvc['ctk']} -ctv {kvc['ctv']} -fa on --no-repack`)",
                    f"- **Runtime Safety Verification:** `0` GPU layers offloaded verified on `{rv['verified_zero_gpu_layers_tasks']}/{sm['tasks_total']}` runs (`{rv['gpu_offload_violations']}` violations); 4-bit `{kvc['ctk']}/{kvc['ctv']}` KV verified on `{rv['verified_4bit_kv_tasks']}/{sm['tasks_total']}` runs (`{rv['dh2_kv_runtime_violations']}` violations); mean CPU KV buffer = `{rv['observed_kv_cache_mib_mean']}` MiB",
                    f"- **CPU Prompt Eval Throughput:** mean `{sm['prompt_eval_tps']['mean']}` t/s (median `{sm['prompt_eval_tps']['median']}`, range `{sm['prompt_eval_tps']['min']}–{sm['prompt_eval_tps']['max']}` t/s)",
                    f"- **CPU Generation Throughput:** mean `{sm['generation_eval_tps']['mean']}` t/s (median `{sm['generation_eval_tps']['median']}`, range `{sm['generation_eval_tps']['min']}–{sm['generation_eval_tps']['max']}` t/s)",
                    f"- **Syntax Validity (`ast.parse` / `json.loads` / balanced delims):** `{sm['syntax_valid_count']}/{sm['tasks_total']}` (`{sm['syntax_valid_rate'] * 100:.1f}%`; truncated at `max_tokens={cfg['max_tokens']}`: `{sm.get('truncated_at_max_tokens_count', 0)}`)",
                    f"- **Domain Static Invariants Passed:** `{sm['invariants_passed_count']}/{sm['tasks_total']}` (`{sm['invariants_passed_rate'] * 100:.1f}%`)",
                    f"- **Python `ast.parse` Rate:** `{sm['python_ast_valid_count']}/{sm['python_ast_total_tasks']}`",
                    f"- **JSON `json.loads` Rate:** `{sm['json_valid_count']}/{sm['json_total_tasks']}`",
                    f"- **Sandboxed Python Execution Pass Rate:** `{sm['python_sandbox_passed']}/{sm['python_sandbox_attempted']}` of AST-valid attempts (`{sm['python_sandbox_passed']}/{sm['python_ast_total_tasks']}` of all Python-bearing tasks; `{sm['unittest_classes_passed']}/{sm['unittest_classes_attempted']}` unittest suites passed)",
                    f"- **Lean DH2 Clean Responses:** `{sm['dh2_clean_count']}/{sm['tasks_total']}` (`{sm['dh2_clean_rate'] * 100:.1f}%`)",
                    "",
                    "### Per-Task Measured Results",
                    "",
                    "| Task ID | Category | Lang | Prompt t/s | Gen t/s | Syntax | Invariants | Py Sandbox | DH2 |",
                    "| --- | --- | --- | ---: | ---: | :---: | :---: | :---: | :---: |",
                ]
            )
            for t in live["tasks"]:
                tel = t["telemetry"]
                ev = t["evaluation"]
                sb = ev["python_sandbox"]
                sb_s = "PASS" if (sb and sb["passed"]) else ("FAIL" if sb else "n/a")
                lines.append(
                    f"| `{t['id']}` | `{t['category']}` | `{t['language']}` | "
                    f"{tel['prompt_eval_tps']} | {tel['eval_tps']} | "
                    f"{'PASS' if ev['syntax_valid'] else 'FAIL'} | "
                    f"{'PASS' if ev['invariants_passed'] else 'FAIL'} | "
                    f"{sb_s} | {'OK' if not ev['dh2_violations'] else 'VIOLATION'} |"
                )
        lines.append("")
    return "\n".join(lines)


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="Track B LFM3-1.7B-GSQ coding corpus verifier & CPU-only 4-bit KV benchmark."
    )
    ap.add_argument("--audit-corpus", action="store_true", help="Mode A: verify all Track B corpus rows.")
    ap.add_argument("--live-cpu-bench", action="store_true", help="Mode B: CPU-only 4-bit KV live inference.")
    ap.add_argument("--dataset-dir", type=Path, default=DEFAULT_DATASET_DIR)
    ap.add_argument("--gguf", type=Path, default=DEFAULT_GGUF_PATH)
    ap.add_argument("--llama-bin", type=Path, default=None)
    ap.add_argument("--kv-k", default="q4_0", help="4-bit K cache type (q4_0/q4_1/iq4_nl; DH2 rejects q8_0/f16/f32).")
    ap.add_argument("--kv-v", default="q4_0", help="4-bit V cache type (q4_0/q4_1/iq4_nl; DH2 rejects q8_0/f16/f32).")
    ap.add_argument("--ngl", type=int, default=0, help="Must remain 0 (strict CPU-only guard).")
    ap.add_argument("--device", default="none", help="Must remain 'none' (strict CPU-only guard).")
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--ctx-size", type=int, default=2048)
    ap.add_argument("--max-tokens", type=int, default=512)
    ap.add_argument("--live-samples", type=int, default=16)
    ap.add_argument("--task-timeout", type=float, default=120.0)
    ap.add_argument("--sandbox-timeout", type=float, default=5.0)
    ap.add_argument("--no-sandbox", action="store_true", help="Skip sandboxed Python execution in Mode A.")
    ap.add_argument("--json-out", type=Path, default=None)
    ap.add_argument("--md-out", type=Path, default=None)
    args = ap.parse_args(argv)

    run_corpus = args.audit_corpus or not args.live_cpu_bench
    run_live = args.live_cpu_bench

    try:
        if run_live:
            validate_runtime_kv_types(args.kv_k, args.kv_v)
            validate_cpu_only_config(args.ngl, args.device)
    except (DH2ViolationError, GPUContentionViolationError) as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2), file=sys.stderr)
        return 2

    report: Dict[str, Any] = {
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python": platform.python_version(),
        },
        "overall_status": "ok",
    }
    ok_all = True
    if run_corpus:
        c_rep = audit_trackb_corpus(
            args.dataset_dir,
            run_python_sandbox=not args.no_sandbox,
            sandbox_timeout_s=args.sandbox_timeout,
        )
        report["corpus_audit"] = c_rep
        ok_all = ok_all and bool(c_rep.get("ok"))
    if run_live:
        l_rep = run_live_cpu_benchmark(
            dataset_dir=args.dataset_dir,
            gguf_path=args.gguf,
            llama_bin=args.llama_bin,
            kv_k=args.kv_k,
            kv_v=args.kv_v,
            ngl=args.ngl,
            device=args.device,
            threads=args.threads,
            ctx_size=args.ctx_size,
            max_tokens=args.max_tokens,
            sample_size=args.live_samples,
            task_timeout_s=args.task_timeout,
            sandbox_timeout_s=args.sandbox_timeout,
        )
        report["live_cpu_bench"] = l_rep
        ok_all = ok_all and bool(l_rep.get("ok"))

    report["overall_status"] = "passed" if ok_all else "failed"
    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if args.md_out is not None:
        args.md_out.parent.mkdir(parents=True, exist_ok=True)
        args.md_out.write_text(render_markdown_report(report) + "\n", encoding="utf-8")

    summary_out = {
        "overall_status": report["overall_status"],
        "corpus_audit": (
            {
                "status": report["corpus_audit"]["status"],
                "total_rows": report["corpus_audit"].get("total_rows"),
                "combined_summary": report["corpus_audit"].get("combined_summary"),
            }
            if "corpus_audit" in report
            else None
        ),
        "live_cpu_bench": (
            {
                "status": report["live_cpu_bench"]["status"],
                "runtime_safety_verification": report["live_cpu_bench"].get(
                    "runtime_safety_verification"
                ),
                "summary": report["live_cpu_bench"].get("summary"),
            }
            if "live_cpu_bench" in report
            else None
        ),
    }
    print(json.dumps(summary_out, indent=2))
    return 0 if ok_all else 1


if __name__ == "__main__":
    raise SystemExit(main())
