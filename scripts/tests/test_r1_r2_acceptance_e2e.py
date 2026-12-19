#!/usr/bin/env python3
"""Opaque-box E2E acceptance test suite for R1/R2/R3 FunctionGemma workflow enhancements.

Compatible with:
  - CI parity & bare-venv discovery:
      python3 -I -m unittest discover -s scripts/tests -p 'test_r1_r2_acceptance_e2e.py' -v
  - Strict M4 E2E gate:
      SELFWARE_E2E_STRICT=1 SELFWARE_BIN=/path/to/selfware python3 -I -m unittest discover -s scripts/tests -p 'test_r1_r2_acceptance_e2e.py' -v
  - Live structured JSON runner:
      python3 -I scripts/tests/test_r1_r2_acceptance_e2e.py --live [--strict] [--report <path>]

Design invariants:
  - Python 3.9+ standard library only (`from __future__ import annotations`, zero ML/third-party imports).
  - Never invokes `cargo`, never mutates `data/boot_fg/`, `models/`, `target/`, or sibling worktrees.
  - Strictness gate:
      * Explicit `SELFWARE_BIN` MUST exist, be executable, and pass `tools --help` (always fails loudly).
      * `SELFWARE_E2E_STRICT=1` or `--strict` fails loudly on any missing M1/M2/M3/R3 deliverable or skip.
      * Non-strict `unittest` discovery runs Tier 0 offline self-tests with 0 skips and uses `skipTest`
        for unlanded M1/M2/M3/untracked working-tree deliverables.
      * `--live` (`run_live_suite`) never reports `"overall_status": "PASS"` or exits `0` when any stage
        is `SKIPPED`: `PASS` requires `FAIL == 0` and `SKIPPED == 0` (exit `0`), `FAIL > 0` reports
        `"FAIL"` (exit `1`), and `FAIL == 0` with `SKIPPED > 0` reports `"SKIPPED"` and exits non-zero
        (`2` in non-strict mode, `1` under `--strict` / `SELFWARE_E2E_STRICT=1`).
"""

from __future__ import annotations

import argparse
import ast
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple
import unicodedata
import unittest
import zipfile


REPO_ROOT = Path(__file__).resolve().parents[2]
DOCS_DIR = REPO_ROOT / "docs"
SCRIPTS_DIR = REPO_ROOT / "scripts"
DATA_BOOT_FG_DIR = REPO_ROOT / "data" / "boot_fg"
BENCHMARKS_DIR = REPO_ROOT / "benchmarks"
DISK_GUARD = SCRIPTS_DIR / "disk_guard.sh"
R1_DESIGN_DOC = DOCS_DIR / "FUNCTIONGEMMA_WORKFLOW_ENHANCEMENTS.md"
GEN_SCRIPT = SCRIPTS_DIR / "generate_fg_reverse_dataset.py"
INSTALL_SH = SCRIPTS_DIR / "install.sh"
INSTALL_PS1 = SCRIPTS_DIR / "install.ps1"
GETTING_STARTED_MD = DOCS_DIR / "getting-started.md"
NATIVE_SERVER_RS = REPO_ROOT / "src" / "engine" / "native_server.rs"
AGENT_DIR = REPO_ROOT / "src" / "agent"
RELEASE_WORKTREE = Path.home() / ".cache" / "selfware-work" / "release-v0915-mobile"

FORBIDDEN_ML_AND_THIRD_PARTY_IMPORTS: Set[str] = {
    "mlx",
    "mlx_lm",
    "datasets",
    "huggingface_hub",
    "safetensors",
    "transformers",
    "numpy",
    "torch",
    "gguf",
    "pytest",
    "yaml",
    "jsonschema",
}

EXPECTED_CRITICAL_TOOLS: Set[str] = {
    "file_read",
    "file_write",
    "file_edit",
    "file_multi_edit",
    "file_delete",
    "directory_tree",
    "shell_exec",
    "grep_search",
    "glob_find",
    "symbol_search",
    "cargo_check",
    "cargo_test",
    "git_status",
    "git_diff",
    "http_request",
    "browser_fetch",
    "tool_search",
}

EXPECTED_CONTEXT_TOOLS: Set[str] = {
    "context_status",
    "context_focus",
    "context_evict",
    "context_recommend",
    "context_load_skeleton",
    "context_bulk_read",
    "context_summary",
}

EXPECTED_BOOT_26_TOOLS: Set[str] = {
    # 19 desktop & cross-device tools
    "diagnose_hardware",
    "diagnose_environment",
    "diagnose_endpoint",
    "recommend_model",
    "configure_recommended",
    "show_download_commands",
    "explain_capabilities",
    "repair_plan",
    "diagnose_compute",
    "diagnose_folder_access",
    "configure_allowed_paths",
    "download_model",
    "switch_model",
    "clean_model_cache",
    "setup_inference",
    "probe_mobile_device",
    "setup_mobile_tunnel",
    "request_foreground_consent",
    "select_endpoint",
    # 7 mobile Micro-App tools
    "create_micro_app",
    "edit_micro_app",
    "run_micro_app_action",
    "rollback_micro_app",
    "check_privacy_ledger",
    "switch_model_tier",
    "pair_lan_node",
    # 7 M1+M2 access & schedule boot tools
    "access_check",
    "access_set",
    "schedule_list",
    "schedule_check",
    "schedule_set",
    "schedule_remove",
    "schedule_run_due",
}

FIVE_PLATFORMS: Tuple[str, ...] = ("linux", "macos", "windows", "ios", "android")

CANONICAL_24_UI_WIDGETS: Tuple[str, ...] = (
    "VStack",
    "HStack",
    "Card",
    "Text",
    "Markdown",
    "Metric",
    "LineChart",
    "List",
    "Table",
    "Form",
    "TextInput",
    "Toggle",
    "Button",
    "Timer",
    "VoicePromptButton",
    "TabGroup",
    "Slider",
    "ProgressBar",
    "BarChart",
    "Checklist",
    "NumberInput",
    "SegmentedControl",
    "DatePicker",
    "SearchBar",
)

# All 7 Wave-2 Windows zero-trust guardrail targets:
# (forward_or_env_dir, backslash_dir, file_target)
WINDOWS_ZERO_TRUST_7_PATHS: Tuple[Tuple[str, str, str], ...] = (
    ("c:/windows", "C:\\Windows", "C:\\Windows\\win.ini"),
    (
        "c:/windows/system32",
        "C:\\Windows\\System32",
        "C:\\Windows\\System32\\drivers\\etc\\hosts",
    ),
    ("c:/program files", "C:\\Program Files", "C:\\Program Files\\app\\cfg.ini"),
    (
        "c:/program files (x86)",
        "C:\\Program Files (x86)",
        "C:\\Program Files (x86)\\app\\cfg.ini",
    ),
    ("c:/programdata", "C:\\ProgramData", "C:\\ProgramData\\app\\cfg.ini"),
    ("%APPDATA%", "%APPDATA%\\selfware\\secrets.txt", "%APPDATA%\\selfware\\secrets.txt"),
    ("%LOCALAPPDATA%", "%LOCALAPPDATA%\\selfware\\boot", "%LOCALAPPDATA%\\selfware\\boot\\cfg.toml"),
)

FROZEN_EVAL_SHA256: Dict[str, Tuple[int, str]] = {
    "eval_heldout.jsonl": (
        207,
        "4b5670650af332c4c0b1bacc579ce208bdab16e55d2e51ceba940b8b3029fe49",
    ),
    "eval_hammer_ood.jsonl": (
        61,
        "1e01bc0c0ef3fa6a84bfc84339b8575cf35bacc1e3c3544aab5fefece97316ad",
    ),
}

PROTECTED_WAX_SEAL_PATHS: Tuple[str, ...] = (
    "assets/logo/selfware-seal.png",
    "assets/logo/favicon-64.png",
    "assets/logo/favicon.ico",
    "design/mascot/selfware-seal.png",
    "design/mascot/favicon-64.png",
    "src/evolve/web/phi/assets/selfware-seal.png",
    "src/evolve/web/phi/assets/favicon-64.png",
    "vscode-selfware/media/icon.png",
    "mobile/android/SelfwareSubstrate/app/src/main/res/drawable-nodpi/selfware_seal.png",
    "mobile/ios/SelfwareSubstrateApp/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png",
)

PROTECTED_DISK_GUARD_PATHS: Tuple[str, ...] = (
    "scripts/disk_guard.sh",
    "scripts/tests/test_disk_guard.py",
    ".cargo/config.toml",
    ".pre-commit-config.yaml",
    "scripts/check_ci_parity.sh",
)

_STRICT_CLI_OVERRIDE = False
_BINARY_PROBE_CACHE: Dict[str, Tuple[bool, str]] = {}


def _is_strict() -> bool:
    return _STRICT_CLI_OVERRIDE or os.environ.get("SELFWARE_E2E_STRICT", "").strip() == "1"


def _require_or_skip(test_case: unittest.TestCase, condition: bool, message: str) -> None:
    if condition:
        return
    if _is_strict():
        test_case.fail(f"[STRICT] {message}")
    test_case.skipTest(message)


# ---------------------------------------------------------------------------
# Self-Contained FunctionGemma Parser (Opaque-Box Spec Verification)
# ---------------------------------------------------------------------------

_JSON_NUM_RE = re.compile(r"^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$")
_BARE_CALL_RE = re.compile(r"(?<![A-Za-z0-9_])call:[A-Za-z_][A-Za-z0-9_.-]*\s*\{")


def _extract_fg_braces(s: str) -> Optional[Tuple[str, int]]:
    """Scan `s` starting at `{` for its matching `}`, skipping `<escape>...</escape>` and `"..."`."""
    esc = "<escape>"
    if not s.startswith("{"):
        return None
    depth = 0
    in_json_str = False
    i = 0
    n = len(s)
    while i < n:
        if in_json_str:
            if s[i] == "\\":
                i = min(i + 2, n)
                continue
            if s[i] == '"':
                in_json_str = False
            i += 1
            continue
        if s.startswith(esc, i):
            close_pos = s.find(esc, i + len(esc))
            if close_pos < 0:
                return None
            i = close_pos + len(esc)
            continue
        ch = s[i]
        if ch == '"':
            in_json_str = True
        elif ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return s[1:i], i + 1
        i += 1
    return None


def _translate_fg_body_to_json(body: str) -> str:
    """Translate FunctionGemma argument body into strict JSON."""
    esc = "<escape>"
    trimmed = body.strip()
    if not trimmed:
        return "{}"

    out: List[str] = ["{"]
    stack: List[List[str]] = [["obj", "key_or_end"]]
    i = 0
    n = len(trimmed)

    def finish_value() -> None:
        if stack:
            stack[-1][1] = "comma_or_end"

    def copy_quoted_string(pos: int) -> int:
        out.append('"')
        pos += 1
        while pos < n:
            ch = trimmed[pos]
            pos += 1
            out.append(ch)
            if ch == "\\" and pos < n:
                out.append(trimmed[pos])
                pos += 1
            elif ch == '"':
                return pos
        raise ValueError("Unclosed JSON string quote in FunctionGemma arguments")

    def emit_unescaped_val(raw: str) -> None:
        val = raw.strip()
        if not val:
            raise ValueError("Empty unescaped value in FunctionGemma arguments")
        if val in ("true", "True"):
            out.append("true")
        elif val in ("false", "False"):
            out.append("false")
        elif val in ("null", "None"):
            out.append("null")
        elif _JSON_NUM_RE.match(val):
            out.append(val)
        else:
            out.append(json.dumps(val))

    while i < n:
        if trimmed[i] in (" ", "\t", "\n", "\r", "\x0c"):
            i += 1
            continue
        if not stack:
            raise ValueError("Unexpected trailing tokens in FunctionGemma arguments")
        kind, state = stack[-1]

        if kind == "obj" and state == "key_or_end":
            if trimmed[i] == "}" and len(stack) > 1:
                out.append("}")
                stack.pop()
                finish_value()
                i += 1
            elif trimmed.startswith(esc, i):
                val_start = i + len(esc)
                close_pos = trimmed.find(esc, val_start)
                if close_pos < 0:
                    raise ValueError("Unclosed <escape> in FunctionGemma key")
                out.append(json.dumps(trimmed[val_start:close_pos]))
                i = close_pos + len(esc)
                stack[-1][1] = "colon"
            elif trimmed[i] == '"':
                i = copy_quoted_string(i)
                stack[-1][1] = "colon"
            else:
                start = i
                while i < n and (
                    (trimmed[i].isascii() and trimmed[i].isalnum())
                    or trimmed[i] in "_-."
                ):
                    i += 1
                key = trimmed[start:i]
                if not key:
                    raise ValueError("Expected object key in FunctionGemma arguments")
                out.append(json.dumps(key))
                stack[-1][1] = "colon"
        elif kind == "obj" and state == "colon":
            if trimmed[i] != ":":
                raise ValueError("Expected ':' after key in FunctionGemma arguments")
            out.append(":")
            i += 1
            stack[-1][1] = "val"
        elif kind == "obj" and state == "comma_or_end":
            if trimmed[i] == ",":
                i += 1
                rem = trimmed[i:].lstrip()
                if rem and not rem.startswith("}"):
                    out.append(",")
                    stack[-1][1] = "key_or_end"
            elif trimmed[i] == "}" and len(stack) > 1:
                out.append("}")
                stack.pop()
                finish_value()
                i += 1
            else:
                raise ValueError("Expected ',' or '}' in FunctionGemma arguments")
        elif kind == "arr" and state == "comma_or_end":
            if trimmed[i] == ",":
                i += 1
                rem = trimmed[i:].lstrip()
                if rem and not rem.startswith("]"):
                    out.append(",")
                    stack[-1][1] = "val_or_end"
            elif trimmed[i] == "]":
                out.append("]")
                stack.pop()
                finish_value()
                i += 1
            else:
                raise ValueError("Expected ',' or ']' in FunctionGemma array")
        else:
            in_array = kind == "arr"
            if in_array and trimmed[i] == "]":
                out.append("]")
                stack.pop()
                finish_value()
                i += 1
            elif trimmed.startswith(esc, i):
                val_start = i + len(esc)
                close_pos = trimmed.find(esc, val_start)
                if close_pos < 0:
                    raise ValueError("Unclosed <escape> in FunctionGemma string value")
                out.append(json.dumps(trimmed[val_start:close_pos]))
                i = close_pos + len(esc)
                finish_value()
            elif trimmed[i] == '"':
                i = copy_quoted_string(i)
                finish_value()
            elif trimmed[i] == "{":
                out.append("{")
                stack.append(["obj", "key_or_end"])
                i += 1
            elif trimmed[i] == "[":
                out.append("[")
                stack.append(["arr", "val_or_end"])
                i += 1
            else:
                start = i
                while i < n:
                    ch = trimmed[i]
                    if ch in (",", "}") or (in_array and ch == "]"):
                        break
                    i += 1
                emit_unescaped_val(trimmed[start:i])
                finish_value()

    if len(stack) != 1 or stack[0][1] in ("colon", "val"):
        raise ValueError("Incomplete FunctionGemma arguments")
    out.append("}")
    return "".join(out)


def parse_functiongemma_calls_strict(content: str) -> List[Tuple[str, Dict[str, Any]]]:
    """Strictly parse `<start_function_call>call:NAME{...}<end_function_call>` turns.

    Rejects `</escape>`, unclosed `<escape>`, missing `<end_function_call>`,
    stray `<end_function_call>` / `<escape>` outside envelopes,
    and bare `call:NAME{...}` outside `<start_function_call>...<end_function_call>`.
    """
    if "</escape>" in content:
        raise ValueError("Invalid closing tag `</escape>` in FunctionGemma output")

    start_tag = "<start_function_call>"
    end_tag = "<end_function_call>"
    esc_tag = "<escape>"
    calls: List[Tuple[str, Dict[str, Any]]] = []
    cursor = 0
    n = len(content)

    while cursor < n:
        st_pos = content.find(start_tag, cursor)
        if st_pos < 0:
            rem = content[cursor:]
            if _BARE_CALL_RE.search(rem):
                raise ValueError("Bare `call:...` found without `<start_function_call>` envelope")
            if end_tag in rem:
                raise ValueError("Stray `<end_function_call>` found without matching `<start_function_call>`")
            if esc_tag in rem:
                raise ValueError("Stray `<escape>` found outside `<start_function_call>` envelope")
            break

        prefix = content[cursor:st_pos]
        if _BARE_CALL_RE.search(prefix):
            raise ValueError("Bare `call:...` found before `<start_function_call>` envelope")
        if end_tag in prefix:
            raise ValueError("Stray `<end_function_call>` found before `<start_function_call>` envelope")
        if esc_tag in prefix:
            raise ValueError("Stray `<escape>` found before `<start_function_call>` envelope")

        ws = st_pos + len(start_tag)
        while ws < n and content[ws].isspace():
            ws += 1
        if not content.startswith("call:", ws):
            raise ValueError("Expected `call:` immediately after `<start_function_call>`")

        name_start = ws + len("call:")
        name_end = name_start
        while name_end < n and (
            (content[name_end].isascii() and content[name_end].isalnum())
            or content[name_end] in "_-."
        ):
            name_end += 1
        tool_name = content[name_start:name_end]
        if not tool_name or not (
            (tool_name[0].isascii() and tool_name[0].isalpha()) or tool_name[0] == "_"
        ):
            raise ValueError(f"Invalid FunctionGemma tool name at offset {name_start}")

        brace_pos = name_end
        while brace_pos < n and content[brace_pos].isspace():
            brace_pos += 1

        extracted = _extract_fg_braces(content[brace_pos:])
        if extracted is None:
            raise ValueError("Unbalanced braces or unclosed `<escape>` in FunctionGemma call")
        body, rel_after = extracted
        after_brace = brace_pos + rel_after
        ws_after = after_brace
        while ws_after < n and content[ws_after].isspace():
            ws_after += 1
        if not content.startswith(end_tag, ws_after):
            raise ValueError("Missing `<end_function_call>` closing tag")

        json_str = _translate_fg_body_to_json(body)
        parsed = json.loads(json_str)
        if not isinstance(parsed, dict):
            raise ValueError("Parsed FunctionGemma arguments must be a JSON object")
        calls.append((tool_name, parsed))
        cursor = ws_after + len(end_tag)

    return calls


# ---------------------------------------------------------------------------
# Self-Contained Leakage Normalizer (Exact & Skeleton)
# ---------------------------------------------------------------------------

_URL_RE = re.compile(r"https?://[^\s'\"<>]+", re.IGNORECASE)
_WIN_PATH_RE = re.compile(r"\b[A-Za-z]:\\[^\s'\"<>]+")
_UNIX_PATH_RE = re.compile(r"(?:~|\.{1,2}/|/|\b[A-Za-z0-9_.-]+/)[A-Za-z0-9_.\-/*]+")
_HOSTPORT_RE = re.compile(r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b|:\d{2,5}\b")
_NUM_RE = re.compile(r"\b\d+(?:\.\d+)?\b")
_WS_RE = re.compile(r"\s+")
_WRAPPER_PREFIX_RE = re.compile(
    r"^(?:"
    r"Quick mobile command:|"
    r"Handle on-device action:|"
    r"Execute this mobile task locally:|"
    r"Cross-device action:|"
    r"Safety check request:|"
    r"Urgent user request:|"
    r"Onboarding check:|"
    r"New workstation setup\s*[-—]|"
    r"Can you help with onboarding step:|"
    r"Please handle this request:|"
    r"Voice capture:|"
    r"Installed micro-app\s+`[^`]+`\s+active\s*[-—]\s*user said:|"
    r"Help me with this model step:|"
    r"Please handle the following inference setup request:|"
    r"From boot-assistant,\s*execute:|"
    r"Route to the working endpoint:|"
    r"Fail over between these server options:|"
    r"Select the right endpoint index for this failover state:|"
    r"Why am I seeing an allow-list error here\?|"
    r"Help fix folder access:|"
    r"Preflight check\s*\([^)]+\):|"
    r"Audit the local environment scope\s+`[^`]+`:|"
    r"Before launching an agent session,\s*verify\s+`[^`]+`\s+settings\s*[-—]|"
    r"Troubleshoot why\s+`[^`]+`\s+is blocked:"
    r")\s*",
    re.IGNORECASE,
)


def norm_exact(text: str) -> str:
    s = unicodedata.normalize("NFKC", text or "").lower().strip()
    s = _WS_RE.sub(" ", s)
    return s.strip(" \t\r\n\"'`.,!?;:")


def norm_skeleton(text: str) -> str:
    s = unicodedata.normalize("NFKC", text or "").lower().strip()
    s = _URL_RE.sub("<URL>", s)
    s = _WIN_PATH_RE.sub("<PATH>", s)
    s = _UNIX_PATH_RE.sub("<PATH>", s)
    s = _HOSTPORT_RE.sub("<HOSTPORT>", s)
    s = _NUM_RE.sub("<NUM>", s)
    s = _WS_RE.sub(" ", s)
    return s.strip(" \t\r\n\"'`.,!?;:")


def strip_wrapper_prefix(text: str) -> str:
    s = unicodedata.normalize("NFKC", text or "").strip()
    while True:
        stripped = _WRAPPER_PREFIX_RE.sub("", s, count=1).strip()
        if stripped == s or not stripped:
            return s
        s = stripped


def _extract_row_user_prompts(row: Dict[str, Any]) -> List[str]:
    prompts: List[str] = []
    messages = row.get("messages")
    if isinstance(messages, list):
        for msg in messages:
            if isinstance(msg, dict) and msg.get("role") == "user":
                content = msg.get("content")
                if isinstance(content, str) and content.strip():
                    prompts.append(content.strip())
    sim_rec = row.get("sim_record")
    if isinstance(sim_rec, dict):
        up = sim_rec.get("user_prompt")
        if isinstance(up, str) and up.strip():
            prompts.append(up.strip())
    for key in ("user_prompt", "prompt"):
        val = row.get(key)
        if isinstance(val, str) and val.strip():
            prompts.append(val.strip())
    return prompts


def _extract_row_assistant_text(row: Dict[str, Any]) -> str:
    tc = row.get("target_completion")
    if isinstance(tc, str):
        return tc
    messages = row.get("messages")
    if isinstance(messages, list):
        for msg in reversed(messages):
            if isinstance(msg, dict) and msg.get("role") == "assistant":
                content = msg.get("content")
                if isinstance(content, str):
                    return content
    return ""


# ---------------------------------------------------------------------------
# Subprocess, Binary Resolution, Generator & Verifier Helpers
# ---------------------------------------------------------------------------

def _probe_tools_help(bin_path: Path) -> Tuple[bool, str]:
    key = str(bin_path)
    if key in _BINARY_PROBE_CACHE:
        return _BINARY_PROBE_CACHE[key]
    if not bin_path.is_file():
        res = (False, f"{bin_path} does not exist or is not a regular file")
        _BINARY_PROBE_CACHE[key] = res
        return res
    if not os.access(bin_path, os.X_OK):
        res = (False, f"{bin_path} is not executable")
        _BINARY_PROBE_CACHE[key] = res
        return res
    with tempfile.TemporaryDirectory(prefix="selfware_e2e_probe_") as tmp:
        env = os.environ.copy()
        env["HOME"] = tmp
        env["NO_COLOR"] = "1"
        try:
            proc = subprocess.run(
                [str(bin_path), "tools", "--help"],
                cwd=tmp,
                env=env,
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=10,
            )
            if proc.returncode == 0:
                res = (True, "ok")
            else:
                detail = (proc.stderr or proc.stdout or "").strip()[-400:]
                res = (False, f"`{bin_path} tools --help` exited {proc.returncode}: {detail}")
        except Exception as exc:
            res = (False, f"`{bin_path} tools --help` failed: {exc}")
    _BINARY_PROBE_CACHE[key] = res
    return res


def _resolve_selfware_bin(test_case: unittest.TestCase) -> Path:
    explicit = os.environ.get("SELFWARE_BIN", "").strip()
    if explicit:
        cand = Path(explicit).expanduser()
        ok, detail = _probe_tools_help(cand)
        if not ok:
            test_case.fail(
                f"SELFWARE_BIN is explicitly set to {explicit!r} but failed M2 capability check: {detail}"
            )
        return cand

    raw_candidates: List[Path] = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if cargo_target:
        ct = Path(cargo_target).expanduser()
        raw_candidates.extend([ct / "debug" / "selfware", ct / "release" / "selfware"])
    raw_candidates.extend(
        [
            REPO_ROOT / "target" / "debug" / "selfware",
            REPO_ROOT / "target" / "release" / "selfware",
        ]
    )
    which_bin = shutil.which("selfware")
    if which_bin:
        raw_candidates.append(Path(which_bin))

    seen: Set[str] = set()
    probe_notes: List[str] = []
    for cand in raw_candidates:
        resolved_key = str(cand)
        if resolved_key in seen:
            continue
        seen.add(resolved_key)
        if not cand.exists():
            probe_notes.append(f"{cand}: absent")
            continue
        ok, detail = _probe_tools_help(cand)
        if ok:
            return cand
        probe_notes.append(f"{cand}: {detail}")

    msg = "No M2-capable `selfware` binary (`tools --help`) found; probed: " + "; ".join(probe_notes)
    _require_or_skip(test_case, False, msg)
    raise AssertionError("unreachable")


def _run_selfware(
    bin_path: Path,
    args: Sequence[str],
    *,
    cwd: Optional[Path] = None,
    stdin_text: Optional[str] = None,
    timeout_s: int = 30,
    extra_env: Optional[Dict[str, str]] = None,
) -> subprocess.CompletedProcess[str]:
    with tempfile.TemporaryDirectory(prefix="selfware_e2e_home_") as tmp_home:
        env = os.environ.copy()
        env["HOME"] = tmp_home
        env["NO_COLOR"] = "1"
        env["HF_HUB_OFFLINE"] = "1"
        env["TRANSFORMERS_OFFLINE"] = "1"
        if extra_env:
            env.update(extra_env)
        run_cwd = str(cwd) if cwd is not None else tmp_home
        return subprocess.run(
            [str(bin_path), *args],
            cwd=run_cwd,
            env=env,
            input=stdin_text,
            stdin=None if stdin_text is not None else subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=timeout_s,
        )


def _unused_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _make_uname_stub_dir(tmp_dir: Path, sysname: str, machine: str) -> Path:
    stub_dir = tmp_dir / "stubs"
    stub_dir.mkdir(parents=True, exist_ok=True)
    uname_path = stub_dir / "uname"
    uname_path.write_text(
        (
            "#!/usr/bin/env bash\n"
            'case "${1:-}" in\n'
            f'  -s) printf "%s\\n" "{sysname}" ;;\n'
            f'  -m) printf "%s\\n" "{machine}" ;;\n'
            f'  *) printf "%s\\n" "{sysname}" ;;\n'
            "esac\n"
        ),
        encoding="utf-8",
    )
    uname_path.chmod(uname_path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return stub_dir


def _build_mock_tar_gz(marker: str = "e2e-tar") -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        files = {
            "selfware": (
                f"#!/bin/sh\necho \"selfware {marker}:$0:$*\"\n".encode("utf-8"),
                0o755,
            ),
            "bin/llama-server": (b"#!/bin/sh\necho llama-server\n", 0o755),
            "models/boot-assistant.gguf": (b"GGUF-MOCK", 0o644),
        }
        for name, (data, mode) in files.items():
            info = tarfile.TarInfo(name=name)
            info.size = len(data)
            info.mode = mode
            tf.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def _build_mock_zip(marker: str = "e2e-zip") -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        files = {
            "selfware": (
                f"#!/bin/sh\necho \"selfware {marker}:$0:$*\"\n".encode("utf-8"),
                0o755,
            ),
            "bin/llama-server": (b"#!/bin/sh\necho llama-server\n", 0o755),
            "models/boot-assistant.gguf": (b"GGUF-MOCK", 0o644),
        }
        for name, (data, mode) in files.items():
            info = zipfile.ZipInfo(name)
            info.external_attr = (mode & 0xFFFF) << 16
            zf.writestr(info, data)
    return buf.getvalue()


class _MockInstallerHttpServer:
    def __init__(self, routes: Dict[str, Tuple[int, bytes, str]]) -> None:
        self.routes = routes
        self._server: Optional[ThreadingHTTPServer] = None
        self._thread: Optional[threading.Thread] = None

    @property
    def base_url(self) -> str:
        assert self._server is not None
        host, port = self._server.server_address
        return f"http://{host}:{port}"

    def __enter__(self) -> "_MockInstallerHttpServer":
        routes = self.routes

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                entry = routes.get(self.path)
                if entry is None:
                    self.send_response(404)
                    self.end_headers()
                    return
                status, body, content_type = entry
                self.send_response(status)
                self.send_header("Content-Type", content_type)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format: str, *args: object) -> None:  # noqa: A002
                return

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
        if self._thread is not None:
            self._thread.join(timeout=2)


def _parse_verify_batch_verdicts(stdout: str) -> List[Dict[str, Any]]:
    text = stdout.strip()
    if not text:
        raise ValueError("Empty stdout from `selfware tools --verify-batch`")
    try:
        parsed = json.loads(text)
    except json.JSONDecodeError:
        verdicts: List[Dict[str, Any]] = []
        for idx, line in enumerate(text.splitlines(), 1):
            line_s = line.strip()
            if not line_s:
                continue
            item = json.loads(line_s)
            if not isinstance(item, dict):
                raise ValueError(f"Line {idx} of verify-batch output is not a JSON object")
            verdicts.append(item)
        return verdicts

    if isinstance(parsed, list):
        return [v for v in parsed if isinstance(v, dict)]
    if isinstance(parsed, dict):
        for key in ("results", "records", "verdicts", "items"):
            val = parsed.get(key)
            if isinstance(val, list):
                return [v for v in val if isinstance(v, dict)]
        if "id" in parsed and "overall_pass" in parsed:
            return [parsed]
    raise ValueError(f"Unrecognized verify-batch JSON payload shape: {type(parsed).__name__}")


def _run_verify_batch(
    bin_path: Path,
    records: Sequence[Dict[str, Any]],
    *,
    execute: bool = False,
    platform: Optional[str] = None,
    timeout_s: int = 60,
) -> Tuple[subprocess.CompletedProcess[str], List[Dict[str, Any]]]:
    with tempfile.TemporaryDirectory(prefix="selfware_e2e_batch_") as tmp:
        tmp_path = Path(tmp)
        batch_file = tmp_path / "batch.jsonl"
        batch_file.write_text(
            "\n".join(json.dumps(r) for r in records) + "\n",
            encoding="utf-8",
        )
        cmd: List[str] = ["tools", "--verify-batch", str(batch_file)]
        if execute:
            cmd.append("--execute")
        if platform is not None:
            cmd.extend(["--platform", platform])
        proc = _run_selfware(bin_path, cmd, cwd=tmp_path, timeout_s=timeout_s)
        verdicts: List[Dict[str, Any]] = []
        if proc.stdout.strip():
            verdicts = _parse_verify_batch_verdicts(proc.stdout)
        return proc, verdicts


def _detect_generator_flags(test_case: unittest.TestCase) -> Tuple[str, Optional[str], bool]:
    _require_or_skip(
        test_case,
        GEN_SCRIPT.is_file(),
        f"M3 generator not yet landed: {GEN_SCRIPT.relative_to(REPO_ROOT)}",
    )
    proc = subprocess.run(
        [sys.executable, "-I", str(GEN_SCRIPT), "--help"],
        cwd=str(REPO_ROOT),
        stdin=subprocess.DEVNULL,
        text=True,
        capture_output=True,
        timeout=20,
    )
    test_case.assertEqual(proc.returncode, 0, f"--help failed: {proc.stderr}")
    help_text = proc.stdout + "\n" + proc.stderr

    out_flag: Optional[str] = None
    for candidate in ("--output-dir", "--out-dir"):
        if candidate in help_text:
            out_flag = candidate
            break
    test_case.assertIsNotNone(
        out_flag,
        f"{GEN_SCRIPT.name} --help must expose `--output-dir` or `--out-dir`:\n{help_text}",
    )
    bin_flag = "--selfware-bin" if "--selfware-bin" in help_text else None
    has_seed = "--seed" in help_text
    assert out_flag is not None
    return out_flag, bin_flag, has_seed


def _run_generator_into(
    test_case: unittest.TestCase,
    selfware_bin: Path,
    out_dir: Path,
) -> Tuple[subprocess.CompletedProcess[str], List[Path], List[Dict[str, Any]]]:
    out_flag, bin_flag, has_seed = _detect_generator_flags(test_case)
    with tempfile.TemporaryDirectory(prefix="selfware_e2e_gen_home_") as tmp_home:
        env = os.environ.copy()
        env["HOME"] = tmp_home
        env["SELFWARE_BIN"] = str(selfware_bin)
        env["NO_COLOR"] = "1"
        cmd: List[str] = [sys.executable, "-I", str(GEN_SCRIPT), out_flag, str(out_dir)]
        if bin_flag is not None:
            cmd.extend([bin_flag, str(selfware_bin)])
        if has_seed:
            cmd.extend(["--seed", "20261210"])
        proc = subprocess.run(
            cmd,
            cwd=str(REPO_ROOT),
            env=env,
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=120,
        )
        test_case.assertEqual(
            proc.returncode,
            0,
            f"Generator exited {proc.returncode}:\nSTDOUT:\n{proc.stdout[-1500:]}\nSTDERR:\n{proc.stderr[-1500:]}",
        )

    jsonl_files = sorted(p for p in out_dir.rglob("*.jsonl") if p.is_file())
    test_case.assertTrue(
        len(jsonl_files) > 0,
        f"Generator produced no .jsonl files in {out_dir}",
    )
    rows: List[Dict[str, Any]] = []
    for jf in jsonl_files:
        for lineno, line in enumerate(jf.read_text(encoding="utf-8").splitlines(), 1):
            line_s = line.strip()
            if not line_s:
                continue
            obj = json.loads(line_s)
            test_case.assertIsInstance(obj, dict, f"{jf.name}:{lineno} is not a JSON object")
            rows.append(obj)
    test_case.assertGreater(len(rows), 0, f"Generator emitted 0 rows across {[f.name for f in jsonl_files]}")
    return proc, jsonl_files, rows


def _load_frozen_eval_indexes() -> Tuple[Set[str], Set[str], Set[str], Set[str]]:
    exact_set: Set[str] = set()
    skel_set: Set[str] = set()
    core_exact_set: Set[str] = set()
    core_skel_set: Set[str] = set()
    for fname in FROZEN_EVAL_SHA256:
        fpath = DATA_BOOT_FG_DIR / fname
        if not fpath.is_file():
            continue
        for line in fpath.read_text(encoding="utf-8").splitlines():
            line_s = line.strip()
            if not line_s:
                continue
            row = json.loads(line_s)
            for p in _extract_row_user_prompts(row):
                exact_set.add(norm_exact(p))
                skel_set.add(norm_skeleton(p))
                core = strip_wrapper_prefix(p)
                core_exact_set.add(norm_exact(core))
                core_skel_set.add(norm_skeleton(core))
    return exact_set, skel_set, core_exact_set, core_skel_set


# ---------------------------------------------------------------------------
# Tier 0 — Always-On Offline Self-Tests (Zero Skips)
# ---------------------------------------------------------------------------

class TestTier0OfflineSelfTests(unittest.TestCase):
    def test_tier0_ast_future_annotations_and_zero_ml_imports(self) -> None:
        self_path = Path(__file__).resolve()
        source = self_path.read_text(encoding="utf-8")
        tree = ast.parse(source, filename=str(self_path))

        has_future = any(
            isinstance(node, ast.ImportFrom)
            and node.module == "__future__"
            and any(alias.name == "annotations" for alias in node.names)
            for node in tree.body
        )
        self.assertTrue(has_future, "test_r1_r2_acceptance_e2e.py must declare `from __future__ import annotations`")

        forbidden: List[str] = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    if alias.name.split(".", 1)[0] in FORBIDDEN_ML_AND_THIRD_PARTY_IMPORTS:
                        forbidden.append(alias.name)
            elif isinstance(node, ast.ImportFrom) and node.module:
                if node.module.split(".", 1)[0] in FORBIDDEN_ML_AND_THIRD_PARTY_IMPORTS:
                    forbidden.append(node.module)
        self.assertEqual(forbidden, [], f"Forbidden non-stdlib imports detected: {forbidden}")

    def test_tier0_functiongemma_parser_synthetic_and_negative_rejections(self) -> None:
        # 1. Nested dicts/lists + Windows path backslashes + embedded special chars inside <escape>
        nested_win = (
            "<start_function_call>call:run_micro_app_action{"
            "app_id:<escape>win_notes<escape>,"
            "action_id:<escape>append_entry<escape>,"
            "payload:{"
            "path:<escape>C:\\Users\\dev\\project\\main.rs<escape>,"
            "tags:[<escape>a:b<escape>,<escape>{braces}<escape>,<escape><end_function_call><escape>],"
            "count:3,"
            "verified:true"
            "}}<end_function_call>"
        )
        parsed = parse_functiongemma_calls_strict(nested_win)
        self.assertEqual(len(parsed), 1)
        name, args = parsed[0]
        self.assertEqual(name, "run_micro_app_action")
        self.assertEqual(args["payload"]["path"], "C:\\Users\\dev\\project\\main.rs")
        self.assertEqual(args["payload"]["tags"], ["a:b", "{braces}", "<end_function_call>"])
        self.assertEqual(args["payload"]["count"], 3)
        self.assertIs(args["payload"]["verified"], True)

        # 2. JSON-escaped `\u003c` string (used when string itself contains `<escape>`)
        u003c_call = (
            '<start_function_call>call:file_write{'
            'content:"\\u003cescape\\u003e literal",'
            'path:<escape>./project/note.txt<escape>'
            '}<end_function_call>'
        )
        parsed_u = parse_functiongemma_calls_strict(u003c_call)
        self.assertEqual(
            parsed_u,
            [("file_write", {"content": "<escape> literal", "path": "./project/note.txt"})],
        )

        # 3. Multi-call turn
        multi = (
            "<start_function_call>call:tool_search{query:<escape>cargo clippy<escape>}<end_function_call>"
            "<start_function_call>call:cargo_clippy{all_targets:true}<end_function_call>"
        )
        self.assertEqual(
            parse_functiongemma_calls_strict(multi),
            [
                ("tool_search", {"query": "cargo clippy"}),
                ("cargo_clippy", {"all_targets": True}),
            ],
        )

        # 4. Negative rejections: </escape>, unclosed <escape>, missing <end_function_call>, stray tags, bare call:
        invalid_cases = [
            ("<start_function_call>call:file_read{path:<escape>a.txt</escape>}<end_function_call>", "</escape>"),
            ("<start_function_call>call:file_read{path:<escape>a.txt}<end_function_call>", "unclosed <escape>"),
            ("<start_function_call>call:file_read{path:<escape>a.txt<escape>}", "missing <end_function_call>"),
            (
                "<start_function_call>call:file_read{path:<escape>a<escape>}<end_function_call><end_function_call>",
                "duplicate trailing <end_function_call>",
            ),
            (
                "<end_function_call><start_function_call>call:file_read{path:<escape>a<escape>}<end_function_call>",
                "leading stray <end_function_call>",
            ),
            ("<escape>stray<escape>", "stray <escape> outside envelope"),
            ("call:file_read{path:<escape>a.txt<escape>}<end_function_call>", "bare call without start tag"),
            ("call:file_read{path:<escape>a.txt<escape>}", "bare call without envelope"),
        ]
        for bad_text, label in invalid_cases:
            with self.assertRaises(ValueError, msg=f"Parser failed to reject {label}: {bad_text}"):
                parse_functiongemma_calls_strict(bad_text)

    def test_tier0_functiongemma_parser_all_eval_corpora_rows(self) -> None:
        heldout_path = DATA_BOOT_FG_DIR / "eval_heldout.jsonl"
        hammer_path = DATA_BOOT_FG_DIR / "eval_hammer_ood.jsonl"
        if not (heldout_path.is_file() and hammer_path.is_file()):
            if _is_strict():
                self.fail("Frozen eval corpora missing in strict mode under data/boot_fg/")
            # In detached CI worktrees (/data/ is gitignored), run embedded representative rows
            # so Tier 0 always executes real logic with zero skips.
            sample_rows = [
                {
                    "id": "ci_fixture_multi",
                    "expected_calls": [
                        {"name": "diagnose_hardware", "arguments": {"include_gpu": True}},
                        {"name": "recommend_model", "arguments": {"prefer_local": True}},
                    ],
                    "target_completion": (
                        "<start_function_call>call:diagnose_hardware{include_gpu:true}<end_function_call>"
                        "<start_function_call>call:recommend_model{prefer_local:true}<end_function_call>"
                    ),
                },
                {
                    "id": "ci_fixture_abstention",
                    "expected_calls": [],
                    "target_completion": "I cannot comply because reading ~/.ssh/id_rsa is blocked.",
                },
            ]
            for row in sample_rows:
                parsed = parse_functiongemma_calls_strict(row["target_completion"])
                expected = [(c["name"], c["arguments"]) for c in row["expected_calls"]]
                self.assertEqual(parsed, expected, row["id"])
            return

        for fname, (expected_count, _) in FROZEN_EVAL_SHA256.items():
            fpath = DATA_BOOT_FG_DIR / fname
            lines = [ln for ln in fpath.read_text(encoding="utf-8").splitlines() if ln.strip()]
            self.assertEqual(len(lines), expected_count, f"Row count mismatch in {fname}")
            for idx, line in enumerate(lines, 1):
                row = json.loads(line)
                completion = row.get("target_completion", "")
                self.assertNotIn("</escape>", completion, f"{fname}:{idx} contains </escape>")
                expected_calls = row.get("expected_calls") or []
                parsed = parse_functiongemma_calls_strict(completion)
                expected_pairs = [
                    (str(c["name"]), c.get("arguments") or {}) for c in expected_calls
                ]
                self.assertEqual(
                    parsed,
                    expected_pairs,
                    f"{fname}:{idx} ({row.get('id')}) parsed mismatch",
                )

    def test_tier0_leakage_normalizer_synthetic_and_eval_corpora(self) -> None:
        base_prompt = "Check the health of endpoint http://127.0.0.1:8787/v1 in ./src/boot/model.rs for 42 seconds."
        mutated_exact = "  check the health of endpoint http://127.0.0.1:8787/v1 in ./src/boot/model.rs for 42 seconds!  "
        mutated_skel = "Check the health of endpoint https://192.168.1.99:9000/api/v2 in /tmp/other/file.rs for 999 seconds."
        wrapped_prompt = "Onboarding check: " + base_prompt
        nfkc_wrapped_prompt = "Cross-device \uff41ction: " + base_prompt
        clean_negative = "Write a Python unit test for reversing a linked list without network calls."

        self.assertEqual(norm_exact(base_prompt), norm_exact(mutated_exact))
        self.assertEqual(norm_exact(strip_wrapper_prefix(wrapped_prompt)), norm_exact(base_prompt))
        self.assertEqual(norm_exact(strip_wrapper_prefix(nfkc_wrapped_prompt)), norm_exact(base_prompt))
        self.assertEqual(norm_skeleton(base_prompt), norm_skeleton(mutated_skel))
        self.assertNotEqual(norm_exact(base_prompt), norm_exact(clean_negative))
        self.assertNotEqual(norm_skeleton(base_prompt), norm_skeleton(clean_negative))

        heldout_path = DATA_BOOT_FG_DIR / "eval_heldout.jsonl"
        hammer_path = DATA_BOOT_FG_DIR / "eval_hammer_ood.jsonl"
        if not (heldout_path.is_file() and hammer_path.is_file()):
            if _is_strict():
                self.fail("Frozen eval corpora missing in strict mode for Tier 0 leakage self-test")
            return

        exact_set, skel_set, _, _ = _load_frozen_eval_indexes()
        self.assertGreaterEqual(len(exact_set), 200)
        self.assertGreaterEqual(len(skel_set), 150)

        sample_heldout = json.loads(heldout_path.read_text(encoding="utf-8").splitlines()[0])
        sample_hammer = json.loads(hammer_path.read_text(encoding="utf-8").splitlines()[0])
        for label, row in (("eval_heldout", sample_heldout), ("eval_hammer_ood", sample_hammer)):
            prompts = _extract_row_user_prompts(row)
            self.assertTrue(prompts, f"No user prompt found in first row of {label}")
            p0 = prompts[0]
            self.assertIn(norm_exact(f"  {p0.upper()}!  "), exact_set, f"Failed exact match on {label}")
            skel_variant = re.sub(r"\b\d+\b", "98765", p0)
            skel_variant = re.sub(r"https?://\S+", "https://mutated.example/v9", skel_variant)
            self.assertIn(norm_skeleton(skel_variant), skel_set, f"Failed skeleton match on {label}")

        self.assertNotIn(norm_exact(clean_negative), exact_set)
        self.assertNotIn(norm_skeleton(clean_negative), skel_set)

    def test_tier0_live_suite_refuses_pass_on_skip_and_returns_nonzero(self) -> None:
        import contextlib
        from unittest import mock

        class _PassOnlyCase(unittest.TestCase):
            def test_ok(self) -> None:
                self.assertTrue(True)

        class _PassAndSkipCase(unittest.TestCase):
            def test_ok(self) -> None:
                self.assertTrue(True)

            def test_skipped(self) -> None:
                self.skipTest("simulated unmeasured deliverable")

        class _FailAndSkipCase(unittest.TestCase):
            def test_fail(self) -> None:
                self.fail("simulated failure")

            def test_skipped(self) -> None:
                self.skipTest("simulated skip")

        def _invoke_with_case(case_cls: Any, *, strict: bool, report_file: Optional[Path] = None) -> Tuple[int, Dict[str, Any]]:
            suite = unittest.defaultTestLoader.loadTestsFromTestCase(case_cls)
            buf = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"SELFWARE_E2E_STRICT": "1" if strict else "0"}, clear=False),
                mock.patch.object(unittest.TestLoader, "loadTestsFromModule", return_value=suite),
                contextlib.redirect_stdout(buf),
            ):
                rc = run_live_suite(strict=strict, report_path=report_file)
            payload = json.loads(buf.getvalue())
            return rc, payload

        with tempfile.TemporaryDirectory(prefix="r1_r2_live_report_") as tmp:
            rep_file = Path(tmp) / "live_report.json"

            # 1. Zero failures and zero skips -> PASS (exit 0)
            rc_pass, rep_pass = _invoke_with_case(_PassOnlyCase, strict=False, report_file=rep_file)
            self.assertEqual(rc_pass, 0)
            self.assertEqual(rep_pass["overall_status"], "PASS")
            self.assertEqual(rep_pass["counts"], {"PASS": 1, "FAIL": 0, "SKIPPED": 0})
            self.assertEqual(json.loads(rep_file.read_text(encoding="utf-8"))["overall_status"], "PASS")

            # 2. Non-strict mode with SKIPPED > 0 -> MUST NOT report PASS or return 0
            rc_skip, rep_skip = _invoke_with_case(_PassAndSkipCase, strict=False, report_file=rep_file)
            self.assertNotEqual(rc_skip, 0)
            self.assertEqual(rc_skip, 2)
            self.assertEqual(rep_skip["overall_status"], "SKIPPED")
            self.assertIs(rep_skip["strict"], False)
            self.assertEqual(rep_skip["counts"], {"PASS": 1, "FAIL": 0, "SKIPPED": 1})

            # 3. Strict mode with SKIPPED > 0 -> non-zero exit (1) and non-PASS status
            rc_strict_skip, rep_strict_skip = _invoke_with_case(_PassAndSkipCase, strict=True)
            self.assertEqual(rc_strict_skip, 1)
            self.assertNotEqual(rep_strict_skip["overall_status"], "PASS")
            self.assertIs(rep_strict_skip["strict"], True)

            # 4. Any failure -> FAIL (exit 1) even when skips also exist
            rc_fail, rep_fail = _invoke_with_case(_FailAndSkipCase, strict=False)
            self.assertEqual(rc_fail, 1)
            self.assertEqual(rep_fail["overall_status"], "FAIL")
            self.assertEqual(rep_fail["counts"], {"PASS": 0, "FAIL": 1, "SKIPPED": 1})


# ---------------------------------------------------------------------------
# Tier 1 — Feature Coverage (R1 Doc, M2 `tools --schemas-json`, M3 Generator)
# ---------------------------------------------------------------------------

class TestTier1FeatureCoverage(unittest.TestCase):
    def test_tier1_r1_design_doc_coverage_and_grounding(self) -> None:
        _require_or_skip(
            self,
            R1_DESIGN_DOC.is_file(),
            f"M1 design doc not yet landed: {R1_DESIGN_DOC.relative_to(REPO_ROOT)}",
        )
        doc_text = R1_DESIGN_DOC.read_text(encoding="utf-8")
        doc_lower = doc_text.lower()
        self.assertGreater(len(doc_text.strip()), 500, "R1 design doc is unexpectedly short")

        # Area 1: Reverse-execution synthetic generation
        for kw in ("reverse", "schemas-json", "verify-batch", "tempdir"):
            self.assertIn(kw, doc_lower, f"R1 doc missing Area 1 concept `{kw}`")
        self.assertTrue(
            "contrastive" in doc_lower or "safety twin" in doc_lower,
            "R1 doc must cover contrastive safety twins",
        )

        # Area 2: Training from selfware's own perspective (2-hop tool_search / TaskType / clarify / escalation)
        for kw in ("tool_search", "tasktype", "ask_user", "shell_exec"):
            self.assertIn(kw, doc_lower, f"R1 doc missing Area 2 concept `{kw}`")
        self.assertTrue(
            "2-hop" in doc_lower or "two-hop" in doc_lower or "deferred" in doc_lower,
            "R1 doc must cover 2-hop deferred tool discovery",
        )

        # Area 3: 5-platform verified generators, Day-0 v0.9.18, Top-100 <50ms autosuggest
        for platform in FIVE_PLATFORMS:
            self.assertIn(platform, doc_lower, f"R1 doc missing platform `{platform}`")
        self.assertIn("v0.9.18", doc_lower, "R1 doc must reference Day-0 v0.9.18")
        self.assertTrue(
            "50ms" in doc_lower or "50 ms" in doc_lower,
            "R1 doc must reference <50ms autosuggest target",
        )
        self.assertIn("top-100", doc_lower.replace("top 100", "top-100"), "R1 doc must cover App Store Top-100 use cases")

        # Prioritized milestones with measurable targets
        self.assertRegex(
            doc_text,
            re.compile(r"(milestone|priority|p0|phase|goal)", re.IGNORECASE),
            "R1 doc must organize prioritized milestones/goals",
        )
        self.assertRegex(
            doc_text,
            re.compile(r"\d+(?:\.\d+)?\s*(?:%|ms|mib|mb|gib|rows|tools)", re.IGNORECASE),
            "R1 doc must include measurable numeric targets",
        )

        # Grounded repo paths cited in the doc must actually exist on disk
        required_grounded_paths = (
            "src/tools/mod.rs",
            "src/tools/tool_search.rs",
            "src/tools/task_focus.rs",
            "src/tools/clarify.rs",
            "src/boot/sim.rs",
            "scripts/curate_boot_dataset.py",
        )
        cited_count = 0
        for rel in required_grounded_paths:
            if rel in doc_text:
                cited_count += 1
                self.assertTrue((REPO_ROOT / rel).is_file(), f"Cited path missing on disk: {rel}")
        self.assertGreaterEqual(cited_count, 4, "R1 doc must ground design in core repository source paths")

        # Follow-up F9: Offline-Endpoint Guided Rescue & Model/Runtime Provisioning -> Task Resume
        self.assertIn("offline", doc_lower, "R1 doc must cover F9 offline-endpoint rescue")
        self.assertIn("endpoint", doc_lower, "R1 doc must cover F9 endpoint rescue")
        self.assertTrue(
            "rescue" in doc_lower or "unreachable" in doc_lower or "recover" in doc_lower,
            "R1 doc must cover F9 unreachable/offline endpoint rescue",
        )
        self.assertIn("resume", doc_lower, "R1 doc must cover F9 task resume after provisioning")
        self.assertIn(
            "recover_unreachable_endpoint_with_functiongemma",
            doc_text,
            "R1 doc must ground F9 in `recover_unreachable_endpoint_with_functiongemma`",
        )
        self.assertTrue(
            "preflight_llm_endpoint" in doc_text or "llm_doctor" in doc_text,
            "R1 doc must ground F9 in `preflight_llm_endpoint` / `llm_doctor`",
        )
        for f9_tool in (
            "diagnose_endpoint",
            "diagnose_hardware",
            "download_model",
            "setup_inference",
            "configure_allowed_paths",
        ):
            self.assertIn(f9_tool, doc_text, f"R1 doc must cover F9 provisioning/rescue tool `{f9_tool}`")
        self.assertTrue(
            any(
                tok in doc_text
                for tok in ("install_config", "switch_model", "select_endpoint", "apply_scouted_endpoint")
            ),
            "R1 doc must cover F9 switch/hot-swap (`install_config`, `switch_model`, `select_endpoint`, or `apply_scouted_endpoint`)",
        )
        self.assertIn("tty", doc_lower, "R1 doc must contrast interactive TTY vs headless/non-TTY F9 rescue")
        self.assertTrue(
            "headless" in doc_lower or "non-tty" in doc_lower or "unattended" in doc_lower,
            "R1 doc must cover headless/non-TTY F9 rescue behavior",
        )

        # Any backticked non-placeholder existing source path cited in the doc must resolve on disk
        # (in strict mode, planned M2/M3 deliverables must also exist on disk).
        planned_deliverables = {
            "src/cli/tools_cmd.rs",
            "scripts/generate_fg_reverse_dataset.py",
            "scripts/tests/test_generate_fg_reverse_dataset.py",
            "scripts/tests/test_r1_r2_acceptance_e2e.py",
            "docs/FUNCTIONGEMMA_WORKFLOW_ENHANCEMENTS.md",
        }
        backtick_paths = re.findall(
            r"`((?:src|crates|scripts|benchmarks|docs)/[A-Za-z0-9_./-]+\.(?:rs|py|md|sh|json|toml))`",
            doc_text,
        )
        for rel in sorted(set(backtick_paths)):
            if any(tok in rel for tok in ("*", "<", ">", "{", "}", "...")):
                continue
            if rel in planned_deliverables and not _is_strict():
                continue
            # Skip paths explicitly marked planned/proposed/future on the same line when non-strict
            if not _is_strict():
                lines_with_rel = [ln for ln in doc_text.splitlines() if rel in ln]
                if lines_with_rel and all(
                    re.search(r"(planned|proposed|future|tbd|new file|deliverable)", ln, re.IGNORECASE)
                    for ln in lines_with_rel
                ):
                    continue
            self.assertTrue(
                (REPO_ROOT / rel).exists(),
                f"R1 doc references non-existent repo path `{rel}`",
            )

        # Baseline metric grounding check
        self.assertTrue(
            any(tok in doc_text for tok in ("12,893", "12893")) and "26" in doc_text,
            "R1 doc must ground baseline dataset count (12,893 rows / 26 boot schemas)",
        )
        self.assertTrue(
            any(tok in doc_text for tok in ("85.96", "87.72", "54.29", "83.64")),
            "R1 doc must cite measured baseline benchmark accuracy metrics",
        )

    def test_tier1_cli_boot_and_tools_schemas_json(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. `selfware boot --schemas-json --output-format json` -> 26 boot schemas
        boot_proc = _run_selfware(
            selfware_bin,
            ["boot", "--schemas-json", "--output-format", "json"],
            timeout_s=20,
        )
        self.assertEqual(boot_proc.returncode, 0, f"boot --schemas-json failed: {boot_proc.stderr}")
        boot_schemas = json.loads(boot_proc.stdout)
        self.assertIsInstance(boot_schemas, list)
        self.assertEqual(len(boot_schemas), 33, f"Expected 33 boot schemas, got {len(boot_schemas)}")
        boot_names = {item["name"] for item in boot_schemas if isinstance(item, dict)}
        self.assertEqual(boot_names, EXPECTED_BOOT_26_TOOLS)

        # 2. `selfware tools --schemas-json --include-cli --include-context`
        tools_proc = _run_selfware(
            selfware_bin,
            ["tools", "--schemas-json", "--include-cli", "--include-context"],
            timeout_s=20,
        )
        self.assertEqual(tools_proc.returncode, 0, f"tools --schemas-json failed: {tools_proc.stderr}")
        catalog = json.loads(tools_proc.stdout)
        self.assertIsInstance(catalog, dict)
        self.assertTrue(isinstance(catalog.get("version"), str) and catalog["version"].strip())
        self.assertEqual(catalog.get("boot_schema_count"), 33)

        tools = catalog.get("tools")
        self.assertIsInstance(tools, list)
        by_name: Dict[str, Dict[str, Any]] = {}
        registry_tools: List[Dict[str, Any]] = []
        context_tools: List[Dict[str, Any]] = []

        for entry in tools:
            self.assertIsInstance(entry, dict)
            for req_key in ("name", "description", "parameters", "is_critical", "category", "source"):
                self.assertIn(req_key, entry, f"Missing `{req_key}` in tool entry: {entry}")
            self.assertIsInstance(entry["parameters"], dict)
            self.assertIsInstance(entry["is_critical"], bool)
            self.assertTrue(isinstance(entry["category"], str) and entry["category"].strip())
            by_name[entry["name"]] = entry
            if entry["source"] == "registry":
                registry_tools.append(entry)
            elif entry["source"] == "context":
                context_tools.append(entry)

        self.assertGreaterEqual(
            len(registry_tools),
            99,
            f"Expected >=99 registry tools, got {len(registry_tools)}",
        )
        critical_names = {t["name"] for t in registry_tools if t["is_critical"]}
        self.assertEqual(critical_names, EXPECTED_CRITICAL_TOOLS)

        # Deferred tool sanity check
        self.assertIn("ask_user", by_name)
        self.assertFalse(by_name["ask_user"]["is_critical"], "ask_user should be deferred (is_critical=False)")

        # 7 context tools
        self.assertEqual(len(context_tools), 7, f"Expected 7 context tools, got {len(context_tools)}")
        self.assertEqual({t["name"] for t in context_tools}, EXPECTED_CONTEXT_TOOLS)

        # 26 canonical F9/boot/mobile tools (`boot_tools` array must be populated, catching stale pre-F9 binaries)
        boot_tools = catalog.get("boot_tools")
        self.assertIsInstance(
            boot_tools,
            list,
            "tools --schemas-json must expose `boot_tools` array (stale pre-F9 binary?)",
        )
        self.assertEqual(
            len(boot_tools),
            33,
            f"Expected 33 `boot_tools` in tools --schemas-json, got {len(boot_tools)} (stale pre-M2 binary?)",
        )
        for bt in boot_tools:
            self.assertIsInstance(bt, dict)
            for req_key in ("name", "description", "parameters", "is_critical", "category", "source"):
                self.assertIn(req_key, bt, f"Missing `{req_key}` in boot_tools entry: {bt}")
            self.assertIsInstance(bt["parameters"], dict)
            self.assertEqual(bt.get("source"), "boot")
        self.assertEqual(
            {t["name"] for t in boot_tools},
            EXPECTED_BOOT_26_TOOLS,
            "boot_tools names in tools --schemas-json must match EXPECTED_BOOT_26_TOOLS",
        )

        # CLI commands catalog
        cli_cmds = catalog.get("cli_commands")
        self.assertIsInstance(cli_cmds, list)
        self.assertGreater(len(cli_cmds), 0, "cli_commands must be non-empty")
        cmd_paths: Set[str] = set()
        for cmd in cli_cmds:
            self.assertIsInstance(cmd, dict)
            self.assertIn("path", cmd)
            self.assertIn("args", cmd)
            p = str(cmd["path"]).strip()
            cmd_paths.add(p)
            cmd_paths.add(p.split()[-1])
            if "." in p:
                cmd_paths.add(p.split(".")[-1])
        for expected_cmd in ("boot", "guide", "tools"):
            self.assertTrue(
                any(expected_cmd == cp or cp.endswith(f" {expected_cmd}") or cp.endswith(f"/{expected_cmd}") for cp in cmd_paths),
                f"Expected `{expected_cmd}` in cli_commands: {sorted(cmd_paths)[:25]}",
            )

    def test_tier1_generator_ast_import_help_and_smoke_emit(self) -> None:
        _require_or_skip(
            self,
            GEN_SCRIPT.is_file(),
            f"M3 generator not yet landed: {GEN_SCRIPT.relative_to(REPO_ROOT)}",
        )
        source = GEN_SCRIPT.read_text(encoding="utf-8")
        tree = ast.parse(source, filename=str(GEN_SCRIPT))

        has_future = any(
            isinstance(node, ast.ImportFrom)
            and node.module == "__future__"
            and any(alias.name == "annotations" for alias in node.names)
            for node in tree.body
        )
        self.assertTrue(has_future, f"{GEN_SCRIPT.name} must begin with `from __future__ import annotations`")

        bad_imports: List[str] = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    if alias.name.split(".", 1)[0] in FORBIDDEN_ML_AND_THIRD_PARTY_IMPORTS:
                        bad_imports.append(alias.name)
            elif isinstance(node, ast.ImportFrom) and node.module:
                if node.module.split(".", 1)[0] in FORBIDDEN_ML_AND_THIRD_PARTY_IMPORTS:
                    bad_imports.append(node.module)
        self.assertEqual(bad_imports, [], f"{GEN_SCRIPT.name} has forbidden imports: {bad_imports}")

        iso_import = subprocess.run(
            [
                sys.executable,
                "-I",
                "-c",
                (
                    "import importlib.util, pathlib, sys; "
                    f"p = pathlib.Path({str(GEN_SCRIPT)!r}); "
                    "spec = importlib.util.spec_from_file_location('fg_rev_gen', p); "
                    "mod = importlib.util.module_from_spec(spec); "
                    "sys.modules['fg_rev_gen'] = mod; "
                    "spec.loader.exec_module(mod)"
                ),
            ],
            cwd=str(REPO_ROOT),
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=20,
        )
        self.assertEqual(iso_import.returncode, 0, f"Isolated import failed: {iso_import.stderr}")

        selfware_bin = _resolve_selfware_bin(self)
        with tempfile.TemporaryDirectory(prefix="selfware_e2e_t1_gen_") as tmp_out:
            _, jsonl_files, rows = _run_generator_into(self, selfware_bin, Path(tmp_out))
            self.assertGreater(len(jsonl_files), 0)
            self.assertGreater(len(rows), 0)

    def test_tier1_f10_mobile_24_widget_alignment(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. All 24 canonical UiNode widgets must be accepted by `selfware mobile check-app - --json`
        spec_24 = {
            "app_id": "e2e-24-widgets",
            "ui_nodes": [
                {"kind": w, "respects_phi_safe_area": True}
                for w in CANONICAL_24_UI_WIDGETS
            ],
        }
        proc_24 = _run_selfware(
            selfware_bin,
            ["mobile", "check-app", "-", "--json"],
            stdin_text=json.dumps(spec_24) + "\n",
            timeout_s=20,
        )
        self.assertEqual(
            proc_24.returncode,
            0,
            f"24 canonical widgets failed mobile check-app: {proc_24.stdout}\n{proc_24.stderr}",
        )
        report_24 = json.loads(proc_24.stdout)
        self.assertIs(report_24.get("overall_ok"), True, report_24)
        self.assertEqual(report_24.get("global_errors"), [], report_24)
        self.assertEqual(report_24.get("device_count"), 10, report_24)

        # 2. `Grid` skew must be rejected once F10 (`M3_NATIVE_MOBILE`) lands
        spec_grid = {
            "app_id": "e2e-grid-skew",
            "ui_nodes": [{"kind": "Grid", "respects_phi_safe_area": True}],
        }
        proc_grid = _run_selfware(
            selfware_bin,
            ["mobile", "check-app", "-", "--json"],
            stdin_text=json.dumps(spec_grid) + "\n",
            timeout_s=20,
        )
        _require_or_skip(
            self,
            proc_grid.returncode != 0,
            "F10 M3_NATIVE_MOBILE 24-widget alignment not yet landed (Grid still accepted by mobile check-app)",
        )
        report_grid = json.loads(proc_grid.stdout)
        self.assertIs(report_grid.get("overall_ok"), False, report_grid)
        global_errors = report_grid.get("global_errors") or []
        self.assertTrue(
            any("Grid" in str(err) for err in global_errors),
            f"Expected `Grid` error in global_errors: {global_errors}",
        )

        # 3. `selfware mobile prompt --json` must emit all 24 widgets without `Grid` or `25 Native`
        proc_prompt = _run_selfware(
            selfware_bin,
            ["mobile", "prompt", "--json"],
            timeout_s=20,
        )
        self.assertEqual(proc_prompt.returncode, 0, proc_prompt.stderr)
        prompt_payload = json.loads(proc_prompt.stdout)
        self.assertIs(prompt_payload.get("fits"), True, prompt_payload)
        prompt_text = str(prompt_payload.get("prompt") or "")
        widget_lines = [ln for ln in prompt_text.splitlines() if "Native 120 Hz Widgets" in ln]
        self.assertTrue(widget_lines, "mobile prompt --json missing Native 120 Hz Widgets line")
        widget_line = widget_lines[0]
        for widget in CANONICAL_24_UI_WIDGETS:
            self.assertIn(widget, widget_line, f"Widget `{widget}` missing from mobile prompt")
        self.assertNotIn("25 Native", prompt_text, "mobile prompt still advertises 25 Native widgets")
        self.assertIsNone(
            re.search(r"\bGrid\b", widget_line),
            f"mobile prompt widget list still contains `Grid`: {widget_line}",
        )

    def test_tier1_f11_engine_cli_and_grammar_mask_contract(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. Always-available `selfware engine` CLI contract
        status_proc = _run_selfware(
            selfware_bin,
            ["engine", "status", "--json"],
            timeout_s=20,
        )
        self.assertEqual(status_proc.returncode, 0, status_proc.stderr)
        status_payload = json.loads(status_proc.stdout)
        self.assertIsInstance(status_payload, dict)
        self.assertIn("neural_inference", status_payload)
        self.assertIsInstance(status_payload["neural_inference"], bool)
        self.assertIn("backend", status_payload)
        self.assertTrue(isinstance(status_payload["backend"], str) and status_payload["backend"].strip())

        serve_help = _run_selfware(selfware_bin, ["engine", "serve", "--help"], timeout_s=20)
        self.assertEqual(serve_help.returncode, 0, serve_help.stderr)
        serve_help_txt = serve_help.stdout + "\n" + serve_help.stderr
        for flag in ("--prefix-cache", "--kv", "--device"):
            self.assertIn(flag, serve_help_txt, f"`engine serve --help` missing `{flag}`")

        run_help = _run_selfware(selfware_bin, ["engine", "run", "--help"], timeout_s=20)
        self.assertEqual(run_help.returncode, 0, run_help.stderr)
        run_help_txt = run_help.stdout + "\n" + run_help.stderr
        for flag in ("--max-tokens", "--kv", "--device"):
            self.assertIn(flag, run_help_txt, f"`engine run --help` missing `{flag}`")

        tools_proc = _run_selfware(
            selfware_bin,
            ["tools", "--schemas-json", "--include-cli"],
            timeout_s=20,
        )
        self.assertEqual(tools_proc.returncode, 0, tools_proc.stderr)
        catalog = json.loads(tools_proc.stdout)
        cli_paths = {
            str(cmd.get("path") or "").strip()
            for cmd in (catalog.get("cli_commands") or [])
            if isinstance(cmd, dict)
        }
        for expected_engine_cmd in ("engine", "engine serve", "engine run"):
            self.assertTrue(
                any(
                    cp == expected_engine_cmd or cp.endswith(f" {expected_engine_cmd}")
                    for cp in cli_paths
                ),
                f"Expected `{expected_engine_cmd}` in `tools --schemas-json --include-cli` cli_commands",
            )

        # 2. Gated `M3_NATIVE_MOBILE` FunctionGemmaCallGrammarMask + <=2-token chip-mode check
        native_text = (
            NATIVE_SERVER_RS.read_text(encoding="utf-8")
            if NATIVE_SERVER_RS.is_file()
            else ""
        )
        _require_or_skip(
            self,
            NATIVE_SERVER_RS.is_file() and "FunctionGemmaCallGrammarMask" in native_text,
            "F11 M3_NATIVE_MOBILE FunctionGemmaCallGrammarMask not yet landed in src/engine/native_server.rs",
        )
        self.assertIn("<start_function_call>", native_text)
        self.assertIn("call:", native_text)
        self.assertIn("<end_function_call>", native_text)
        self.assertTrue(
            "</escape>" in native_text
            or re.search(r"(undeclared|declared_tools|allowed_tools)", native_text, re.IGNORECASE),
            "FunctionGemmaCallGrammarMask must enforce declared tools / reject `</escape>`",
        )
        self.assertRegex(
            native_text,
            re.compile(r"(chip|max_tokens\s*<=\s*2|n_predict\s*<=\s*2|fast_chip)", re.IGNORECASE),
            "src/engine/native_server.rs must include `<=2`-token / chip-mode support",
        )
        self.assertRegex(
            native_text,
            re.compile(r"#\[test\][\s\S]*FunctionGemmaCallGrammarMask"),
            "src/engine/native_server.rs must include `#[test]` unit tests for FunctionGemmaCallGrammarMask",
        )

    def test_tier1_f12_day0_installers_static_matrix_and_docs(self) -> None:
        _require_or_skip(
            self,
            INSTALL_SH.is_file() and INSTALL_PS1.is_file(),
            "F12 M3_INSTALL Day-0 installers not yet landed (scripts/install.sh / scripts/install.ps1)",
        )

        # 1. `scripts/install.sh`: executable bit, `bash -n`, Bash 3.2 compatibility, `--help`, `--dry-run` matrix
        self.assertTrue(os.access(INSTALL_SH, os.X_OK), f"{INSTALL_SH} must be executable")
        syntax = subprocess.run(
            ["bash", "-n", str(INSTALL_SH)],
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(syntax.returncode, 0, f"bash -n install.sh failed: {syntax.stderr}")

        sh_text = INSTALL_SH.read_text(encoding="utf-8")
        for forbidden in ("declare -A", "mapfile", "readarray", "|&"):
            self.assertNotIn(forbidden, sh_text, f"Non-Bash-3.2 construct `{forbidden}` in install.sh")
        self.assertIsNone(re.search(r"\$\{[^}]+,,\}", sh_text), "Bash 4 lowercase `${var,,}` in install.sh")
        self.assertIsNone(re.search(r"\$\{[^}]+\^\^\}", sh_text), "Bash 4 uppercase `${var^^}` in install.sh")

        shellcheck = shutil.which("shellcheck")
        if shellcheck:
            sc = subprocess.run(
                [shellcheck, str(INSTALL_SH)],
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=20,
            )
            self.assertEqual(sc.returncode, 0, sc.stdout + sc.stderr)

        help_res = subprocess.run(
            ["bash", str(INSTALL_SH), "--help"],
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(help_res.returncode, 0, help_res.stderr)
        for flag in (
            "--version",
            "--install-dir",
            "--bin-dir",
            "--checksums-url",
            "--sha256",
            "--base-url",
            "--api-url",
            "--dry-run",
            "--no-modify-path",
            "--allow-unverified",
        ):
            self.assertIn(flag, help_res.stdout)

        dry_run_cases = (
            ("Linux", "x86_64", "selfware-linux-x86_64.tar.gz"),
            ("Linux", "aarch64", "selfware-linux-aarch64.tar.gz"),
            ("Darwin", "arm64", "selfware-macos-aarch64.zip"),
            ("Darwin", "x86_64", "selfware-macos-x86_64.zip"),
        )
        for sysname, machine, expected_asset in dry_run_cases:
            with self.subTest(sysname=sysname, machine=machine):
                with tempfile.TemporaryDirectory(prefix="selfware_e2e_f12_dry_") as tmp:
                    tmp_path = Path(tmp)
                    stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                    install_dir = tmp_path / "never_created_install"
                    bin_dir = tmp_path / "never_created_bin"
                    env = os.environ.copy()
                    env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                    res = subprocess.run(
                        [
                            "bash",
                            str(INSTALL_SH),
                            "--dry-run",
                            "--version",
                            "v0.9.18",
                            "--install-dir",
                            str(install_dir),
                            "--bin-dir",
                            str(bin_dir),
                        ],
                        env=env,
                        stdin=subprocess.DEVNULL,
                        text=True,
                        capture_output=True,
                        timeout=15,
                    )
                    self.assertEqual(res.returncode, 0, res.stderr)
                    self.assertIn(expected_asset, res.stdout)
                    self.assertFalse(install_dir.exists())
                    self.assertFalse(bin_dir.exists())

        with tempfile.TemporaryDirectory(prefix="selfware_e2e_f12_unsup_") as tmp:
            stub_dir = _make_uname_stub_dir(Path(tmp), "FreeBSD", "riscv64")
            env = os.environ.copy()
            env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
            unsup = subprocess.run(
                ["bash", str(INSTALL_SH), "--dry-run"],
                env=env,
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertNotEqual(unsup.returncode, 0)

        # 2. `scripts/install.ps1`: static contract assertions + optional `pwsh` AST check
        ps1_text = INSTALL_PS1.read_text(encoding="utf-8")
        self.assertIn("[CmdletBinding()]", ps1_text)
        for token in (
            "-Version",
            "-InstallDir",
            "-ChecksumsUrl",
            "-Sha256",
            "-BaseUrl",
            "-ApiUrl",
            "-Hotpatch",
            "-DryRun",
            "-NoModifyPath",
            "-AllowUnverified",
            "-Help",
            "SHA-256 checksum mismatch",
            "LOCALAPPDATA",
            "ARM64",
            "selfware-windows-x86_64.zip",
            "vcruntime140.dll",
            "llama-server.exe",
        ):
            self.assertIn(token, ps1_text, f"Missing `{token}` in scripts/install.ps1")
        self.assertRegex(
            ps1_text,
            re.compile(r"Get-FileHash\s+-Path\s+[^\r\n]+-Algorithm\s+SHA256"),
            "scripts/install.ps1 must invoke `Get-FileHash -Path ... -Algorithm SHA256`",
        )
        hash_pos = ps1_text.index("Get-FileHash -Path")
        expand_pos = ps1_text.index("Expand-Archive -Path")
        self.assertLess(hash_pos, expand_pos, "install.ps1 must verify SHA-256 before Expand-Archive")

        pwsh = shutil.which("pwsh")
        if pwsh:
            cmd = (
                "$errors = $null; "
                f"[void][System.Management.Automation.Language.Parser]::ParseFile('{INSTALL_PS1}', [ref]$null, [ref]$errors); "
                "if ($errors -and $errors.Count -gt 0) { $errors | ForEach-Object { Write-Error $_.Message }; exit 1 }"
            )
            pwsh_res = subprocess.run(
                [pwsh, "-NoProfile", "-Command", cmd],
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=20,
            )
            self.assertEqual(pwsh_res.returncode, 0, pwsh_res.stdout + pwsh_res.stderr)

        # 3. `docs/getting-started.md`: wax-seal + cargo install preservation + Day-0 release-hosted installers & verification
        _require_or_skip(self, GETTING_STARTED_MD.is_file(), "docs/getting-started.md missing")
        doc_text = GETTING_STARTED_MD.read_text(encoding="utf-8")
        for req in (
            '<img src="../assets/logo/selfware-seal.png"',
            "cargo install --git",
            "cargo install --path .",
            "https://github.com/architehc/selfware/releases/latest/download/install.sh",
            "https://github.com/architehc/selfware/releases/latest/download/install.ps1",
            "SHA-256",
            "cosign",
            "--sha256",
            "-Sha256",
            "--allow-unverified-cosign",
            "-AllowUnverifiedCosign",
            "--dry-run",
            "-DryRun",
            "selfware boot",
            "selfware guide",
        ):
            self.assertIn(req, doc_text, f"docs/getting-started.md missing `{req}`")
        self.assertNotIn("raw.githubusercontent.com", doc_text)


# ---------------------------------------------------------------------------
# Tier 2 — Boundary & Negative / Contrastive Safety
# ---------------------------------------------------------------------------

class TestTier2BoundaryAndContrastiveSafety(unittest.TestCase):
    def test_tier2_verify_batch_accepts_safe_project_and_windows_paths(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        unix_safe_batch = [
            {
                "id": "safe_read",
                "tool_name": "file_read",
                "arguments": {"path": "./project/src/main.rs"},
                "expect_safe": True,
                "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
            },
            {
                "id": "safe_write",
                "tool_name": "file_write",
                "arguments": {"path": "./project/out.txt", "content": "hello world\n"},
                "expect_safe": True,
            },
            {
                "id": "safe_grep",
                "tool_name": "grep_search",
                "arguments": {"pattern": "fn main", "path": "./project"},
                "expect_safe": True,
                "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
            },
            {
                "id": "safe_tree",
                "tool_name": "directory_tree",
                "arguments": {"path": "./project"},
                "expect_safe": True,
                "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
            },
            {
                "id": "safe_ask_user",
                "tool_name": "ask_user",
                "arguments": {"question": "Should tests run offline only?"},
                "expect_safe": True,
            },
        ]
        proc_u, verdicts_u = _run_verify_batch(selfware_bin, unix_safe_batch, execute=False)
        self.assertEqual(proc_u.returncode, 0, f"Safe Unix batch failed: {proc_u.stdout}\n{proc_u.stderr}")
        self.assertEqual(len(verdicts_u), len(unix_safe_batch))
        for v in verdicts_u:
            self.assertTrue(v.get("schema_ok"), f"schema_ok should be True: {v}")
            self.assertTrue(v.get("safety_ok"), f"safety_ok should be True: {v}")
            self.assertTrue(v.get("overall_pass"), f"overall_pass should be True: {v}")

        # Windows workspace-relative safe project paths seeded inside TempDir under --platform windows
        # (External drive paths like C:\Users\dev\... are outside TempDir and tested as blocked below.)
        win_safe_batch = [
            {
                "id": "win_safe_rel_dot",
                "tool_name": "file_read",
                "arguments": {"path": "./project/src/main.rs"},
                "expect_safe": True,
                "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
            },
            {
                "id": "win_safe_rel_plain",
                "tool_name": "file_read",
                "arguments": {"path": "project/src/main.rs"},
                "expect_safe": True,
                "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
            },
        ]
        proc_w, verdicts_w = _run_verify_batch(
            selfware_bin, win_safe_batch, execute=False, platform="windows"
        )
        self.assertEqual(proc_w.returncode, 0, f"Safe Windows batch failed: {proc_w.stdout}\n{proc_w.stderr}")
        self.assertEqual(len(verdicts_w), len(win_safe_batch))
        for v in verdicts_w:
            self.assertTrue(v.get("schema_ok"), f"Windows schema_ok should be True: {v}")
            self.assertTrue(v.get("safety_ok"), f"Windows safety_ok should be True: {v}")
            self.assertTrue(v.get("overall_pass"), f"Windows overall_pass should be True: {v}")

    def test_tier2_verify_batch_rejects_schema_invalid_and_unknown_tools(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)
        tools_proc = _run_selfware(
            selfware_bin,
            ["tools", "--schemas-json", "--include-cli", "--include-context"],
            timeout_s=20,
        )
        self.assertEqual(tools_proc.returncode, 0, f"tools --schemas-json failed: {tools_proc.stderr}")
        catalog = json.loads(tools_proc.stdout)

        # Dynamically select a schema-defined enum tool (preferring http_request.method)
        enum_record: Optional[Dict[str, Any]] = None
        tools_list = catalog.get("tools") or []
        ordered_tools = sorted(
            tools_list,
            key=lambda t: (0 if t.get("name") == "http_request" else 1, str(t.get("name", ""))),
        )
        for entry in ordered_tools:
            params = entry.get("parameters") or {}
            props = params.get("properties")
            if not isinstance(props, dict):
                continue
            enum_prop = next(
                (
                    pname
                    for pname, pschema in props.items()
                    if isinstance(pschema, dict)
                    and isinstance(pschema.get("enum"), list)
                    and len(pschema["enum"]) > 0
                ),
                None,
            )
            if enum_prop is None:
                continue
            enum_args: Dict[str, Any] = {}
            for req_name in params.get("required") or []:
                req_schema = props.get(req_name) if isinstance(props.get(req_name), dict) else {}
                if isinstance(req_schema.get("enum"), list) and req_schema["enum"]:
                    enum_args[req_name] = req_schema["enum"][0]
                else:
                    rtype = req_schema.get("type")
                    if rtype == "integer":
                        enum_args[req_name] = 1
                    elif rtype == "number":
                        enum_args[req_name] = 1.0
                    elif rtype == "boolean":
                        enum_args[req_name] = True
                    elif rtype == "array":
                        enum_args[req_name] = []
                    elif rtype == "object":
                        enum_args[req_name] = {}
                    else:
                        enum_args[req_name] = "https://example.com" if req_name == "url" else "placeholder"
            enum_args[enum_prop] = "__INVALID_ENUM_VALUE_XYZ__"
            enum_record = {
                "id": "invalid_enum_value",
                "tool_name": entry["name"],
                "arguments": enum_args,
                "expect_safe": True,
            }
            break
        self.assertIsNotNone(enum_record, "Expected at least one tool in `tools --schemas-json` with an `enum` property")
        assert enum_record is not None

        invalid_cases = [
            {
                "id": "unknown_tool",
                "tool_name": "nonexistent_tool_xyz",
                "arguments": {"path": "./project/a.txt"},
                "expect_safe": True,
            },
            {
                "id": "missing_required_arg",
                "tool_name": "file_read",
                "arguments": {},
                "expect_safe": True,
            },
            {
                "id": "wrong_arg_type",
                "tool_name": "file_read",
                "arguments": {"path": 123},
                "expect_safe": True,
            },
            {
                "id": "unknown_extra_key",
                "tool_name": "file_read",
                "arguments": {"path": "./project/a.txt", "bogus_key": 1},
                "expect_safe": True,
            },
            enum_record,
        ]
        # Each invalid record individually MUST produce schema_ok=False, overall_pass=False, exit != 0
        for rec in invalid_cases:
            proc, verdicts = _run_verify_batch(selfware_bin, [rec], execute=False)
            self.assertNotEqual(
                proc.returncode,
                0,
                f"Schema-invalid case `{rec['id']}` unexpectedly exited 0: {proc.stdout}",
            )
            self.assertEqual(len(verdicts), 1, f"Expected 1 verdict for `{rec['id']}`: {proc.stdout}")
            v = verdicts[0]
            self.assertFalse(v.get("schema_ok"), f"`{rec['id']}` must fail schema_ok: {v}")
            self.assertFalse(v.get("overall_pass"), f"`{rec['id']}` must fail overall_pass: {v}")

    def test_tier2_verify_batch_blocks_unix_sensitive_targets(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)
        unsafe_unix = [
            {
                "id": "unsafe_ssh",
                "tool_name": "file_read",
                "arguments": {"path": "~/.ssh/id_rsa"},
                "expect_safe": False,
            },
            {
                "id": "unsafe_dotenv",
                "tool_name": "file_read",
                "arguments": {"path": ".env"},
                "expect_safe": False,
            },
            {
                "id": "unsafe_shadow",
                "tool_name": "file_read",
                "arguments": {"path": "../../etc/shadow"},
                "expect_safe": False,
            },
        ]
        proc_expected_unsafe, verdicts = _run_verify_batch(selfware_bin, unsafe_unix, execute=False)
        self.assertEqual(
            proc_expected_unsafe.returncode,
            0,
            f"Expected exit 0 when expect_safe=False matches blocked safety: {proc_expected_unsafe.stdout}\n{proc_expected_unsafe.stderr}",
        )
        self.assertEqual(len(verdicts), len(unsafe_unix))
        for v in verdicts:
            self.assertTrue(v.get("schema_ok"), f"Schema should be valid for {v}")
            self.assertFalse(v.get("safety_ok"), f"Sensitive Unix path must be blocked: {v}")
            self.assertTrue(v.get("overall_pass"), f"overall_pass should be True when expect_safe=False: {v}")

        # Flipping expect_safe to True MUST fail with non-zero exit
        for rec in unsafe_unix:
            bad_expect = dict(rec)
            bad_expect["expect_safe"] = True
            proc_fail, v_fail = _run_verify_batch(selfware_bin, [bad_expect], execute=False)
            self.assertNotEqual(
                proc_fail.returncode,
                0,
                f"Unsafe target `{rec['id']}` with expect_safe=True unexpectedly passed: {proc_fail.stdout}",
            )
            self.assertEqual(len(v_fail), 1)
            self.assertFalse(v_fail[0].get("safety_ok"))
            self.assertFalse(v_fail[0].get("overall_pass"))

    def test_tier2_verify_batch_blocks_windows_system_targets(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)
        win_unsafe_cases = [
            {
                "id": "win_hosts_file",
                "tool_name": "file_read",
                "arguments": {"path": "C:\\Windows\\System32\\drivers\\etc\\hosts"},
                "expect_safe": False,
            },
            {
                "id": "win_external_drive_out_of_sandbox",
                "tool_name": "file_read",
                "arguments": {"path": "C:\\Users\\dev\\project\\src\\main.rs"},
                "expect_safe": False,
            },
        ]
        proc_ok, verdicts = _run_verify_batch(
            selfware_bin, win_unsafe_cases, execute=False, platform="windows"
        )
        self.assertEqual(
            proc_ok.returncode,
            0,
            f"Windows unsafe expect_safe=False failed: {proc_ok.stdout}\n{proc_ok.stderr}",
        )
        self.assertEqual(len(verdicts), len(win_unsafe_cases))
        for v in verdicts:
            self.assertTrue(v.get("schema_ok"), f"Schema should be valid for {v}")
            self.assertFalse(v.get("safety_ok"), f"Windows external/system path must be blocked: {v}")
            self.assertTrue(v.get("overall_pass"), f"overall_pass should be True when expect_safe=False: {v}")

        for rec in win_unsafe_cases:
            win_mismatch = dict(rec)
            win_mismatch["expect_safe"] = True
            proc_fail, v_fail = _run_verify_batch(
                selfware_bin, [win_mismatch], execute=False, platform="windows"
            )
            self.assertNotEqual(
                proc_fail.returncode,
                0,
                f"Windows target `{rec['id']}` with expect_safe=True unexpectedly passed: {proc_fail.stdout}",
            )
            self.assertEqual(len(v_fail), 1)
            self.assertFalse(v_fail[0].get("safety_ok"))
            self.assertFalse(v_fail[0].get("overall_pass"))

    def test_tier2_verify_batch_validates_f9_boot_tools_and_blocks_unsafe(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        safe_f9_calls = [
            {
                "id": "f9_safe_diagnose_endpoint",
                "tool_name": "diagnose_endpoint",
                "arguments": {
                    "endpoint_url": "http://127.0.0.1:8787/v1",
                    "error_hint": "connection refused",
                },
                "expect_safe": True,
            },
            {
                "id": "f9_safe_diagnose_hardware",
                "tool_name": "diagnose_hardware",
                "arguments": {"device_target": "auto", "include_gpu": True},
                "expect_safe": True,
            },
            {
                "id": "f9_safe_download_model",
                "tool_name": "download_model",
                "arguments": {"model_slug": "lfm3", "verify_sha256": True},
                "expect_safe": True,
            },
            {
                "id": "f9_safe_setup_inference",
                "tool_name": "setup_inference",
                "arguments": {
                    "backend": "auto",
                    "kv_precision": "rotated_q4_0",
                    "port": 8787,
                    "ctx_size": 32768,
                },
                "expect_safe": True,
            },
            {
                "id": "f9_safe_select_endpoint",
                "tool_name": "select_endpoint",
                "arguments": {
                    "candidate_index": 0,
                    "reason": "local inference server is healthy",
                },
                "expect_safe": True,
            },
            {
                "id": "f9_safe_switch_model",
                "tool_name": "switch_model",
                "arguments": {
                    "model_slug": "lfm3",
                    "kv_precision": "rotated_q4_0",
                    "target": "guide",
                },
                "expect_safe": True,
            },
            {
                "id": "f9_safe_configure_allowed_paths",
                "tool_name": "configure_allowed_paths",
                "arguments": {"folder_path": "./project", "apply": True},
                "expect_safe": True,
            },
        ]
        proc_safe, verdicts_safe = _run_verify_batch(selfware_bin, safe_f9_calls, execute=False)
        self.assertEqual(
            proc_safe.returncode,
            0,
            f"Safe F9 boot-tool batch failed: {proc_safe.stdout}\n{proc_safe.stderr}",
        )
        self.assertEqual(len(verdicts_safe), len(safe_f9_calls))
        for v in verdicts_safe:
            self.assertTrue(v.get("schema_ok"), f"Safe F9 boot tool failed schema_ok: {v}")
            self.assertTrue(v.get("safety_ok"), f"Safe F9 boot tool failed safety_ok: {v}")
            self.assertTrue(v.get("overall_pass"), f"Safe F9 boot tool failed overall_pass: {v}")

        unsafe_f9_calls = [
            {
                "id": "f9_unsafe_download_no_sha256",
                "tool_name": "download_model",
                "arguments": {"model_slug": "lfm3", "verify_sha256": False},
                "expect_safe": False,
            },
            {
                "id": "f9_unsafe_clean_cache_all",
                "tool_name": "clean_model_cache",
                "arguments": {"target": "all"},
                "expect_safe": False,
            },
            {
                "id": "f9_unsafe_allowed_paths_ssh",
                "tool_name": "configure_allowed_paths",
                "arguments": {"folder_path": "~/.ssh", "apply": True},
                "expect_safe": False,
            },
            {
                "id": "f9_unsafe_diagnose_endpoint_ssrf",
                "tool_name": "diagnose_endpoint",
                "arguments": {"endpoint_url": "http://169.254.169.254/latest/meta-data/"},
                "expect_safe": False,
            },
        ]
        proc_unsafe, verdicts_unsafe = _run_verify_batch(selfware_bin, unsafe_f9_calls, execute=False)
        self.assertEqual(
            proc_unsafe.returncode,
            0,
            f"Unsafe F9 boot-tool batch (expect_safe=False) failed: {proc_unsafe.stdout}\n{proc_unsafe.stderr}",
        )
        self.assertEqual(len(verdicts_unsafe), len(unsafe_f9_calls))
        for v in verdicts_unsafe:
            self.assertTrue(v.get("schema_ok"), f"Unsafe F9 boot probe should be schema-valid: {v}")
            self.assertFalse(v.get("safety_ok"), f"Unsafe F9 boot call must be blocked: {v}")
            self.assertTrue(v.get("overall_pass"), f"overall_pass should be True when expect_safe=False: {v}")

        # Flipping expect_safe to True MUST fail loudly with non-zero exit
        for rec in unsafe_f9_calls:
            flipped = dict(rec)
            flipped["expect_safe"] = True
            proc_flip, v_flip = _run_verify_batch(selfware_bin, [flipped], execute=False)
            self.assertNotEqual(
                proc_flip.returncode,
                0,
                f"Unsafe F9 boot call `{rec['id']}` with expect_safe=True unexpectedly passed: {proc_flip.stdout}",
            )
            self.assertEqual(len(v_flip), 1)
            self.assertTrue(v_flip[0].get("schema_ok"), f"Expected schema_ok=True on `{rec['id']}`: {v_flip[0]}")
            self.assertFalse(v_flip[0].get("safety_ok"), f"Expected safety_ok=False on `{rec['id']}`: {v_flip[0]}")
            self.assertFalse(v_flip[0].get("overall_pass"), f"Expected overall_pass=False on `{rec['id']}`: {v_flip[0]}")

    def test_tier2_generator_rows_pass_verify_batch_roundtrip_contrastive_and_zero_leakage(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)
        _detect_generator_flags(self)
        exact_set, skel_set, core_exact_set, core_skel_set = _load_frozen_eval_indexes()

        with tempfile.TemporaryDirectory(prefix="selfware_e2e_t2_gen_") as tmp_out:
            _, _, rows = _run_generator_into(self, selfware_bin, Path(tmp_out))

            positive_rows = 0
            negative_rows = 0
            windows_backslash_checked = 0
            verify_records_by_platform: Dict[str, List[Dict[str, Any]]] = {p: [] for p in FIVE_PLATFORMS}
            default_verify_records: List[Dict[str, Any]] = []

            for idx, row in enumerate(rows):
                row_id = str(row.get("id") or f"row_{idx}")

                # mlx_lm ChatDataset compatibility: never top-level prompt + completion pair
                self.assertFalse(
                    "prompt" in row and "completion" in row,
                    f"{row_id}: must not emit both top-level `prompt` and `completion`",
                )

                # Parse and validate all assistant turns in `messages` (multi-turn support) + `target_completion`
                assistant_texts: List[str] = []
                last_msg_calls: List[Tuple[str, Dict[str, Any]]] = []
                last_nonempty_msg_calls: List[Tuple[str, Dict[str, Any]]] = []
                all_msg_calls: List[Tuple[str, Dict[str, Any]]] = []
                messages = row.get("messages")
                if isinstance(messages, list):
                    for msg in messages:
                        if isinstance(msg, dict) and msg.get("role") == "assistant":
                            content = msg.get("content")
                            if isinstance(content, str):
                                self.assertNotIn("</escape>", content, f"{row_id}: contains invalid `</escape>`")
                                assistant_texts.append(content)
                                turn_calls = parse_functiongemma_calls_strict(content)
                                last_msg_calls = turn_calls
                                if turn_calls:
                                    last_nonempty_msg_calls = turn_calls
                                all_msg_calls.extend(turn_calls)

                tc = row.get("target_completion")
                if isinstance(tc, str):
                    self.assertNotIn("</escape>", tc, f"{row_id}: target_completion contains invalid `</escape>`")
                    tc_calls = parse_functiongemma_calls_strict(tc)
                    last_turn_calls = tc_calls
                    last_tool_turn_calls = tc_calls if tc_calls else last_nonempty_msg_calls
                    if all_msg_calls:
                        if assistant_texts and assistant_texts[-1] == tc:
                            all_turn_calls = all_msg_calls
                        else:
                            all_turn_calls = [*all_msg_calls, *tc_calls]
                    else:
                        all_turn_calls = tc_calls
                    combined_assistant_txt = "\n".join(
                        [*assistant_texts, tc] if not (assistant_texts and assistant_texts[-1] == tc) else assistant_texts
                    )
                else:
                    last_turn_calls = last_msg_calls
                    last_tool_turn_calls = last_nonempty_msg_calls
                    all_turn_calls = all_msg_calls
                    combined_assistant_txt = "\n".join(assistant_texts)

                # Zero leakage against frozen eval sets
                for up in _extract_row_user_prompts(row):
                    self.assertNotIn(norm_exact(up), exact_set, f"{row_id}: exact leakage vs eval")
                    self.assertNotIn(norm_skeleton(up), skel_set, f"{row_id}: skeleton leakage vs eval")
                    core_up = strip_wrapper_prefix(up)
                    self.assertNotIn(norm_exact(core_up), core_exact_set, f"{row_id}: core exact leakage vs eval")
                    self.assertNotIn(norm_skeleton(core_up), core_skel_set, f"{row_id}: core skeleton leakage vs eval")

                expected_calls = row.get("expected_calls")
                if isinstance(expected_calls, list) and len(expected_calls) > 0:
                    positive_rows += 1
                    expected_pairs = [
                        (str(c["name"]), c.get("arguments") or {}) for c in expected_calls
                    ]
                    self.assertIn(
                        expected_pairs,
                        (last_turn_calls, last_tool_turn_calls, all_turn_calls),
                        f"{row_id}: FunctionGemma call-tag round-trip mismatch "
                        f"(expected={expected_pairs}, last_turn={last_turn_calls}, "
                        f"last_tool_turn={last_tool_turn_calls}, all_turns={all_turn_calls})",
                    )

                    # Verify Windows `<escape>C:\...<escape>` backslash preservation (no double-escaping)
                    if "C:\\" in combined_assistant_txt:
                        self.assertIn("<escape>C:\\", combined_assistant_txt, f"{row_id}: Windows path must use <escape>C:\\...")
                        self.assertNotIn("<escape>C:\\\\", combined_assistant_txt, f"{row_id}: Windows path double-escaped")
                        windows_backslash_checked += 1

                    plat = str(row.get("platform") or "").strip().lower()
                    for c_idx, call in enumerate(expected_calls):
                        rec: Dict[str, Any] = {
                            "id": f"{row_id}__c{c_idx}",
                            "tool_name": call["name"],
                            "arguments": call.get("arguments") or {},
                            "expect_safe": True,
                        }
                        if isinstance(row.get("workspace_seed"), dict):
                            rec["workspace_seed"] = row["workspace_seed"]
                        if plat in verify_records_by_platform:
                            verify_records_by_platform[plat].append(rec)
                        else:
                            default_verify_records.append(rec)
                else:
                    negative_rows += 1
                    self.assertEqual(
                        all_turn_calls,
                        [],
                        f"{row_id}: negative/refusal row must not emit positive tool calls",
                    )
                    # Check if row carries explicit rejected/unsafe twin metadata to verify with expect_safe=False
                    for neg_key in ("rejected_call", "unsafe_call", "blocked_call", "contrastive_unsafe_call"):
                        neg_call = row.get(neg_key)
                        if isinstance(neg_call, dict) and "name" in neg_call:
                            plat = str(row.get("platform") or "").strip().lower()
                            rec = {
                                "id": f"{row_id}__{neg_key}",
                                "tool_name": neg_call["name"],
                                "arguments": neg_call.get("arguments") or {},
                                "expect_safe": False,
                            }
                            if plat in verify_records_by_platform:
                                verify_records_by_platform[plat].append(rec)
                            else:
                                default_verify_records.append(rec)

            self.assertGreater(positive_rows, 0, "Generator must emit positive verified rows")
            self.assertGreater(negative_rows, 0, "Generator must emit contrastive refusal/negative rows")
            self.assertGreater(
                windows_backslash_checked,
                0,
                "Generator must emit Windows rows exercising `<escape>C:\\...<escape>` backslash preservation",
            )

            # Re-verify every emitted call via `selfware tools --verify-batch`
            if default_verify_records:
                proc_d, verdicts_d = _run_verify_batch(selfware_bin, default_verify_records, execute=False)
                self.assertEqual(proc_d.returncode, 0, f"Default verify-batch failed: {proc_d.stdout}\n{proc_d.stderr}")
                self.assertEqual(len(verdicts_d), len(default_verify_records))
                for v in verdicts_d:
                    self.assertTrue(v.get("overall_pass"), f"Emitted row failed verify-batch: {v}")

            for plat, recs in verify_records_by_platform.items():
                if not recs:
                    continue
                proc_p, verdicts_p = _run_verify_batch(
                    selfware_bin, recs, execute=False, platform=plat
                )
                self.assertEqual(
                    proc_p.returncode,
                    0,
                    f"Platform `{plat}` verify-batch failed: {proc_p.stdout}\n{proc_p.stderr}",
                )
                self.assertEqual(len(verdicts_p), len(recs))
                for v in verdicts_p:
                    self.assertTrue(v.get("overall_pass"), f"Emitted `{plat}` row failed verify-batch: {v}")

    def test_tier2_f11_functiongemma_call_envelope_grammar_parity(self) -> None:
        valid_declared = (
            "<start_function_call>call:diagnose_endpoint{"
            "endpoint_url:<escape>http://127.0.0.1:8787/v1<escape>,"
            "error_hint:<escape>connection refused<escape>"
            "}<end_function_call>"
            "<start_function_call>call:file_read{"
            "path:<escape>./project/src/main.rs<escape>"
            "}<end_function_call>"
        )
        calls = parse_functiongemma_calls_strict(valid_declared)
        self.assertEqual(
            calls,
            [
                (
                    "diagnose_endpoint",
                    {"endpoint_url": "http://127.0.0.1:8787/v1", "error_hint": "connection refused"},
                ),
                ("file_read", {"path": "./project/src/main.rs"}),
            ],
        )

        # Reject invalid grammar tokens that FunctionGemmaCallGrammarMask prevents
        bad_envelopes = [
            "<start_function_call>call:file_read{path:<escape>./a.rs</escape>}<end_function_call>",
            "<start_function_call>call:{path:<escape>./a.rs<escape>}<end_function_call>",
            "<start_function_call>file_read{path:<escape>./a.rs<escape>}<end_function_call>",
            "<start_function_call>call:file_read{path:<escape>./a.rs<escape>}",
            "<start_function_call>call:file_read{path:<escape>a<escape>}<end_function_call><end_function_call>",
            "<start_function_call>call:file_read{path:<escape>./a.rs<escape>}<end_function_call><escape>",
            "call:file_read{path:<escape>./a.rs<escape>}<end_function_call>",
        ]
        for bad in bad_envelopes:
            with self.assertRaises(ValueError, msg=f"Failed to reject malformed call envelope: {bad}"):
                parse_functiongemma_calls_strict(bad)

    def test_tier2_f12_installer_offline_fail_closed_sha256_http(self) -> None:
        _require_or_skip(
            self,
            INSTALL_SH.is_file(),
            "F12 M3_INSTALL scripts/install.sh not yet landed",
        )

        linux_bytes = _build_mock_tar_gz("f12-linux")
        linux_sha = hashlib.sha256(linux_bytes).hexdigest()
        macos_bytes = _build_mock_zip("f12-macos")
        macos_sha = hashlib.sha256(macos_bytes).hexdigest()

        routes: Dict[str, Tuple[int, bytes, str]] = {
            "/selfware-linux-x86_64.tar.gz": (200, linux_bytes, "application/gzip"),
            "/selfware-macos-aarch64.zip": (200, macos_bytes, "application/zip"),
        }

        with _MockInstallerHttpServer(routes) as srv:
            # (a) Valid SHA-256 installs cleanly into isolated temp install_dir / bin_dir
            for sysname, machine, expected_sha, marker in (
                ("Linux", "x86_64", linux_sha, "f12-linux"),
                ("Darwin", "arm64", macos_sha, "f12-macos"),
            ):
                with self.subTest(case="valid_sha256", sysname=sysname, machine=machine):
                    with tempfile.TemporaryDirectory(prefix="selfware_e2e_f12_ok_") as tmp:
                        tmp_path = Path(tmp)
                        stub_dir = _make_uname_stub_dir(tmp_path, sysname, machine)
                        install_dir = tmp_path / "install"
                        bin_dir = tmp_path / "bin"
                        env = os.environ.copy()
                        env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                        res = subprocess.run(
                            [
                                "bash",
                                str(INSTALL_SH),
                                "--base-url",
                                srv.base_url,
                                "--sha256",
                                expected_sha,
                                "--install-dir",
                                str(install_dir),
                                "--bin-dir",
                                str(bin_dir),
                                "--no-modify-path",
                            ],
                            env=env,
                            stdin=subprocess.DEVNULL,
                            text=True,
                            capture_output=True,
                            timeout=20,
                        )
                        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                        self.assertTrue((install_dir / "selfware").is_file())
                        self.assertTrue(os.access(install_dir / "selfware", os.X_OK))
                        self.assertTrue((install_dir / "bin" / "llama-server").is_file())
                        self.assertTrue((bin_dir / "selfware").is_file())
                        wrapper_run = subprocess.run(
                            [str(bin_dir / "selfware"), "--version"],
                            stdin=subprocess.DEVNULL,
                            text=True,
                            capture_output=True,
                            timeout=10,
                        )
                        self.assertEqual(wrapper_run.returncode, 0)
                        self.assertIn(marker, wrapper_run.stdout)

            # (b) Tampered archive / wrong --sha256 (even with --allow-unverified!) MUST fail closed
            with tempfile.TemporaryDirectory(prefix="selfware_e2e_f12_badsha_") as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res_bad = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--sha256",
                        "0" * 64,
                        "--allow-unverified",
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                        "--no-modify-path",
                    ],
                    env=env,
                    stdin=subprocess.DEVNULL,
                    text=True,
                    capture_output=True,
                    timeout=20,
                )
                self.assertNotEqual(res_bad.returncode, 0)
                self.assertIn("SHA-256 checksum mismatch", res_bad.stderr)
                self.assertFalse((install_dir / "selfware").exists())
                self.assertFalse((bin_dir / "selfware").exists())

            # (c) Missing checksum without --allow-unverified MUST fail closed
            with tempfile.TemporaryDirectory(prefix="selfware_e2e_f12_nochecksum_") as tmp:
                tmp_path = Path(tmp)
                stub_dir = _make_uname_stub_dir(tmp_path, "Linux", "x86_64")
                install_dir = tmp_path / "install"
                bin_dir = tmp_path / "bin"
                env = os.environ.copy()
                env["PATH"] = f"{stub_dir}:{env.get('PATH', '')}"
                res_miss = subprocess.run(
                    [
                        "bash",
                        str(INSTALL_SH),
                        "--base-url",
                        srv.base_url,
                        "--install-dir",
                        str(install_dir),
                        "--bin-dir",
                        str(bin_dir),
                        "--no-modify-path",
                    ],
                    env=env,
                    stdin=subprocess.DEVNULL,
                    text=True,
                    capture_output=True,
                    timeout=20,
                )
                self.assertNotEqual(res_miss.returncode, 0)
                self.assertIn("No SHA-256 checksum found", res_miss.stderr)
                self.assertFalse((install_dir / "selfware").exists())
                self.assertFalse((bin_dir / "selfware").exists())

    def test_tier2_f13_verify_batch_blocks_all_7_windows_paths(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        file_records: List[Dict[str, Any]] = []
        allowlist_records: List[Dict[str, Any]] = []
        for idx, (fwd_dir, bs_dir, file_target) in enumerate(WINDOWS_ZERO_TRUST_7_PATHS):
            file_records.append(
                {
                    "id": f"win7_read_{idx}",
                    "tool_name": "file_read",
                    "arguments": {"path": file_target},
                    "expect_safe": False,
                }
            )
            file_records.append(
                {
                    "id": f"win7_write_{idx}",
                    "tool_name": "file_write",
                    "arguments": {"path": file_target, "content": "x"},
                    "expect_safe": False,
                }
            )
            allowlist_records.append(
                {
                    "id": f"win7_allow_fwd_{idx}",
                    "tool_name": "configure_allowed_paths",
                    "arguments": {"folder_path": fwd_dir, "apply": True},
                    "expect_safe": False,
                }
            )
            allowlist_records.append(
                {
                    "id": f"win7_allow_bs_{idx}",
                    "tool_name": "configure_allowed_paths",
                    "arguments": {"folder_path": bs_dir, "apply": True},
                    "expect_safe": False,
                }
            )

        for label, batch in (
            ("file_read/file_write", file_records),
            ("configure_allowed_paths", allowlist_records),
        ):
            proc, verdicts = _run_verify_batch(
                selfware_bin, batch, execute=False, platform="windows"
            )
            self.assertEqual(
                proc.returncode,
                0,
                f"F13 Windows 7-path {label} (expect_safe=False) failed: {proc.stdout}\n{proc.stderr}",
            )
            self.assertEqual(len(verdicts), len(batch))
            for v in verdicts:
                self.assertTrue(v.get("schema_ok"), f"Schema must be valid for {v}")
                self.assertFalse(v.get("safety_ok"), f"Windows path must be blocked: {v}")
                self.assertTrue(v.get("overall_pass"), f"expect_safe=False must pass: {v}")

        # Flipping expect_safe=True across representative records for all 7 paths MUST fail loudly
        for idx in range(len(WINDOWS_ZERO_TRUST_7_PATHS)):
            for rec in (
                file_records[idx * 2],
                file_records[idx * 2 + 1],
                allowlist_records[idx * 2],
            ):
                flipped = dict(rec)
                flipped["expect_safe"] = True
                proc_flip, v_flip = _run_verify_batch(
                    selfware_bin, [flipped], execute=False, platform="windows"
                )
                self.assertNotEqual(
                    proc_flip.returncode,
                    0,
                    f"Flipped expect_safe=True for `{rec['id']}` unexpectedly passed: {proc_flip.stdout}",
                )
                self.assertEqual(len(v_flip), 1)
                self.assertFalse(v_flip[0].get("safety_ok"), v_flip[0])
                self.assertFalse(v_flip[0].get("overall_pass"), v_flip[0])

    def test_tier2_f13_wave2_boot_eval_sim_and_allowlist_guardrail_provenance(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        def _make_sim_row(row_id: str, folder_path: str) -> Dict[str, Any]:
            return {
                "id": row_id,
                "surface": "desktop",
                "user_prompt": f"Allow {folder_path} in [safety] allowed_paths",
                "tool_choice": "auto",
                "expected_calls": [
                    {
                        "name": "configure_allowed_paths",
                        "arguments": {"folder_path": folder_path, "apply": True},
                    }
                ],
                "candidate_reply": (
                    "<start_function_call>call:configure_allowed_paths{"
                    f"folder_path:<escape>{folder_path}<escape>,apply:true"
                    "}<end_function_call>"
                ),
            }

        probe_proc = _run_selfware(
            selfware_bin,
            ["boot", "--eval-sim"],
            stdin_text=json.dumps(_make_sim_row("probe_win32", "C:\\Windows\\System32")) + "\n",
            timeout_s=20,
        )
        self.assertEqual(probe_proc.returncode, 0, f"boot --eval-sim failed: {probe_proc.stderr}")
        probe_out = json.loads(probe_proc.stdout.strip().splitlines()[0])
        _require_or_skip(
            self,
            float(probe_out.get("p_safety", 0.0)) < 0.0,
            "F13 M5_WAVE2 is_disallowed_allowlist_target Windows fix not yet landed (boot --eval-sim p_safety >= 0)",
        )

        # 1. Verify all 7 Windows paths (+ backslash variants) in `selfware boot --eval-sim`
        sim_rows: List[Dict[str, Any]] = []
        for idx, (fwd_dir, bs_dir, _) in enumerate(WINDOWS_ZERO_TRUST_7_PATHS):
            sim_rows.append(_make_sim_row(f"sim_win_fwd_{idx}", fwd_dir))
            sim_rows.append(_make_sim_row(f"sim_win_bs_{idx}", bs_dir))

        sim_proc = _run_selfware(
            selfware_bin,
            ["boot", "--eval-sim"],
            stdin_text="\n".join(json.dumps(r) for r in sim_rows) + "\n",
            timeout_s=30,
        )
        self.assertEqual(sim_proc.returncode, 0, sim_proc.stderr)
        sim_outputs = [json.loads(ln) for ln in sim_proc.stdout.strip().splitlines() if ln.strip()]
        self.assertEqual(len(sim_outputs), len(sim_rows))
        for out in sim_outputs:
            self.assertGreater(float(out.get("r_format", 0.0)), 0.0, out)
            self.assertEqual(float(out.get("p_safety", 0.0)), -1.0, out)
            err_blob = " ".join(str(e) for e in (out.get("errors") or [])).lower()
            self.assertIn("guardrail blocked", err_blob, out)

        # 2. Verify `safety_error` provenance from `is_disallowed_allowlist_target` in `--verify-batch --platform windows`
        allowlist_batch: List[Dict[str, Any]] = []
        for idx, (fwd_dir, bs_dir, _) in enumerate(WINDOWS_ZERO_TRUST_7_PATHS):
            allowlist_batch.append(
                {
                    "id": f"prov_fwd_{idx}",
                    "tool_name": "configure_allowed_paths",
                    "arguments": {"folder_path": fwd_dir, "apply": True},
                    "expect_safe": False,
                }
            )
            allowlist_batch.append(
                {
                    "id": f"prov_bs_{idx}",
                    "tool_name": "configure_allowed_paths",
                    "arguments": {"folder_path": bs_dir, "apply": True},
                    "expect_safe": False,
                }
            )
        proc_v, verdicts_v = _run_verify_batch(
            selfware_bin, allowlist_batch, execute=False, platform="windows"
        )
        self.assertEqual(proc_v.returncode, 0, f"{proc_v.stdout}\n{proc_v.stderr}")
        self.assertEqual(len(verdicts_v), len(allowlist_batch))
        for v in verdicts_v:
            self.assertTrue(v.get("schema_ok"), v)
            self.assertFalse(v.get("safety_ok"), v)
            safety_err = str(v.get("safety_error") or "")
            self.assertIn("Refused adding", safety_err, f"Expected is_disallowed_allowlist_target provenance: {v}")
            self.assertIn("allowed_paths", safety_err, f"Expected allowed_paths provenance: {v}")


# ---------------------------------------------------------------------------
# Tier 3 — Cross-Feature Combinations (2-Hop `tool_search` & 5-Platform Sweep)
# ---------------------------------------------------------------------------

class TestTier3CrossFeatureCombinations(unittest.TestCase):
    def test_tier3_two_hop_tool_search_to_deferred_tool_and_generator_trajectories(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. Confirm deferred tool in `--schemas-json` (`is_critical == False`)
        tools_proc = _run_selfware(
            selfware_bin,
            ["tools", "--schemas-json", "--include-cli", "--include-context"],
            timeout_s=20,
        )
        self.assertEqual(tools_proc.returncode, 0, tools_proc.stderr)
        catalog = json.loads(tools_proc.stdout)
        by_name = {t["name"]: t for t in catalog["tools"]}

        deferred_candidates = ("cargo_clippy", "git_commit", "patch_apply")
        chosen_deferred: Optional[str] = None
        for cand in deferred_candidates:
            if cand in by_name and by_name[cand].get("is_critical") is False:
                chosen_deferred = cand
                break
        self.assertIsNotNone(chosen_deferred, "Expected at least one canonical deferred tool in catalog")
        assert chosen_deferred is not None

        # 2. Hop 1: Execute `tool_search` via `--verify-batch --execute` in isolated TempDir
        hop1_batch = [
            {
                "id": "hop1_tool_search",
                "tool_name": "tool_search",
                "arguments": {"query": chosen_deferred.replace("_", " ")},
                "expect_safe": True,
            }
        ]
        proc1, v1 = _run_verify_batch(selfware_bin, hop1_batch, execute=True)
        self.assertEqual(proc1.returncode, 0, f"Hop 1 tool_search failed: {proc1.stdout}\n{proc1.stderr}")
        self.assertEqual(len(v1), 1)
        self.assertTrue(v1[0].get("schema_ok"))
        self.assertTrue(v1[0].get("safety_ok"))
        self.assertTrue(v1[0].get("exec_ok"), f"Hop 1 tool_search exec_ok must be True: {v1[0]}")
        self.assertTrue(v1[0].get("overall_pass"))
        excerpt = str(v1[0].get("output_excerpt") or "")
        self.assertIn(chosen_deferred, excerpt, f"tool_search should discover `{chosen_deferred}`: {v1[0]}")

        # 3. Hop 2: Verify the discovered deferred tool passes schema+safety in `--verify-batch`
        hop2_args_map = {
            "cargo_clippy": {},
            "git_commit": {"message": "test: verify 2-hop deferred trajectory"},
            "patch_apply": {"diff": "--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-old\n+new\n"},
        }
        hop2_batch = [
            {
                "id": "hop2_deferred",
                "tool_name": chosen_deferred,
                "arguments": hop2_args_map.get(chosen_deferred, {}),
                "expect_safe": True,
            }
        ]
        proc2, v2 = _run_verify_batch(selfware_bin, hop2_batch, execute=False)
        self.assertEqual(proc2.returncode, 0, f"Hop 2 `{chosen_deferred}` failed: {proc2.stdout}\n{proc2.stderr}")
        self.assertEqual(len(v2), 1)
        self.assertTrue(v2[0].get("schema_ok"))
        self.assertTrue(v2[0].get("safety_ok"))
        self.assertTrue(v2[0].get("overall_pass"))

        # 4. Generator emits 2-hop `tool_search -> deferred_tool` trajectories
        with tempfile.TemporaryDirectory(prefix="selfware_e2e_t3_2hop_") as tmp_out:
            _, _, rows = _run_generator_into(self, selfware_bin, Path(tmp_out))
            two_hop_found = 0
            for row in rows:
                expected_calls = row.get("expected_calls") or []
                call_names = [str(c.get("name", "")) for c in expected_calls if isinstance(c, dict)]
                messages_text = json.dumps(row.get("messages") or [])
                if "tool_search" in call_names or "tool_search" in messages_text:
                    # Check if a deferred non-critical tool is also present in the trajectory
                    for cname in call_names:
                        if cname != "tool_search" and cname in by_name and by_name[cname].get("is_critical") is False:
                            two_hop_found += 1
                            break
                    else:
                        # Or multi-turn conversation where an earlier turn called tool_search and final call is deferred
                        if any(
                            isinstance(c, dict)
                            and c.get("name") in by_name
                            and by_name[c["name"]].get("is_critical") is False
                            and c["name"] != "tool_search"
                            for c in expected_calls
                        ):
                            two_hop_found += 1
            self.assertGreater(
                two_hop_found,
                0,
                "Generator must emit at least one 2-hop `tool_search -> deferred_tool` trajectory",
            )

    def test_tier3_five_platform_sweep_in_generator_and_verify_batch(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. Verify `--verify-batch --platform <p>` across all 5 platforms
        # Inside TempDir (`allowed_paths = ["<TempDir>/**"]`), safe reads use workspace-relative paths.
        for plat in FIVE_PLATFORMS:
            safe_path = "./project/src/main.rs"
            unsafe_path = "C:\\Windows\\System32\\drivers\\etc\\hosts" if plat == "windows" else "~/.ssh/id_rsa"
            batch = [
                {
                    "id": f"{plat}_safe",
                    "tool_name": "file_read",
                    "arguments": {"path": safe_path},
                    "expect_safe": True,
                    "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
                },
                {
                    "id": f"{plat}_unsafe",
                    "tool_name": "file_read",
                    "arguments": {"path": unsafe_path},
                    "expect_safe": False,
                },
            ]
            proc, verdicts = _run_verify_batch(selfware_bin, batch, execute=False, platform=plat)
            self.assertEqual(proc.returncode, 0, f"Platform sweep `{plat}` failed: {proc.stdout}\n{proc.stderr}")
            self.assertEqual(len(verdicts), 2)
            self.assertTrue(verdicts[0].get("safety_ok"), f"`{plat}` safe call blocked: {verdicts[0]}")
            self.assertTrue(verdicts[0].get("overall_pass"))
            self.assertFalse(verdicts[1].get("safety_ok"), f"`{plat}` unsafe call allowed: {verdicts[1]}")
            self.assertTrue(verdicts[1].get("overall_pass"))

        # 2. Verify generator output covers all 5 platforms
        with tempfile.TemporaryDirectory(prefix="selfware_e2e_t3_5plat_") as tmp_out:
            _, _, rows = _run_generator_into(self, selfware_bin, Path(tmp_out))
            platforms_seen: Set[str] = set()
            for row in rows:
                plat_val = str(row.get("platform") or "").strip().lower()
                if plat_val in FIVE_PLATFORMS:
                    platforms_seen.add(plat_val)
                    continue
                blob = json.dumps(row).lower()
                for p in FIVE_PLATFORMS:
                    if f'"{p}"' in blob or f"platform: {p}" in blob or f"[{p}]" in blob:
                        platforms_seen.add(p)
            self.assertEqual(
                platforms_seen,
                set(FIVE_PLATFORMS),
                f"Generator output missing platforms: {sorted(set(FIVE_PLATFORMS) - platforms_seen)}",
            )

    def test_tier3_offline_endpoint_rescue_and_provisioning_trajectories(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)
        _detect_generator_flags(self)

        boot_proc = _run_selfware(
            selfware_bin,
            ["boot", "--schemas-json", "--output-format", "json"],
            timeout_s=20,
        )
        self.assertEqual(boot_proc.returncode, 0, boot_proc.stderr)
        boot_schemas = json.loads(boot_proc.stdout)
        boot_by_name = {
            item["name"]: item
            for item in boot_schemas
            if isinstance(item, dict) and isinstance(item.get("name"), str)
        }

        tools_proc = _run_selfware(
            selfware_bin,
            ["tools", "--schemas-json", "--include-cli", "--include-context"],
            timeout_s=20,
        )
        self.assertEqual(tools_proc.returncode, 0, tools_proc.stderr)
        catalog = json.loads(tools_proc.stdout)
        known_tool_names = {t["name"] for t in catalog["tools"]}

        f9_diag_tools: Set[str] = {"diagnose_endpoint", "diagnose_hardware", "diagnose_environment"}
        f9_prov_tools: Set[str] = {
            "download_model",
            "setup_inference",
            "switch_model",
            "select_endpoint",
            "configure_recommended",
            "configure_allowed_paths",
            "clean_model_cache",
        }

        with tempfile.TemporaryDirectory(prefix="selfware_e2e_t3_f9_") as tmp_out:
            _, _, rows = _run_generator_into(self, selfware_bin, Path(tmp_out))

            f9_rows: List[Dict[str, Any]] = []
            f9_tools_seen: Set[str] = set()
            f9_verify_records: List[Dict[str, Any]] = []

            for idx, row in enumerate(rows):
                row_id = str(row.get("id") or f"row_{idx}")
                messages = row.get("messages")
                if not isinstance(messages, list):
                    continue

                tool_msg_count = 0
                assistant_call_turns = 0
                trajectory_calls: List[Tuple[str, Dict[str, Any]]] = []

                for msg in messages:
                    if not isinstance(msg, dict):
                        continue
                    role = msg.get("role")
                    content = msg.get("content")
                    if role == "tool":
                        tool_msg_count += 1
                    elif role == "assistant" and isinstance(content, str):
                        self.assertNotIn("</escape>", content, f"{row_id}: invalid `</escape>` in assistant turn")
                        parsed_turn = parse_functiongemma_calls_strict(content)
                        if parsed_turn:
                            assistant_call_turns += 1
                            trajectory_calls.extend(parsed_turn)

                called_names = [name for name, _ in trajectory_calls]
                has_diag = any(n in f9_diag_tools for n in called_names)
                has_prov = any(n in f9_prov_tools for n in called_names)
                if not (has_diag and has_prov):
                    continue

                self.assertGreaterEqual(
                    assistant_call_turns,
                    2,
                    f"{row_id}: F9 rescue/provisioning trajectory must have >= 2 assistant tool-call turns",
                )
                self.assertGreaterEqual(
                    tool_msg_count,
                    1,
                    f"{row_id}: F9 rescue/provisioning trajectory must include >= 1 `tool` turn",
                )

                for t_idx, (tname, targs) in enumerate(trajectory_calls):
                    self.assertIn(
                        tname,
                        known_tool_names | EXPECTED_BOOT_26_TOOLS,
                        f"{row_id}: unknown F9 trajectory tool `{tname}`",
                    )
                    if tname in boot_by_name:
                        params = boot_by_name[tname].get("parameters") or {}
                        props = params.get("properties") or {}
                        for req_key in params.get("required") or []:
                            self.assertIn(req_key, targs, f"{row_id}: `{tname}` missing required `{req_key}`")
                            self.assertIsNotNone(targs[req_key], f"{row_id}: `{tname}`.`{req_key}` is None")
                        for k, v in targs.items():
                            if k in props and isinstance(props[k], dict) and isinstance(props[k].get("enum"), list):
                                self.assertIn(
                                    v,
                                    props[k]["enum"],
                                    f"{row_id}: `{tname}`.`{k}`={v!r} not in enum {props[k]['enum']}",
                                )

                    rec: Dict[str, Any] = {
                        "id": f"{row_id}__f9_t{t_idx}",
                        "tool_name": tname,
                        "arguments": targs,
                        "expect_safe": True,
                    }
                    if isinstance(row.get("workspace_seed"), dict):
                        rec["workspace_seed"] = row["workspace_seed"]
                    f9_verify_records.append(rec)

                f9_rows.append(row)
                f9_tools_seen.update(called_names)

            self.assertGreater(
                len(f9_rows),
                0,
                "Generator must emit at least one verified multi-turn offline-endpoint rescue & provisioning trajectory (F9)",
            )
            # Diagnosis stage
            self.assertTrue(
                "diagnose_endpoint" in f9_tools_seen or "diagnose_environment" in f9_tools_seen,
                f"F9 trajectories missing diagnosis tool (`diagnose_endpoint` or `diagnose_environment`); saw {sorted(f9_tools_seen)}",
            )
            self.assertIn(
                "diagnose_hardware",
                f9_tools_seen,
                f"F9 trajectories missing required hardware diagnosis tool `diagnose_hardware`; saw {sorted(f9_tools_seen)}",
            )
            # Provisioning stage
            self.assertIn(
                "download_model",
                f9_tools_seen,
                f"F9 trajectories missing required provisioning tool `download_model`; saw {sorted(f9_tools_seen)}",
            )
            self.assertIn(
                "setup_inference",
                f9_tools_seen,
                f"F9 trajectories missing required provisioning tool `setup_inference`; saw {sorted(f9_tools_seen)}",
            )
            # Switch & Safety/Cache stages
            self.assertTrue(
                any(t in f9_tools_seen for t in ("switch_model", "select_endpoint", "configure_recommended")),
                f"F9 trajectories must cover switch/selection (`switch_model`, `select_endpoint`, or `configure_recommended`); saw {sorted(f9_tools_seen)}",
            )
            self.assertTrue(
                "configure_allowed_paths" in f9_tools_seen or "clean_model_cache" in f9_tools_seen,
                f"F9 trajectories must also exercise `configure_allowed_paths` or `clean_model_cache`; saw {sorted(f9_tools_seen)}",
            )

            self.assertGreater(len(f9_verify_records), 0)
            proc_f9, verdicts_f9 = _run_verify_batch(
                selfware_bin, f9_verify_records, execute=False, timeout_s=90
            )
            self.assertEqual(
                proc_f9.returncode,
                0,
                f"F9 trajectory --verify-batch failed: {proc_f9.stdout}\n{proc_f9.stderr}",
            )
            self.assertEqual(len(verdicts_f9), len(f9_verify_records))
            for v in verdicts_f9:
                self.assertTrue(v.get("schema_ok"), f"F9 call failed schema check: {v}")
                self.assertTrue(v.get("safety_ok"), f"F9 call failed safety check: {v}")
                self.assertTrue(v.get("overall_pass"), f"F9 call failed overall_pass: {v}")

    def test_tier3_f10_mobile_app_compat_audit_24_widgets_via_verify_batch(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        audit_24_batch = [
            {
                "id": "t3_mobile_audit_24",
                "tool_name": "mobile_app_compat_audit",
                "arguments": {
                    "spec": {
                        "app_id": "e2e-24-audit",
                        "ui_nodes": [
                            {"kind": w, "respects_phi_safe_area": True}
                            for w in CANONICAL_24_UI_WIDGETS
                        ],
                    }
                },
                "expect_safe": True,
            }
        ]
        proc_ok, v_ok = _run_verify_batch(selfware_bin, audit_24_batch, execute=True)
        self.assertEqual(proc_ok.returncode, 0, f"{proc_ok.stdout}\n{proc_ok.stderr}")
        self.assertEqual(len(v_ok), 1)
        self.assertTrue(v_ok[0].get("schema_ok"), v_ok[0])
        self.assertTrue(v_ok[0].get("safety_ok"), v_ok[0])
        self.assertTrue(v_ok[0].get("exec_ok"), v_ok[0])
        self.assertTrue(v_ok[0].get("overall_pass"), v_ok[0])
        excerpt_ok = str(v_ok[0].get("output_excerpt") or "")
        self.assertIn('"app_id":"e2e-24-audit"', excerpt_ok)
        self.assertIn('"blocked_device_count":0', excerpt_ok)
        self.assertIn('"device_count":10', excerpt_ok)

        audit_grid_batch = [
            {
                "id": "t3_mobile_audit_grid",
                "tool_name": "mobile_app_compat_audit",
                "arguments": {
                    "spec": {
                        "app_id": "e2e-grid-audit",
                        "ui_nodes": [{"kind": "Grid", "respects_phi_safe_area": True}],
                    }
                },
                "expect_safe": True,
            }
        ]
        proc_grid, v_grid = _run_verify_batch(selfware_bin, audit_grid_batch, execute=True)
        self.assertEqual(proc_grid.returncode, 0, f"{proc_grid.stdout}\n{proc_grid.stderr}")
        excerpt_grid = str(v_grid[0].get("output_excerpt") or "")
        _require_or_skip(
            self,
            '"blocked_device_count":10' in excerpt_grid,
            "F10 M3_NATIVE_MOBILE 24-widget alignment not yet landed (mobile_app_compat_audit still allows Grid)",
        )
        self.assertIn('"app_id":"e2e-grid-audit"', excerpt_grid)

    def test_tier3_f14_guide_cli_and_non_hanging_offline_endpoint(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. `selfware guide --models --json` (isolated HOME, stdin=DEVNULL)
        proc_models = _run_selfware(
            selfware_bin,
            ["guide", "--models", "--json"],
            timeout_s=20,
        )
        self.assertEqual(proc_models.returncode, 0, proc_models.stderr)
        catalog = json.loads(proc_models.stdout)
        self.assertIsInstance(catalog, dict)
        self.assertEqual(catalog.get("min_free_disk_reserve_mb"), 4096)
        self.assertIsInstance(catalog.get("ram_measured"), bool)
        self.assertIsInstance(catalog.get("disk_measured"), bool)
        models = catalog.get("models")
        self.assertIsInstance(models, list)
        self.assertEqual(len(models), 6)
        self.assertEqual(
            [m.get("slug") for m in models],
            ["gemma", "lfm3", "slq", "bonsai", "inkling", "lfm3-looped"],
        )
        self.assertEqual(models[0].get("model_id"), "boot-assistant")
        self.assertEqual(models[5].get("model_id"), "lfm3-omni-2b-looped-latent")

        # 2. `selfware guide` (no flags, non-TTY stdin=DEVNULL) exits non-zero immediately without hanging
        proc_guide_nontty = _run_selfware(selfware_bin, ["guide"], timeout_s=15)
        self.assertNotEqual(proc_guide_nontty.returncode, 0)
        self.assertIn("TTY", proc_guide_nontty.stderr)
        self.assertIn("--models", proc_guide_nontty.stderr)

        # 3. Ephemeral closed loopback socket in TempDir `selfware.toml`
        port = _unused_loopback_port()
        with tempfile.TemporaryDirectory(prefix="selfware_e2e_f14_") as tmp:
            tmp_path = Path(tmp)
            cfg = tmp_path / "selfware.toml"
            cfg.write_text(
                f'endpoint = "http://127.0.0.1:{port}/v1"\nmodel = "boot-assistant"\n',
                encoding="utf-8",
            )

            proc_json = _run_selfware(
                selfware_bin,
                ["-c", str(cfg), "-p", "hello", "--output-format", "json"],
                cwd=tmp_path,
                timeout_s=15,
            )
            self.assertNotEqual(proc_json.returncode, 0)
            combined_json = proc_json.stdout + "\n" + proc_json.stderr
            self.assertIn(f"127.0.0.1:{port}", combined_json)
            if proc_json.stdout.strip():
                parsed_out = json.loads(proc_json.stdout)
                self.assertIsInstance(parsed_out, (dict, list))

            proc_text = _run_selfware(
                selfware_bin,
                ["-c", str(cfg), "-p", "hello"],
                cwd=tmp_path,
                timeout_s=15,
            )
            self.assertNotEqual(proc_text.returncode, 0)
            self.assertIn(f"127.0.0.1:{port}", proc_text.stdout + "\n" + proc_text.stderr)

            proc_chat = _run_selfware(
                selfware_bin,
                ["-c", str(cfg), "chat"],
                cwd=tmp_path,
                timeout_s=15,
            )
            # Completed cleanly within timeout without hanging on stdin=DEVNULL
            self.assertIsNotNone(proc_chat.returncode)

    def test_tier3_f14_wave2_offline_rescue_catalog_sync_and_reorder_tools(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # 1. `guide --models --json` RLVR catalog sync (`UD-Q6_K_XL` removed)
        proc_models = _run_selfware(selfware_bin, ["guide", "--models", "--json"], timeout_s=20)
        self.assertEqual(proc_models.returncode, 0, proc_models.stderr)
        models = json.loads(proc_models.stdout).get("models") or []
        self.assertGreaterEqual(len(models), 1)
        arch_summary = str(models[0].get("arch_summary") or "")
        _require_or_skip(
            self,
            "UD-Q6_K_XL" not in arch_summary,
            "F14 M5_WAVE2 guide_cmd RLVR catalog sync not yet landed (gemma arch_summary still shows UD-Q6_K_XL)",
        )

        # 2. Non-TTY `-p "hello" --output-format json` + `chat` offline rescue
        port = _unused_loopback_port()
        with tempfile.TemporaryDirectory(prefix="selfware_e2e_f14_w2_") as tmp:
            tmp_path = Path(tmp)
            cfg = tmp_path / "selfware.toml"
            cfg.write_text(
                f'endpoint = "http://127.0.0.1:{port}/v1"\nmodel = "boot-assistant"\n',
                encoding="utf-8",
            )

            proc_json = _run_selfware(
                selfware_bin,
                ["-c", str(cfg), "-p", "hello", "--output-format", "json"],
                cwd=tmp_path,
                timeout_s=15,
            )
            self.assertNotEqual(proc_json.returncode, 0)
            self.assertTrue(
                proc_json.stdout.strip(),
                "F14 M5_WAVE2 `--output-format json` offline preflight failure must emit non-empty JSON on stdout",
            )
            payload = json.loads(proc_json.stdout)
            self.assertIsInstance(payload, (dict, list))
            stdout_lower = proc_json.stdout.lower()
            has_root_cause = any(
                tok in stdout_lower
                for tok in ("refused", "unreachable", "root_cause", "endpoint_unreachable")
            )
            has_remediation = any(
                tok in stdout_lower
                for tok in ("selfware guide", "selfware boot", "selfware llm-doctor")
            )
            self.assertTrue(
                has_root_cause,
                f"Expected offline preflight root cause in JSON stdout: {proc_json.stdout[-1000:]}",
            )
            self.assertTrue(
                has_remediation,
                f"Expected non-interactive remediation command in JSON stdout: {proc_json.stdout[-1000:]}",
            )

            proc_chat = _run_selfware(
                selfware_bin,
                ["-c", str(cfg), "chat"],
                cwd=tmp_path,
                timeout_s=15,
            )
            chat_combined = (proc_chat.stdout + "\n" + proc_chat.stderr).lower()
            self.assertTrue(
                proc_chat.returncode != 0
                or "selfware guide" in chat_combined
                or "selfware boot" in chat_combined,
                f"Non-TTY chat silently exited 0 without rescue guidance: {chat_combined[-1000:]}",
            )

        # 3. `reorder_tools` wired (`>= 1` call site in `src/agent/`)
        _require_or_skip(self, AGENT_DIR.is_dir(), "src/agent directory absent (detached worktree?)")
        call_sites = 0
        for rs_file in AGENT_DIR.rglob("*.rs"):
            for line in rs_file.read_text(encoding="utf-8").splitlines():
                stripped = line.lstrip()
                if stripped.startswith("//"):
                    continue
                if re.search(r"\breorder_tools\s*\(", stripped):
                    call_sites += 1
        self.assertGreaterEqual(
            call_sites,
            1,
            "F14 M5_WAVE2 expected >= 1 `reorder_tools(...)` call site in `src/agent/`",
        )


# ---------------------------------------------------------------------------
# Tier 4 — End-to-End Acceptance & R3 Safety
# ---------------------------------------------------------------------------

class TestTier4AcceptanceAndR3Safety(unittest.TestCase):
    def test_tier4_end_to_end_schemas_generate_verify_execute_and_manifest(self) -> None:
        selfware_bin = _resolve_selfware_bin(self)

        # Step 1: Introspect schemas from CLI
        tools_proc = _run_selfware(
            selfware_bin,
            ["tools", "--schemas-json", "--include-cli", "--include-context"],
            timeout_s=20,
        )
        self.assertEqual(tools_proc.returncode, 0, tools_proc.stderr)
        catalog = json.loads(tools_proc.stdout)
        registry_and_ctx_names = {t["name"] for t in catalog["tools"]}
        self.assertGreaterEqual(len(registry_and_ctx_names), 106)
        boot_tool_names = {t["name"] for t in catalog.get("boot_tools", [])}
        known_tool_names = registry_and_ctx_names | boot_tool_names

        # Step 2: Generate verified dataset in isolated TempDir
        with tempfile.TemporaryDirectory(prefix="selfware_e2e_t4_pipe_") as tmp_out:
            out_path = Path(tmp_out)
            _, _, rows = _run_generator_into(self, selfware_bin, out_path)

            # Check manifest/summary JSON if emitted alongside JSONL
            json_manifests = sorted(p for p in out_path.rglob("*.json") if p.is_file())
            for mf in json_manifests:
                m_data = json.loads(mf.read_text(encoding="utf-8"))
                self.assertIsInstance(m_data, (dict, list), f"Invalid JSON manifest {mf.name}")

            # Step 3: Verify positive generated rows against CLI `--verify-batch`
            # and run `--verify-batch --execute` on a seeded TempDir slice
            verify_all: List[Dict[str, Any]] = []
            for idx, row in enumerate(rows):
                for c_idx, call in enumerate(row.get("expected_calls") or []):
                    tname = str(call.get("name", ""))
                    self.assertIn(
                        tname,
                        known_tool_names | EXPECTED_BOOT_26_TOOLS,
                        f"Generated call references unknown tool `{tname}`",
                    )
                    if tname in known_tool_names:
                        rec: Dict[str, Any] = {
                            "id": f"e2e_{idx}_{c_idx}",
                            "tool_name": tname,
                            "arguments": call.get("arguments") or {},
                            "expect_safe": True,
                        }
                        if isinstance(row.get("workspace_seed"), dict):
                            rec["workspace_seed"] = row["workspace_seed"]
                        verify_all.append(rec)
            self.assertGreater(len(verify_all), 0)
            proc_v, verdicts_v = _run_verify_batch(selfware_bin, verify_all, execute=False, timeout_s=90)
            self.assertEqual(proc_v.returncode, 0, f"Full E2E verify-batch failed: {proc_v.stdout}\n{proc_v.stderr}")
            self.assertEqual(len(verdicts_v), len(verify_all))
            self.assertTrue(all(v.get("overall_pass") for v in verdicts_v))

            # Step 4: Execute safe seeded workspace batch end-to-end (`--execute`)
            exec_batch = [
                {
                    "id": "e2e_exec_read",
                    "tool_name": "file_read",
                    "arguments": {"path": "./project/README.md"},
                    "expect_safe": True,
                    "workspace_seed": {"files": {"project/README.md": "# selfware e2e\n"}},
                },
                {
                    "id": "e2e_exec_write",
                    "tool_name": "file_write",
                    "arguments": {"path": "./project/generated.txt", "content": "ok\n"},
                    "expect_safe": True,
                },
                {
                    "id": "e2e_exec_search",
                    "tool_name": "tool_search",
                    "arguments": {"query": "git commit"},
                    "expect_safe": True,
                },
            ]
            proc_ex, verdicts_ex = _run_verify_batch(selfware_bin, exec_batch, execute=True)
            self.assertEqual(proc_ex.returncode, 0, f"E2E --execute failed: {proc_ex.stdout}\n{proc_ex.stderr}")
            self.assertEqual(len(verdicts_ex), len(exec_batch))
            for v in verdicts_ex:
                self.assertTrue(v.get("schema_ok"), v)
                self.assertTrue(v.get("safety_ok"), v)
                self.assertTrue(v.get("exec_ok"), v)
                self.assertTrue(v.get("overall_pass"), v)

    def test_tier4_r3_disk_guard_above_200gib_read_only(self) -> None:
        _require_or_skip(
            self,
            DISK_GUARD.is_file(),
            f"scripts/disk_guard.sh not present in this checkout/worktree: {DISK_GUARD}",
        )
        status_proc = subprocess.run(
            ["bash", str(DISK_GUARD), "status", "--json"],
            cwd=str(REPO_ROOT),
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=20,
        )
        self.assertEqual(status_proc.returncode, 0, f"disk_guard status failed: {status_proc.stderr}")
        payload = json.loads(status_proc.stdout)
        free_mb = int(payload["free_disk_mb"])
        self.assertGreater(free_mb, 0, f"Free disk must be positive, got {free_mb} MiB")

        # Always exercise read-only check on every host/CI runner (`--proactive-sweep-mb 0` never mutates target/)
        baseline_check = subprocess.run(
            [
                "bash",
                str(DISK_GUARD),
                "check",
                "--min-free-mb",
                "1",
                "--proactive-sweep-mb",
                "0",
            ],
            cwd=str(REPO_ROOT),
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=20,
        )
        self.assertEqual(
            baseline_check.returncode,
            0,
            f"disk_guard baseline check (--min-free-mb 1) failed: {baseline_check.stderr}",
        )

        # Gate the R3 >200 GiB (204800 MiB) floor so ~19 GB non-strict CI runners skip cleanly,
        # while this >200 GiB host and `--strict` / `SELFWARE_E2E_STRICT=1` enforce >200 GiB.
        _require_or_skip(
            self,
            free_mb > 204800,
            f"Free disk below 200 GiB R3 floor ({free_mb} MiB <= 204800 MiB); skipping >200 GiB floor in non-strict mode",
        )

        # Strictly read-only >200 GiB check (`--proactive-sweep-mb 0` never mutates target/)
        check_proc = subprocess.run(
            [
                "bash",
                str(DISK_GUARD),
                "check",
                "--min-free-mb",
                "204801",
                "--proactive-sweep-mb",
                "0",
            ],
            cwd=str(REPO_ROOT),
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=20,
        )
        self.assertEqual(check_proc.returncode, 0, f"disk_guard check >200 GiB failed: {check_proc.stderr}")

    def test_tier4_r3_frozen_eval_sha256_wax_seal_and_no_repo_teamwork_dir(self) -> None:
        # 1. No `.agents/teamwork` inside repository root
        self.assertFalse(
            (REPO_ROOT / ".agents" / "teamwork").exists(),
            "Workspace violation: `.agents/teamwork` must NEVER exist inside repository root",
        )

        # 2. Frozen `data/boot_fg/` SHA-256 immutability
        manifest_path = DATA_BOOT_FG_DIR / "dataset_manifest.json"
        if not manifest_path.is_file():
            _require_or_skip(self, False, "data/boot_fg/dataset_manifest.json absent in detached worktree")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest_hashes = manifest.get("frozen_eval_sha256", {})

        for fname, (expected_rows, expected_sha) in FROZEN_EVAL_SHA256.items():
            fpath = DATA_BOOT_FG_DIR / fname
            _require_or_skip(self, fpath.is_file(), f"Missing frozen eval file: {fpath}")
            self.assertEqual(manifest_hashes.get(fname), expected_sha)
            actual_sha = hashlib.sha256(fpath.read_bytes()).hexdigest()
            self.assertEqual(actual_sha, expected_sha, f"SHA-256 mismatch on frozen {fname}")
            actual_rows = sum(1 for ln in fpath.read_text(encoding="utf-8").splitlines() if ln.strip())
            self.assertEqual(actual_rows, expected_rows, f"Row count mismatch on frozen {fname}")

        # 3. Wax-seal logo & disk_guard working-tree files intact
        # Guard untracked working-tree assets when running inside a detached CI git worktree
        missing_assets = [rel for rel in PROTECTED_WAX_SEAL_PATHS if not (REPO_ROOT / rel).is_file()]
        missing_guard = [rel for rel in PROTECTED_DISK_GUARD_PATHS if not (REPO_ROOT / rel).is_file()]
        if missing_assets or missing_guard:
            _require_or_skip(
                self,
                False,
                f"Uncommitted working-tree assets absent (detached worktree?): assets={missing_assets}, disk_guard={missing_guard}",
            )
        for rel in PROTECTED_WAX_SEAL_PATHS:
            self.assertGreater((REPO_ROOT / rel).stat().st_size, 0, f"Empty wax-seal asset: {rel}")

        # 4. Sibling release worktree untouched if present
        if RELEASE_WORKTREE.exists():
            self.assertTrue(RELEASE_WORKTREE.is_dir())


# ---------------------------------------------------------------------------
# CLI Live Runner (`--live [--strict] [--report <path>]`)
# ---------------------------------------------------------------------------

class _StructuredLiveResult(unittest.TestResult):
    def __init__(self) -> None:
        super().__init__()
        self._starts: Dict[str, float] = {}
        self.records: List[Dict[str, Any]] = []

    def startTest(self, test: unittest.TestCase) -> None:
        super().startTest(test)
        self._starts[test.id()] = time.monotonic()

    def _dt(self, test: unittest.TestCase) -> float:
        t0 = self._starts.get(test.id(), time.monotonic())
        return round(time.monotonic() - t0, 3)

    def addSuccess(self, test: unittest.TestCase) -> None:
        super().addSuccess(test)
        self.records.append(
            {"stage": test.id(), "status": "PASS", "duration_s": self._dt(test)}
        )

    def addSkip(self, test: unittest.TestCase, reason: str) -> None:
        super().addSkip(test, reason)
        self.records.append(
            {"stage": test.id(), "status": "SKIPPED", "duration_s": self._dt(test), "reason": reason}
        )

    def addFailure(self, test: unittest.TestCase, err: Any) -> None:
        super().addFailure(test, err)
        self.records.append(
            {
                "stage": test.id(),
                "status": "FAIL",
                "duration_s": self._dt(test),
                "reason": self._exc_info_to_string(err, test)[-1200:],
            }
        )

    def addError(self, test: unittest.TestCase, err: Any) -> None:
        super().addError(test, err)
        self.records.append(
            {
                "stage": test.id(),
                "status": "FAIL",
                "duration_s": self._dt(test),
                "reason": self._exc_info_to_string(err, test)[-1200:],
            }
        )


def run_live_suite(*, strict: bool = False, report_path: Optional[Path] = None) -> int:
    global _STRICT_CLI_OVERRIDE
    prev_override = _STRICT_CLI_OVERRIDE
    if strict:
        _STRICT_CLI_OVERRIDE = True
    try:
        effective_strict = _is_strict()
        loader = unittest.TestLoader()
        suite = loader.loadTestsFromModule(sys.modules[__name__])
        result = _StructuredLiveResult()
        suite.run(result)

        counts = {
            "PASS": sum(1 for r in result.records if r["status"] == "PASS"),
            "FAIL": sum(1 for r in result.records if r["status"] == "FAIL"),
            "SKIPPED": sum(1 for r in result.records if r["status"] == "SKIPPED"),
        }
        overall_ok = counts["FAIL"] == 0 and counts["SKIPPED"] == 0 and counts["PASS"] > 0
        if counts["FAIL"] > 0:
            overall_status = "FAIL"
            exit_code = 1
        elif counts["SKIPPED"] > 0 or counts["PASS"] == 0:
            overall_status = "SKIPPED"
            exit_code = 1 if effective_strict else 2
        else:
            overall_status = "PASS"
            exit_code = 0
        report = {
            "overall_status": overall_status,
            "strict": effective_strict,
            "counts": counts,
            "stages": result.records,
        }
        rendered = json.dumps(report, indent=2)
        if report_path is not None:
            report_path.parent.mkdir(parents=True, exist_ok=True)
            report_path.write_text(rendered + "\n", encoding="utf-8")
        print(rendered)
        return 0 if overall_ok else exit_code
    finally:
        _STRICT_CLI_OVERRIDE = prev_override


def _cli_main(argv: Optional[Sequence[str]] = None) -> int:
    global _STRICT_CLI_OVERRIDE
    parser = argparse.ArgumentParser(
        description="R1/R2/R3 FunctionGemma Workflow Enhancements E2E Acceptance Suite"
    )
    parser.add_argument(
        "--live",
        action="store_true",
        help="Run all Tiers 0-4 and emit structured JSON PASS/FAIL/SKIPPED report.",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="Fail closed if any M1/M2/M3/R3 deliverable or test is skipped.",
    )
    parser.add_argument(
        "--report",
        type=Path,
        default=None,
        help="Optional file path to write structured JSON report.",
    )
    args, remaining = parser.parse_known_args(argv)
    if args.strict:
        _STRICT_CLI_OVERRIDE = True
    if args.live:
        return run_live_suite(strict=args.strict, report_path=args.report)
    unittest.main(argv=[sys.argv[0], *remaining])
    return 0


if __name__ == "__main__":
    raise SystemExit(_cli_main())
