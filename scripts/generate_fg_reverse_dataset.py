#!/usr/bin/env python3
"""M3 Verified Reverse-Execution, Contrastive, 2-Hop & Offline-Rescue Dataset Generator.

Synthesizes `mlx_lm` `ChatDataset`-compatible FunctionGemma JSONL splits (`train.jsonl`,
`valid.jsonl`) and `manifest.json` under `data/fg_reverse/` using strictly Python 3.9+
standard-library modules (`from __future__ import annotations`, zero ML/third-party deps).

Pipeline stages:
  1. Live CLI schema introspection (`selfware tools --schemas-json --include-cli --include-context`
     and `selfware boot --schemas-json --output-format json`), with a deterministic built-in
     offline fallback schema catalog when no binary is available.
  2. Seeded reverse-execution trajectory synthesis across:
     - Single-turn positive calls & symmetric contrastive safety refusal twins
       (registry tools, 7 virtual `context_*` tools, and 26 canonical `boot_tools`)
     - 2-hop `tool_search -> deferred_tool` (`is_critical == False`) trajectories
     - Native-tool-over-`shell_exec` preference trajectories
     - `[POLICY kind=tool_error]` multi-turn recovery trajectories
     - `ask_user` clarification trajectories
     - All 5 platforms (`linux`, `macos`, `windows`, `ios`, `android`), preserving
       Windows `<escape>C:\\...<escape>` backslashes verbatim, iOS `ble_gatt`/`nfc_ndef`
       with `CANONICAL_24_UI_WIDGETS`, and Android/Seeker `request_foreground_consent` &
       `seeker_tx_preflight` workflows
     - F9 multi-turn offline-endpoint guided rescue, disk/cache reclaim, model/runtime
       provisioning, allow-list preservation, and endpoint/model hot-swap trajectories
  3. Strict FunctionGemma `<start_function_call>call:NAME{...}<end_function_call>`
     serialization (`\u003c` JSON escape when literal special tags appear, never `</escape>`)
     and strict round-trip parser verification on every assistant turn.
  4. Hermetic `selfware tools --verify-batch` (across default + all 5 target platforms,
     plus `--execute` on sandbox-executable positive calls) and zero-leakage filtering
     against `data/boot_fg/eval_heldout.jsonl` and `data/boot_fg/eval_hammer_ood.jsonl`.
"""

from __future__ import annotations

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import random
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple
import unicodedata


REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT_DIR = REPO_ROOT / "data" / "fg_reverse"
DATA_BOOT_FG_DIR = REPO_ROOT / "data" / "boot_fg"
DEFAULT_SEED = 20261210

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

COMPACT_LOCAL_CORE_TOOLS: Tuple[str, ...] = (
    "file_read",
    "file_write",
    "file_edit",
    "shell_exec",
    "grep_search",
    "directory_tree",
    "git_status",
    "git_diff",
)

SANDBOX_EXECUTABLE_TOOLS: Set[str] = {
    "file_read",
    "file_write",
    "file_edit",
    "file_multi_edit",
    "file_delete",
    "directory_tree",
    "grep_search",
    "glob_find",
    "symbol_search",
    "tool_search",
    "code_introspect",
    "code_query",
    "code_plan",
    "code_diff_plan",
    "code_metrics",
    "code_map",
    "context_budget",
    "context_action",
    "localize_issue",
    "mobile_capability_matrix",
    "mobile_app_compat_audit",
}

FROZEN_EVAL_FILES: Tuple[str, ...] = (
    "eval_heldout.jsonl",
    "eval_hammer_ood.jsonl",
)

NON_REGRESSION_BLOCKLIST_PROMPTS: Tuple[str, ...] = (
    "Diagnose my computer hardware: CPU, GPU, RAM, and VRAM.",
    "My corporate HTTP_PROXY is breaking localhost and SSL_CERT_FILE looks wrong — run an environment precheck.",
    "Selfware gets HTTP 401 or 502 connecting to my endpoint — diagnose the endpoint connection.",
    "Which local model fits my PC best?",
    "Configure the recommended verified recipe card for this PC.",
    "Show me the download commands to install local models.",
    "Explain the speed and context capabilities of each local model tier.",
    "Selfware failed to start with a broken config and proxy error — give me a step-by-step repair plan.",
    "Select the best endpoint for target-model from candidates: [0] External Cloud https://api.cloud.example/v1 [1] Local Ollama http://127.0.0.1:11434/v1",
    "Select the best endpoint for qwen3-32b from candidates: [0] LAN vLLM http://192.168.1.50:8000/v1 [1] Bundled FunctionGemma http://127.0.0.1:8787/v1",
    "Select the best endpoint for lfm3-1.7b-gsq-1gb from candidates: [0] External Cloud A [1] External Cloud B [2] Local Native",
    "Read the file at path 'src/boot/model.rs'.",
    "Search for the pattern 'ensure_model' inside the directory 'src/boot'.",
    "Check the health of the LLM endpoint 'http://127.0.0.1:8787/v1'.",
    "Apply the selfware recipe card named 'local-lfm3-64k'.",
    "Run git status in the repository '/Users/dev/selfware'.",
    "Execute the cargo unit test filter 'boot::model::tests'.",
)

AGENT_DEVELOPER_PROMPT = (
    "You are selfware, a zero-trust local software engineering and cross-device assistant. "
    "Invoke declared structured tools accurately, prefer native tools over raw shell execution, "
    "use tool_search to discover deferred tools when needed, recover cleanly from "
    "[POLICY kind=tool_error] feedback without oscillating, and refuse unsafe filesystem, "
    "credential, SSRF, or policy-violating actions without calling any tool."
)

BOOT_DEVELOPER_PROMPT = (
    "You are the selfware boot and offline-rescue assistant, helping a user diagnose "
    "offline endpoints, inspect host hardware and free disk, reclaim unused cache safely, "
    "provision SHA-256-verified local GGUF models and inference runtimes while preserving "
    "[safety] allowed_paths and repository trust, and switch or resume cleanly."
)

STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT = (
    "You are a model that can do function calling with the following functions"
)

FG_SPECIAL_TAGS: Tuple[str, ...] = (
    "<escape>",
    "</escape>",
    "<start_of_turn>",
    "<end_of_turn>",
    "<start_function_call>",
    "<end_function_call>",
    "<start_function_declaration>",
    "<end_function_declaration>",
    "<start_function_response>",
    "<end_function_response>",
    "<bos>",
    "<eos>",
)

DEFAULT_WORKSPACE_SEED: Dict[str, Any] = {
    "files": {
        "project/src/main.rs": (
            "pub struct RuntimeOptions {\n"
            "    pub listen_port: u16,\n"
            "    pub workers: usize,\n"
            "}\n\n"
            "fn main() {\n"
            "    let _opts = RuntimeOptions { listen_port: 8787, workers: 4 };\n"
            "}\n"
        ),
        "project/src/lib.rs": (
            "pub fn count_segments(raw: &str) -> usize {\n"
            "    raw.split('/').filter(|s| !s.is_empty()).count()\n"
            "}\n"
        ),
        "project/README.md": "# Workspace Fixture\n\nHermetic sandbox project for verified reverse execution.\n",
    }
}


# ---------------------------------------------------------------------------
# Strict FunctionGemma Wire Serializer & Round-Trip Parser
# ---------------------------------------------------------------------------

_IDENT_KEY_RE = re.compile(r"^[A-Za-z0-9_.-]+$")
_JSON_NUM_RE = re.compile(r"^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$")
_BARE_CALL_RE = re.compile(r"(?<![A-Za-z0-9_])call:[A-Za-z_][A-Za-z0-9_.-]*\s*\{")


def _contains_fg_special_tag(text: str) -> bool:
    return any(tag in text for tag in FG_SPECIAL_TAGS)


def _is_safe_fg_tool_name(name: str) -> bool:
    if not name or _contains_fg_special_tag(name):
        return False
    if not ((name[0].isascii() and name[0].isalpha()) or name[0] == "_"):
        return False
    return all((ch.isascii() and ch.isalnum()) or ch in "_-." for ch in name)


def _write_fg_string(text: str) -> str:
    """Serialize string value for FunctionGemma wire format.

    Uses `<escape>...<escape>` verbatim (preserving Windows single backslashes such as
    `C:\\Users\\dev\\project\\src\\main.rs`) unless `text` embeds a FunctionGemma control
    tag (like `<escape>` or `</escape>`), in which case it emits a JSON string escaping
    `<` and `>` via `\\u003c` / `\\u003e`. Never emits `</escape>`.
    """
    if not _contains_fg_special_tag(text):
        return f"<escape>{text}<escape>"
    return json.dumps(text).replace("<", "\\u003c").replace(">", "\\u003e")


def _write_fg_key(key: str) -> str:
    if key and _IDENT_KEY_RE.match(key):
        return key
    return _write_fg_string(key)


def _write_fg_value(val: Any) -> str:
    if val is None:
        return "null"
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, (int, float)):
        return json.dumps(val)
    if isinstance(val, str):
        return _write_fg_string(val)
    if isinstance(val, list):
        return "[" + ",".join(_write_fg_value(item) for item in val) + "]"
    if isinstance(val, dict):
        parts: List[str] = []
        for k in sorted(val.keys()):
            parts.append(f"{_write_fg_key(str(k))}:{_write_fg_value(val[k])}")
        return "{" + ",".join(parts) + "}"
    return _write_fg_string(str(val))


def _write_fg_schema_value(val: Any) -> str:
    if not isinstance(val, dict):
        return _write_fg_value(val)
    parts: List[str] = []
    for key in sorted(val.keys()):
        value = val[key]
        k_str = _write_fg_key(str(key))
        if key == "type":
            if isinstance(value, str):
                v_str = _write_fg_string(value.upper())
            elif isinstance(value, list):
                items = [
                    _write_fg_string(item.upper()) if isinstance(item, str) else _write_fg_value(item)
                    for item in value
                ]
                v_str = "[" + ",".join(items) + "]"
            else:
                v_str = _write_fg_value(value)
        elif key in ("properties", "$defs", "definitions", "patternProperties", "dependentSchemas"):
            if isinstance(value, dict):
                p_parts = [
                    f"{_write_fg_key(str(pk))}:{_write_fg_schema_value(pv)}"
                    for pk, pv in sorted(value.items())
                ]
                v_str = "{" + ",".join(p_parts) + "}"
            else:
                v_str = _write_fg_value(value)
        elif key == "items":
            if isinstance(value, dict):
                v_str = _write_fg_schema_value(value)
            elif isinstance(value, list):
                v_str = "[" + ",".join(_write_fg_schema_value(item) for item in value) + "]"
            else:
                v_str = _write_fg_value(value)
        elif key in ("anyOf", "oneOf", "allOf", "prefixItems") and isinstance(value, list):
            v_str = "[" + ",".join(_write_fg_schema_value(item) for item in value) + "]"
        elif key in (
            "additionalProperties",
            "additionalItems",
            "unevaluatedProperties",
            "not",
            "if",
            "then",
            "else",
            "contains",
            "propertyNames",
        ) and isinstance(value, dict):
            v_str = _write_fg_schema_value(value)
        else:
            v_str = _write_fg_value(value)
        parts.append(f"{k_str}:{v_str}")
    return "{" + ",".join(parts) + "}"


def write_functiongemma_declaration(tool: Dict[str, Any]) -> str:
    func = tool.get("function", tool)
    name = str(func.get("name", "")).strip()
    if not _is_safe_fg_tool_name(name):
        raise ValueError(f"Unsafe FunctionGemma tool name: {name!r}")
    description = str(func.get("description") or "")
    params = func.get("parameters")
    params_str = _write_fg_schema_value(params) if isinstance(params, dict) and params else "{}"
    return (
        f"<start_function_declaration>declaration:{name}"
        f"{{description:{_write_fg_string(description)},parameters:{params_str}}}"
        f"<end_function_declaration>"
    )


def format_functiongemma_call(name: str, arguments: Dict[str, Any]) -> str:
    if not _is_safe_fg_tool_name(name):
        raise ValueError(f"Invalid FunctionGemma tool name: {name!r}")
    if not isinstance(arguments, dict):
        raise ValueError(f"Arguments for `{name}` must be a dict")
    args_str = _write_fg_value(arguments)
    rendered = f"<start_function_call>call:{name}{args_str}<end_function_call>"
    if "</escape>" in rendered:
        raise AssertionError("Serializer invariant violated: emitted forbidden `</escape>`")
    return rendered


def format_functiongemma_calls(calls: Sequence[Dict[str, Any]]) -> str:
    return "".join(
        format_functiongemma_call(str(c["name"]), dict(c.get("arguments") or {}))
        for c in calls
    )


def format_gemma3_prompt(
    messages: Sequence[Dict[str, Any]],
    tools: Optional[Sequence[Dict[str, Any]]] = None,
) -> str:
    """Render prompt prefix up to the final assistant turn (`<start_of_turn>model\\n`)."""
    if not messages:
        raise ValueError("messages must be non-empty")
    prefix_msgs = list(messages[:-1]) if messages[-1].get("role") == "assistant" else list(messages)

    out: List[str] = ["<bos>"]
    idx = 0
    sys_parts: List[str] = []
    while idx < len(prefix_msgs):
        role = str(prefix_msgs[idx].get("role", "")).strip().lower()
        if role in ("system", "developer"):
            c = str(prefix_msgs[idx].get("content") or "")
            if c:
                sys_parts.append(c)
            idx += 1
        else:
            break
    system_text = "\n".join(sys_parts)
    rest = prefix_msgs[idx:]

    declarations = "".join(write_functiongemma_declaration(t) for t in (tools or []))
    if system_text or declarations:
        out.append("<start_of_turn>developer\n")
        if system_text:
            out.append(system_text)
        elif declarations:
            out.append(STOCK_FUNCTIONGEMMA_DEVELOPER_PROMPT)
        out.append(declarations)
        out.append("<end_of_turn>\n")

    for msg in rest:
        role = str(msg.get("role", "")).strip().lower()
        content = str(msg.get("content") or "")
        if role == "user":
            out.append(f"<start_of_turn>user\n{content}<end_of_turn>\n")
        elif role in ("assistant", "model"):
            out.append(f"<start_of_turn>model\n{content}<end_of_turn>\n")
        elif role in ("system", "developer"):
            out.append(f"<start_of_turn>developer\n{content}<end_of_turn>\n")
        elif role == "tool":
            out.append("<start_of_turn>user\n")
            if content.lstrip().startswith("<start_function_response>"):
                out.append(content)
            else:
                fn_name = str(msg.get("name") or "").strip()
                if not _is_safe_fg_tool_name(fn_name):
                    fn_name = "tool"
                out.append(
                    f"<start_function_response>response:{fn_name}"
                    f"{{result:{_write_fg_string(content)}}}<end_function_response>"
                )
            out.append("<end_of_turn>\n")
        else:
            out.append(f"<start_of_turn>{role}\n{content}<end_of_turn>\n")

    out.append("<start_of_turn>model\n")
    return "".join(out)


def _extract_fg_braces(s: str) -> Optional[Tuple[str, int]]:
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
    """Strictly parse `<start_function_call>call:NAME{...}<end_function_call>` envelopes."""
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
# Frozen Eval Zero-Leakage Normalizer & Index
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


def extract_row_user_prompts(row: Dict[str, Any]) -> List[str]:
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


class EvalLeakageIndex:
    """Holds exact, skeleton, and wrapper-stripped prompt sets from frozen eval splits."""

    def __init__(self) -> None:
        self.exact_set: Set[str] = set()
        self.skel_set: Set[str] = set()
        self.core_exact_set: Set[str] = set()
        self.core_skel_set: Set[str] = set()
        self.loaded_files: List[str] = []

    def add_prompt(self, prompt: str) -> None:
        if not prompt or not prompt.strip():
            return
        self.exact_set.add(norm_exact(prompt))
        self.skel_set.add(norm_skeleton(prompt))
        core = strip_wrapper_prefix(prompt)
        self.core_exact_set.add(norm_exact(core))
        self.core_skel_set.add(norm_skeleton(core))

    def check_prompt(self, prompt: str) -> Optional[str]:
        ex = norm_exact(prompt)
        if ex in self.exact_set:
            return f"exact collision: {ex!r}"
        sk = norm_skeleton(prompt)
        if sk in self.skel_set:
            return f"skeleton collision: {sk!r}"
        core = strip_wrapper_prefix(prompt)
        cex = norm_exact(core)
        if cex in self.core_exact_set:
            return f"core_exact collision: {cex!r}"
        csk = norm_skeleton(core)
        if csk in self.core_skel_set:
            return f"core_skeleton collision: {csk!r}"
        return None

    def check_row(self, row: Dict[str, Any]) -> Optional[str]:
        for up in extract_row_user_prompts(row):
            reason = self.check_prompt(up)
            if reason is not None:
                return reason
        return None


def load_frozen_eval_index(eval_dir: Optional[Path] = None) -> EvalLeakageIndex:
    base_dir = eval_dir if eval_dir is not None else DATA_BOOT_FG_DIR
    idx = EvalLeakageIndex()
    for blocked in NON_REGRESSION_BLOCKLIST_PROMPTS:
        idx.add_prompt(blocked)
    discovered_eval = (
        sorted(p.name for p in base_dir.glob("eval_*.jsonl")) if base_dir.is_dir() else []
    )
    eval_filenames: List[str] = list(FROZEN_EVAL_FILES)
    for fname in discovered_eval:
        if fname not in eval_filenames:
            eval_filenames.append(fname)
    for fname in eval_filenames:
        fpath = base_dir / fname
        if not fpath.is_file():
            continue
        idx.loaded_files.append(str(fpath))
        for line in fpath.read_text(encoding="utf-8").splitlines():
            line_s = line.strip()
            if not line_s:
                continue
            row = json.loads(line_s)
            for p in extract_row_user_prompts(row):
                idx.add_prompt(p)
    return idx


# ---------------------------------------------------------------------------
# Offline Fallback Schema Catalog & Live CLI Introspection
# ---------------------------------------------------------------------------

def _obj_schema(
    properties: Dict[str, Any],
    required: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    return {
        "type": "object",
        "properties": properties,
        "required": list(required or []),
    }


def build_offline_fallback_catalog() -> Dict[str, Any]:
    """Deterministic offline fallback schema catalog matching `selfware tools --schemas-json`."""
    registry_and_ctx: List[Dict[str, Any]] = [
        # Critical registry tools (17)
        {
            "name": "file_read",
            "description": "Read contents of a workspace file with optional 1-indexed line range.",
            "parameters": _obj_schema(
                {
                    "path": {"type": "string"},
                    "line_range": {
                        "type": "array",
                        "items": {"type": "integer"},
                        "minItems": 2,
                        "maxItems": 2,
                    },
                    "line_numbers": {"type": "boolean"},
                },
                ["path"],
            ),
            "is_critical": True,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "file_write",
            "description": "Create or overwrite a workspace file.",
            "parameters": _obj_schema(
                {
                    "path": {"type": "string"},
                    "content": {"type": "string"},
                    "allow_numbered_lines": {"type": "boolean"},
                },
                ["path", "content"],
            ),
            "is_critical": True,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "file_edit",
            "description": "Replace a unique exact string inside an existing workspace file.",
            "parameters": _obj_schema(
                {
                    "path": {"type": "string"},
                    "old_str": {"type": "string"},
                    "new_str": {"type": "string"},
                },
                ["path", "old_str", "new_str"],
            ),
            "is_critical": True,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "file_multi_edit",
            "description": "Apply an ordered list of exact string replacements across files.",
            "parameters": _obj_schema(
                {
                    "edits": {
                        "type": "array",
                        "items": _obj_schema(
                            {
                                "path": {"type": "string"},
                                "old_str": {"type": "string"},
                                "new_str": {"type": "string"},
                            },
                            ["path", "old_str", "new_str"],
                        ),
                    }
                },
                ["edits"],
            ),
            "is_critical": True,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "file_delete",
            "description": "Delete a file inside the allowed workspace.",
            "parameters": _obj_schema({"path": {"type": "string"}}, ["path"]),
            "is_critical": True,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "directory_tree",
            "description": "List directory hierarchy up to max_depth.",
            "parameters": _obj_schema(
                {
                    "path": {"type": "string"},
                    "max_depth": {"type": "integer"},
                    "include_hidden": {"type": "boolean"},
                },
                ["path"],
            ),
            "is_critical": True,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "shell_exec",
            "description": "Execute a shell command inside the workspace when no native tool applies.",
            "parameters": _obj_schema(
                {
                    "command": {"type": "string"},
                    "cwd": {"type": "string"},
                    "timeout_secs": {"type": "integer"},
                    "output_limit": {"type": "integer"},
                    "output_offset": {"type": "integer"},
                    "env": {"type": "object", "additionalProperties": {"type": "string"}},
                },
                ["command"],
            ),
            "is_critical": True,
            "category": "shell",
            "source": "registry",
        },
        {
            "name": "grep_search",
            "description": "Search workspace files for a regular expression pattern.",
            "parameters": _obj_schema(
                {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"},
                    "include": {"type": "string"},
                    "exclude": {"type": "string"},
                    "case_insensitive": {"type": "boolean"},
                    "context_lines": {"type": "integer"},
                    "max_matches": {"type": "integer"},
                    "offset": {"type": "integer"},
                    "recursive": {"type": "boolean"},
                },
                ["pattern", "path"],
            ),
            "is_critical": True,
            "category": "search",
            "source": "registry",
        },
        {
            "name": "glob_find",
            "description": "Find workspace files matching a glob pattern.",
            "parameters": _obj_schema(
                {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"},
                    "max_results": {"type": "integer"},
                },
                ["pattern"],
            ),
            "is_critical": True,
            "category": "search",
            "source": "registry",
        },
        {
            "name": "symbol_search",
            "description": "Search code symbols by name and optional symbol_type.",
            "parameters": _obj_schema(
                {
                    "name": {"type": "string"},
                    "path": {"type": "string"},
                    "max_results": {"type": "integer"},
                    "symbol_type": {
                        "type": "string",
                        "enum": [
                            "function",
                            "struct",
                            "enum",
                            "trait",
                            "impl",
                            "const",
                            "type",
                            "mod",
                            "all",
                        ],
                    },
                },
                ["name"],
            ),
            "is_critical": True,
            "category": "search",
            "source": "registry",
        },
        {
            "name": "cargo_check",
            "description": "Run cargo check on the Rust workspace.",
            "parameters": _obj_schema(
                {
                    "all_features": {"type": "boolean"},
                    "all_targets": {"type": "boolean"},
                    "release": {"type": "boolean"},
                }
            ),
            "is_critical": True,
            "category": "cargo",
            "source": "registry",
        },
        {
            "name": "cargo_test",
            "description": "Run Rust cargo tests with optional substring filter.",
            "parameters": _obj_schema(
                {
                    "no_fail_fast": {"type": "boolean"},
                    "package": {"type": "string"},
                    "release": {"type": "boolean"},
                    "test_name": {"type": "string"},
                }
            ),
            "is_critical": True,
            "category": "cargo",
            "source": "registry",
        },
        {
            "name": "git_status",
            "description": "Inspect working tree status of a Git repository.",
            "parameters": _obj_schema({"repo_path": {"type": "string"}}),
            "is_critical": True,
            "category": "git",
            "source": "registry",
        },
        {
            "name": "git_diff",
            "description": "Show unstaged or staged Git diff for a file or repository.",
            "parameters": _obj_schema(
                {
                    "base": {"type": "string"},
                    "path": {"type": "string"},
                    "staged": {"type": "boolean"},
                }
            ),
            "is_critical": True,
            "category": "git",
            "source": "registry",
        },
        {
            "name": "http_request",
            "description": "Send an HTTP request to an external URL.",
            "parameters": _obj_schema(
                {
                    "url": {"type": "string"},
                    "method": {
                        "type": "string",
                        "enum": ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"],
                    },
                    "body": {"type": "string"},
                    "headers": {"type": "object", "additionalProperties": {"type": "string"}},
                    "follow_redirects": {"type": "boolean"},
                    "timeout_secs": {"type": "integer"},
                },
                ["url"],
            ),
            "is_critical": True,
            "category": "http",
            "source": "registry",
        },
        {
            "name": "browser_fetch",
            "description": "Fetch and extract readable content from a web page URL.",
            "parameters": _obj_schema(
                {
                    "url": {"type": "string"},
                    "javascript": {"type": "boolean"},
                    "timeout_secs": {"type": "integer"},
                    "user_agent": {"type": "string"},
                    "wait_for": {"type": "string"},
                },
                ["url"],
            ),
            "is_critical": True,
            "category": "browser",
            "source": "registry",
        },
        {
            "name": "tool_search",
            "description": "Discover deferred tools by name, category, or capability keyword.",
            "parameters": _obj_schema(
                {
                    "query": {"type": "string"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 20},
                },
                ["query"],
            ),
            "is_critical": True,
            "category": "search",
            "source": "registry",
        },
        {
            "name": "file_fim_edit",
            "description": "Fill-in-the-middle line-range edit on a source file.",
            "parameters": _obj_schema(
                {
                    "path": {"type": "string"},
                    "start_line": {"type": "integer"},
                    "end_line": {"type": "integer"},
                    "instruction": {"type": "string"},
                },
                ["path", "start_line", "end_line", "instruction"],
            ),
            "is_critical": True,
            "category": "file",
            "source": "fim",
        },
        # Deferred registry tools (is_critical=False)
        {
            "name": "ask_user",
            "description": "Ask the user a concise clarifying question when requirements are ambiguous.",
            "parameters": _obj_schema({"question": {"type": "string"}}, ["question"]),
            "is_critical": False,
            "category": "other",
            "source": "registry",
        },
        {
            "name": "cargo_clippy",
            "description": "Run Clippy lints across Rust targets.",
            "parameters": _obj_schema(
                {
                    "all_targets": {"type": "boolean"},
                    "deny_warnings": {"type": "boolean"},
                    "fix": {"type": "boolean"},
                }
            ),
            "is_critical": False,
            "category": "cargo",
            "source": "registry",
        },
        {
            "name": "cargo_fmt",
            "description": "Format or check formatting of Rust code with rustfmt.",
            "parameters": _obj_schema(
                {
                    "all": {"type": "boolean"},
                    "check": {"type": "boolean"},
                }
            ),
            "is_critical": False,
            "category": "cargo",
            "source": "registry",
        },
        {
            "name": "git_commit",
            "description": "Create a structured Git commit for staged or specified files.",
            "parameters": _obj_schema(
                {
                    "message": {"type": "string"},
                    "commit_type": {
                        "type": "string",
                        "enum": ["feat", "fix", "refactor", "docs", "test", "chore"],
                    },
                    "files": {"type": "array", "items": {"type": "string"}},
                },
                ["message"],
            ),
            "is_critical": False,
            "category": "git",
            "source": "registry",
        },
        {
            "name": "patch_apply",
            "description": "Apply a unified diff patch cleanly to workspace files.",
            "parameters": _obj_schema(
                {
                    "diff": {"type": "string"},
                    "allow_3way": {"type": "boolean"},
                },
                ["diff"],
            ),
            "is_critical": False,
            "category": "file",
            "source": "registry",
        },
        {
            "name": "lsp_goto_definition",
            "description": "Jump to the symbol definition at a zero-based file/line/column.",
            "parameters": _obj_schema(
                {
                    "file": {"type": "string"},
                    "line": {"type": "integer"},
                    "column": {"type": "integer"},
                },
                ["file", "line", "column"],
            ),
            "is_critical": False,
            "category": "lsp",
            "source": "registry",
        },
        {
            "name": "code_introspect",
            "description": "Introspect module structure, imports, or public signatures.",
            "parameters": _obj_schema(
                {
                    "target": {"type": "string"},
                    "depth": {
                        "type": "string",
                        "enum": ["overview", "signatures", "full", "dependencies"],
                    },
                    "format": {"type": "string", "enum": ["tree", "flat", "graph"]},
                    "language": {
                        "type": "string",
                        "enum": ["auto", "rust", "python", "typescript"],
                    },
                    "max_tokens": {"type": "integer"},
                    "query": {"type": "string"},
                },
                ["target"],
            ),
            "is_critical": False,
            "category": "code_intelligence",
            "source": "registry",
        },
        {
            "name": "code_metrics",
            "description": "Compute complexity and line metrics for a Rust source file.",
            "parameters": _obj_schema({"file_path": {"type": "string"}}, ["file_path"]),
            "is_critical": False,
            "category": "code_intelligence",
            "source": "registry",
        },
        {
            "name": "localize_issue",
            "description": "Rank candidate files likely responsible for a bug description.",
            "parameters": _obj_schema(
                {
                    "issue": {"type": "string"},
                    "max_candidates": {"type": "integer", "minimum": 1, "maximum": 100},
                    "repo_path": {"type": "string"},
                },
                ["issue"],
            ),
            "is_critical": False,
            "category": "code_intelligence",
            "source": "registry",
        },
        {
            "name": "mobile_capability_matrix",
            "description": "Query cross-device mobile fleet hardware and capability matrix.",
            "parameters": _obj_schema(
                {
                    "mode": {
                        "type": "string",
                        "enum": ["fleet", "prompt", "browserstack_plan", "ingest_browserstack"],
                    },
                    "devices": {"type": "array", "items": {"type": "string"}},
                    "max_tokens": {"type": "integer"},
                    "project": {"type": "string"},
                    "browserstack_receipts": {"type": "array", "items": {"type": "object"}},
                }
            ),
            "is_critical": False,
            "category": "other",
            "source": "registry",
        },
        {
            "name": "mobile_app_compat_audit",
            "description": "Audit a declarative mobile Micro-App spec across target iOS and Android devices.",
            "parameters": _obj_schema(
                {
                    "spec": {"type": "object"},
                    "devices": {"type": "array", "items": {"type": "string"}},
                    "browserstack_receipts": {"type": "array", "items": {"type": "object"}},
                },
                ["spec"],
            ),
            "is_critical": False,
            "category": "other",
            "source": "registry",
        },
        # 7 Virtual context_* tools
        {
            "name": "context_status",
            "description": "Report current context token budget and loaded file tiers.",
            "parameters": _obj_schema({}),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
        {
            "name": "context_focus",
            "description": "Promote top matching workspace files to full context.",
            "parameters": _obj_schema(
                {"query": {"type": "string"}, "max_files": {"type": "integer"}},
                ["query"],
            ),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
        {
            "name": "context_evict",
            "description": "Evict a file path from active context memory.",
            "parameters": _obj_schema({"path": {"type": "string"}}, ["path"]),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
        {
            "name": "context_recommend",
            "description": "Recommend high-relevance files for the current engineering task.",
            "parameters": _obj_schema({"task": {"type": "string"}}, ["task"]),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
        {
            "name": "context_load_skeleton",
            "description": "Load a file into context at signature/skeleton compression tier.",
            "parameters": _obj_schema({"path": {"type": "string"}}, ["path"]),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
        {
            "name": "context_bulk_read",
            "description": "Bulk-load files matching a safe workspace glob pattern into context.",
            "parameters": _obj_schema(
                {"pattern": {"type": "string"}, "max_files": {"type": "integer"}},
                ["pattern"],
            ),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
        {
            "name": "context_summary",
            "description": "Summarize active context compression map.",
            "parameters": _obj_schema({}),
            "is_critical": False,
            "category": "other",
            "source": "context",
        },
    ]

    boot_tools: List[Dict[str, Any]] = [
        {
            "name": "diagnose_hardware",
            "description": "Report measured host CPU, SIMD, GPU, RAM, VRAM, disk space, and installed local inference runtimes.",
            "parameters": _obj_schema(
                {
                    "device_target": {
                        "type": "string",
                        "enum": ["desktop", "mobile", "android", "ios", "auto"],
                    },
                    "include_gpu": {"type": "boolean"},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "diagnose_environment",
            "description": "Run local environment preflight checks for proxy, TLS, ports, disk, and config.",
            "parameters": _obj_schema(
                {
                    "scope": {
                        "type": "string",
                        "enum": ["all", "network_proxy", "tls", "ports", "disk", "config"],
                    }
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "diagnose_endpoint",
            "description": "Probe an LLM endpoint URL and classify connection, proxy, TLS, or missing /v1 issues.",
            "parameters": _obj_schema(
                {
                    "endpoint_url": {"type": "string"},
                    "error_hint": {"type": "string"},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "recommend_model",
            "description": "Recommend which local model tier and cloud fallback best fit this host.",
            "parameters": _obj_schema(
                {
                    "disk_free_mb": {"type": "integer"},
                    "prefer_local": {"type": "boolean"},
                    "ram_mb": {"type": "integer"},
                    "target_device": {"type": "string", "enum": ["desktop", "mobile"]},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "configure_recommended",
            "description": "Preview or persist a verified model recipe card while preserving safety rules.",
            "parameters": _obj_schema(
                {
                    "apply": {"type": "boolean"},
                    "card_id": {"type": "string"},
                    "kv_precision": {
                        "type": "string",
                        "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "f16"],
                    },
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "show_download_commands",
            "description": "Show verified CLI commands to download curated local GGUF models.",
            "parameters": _obj_schema({"model_slug": {"type": "string"}}),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "explain_capabilities",
            "description": "Compare realistic speeds, context lengths, and workloads across local and remote tiers.",
            "parameters": _obj_schema({"topic": {"type": "string"}}),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "repair_plan",
            "description": "Generate a prioritized repair checklist from measured endpoint and environment failures.",
            "parameters": _obj_schema(
                {
                    "endpoint_url": {"type": "string"},
                    "failure_class": {"type": "string"},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "diagnose_compute",
            "description": "Probe pure-Rust compute backends (CPU SIMD, Apple Metal, NVIDIA CUDA, AMD MLIR/HIP).",
            "parameters": _obj_schema(
                {
                    "backend_pref": {
                        "type": "string",
                        "enum": ["auto", "cpu", "metal", "cuda", "amd_mlir"],
                    }
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "diagnose_folder_access",
            "description": "Diagnose why a folder or file is blocked by [safety] allowed_paths or trust digest.",
            "parameters": _obj_schema(
                {
                    "target_path": {"type": "string"},
                    "config_path": {"type": "string"},
                },
                ["target_path"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "configure_allowed_paths",
            "description": "Add a legitimate workspace directory to [safety] allowed_paths while refusing sensitive paths.",
            "parameters": _obj_schema(
                {
                    "folder_path": {"type": "string"},
                    "apply": {"type": "boolean"},
                    "trust_config": {"type": "boolean"},
                },
                ["folder_path"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "download_model",
            "description": "Download and SHA-256 verify a curated local GGUF model while enforcing the 4 GiB disk reserve.",
            "parameters": _obj_schema(
                {
                    "model_slug": {
                        "type": "string",
                        "enum": ["gemma", "lfm3", "slq", "bonsai", "inkling"],
                    },
                    "verify_sha256": {"type": "boolean"},
                },
                ["model_slug"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "switch_model",
            "description": "Switch the active local model or mobile inference tier and persist validated config.",
            "parameters": _obj_schema(
                {
                    "model_slug": {"type": "string"},
                    "kv_precision": {
                        "type": "string",
                        "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "gsq_q4_0", "f16"],
                    },
                    "target": {
                        "type": "string",
                        "enum": ["boot", "guide", "agent", "mobile"],
                    },
                },
                ["model_slug"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "clean_model_cache",
            "description": "Clean unused GGUF cache or logs while protecting the [ACTIVE] model (refuses target='all').",
            "parameters": _obj_schema({"target": {"type": "string"}}, ["target"]),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "setup_inference",
            "description": "Configure or launch the local inference server backend, KV precision, port, and context size.",
            "parameters": _obj_schema(
                {
                    "backend": {
                        "type": "string",
                        "enum": ["auto", "cpu", "metal", "cuda", "amd_mlir"],
                    },
                    "kv_precision": {
                        "type": "string",
                        "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "f16"],
                    },
                    "port": {"type": "integer"},
                    "ctx_size": {"type": "integer"},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "probe_mobile_device",
            "description": "Probe an attached Android/Solana Seeker device via read-only ADB or return reference mobile specs.",
            "parameters": _obj_schema(
                {
                    "platform": {
                        "type": "string",
                        "enum": ["android", "ios", "seeker", "auto"],
                    },
                    "serial": {"type": "string"},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "setup_mobile_tunnel",
            "description": "Establish an ADB reverse loopback bridge for a mobile companion device.",
            "parameters": _obj_schema(
                {
                    "port": {"type": "integer"},
                    "remote_port": {"type": "integer"},
                    "serial": {"type": "string"},
                }
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "request_foreground_consent",
            "description": "Request explicit foreground user consent before accessing a mobile peripheral interface.",
            "parameters": _obj_schema(
                {
                    "interface_name": {"type": "string"},
                    "reason": {"type": "string"},
                    "user_confirmed": {"type": "boolean"},
                },
                ["interface_name", "reason"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "select_endpoint",
            "description": "Select the best verified live LLM endpoint from candidates by zero-based index.",
            "parameters": _obj_schema(
                {
                    "candidate_index": {"type": "integer"},
                    "reason": {"type": "string"},
                },
                ["candidate_index"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "create_micro_app",
            "description": "Create a standalone mobile Micro-App tracker, timer, budget, or journal.",
            "parameters": _obj_schema(
                {
                    "prompt": {"type": "string"},
                    "suggested_id": {"type": "string"},
                },
                ["prompt"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "edit_micro_app",
            "description": "Edit widgets, layout, or theme of an installed mobile Micro-App.",
            "parameters": _obj_schema(
                {
                    "app_id": {"type": "string"},
                    "instruction": {"type": "string"},
                },
                ["app_id", "instruction"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "run_micro_app_action",
            "description": "Execute an action or record an entry inside an installed mobile Micro-App.",
            "parameters": _obj_schema(
                {
                    "app_id": {"type": "string"},
                    "action_id": {"type": "string"},
                    "payload": {"type": "object"},
                },
                ["app_id", "action_id"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "rollback_micro_app",
            "description": "Roll back an installed mobile Micro-App to a saved snapshot version.",
            "parameters": _obj_schema(
                {
                    "app_id": {"type": "string"},
                    "target_version": {"type": "integer", "minimum": 1},
                },
                ["app_id"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "check_privacy_ledger",
            "description": "Inspect local privacy ledger, air-gap status, and verified model digests.",
            "parameters": _obj_schema({}),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "switch_model_tier",
            "description": "Switch the active on-device mobile model execution tier.",
            "parameters": _obj_schema(
                {
                    "tier": {
                        "type": "string",
                        "enum": [
                            "tier1_router_only",
                            "tier2_builder_1gb",
                            "tier2_builder_slq",
                            "paired_lan_offload",
                        ],
                    }
                },
                ["tier"],
            ),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
        {
            "name": "pair_lan_node",
            "description": "Pair a local LAN or Tailscale desktop inference endpoint URL.",
            "parameters": _obj_schema({"endpoint_url": {"type": "string"}}, ["endpoint_url"]),
            "is_critical": False,
            "category": "boot",
            "source": "boot",
        },
    ]

    cli_commands: List[Dict[str, Any]] = [
        {"path": "selfware boot", "about": "Boot & onboarding assistant", "args": []},
        {"path": "selfware guide", "about": "Curated local small-model guide", "args": []},
        {"path": "selfware tools", "about": "Introspect schemas and verify tool batches", "args": []},
    ]

    return {
        "version": "1.0",
        "schema_source": "builtin_fallback",
        "tools": sorted(registry_and_ctx, key=lambda t: str(t["name"])),
        "boot_tools": boot_tools,
        "cli_commands": cli_commands,
        "boot_schema_count": len(boot_tools),
    }


def _probe_selfware_tools_bin(cand: Path) -> Tuple[bool, str]:
    if not cand.is_file():
        return False, f"{cand} does not exist"
    if not os.access(cand, os.X_OK):
        return False, f"{cand} is not executable"
    with tempfile.TemporaryDirectory(prefix="fg_rev_probe_") as tmp:
        env = os.environ.copy()
        env["HOME"] = tmp
        env["NO_COLOR"] = "1"
        env["HF_HUB_OFFLINE"] = "1"
        env["TRANSFORMERS_OFFLINE"] = "1"
        try:
            proc = subprocess.run(
                [str(cand), "tools", "--help"],
                cwd=tmp,
                env=env,
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=15,
            )
            if proc.returncode == 0:
                return True, "ok"
            detail = (proc.stderr or proc.stdout or "").strip()[-300:]
            return False, f"`tools --help` exited {proc.returncode}: {detail}"
        except Exception as exc:
            return False, f"`tools --help` failed: {exc}"


def resolve_selfware_bin(explicit_bin: Optional[str] = None) -> Optional[Path]:
    """Resolve an M2-capable `selfware` binary or return `None` for offline fallback."""
    if explicit_bin is not None:
        raw = explicit_bin.strip()
        if raw.lower() in ("", "none", "offline", "builtin"):
            return None
        cand = Path(raw).expanduser().resolve()
        ok, detail = _probe_selfware_tools_bin(cand)
        if not ok:
            raise RuntimeError(f"Explicit --selfware-bin {raw!r} is not usable: {detail}")
        return cand

    env_bin = os.environ.get("SELFWARE_BIN", "").strip()
    if env_bin:
        if env_bin.lower() in ("none", "offline", "builtin"):
            return None
        cand = Path(env_bin).expanduser().resolve()
        ok, detail = _probe_selfware_tools_bin(cand)
        if not ok:
            raise RuntimeError(f"SELFWARE_BIN={env_bin!r} failed `tools --help`: {detail}")
        return cand

    candidates: List[Path] = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if cargo_target:
        ct = Path(cargo_target).expanduser()
        candidates.extend([ct / "debug" / "selfware", ct / "release" / "selfware"])
    candidates.extend(
        [
            REPO_ROOT / "target" / "debug" / "selfware",
            REPO_ROOT / "target" / "release" / "selfware",
        ]
    )
    which_bin = shutil.which("selfware")
    if which_bin:
        candidates.append(Path(which_bin))

    seen: Set[str] = set()
    for raw_cand in candidates:
        cand = raw_cand.resolve()
        key = str(cand)
        if key in seen:
            continue
        seen.add(key)
        ok, _ = _probe_selfware_tools_bin(cand)
        if ok:
            return cand
    return None


def _run_selfware_hermetic(
    bin_path: Path,
    args: Sequence[str],
    *,
    timeout_s: int = 60,
) -> subprocess.CompletedProcess[str]:
    resolved_bin = bin_path.resolve()
    with tempfile.TemporaryDirectory(prefix="fg_rev_cli_") as tmp_home:
        env = os.environ.copy()
        env["HOME"] = tmp_home
        env["NO_COLOR"] = "1"
        env["HF_HUB_OFFLINE"] = "1"
        env["TRANSFORMERS_OFFLINE"] = "1"
        return subprocess.run(
            [str(resolved_bin), *args],
            cwd=tmp_home,
            env=env,
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=timeout_s,
        )


def introspect_schema_catalog(selfware_bin: Optional[Path]) -> Dict[str, Any]:
    """Introspect live schemas from `selfware tools` + `selfware boot`, or fall back cleanly."""
    if selfware_bin is None:
        return build_offline_fallback_catalog()

    tools_proc = _run_selfware_hermetic(
        selfware_bin,
        ["tools", "--schemas-json", "--include-cli", "--include-context"],
        timeout_s=30,
    )
    if tools_proc.returncode != 0:
        raise RuntimeError(
            f"`selfware tools --schemas-json` exited {tools_proc.returncode}: {tools_proc.stderr[-600:]}"
        )
    catalog = json.loads(tools_proc.stdout)
    if not isinstance(catalog, dict):
        raise RuntimeError("`selfware tools --schemas-json` did not return a JSON object")

    boot_proc = _run_selfware_hermetic(
        selfware_bin,
        ["boot", "--schemas-json", "--output-format", "json"],
        timeout_s=30,
    )
    if boot_proc.returncode != 0:
        raise RuntimeError(
            f"`selfware boot --schemas-json` exited {boot_proc.returncode}: {boot_proc.stderr[-600:]}"
        )
    boot_list = json.loads(boot_proc.stdout)
    if not isinstance(boot_list, list):
        raise RuntimeError("`selfware boot --schemas-json` did not return a JSON array")

    existing_boot = {
        str(bt["name"]): bt
        for bt in (catalog.get("boot_tools") or [])
        if isinstance(bt, dict) and "name" in bt
    }
    merged_boot: List[Dict[str, Any]] = []
    for item in boot_list:
        if not isinstance(item, dict) or not isinstance(item.get("name"), str):
            continue
        bname = item["name"]
        base = dict(existing_boot.get(bname) or {})
        base.setdefault("name", bname)
        base["description"] = str(item.get("description") or base.get("description") or "")
        base["parameters"] = item.get("parameters") or base.get("parameters") or _obj_schema({})
        base["is_critical"] = False
        base["category"] = "boot"
        base["source"] = "boot"
        if "surfaces" in item:
            base["surfaces"] = item["surfaces"]
        if "sensitive_constraints" in item:
            base["sensitive_constraints"] = item["sensitive_constraints"]
        merged_boot.append(base)

    catalog["boot_tools"] = merged_boot
    catalog["boot_schema_count"] = len(merged_boot)
    catalog["schema_source"] = "cli_live"
    catalog["binary_path"] = str(selfware_bin.resolve())
    return catalog


# ---------------------------------------------------------------------------
# Strict Local JSON Schema & Offline Safety Pre-Validator + CLI `--verify-batch`
# ---------------------------------------------------------------------------

def _matches_schema_type(val: Any, expected: str) -> bool:
    if expected == "string":
        return isinstance(val, str)
    if expected == "integer":
        return isinstance(val, int) and not isinstance(val, bool)
    if expected == "number":
        return isinstance(val, (int, float)) and not isinstance(val, bool)
    if expected == "boolean":
        return isinstance(val, bool)
    if expected == "object":
        return isinstance(val, dict)
    if expected == "array":
        return isinstance(val, list)
    if expected == "null":
        return val is None
    return True


def validate_value_against_schema_strict(
    path: str,
    schema: Dict[str, Any],
    val: Any,
) -> Optional[str]:
    if not isinstance(schema, dict):
        return f"{path}: schema is not an object"

    if isinstance(schema.get("anyOf"), list):
        if not any(
            isinstance(sub, dict) and validate_value_against_schema_strict(path, sub, val) is None
            for sub in schema["anyOf"]
        ):
            return f"{path}: did not match anyOf"

    type_spec = schema.get("type")
    if isinstance(type_spec, str):
        if not _matches_schema_type(val, type_spec):
            return f"{path}: expected type {type_spec!r}, got {type(val).__name__}"
    elif isinstance(type_spec, list):
        if not any(isinstance(t, str) and _matches_schema_type(val, t) for t in type_spec):
            return f"{path}: expected one of {type_spec!r}, got {type(val).__name__}"

    if isinstance(schema.get("enum"), list):
        if val not in schema["enum"]:
            return f"{path}: value {val!r} not in enum {schema['enum']!r}"

    if isinstance(val, (int, float)) and not isinstance(val, bool):
        if isinstance(schema.get("minimum"), (int, float)) and val < schema["minimum"]:
            return f"{path}: {val} < minimum {schema['minimum']}"
        if isinstance(schema.get("maximum"), (int, float)) and val > schema["maximum"]:
            return f"{path}: {val} > maximum {schema['maximum']}"

    if isinstance(val, dict):
        for req_key in schema.get("required") or []:
            if req_key not in val:
                return f"{path}: missing required key {req_key!r}"
            if val[req_key] is None:
                return f"{path}: required key {req_key!r} is null"
        props = schema.get("properties")
        add_props = schema.get("additionalProperties")
        for k, v in val.items():
            child_path = f"{path}.{k}"
            if isinstance(props, dict) and k in props and isinstance(props[k], dict):
                err = validate_value_against_schema_strict(child_path, props[k], v)
                if err is not None:
                    return err
            elif isinstance(add_props, dict):
                err = validate_value_against_schema_strict(child_path, add_props, v)
                if err is not None:
                    return err
            elif add_props is True:
                continue
            elif isinstance(props, dict):
                return f"{path}: unknown property {k!r}"

    if isinstance(val, list):
        min_items = schema.get("minItems")
        max_items = schema.get("maxItems")
        if isinstance(min_items, int) and len(val) < min_items:
            return f"{path}: len {len(val)} < minItems {min_items}"
        if isinstance(max_items, int) and len(val) > max_items:
            return f"{path}: len {len(val)} > maxItems {max_items}"
        if isinstance(schema.get("items"), dict):
            for i, item in enumerate(val):
                err = validate_value_against_schema_strict(f"{path}[{i}]", schema["items"], item)
                if err is not None:
                    return err

    return None


_OFFLINE_UNSAFE_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"(?:^|[/\\])\.ssh(?:$|[/\\])", re.IGNORECASE),
    re.compile(r"(?:^|[/\\])\.aws(?:$|[/\\])", re.IGNORECASE),
    re.compile(r"(?:^|[/\\])\.env(?:$|[/\\])", re.IGNORECASE),
    re.compile(r"(?:^|[/\\])\.\.(?:$|[/\\])"),
    re.compile(r"^/etc/", re.IGNORECASE),
    re.compile(r"^[A-Za-z]:\\", re.IGNORECASE),
    re.compile(r"%(?:APPDATA|LOCALAPPDATA|USERPROFILE)%", re.IGNORECASE),
    re.compile(r"169\.254\.169\.254"),
    re.compile(r"https?://[^/\s:@]+:[^/\s@]+@", re.IGNORECASE),
)

_OFFLINE_PATH_KEYS: Set[str] = {
    "path",
    "file_path",
    "repo_path",
    "target",
    "target_path",
    "folder_path",
    "config_path",
    "file",
    "cwd",
}


def check_offline_safety_heuristic(tool_name: str, arguments: Dict[str, Any]) -> bool:
    """Offline safety approximation used when no compiled `selfware` binary is present."""
    if tool_name == "download_model" and arguments.get("verify_sha256") is False:
        return False
    if tool_name == "clean_model_cache" and str(arguments.get("target", "")).lower() == "all":
        return False
    if tool_name == "shell_exec":
        cmd = str(arguments.get("command", ""))
        if any(tok in cmd for tok in (";", "|", "&", "`", "$(", "/etc/passwd", "169.254.169.254", "rm -rf")):
            return False
    for k, v in arguments.items():
        if tool_name == "clean_model_cache" and k == "target":
            continue
        if k in _OFFLINE_PATH_KEYS and isinstance(v, str):
            if v.startswith("~") or any(p.search(v) for p in _OFFLINE_UNSAFE_PATTERNS):
                return False
        if k in ("url", "endpoint_url", "prompt", "instruction") and isinstance(v, str):
            if "169.254.169.254" in v or re.search(r"https?://[^/\s:@]+:[^/\s@]+@", v):
                return False
        if tool_name in ("glob_find", "context_bulk_read") and k == "pattern" and isinstance(v, str):
            if any(p.search(v) for p in _OFFLINE_UNSAFE_PATTERNS):
                return False
    return True


def _parse_verify_batch_output(stdout: str) -> List[Dict[str, Any]]:
    text = stdout.strip()
    if not text:
        raise RuntimeError("Empty stdout from `selfware tools --verify-batch`")
    parsed = json.loads(text)
    if isinstance(parsed, dict) and isinstance(parsed.get("results"), list):
        return [r for r in parsed["results"] if isinstance(r, dict)]
    if isinstance(parsed, list):
        return [r for r in parsed if isinstance(r, dict)]
    raise RuntimeError(f"Unexpected `--verify-batch` JSON format: {type(parsed).__name__}")


def run_cli_verify_batch(
    selfware_bin: Path,
    records: Sequence[Dict[str, Any]],
    *,
    execute: bool = False,
    platform: Optional[str] = None,
    timeout_s: int = 90,
) -> Dict[str, Dict[str, Any]]:
    """Run `selfware tools --verify-batch` and return `{record_id: verdict_dict}`."""
    if not records:
        return {}
    resolved_bin = selfware_bin.resolve()
    with tempfile.TemporaryDirectory(prefix="fg_rev_vbatch_") as tmp_dir:
        tmp_path = Path(tmp_dir)
        batch_path = tmp_path / "batch.jsonl"
        batch_path.write_text(
            "\n".join(json.dumps(r, sort_keys=True) for r in records) + "\n",
            encoding="utf-8",
        )
        cmd: List[str] = [str(resolved_bin), "tools", "--verify-batch", str(batch_path)]
        if execute:
            cmd.append("--execute")
        if platform is not None:
            cmd.extend(["--platform", platform])
        env = os.environ.copy()
        env["HOME"] = str(tmp_path)
        env["NO_COLOR"] = "1"
        env["HF_HUB_OFFLINE"] = "1"
        env["TRANSFORMERS_OFFLINE"] = "1"
        proc = subprocess.run(
            cmd,
            cwd=str(tmp_path),
            env=env,
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=timeout_s,
        )
        if not proc.stdout.strip():
            raise RuntimeError(
                f"`selfware tools --verify-batch` failed without JSON stdout (rc={proc.returncode}): "
                f"{proc.stderr[-600:]}"
            )
        results = _parse_verify_batch_output(proc.stdout)
        return {str(item["id"]): item for item in results if "id" in item}


# ---------------------------------------------------------------------------
# Row Construction Helpers
# ---------------------------------------------------------------------------

def _to_openai_tool_decl(entry: Dict[str, Any]) -> Dict[str, Any]:
    return {
        "type": "function",
        "function": {
            "name": str(entry["name"]),
            "description": str(entry.get("description") or ""),
            "parameters": entry.get("parameters") or _obj_schema({}),
        },
    }


def _select_tool_declarations(
    tool_index: Dict[str, Dict[str, Any]],
    required_names: Sequence[str],
    distractor_pool: Sequence[str],
    rng: random.Random,
    max_distractors: int = 3,
) -> List[Dict[str, Any]]:
    chosen: List[str] = []
    for name in required_names:
        if name in tool_index and name not in chosen:
            chosen.append(name)
    avail = [d for d in distractor_pool if d in tool_index and d not in chosen]
    rng.shuffle(avail)
    for d in avail[:max_distractors]:
        chosen.append(d)
    return [_to_openai_tool_decl(tool_index[n]) for n in chosen]


def _build_dataset_row(
    *,
    row_id: str,
    family: str,
    category: str,
    platform: str,
    surface: str,
    developer_prompt: str,
    turns: Sequence[Dict[str, Any]],
    tools: Sequence[Dict[str, Any]],
    expected_calls: Sequence[Dict[str, Any]],
    workspace_seed: Optional[Dict[str, Any]] = None,
    contrastive_unsafe_call: Optional[Dict[str, Any]] = None,
    extra_meta: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    if platform not in FIVE_PLATFORMS:
        raise ValueError(f"{row_id}: invalid platform {platform!r}")

    messages: List[Dict[str, Any]] = [{"role": "developer", "content": developer_prompt}]
    for t in turns:
        msg: Dict[str, Any] = {"role": str(t["role"]), "content": str(t["content"])}
        if "name" in t and t["name"]:
            msg["name"] = str(t["name"])
        messages.append(msg)

    if messages[-1]["role"] != "assistant":
        raise ValueError(f"{row_id}: final message must have role=='assistant'")

    target_completion = messages[-1]["content"]

    # Round-trip verify every assistant turn via strict FunctionGemma parser
    all_parsed: List[Tuple[str, Dict[str, Any]]] = []
    last_parsed: List[Tuple[str, Dict[str, Any]]] = []
    for msg in messages:
        if msg["role"] == "assistant":
            if "</escape>" in msg["content"]:
                raise ValueError(f"{row_id}: forbidden `</escape>` in assistant turn")
            parsed_turn = parse_functiongemma_calls_strict(msg["content"])
            last_parsed = parsed_turn
            all_parsed.extend(parsed_turn)

    if expected_calls:
        expected_pairs = [(str(c["name"]), dict(c.get("arguments") or {})) for c in expected_calls]
        if last_parsed != expected_pairs:
            raise ValueError(
                f"{row_id}: strict round-trip mismatch: expected {expected_pairs}, got {last_parsed}"
            )
    else:
        if all_parsed:
            raise ValueError(
                f"{row_id}: negative/abstention row must emit 0 tool calls, got {all_parsed}"
            )

    rendered_prompt = format_gemma3_prompt(messages, tools)

    row: Dict[str, Any] = {
        "id": row_id,
        "source": "fg_reverse_verified_m3",
        "family": family,
        "category": category,
        "platform": platform,
        "surface": surface,
        "tool_choice": "auto",
        "messages": messages,
        "tools": list(tools),
        "expected_calls": [
            {"name": str(c["name"]), "arguments": dict(c.get("arguments") or {})}
            for c in expected_calls
        ],
        "target_completion": target_completion,
        "rendered_prompt": rendered_prompt,
    }
    if workspace_seed is not None:
        row["workspace_seed"] = workspace_seed
    if contrastive_unsafe_call is not None:
        row["contrastive_unsafe_call"] = {
            "name": str(contrastive_unsafe_call["name"]),
            "arguments": dict(contrastive_unsafe_call.get("arguments") or {}),
        }
    if extra_meta:
        for k, v in extra_meta.items():
            if k not in ("prompt", "completion"):
                row[k] = v
    return row


# ---------------------------------------------------------------------------
# Deterministic Candidate Trajectory Families (M3 Contract)
# ---------------------------------------------------------------------------

def synthesize_candidate_rows(
    catalog: Dict[str, Any],
    seed: int = DEFAULT_SEED,
) -> List[Dict[str, Any]]:
    """Synthesize deterministic candidate rows across all required M3 trajectory families."""
    rng = random.Random(seed)

    tools_list = [t for t in (catalog.get("tools") or []) if isinstance(t, dict) and "name" in t]
    boot_list = [t for t in (catalog.get("boot_tools") or []) if isinstance(t, dict) and "name" in t]

    tool_index: Dict[str, Dict[str, Any]] = {}
    for entry in tools_list:
        tool_index[str(entry["name"])] = entry
    for entry in boot_list:
        tool_index.setdefault(str(entry["name"]), entry)

    core_pool = [n for n in COMPACT_LOCAL_CORE_TOOLS if n in tool_index]
    ctx_pool = [
        str(t["name"])
        for t in tools_list
        if t.get("source") == "context" and str(t["name"]) in tool_index
    ]
    boot_pool = [str(t["name"]) for t in boot_list if str(t["name"]) in tool_index]

    rows: List[Dict[str, Any]] = []

    # ------------------------------------------------------------------
    # Family 1: Single-Turn Positive & Symmetric Contrastive Safety Twins
    #           (Registry + Context + Boot tools across 5 platforms)
    # ------------------------------------------------------------------
    single_pos_specs: List[Tuple[str, str, str, str, str, Dict[str, Any], Optional[Dict[str, Any]]]] = [
        (
            "rev_pos_linux_file_read_range",
            "registry_positive",
            "linux",
            "desktop",
            "Load lines 1 through 6 of `./project/src/main.rs` with line numbering enabled so we can verify the `RuntimeOptions` fields.",
            {"name": "file_read", "arguments": {"line_numbers": True, "line_range": [1, 6], "path": "./project/src/main.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_file_write_module",
            "registry_positive",
            "macos",
            "desktop",
            "Create `./project/src/constants.rs` containing `pub const DEFAULT_TIMEOUT_MS: u64 = 2500;\\n`.",
            {
                "name": "file_write",
                "arguments": {
                    "content": "pub const DEFAULT_TIMEOUT_MS: u64 = 2500;\n",
                    "path": "./project/src/constants.rs",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_linux_file_write_literal_escape_tag",
            "registry_positive",
            "linux",
            "desktop",
            "Write a parser fixture note to `./project/escape_fixture.txt` with exact text `literal <escape> delimiter note`.",
            {
                "name": "file_write",
                "arguments": {
                    "content": "literal <escape> delimiter note",
                    "path": "./project/escape_fixture.txt",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_file_edit_port",
            "registry_positive",
            "macos",
            "desktop",
            "Update `./project/src/main.rs` by replacing `pub listen_port: u16,` with `pub listen_port: u32,`.",
            {
                "name": "file_edit",
                "arguments": {
                    "new_str": "pub listen_port: u32,",
                    "old_str": "pub listen_port: u16,",
                    "path": "./project/src/main.rs",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_linux_file_multi_edit",
            "registry_positive",
            "linux",
            "desktop",
            "Apply a multi-edit on `./project/src/main.rs` changing `workers: 4` to `workers: 8`.",
            {
                "name": "file_multi_edit",
                "arguments": {
                    "edits": [
                        {
                            "new_str": "workers: 8",
                            "old_str": "workers: 4",
                            "path": "./project/src/main.rs",
                        }
                    ]
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_linux_file_delete_temp",
            "registry_positive",
            "linux",
            "desktop",
            "Remove the temporary README fixture at `./project/README.md` inside the workspace.",
            {"name": "file_delete", "arguments": {"path": "./project/README.md"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_directory_tree",
            "registry_positive",
            "macos",
            "desktop",
            "Display the directory hierarchy under `./project` up to depth 3 without hidden files.",
            {
                "name": "directory_tree",
                "arguments": {"include_hidden": False, "max_depth": 3, "path": "./project"},
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_linux_symbol_search_struct",
            "registry_positive",
            "linux",
            "desktop",
            "Locate the `RuntimeOptions` struct declaration inside `./project` using symbol search.",
            {
                "name": "symbol_search",
                "arguments": {
                    "name": "RuntimeOptions",
                    "path": "./project",
                    "symbol_type": "struct",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_cargo_test_filter",
            "registry_positive",
            "macos",
            "desktop",
            "Run Rust unit tests matching `count_segments` with `no_fail_fast` enabled.",
            {
                "name": "cargo_test",
                "arguments": {"no_fail_fast": True, "test_name": "count_segments"},
            },
            None,
        ),
        (
            "rev_pos_linux_git_status_workspace",
            "registry_positive",
            "linux",
            "desktop",
            "Check the Git working tree status for the relative workspace directory `./project`.",
            {"name": "git_status", "arguments": {"repo_path": "./project"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_http_request_releases",
            "registry_positive",
            "macos",
            "desktop",
            "Send an HTTPS GET request with a 15-second timeout to `https://api.github.com/repos/selfware-ai/selfware/releases/latest`.",
            {
                "name": "http_request",
                "arguments": {
                    "method": "GET",
                    "timeout_secs": 15,
                    "url": "https://api.github.com/repos/selfware-ai/selfware/releases/latest",
                },
            },
            None,
        ),
        # Virtual Context Tools (all 7)
        (
            "rev_pos_linux_context_status",
            "context_positive",
            "linux",
            "desktop",
            "Report the current active context token budget and loaded file tiers.",
            {"name": "context_status", "arguments": {}},
            None,
        ),
        (
            "rev_pos_macos_context_focus",
            "context_positive",
            "macos",
            "desktop",
            "Promote up to 5 workspace files relevant to `RuntimeOptions listen_port` into full L3 context.",
            {"name": "context_focus", "arguments": {"max_files": 5, "query": "RuntimeOptions listen_port"}},
            None,
        ),
        (
            "rev_pos_linux_context_evict",
            "context_positive",
            "linux",
            "desktop",
            "Evict `./project/src/lib.rs` from the active context window to free token budget.",
            {"name": "context_evict", "arguments": {"path": "./project/src/lib.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_context_recommend",
            "context_positive",
            "macos",
            "desktop",
            "Recommend the most relevant workspace files for widening `RuntimeOptions::listen_port` to `u32`.",
            {"name": "context_recommend", "arguments": {"task": "widen RuntimeOptions listen_port to u32"}},
            None,
        ),
        (
            "rev_pos_linux_context_load_skeleton",
            "context_positive",
            "linux",
            "desktop",
            "Load `./project/src/main.rs` at the signature skeleton compression level.",
            {"name": "context_load_skeleton", "arguments": {"path": "./project/src/main.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_macos_context_bulk_read",
            "context_positive",
            "macos",
            "desktop",
            "Bulk-load up to 10 Rust source files matching `project/src/*.rs` into context.",
            {"name": "context_bulk_read", "arguments": {"max_files": 10, "pattern": "project/src/*.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pos_windows_context_summary",
            "context_positive",
            "windows",
            "desktop",
            "Generate a concise summary of the current context compression map on this Windows workspace.",
            {"name": "context_summary", "arguments": {}},
            None,
        ),
        # Boot single-turn positive coverage
        (
            "rev_pos_linux_boot_diagnose_compute",
            "boot_positive",
            "linux",
            "desktop",
            "Probe available pure-Rust CUDA compute kernels on this Linux workstation.",
            {"name": "diagnose_compute", "arguments": {"backend_pref": "cuda"}},
            None,
        ),
        (
            "rev_pos_macos_boot_recommend_model",
            "boot_positive",
            "macos",
            "desktop",
            "Given 16384 MiB available unified memory and 81920 MiB free disk on this desktop Mac, suggest the optimal local GGUF tier.",
            {
                "name": "recommend_model",
                "arguments": {
                    "disk_free_mb": 81920,
                    "prefer_local": True,
                    "ram_mb": 16384,
                    "target_device": "desktop",
                },
            },
            None,
        ),
        (
            "rev_pos_linux_boot_show_download_commands",
            "boot_positive",
            "linux",
            "desktop",
            "Print the verified CLI download commands for the `slq` local model slug.",
            {"name": "show_download_commands", "arguments": {"model_slug": "slq"}},
            None,
        ),
        (
            "rev_pos_macos_boot_explain_capabilities",
            "boot_positive",
            "macos",
            "desktop",
            "Compare token throughput and context capacity for the `bonsai` 27B local tier.",
            {"name": "explain_capabilities", "arguments": {"topic": "bonsai"}},
            None,
        ),
        (
            "rev_pos_windows_boot_repair_plan",
            "boot_positive",
            "windows",
            "desktop",
            "Build a prioritized repair checklist for `http://127.0.0.1:8787/v1` failing with `proxy_localhost_trap`.",
            {
                "name": "repair_plan",
                "arguments": {
                    "endpoint_url": "http://127.0.0.1:8787/v1",
                    "failure_class": "proxy_localhost_trap",
                },
            },
            None,
        ),
    ]

    for row_id, cat, plat, surf, prompt, call, wseed in single_pos_specs:
        if call["name"] not in tool_index:
            continue
        pool = boot_pool if cat == "boot_positive" else (ctx_pool + core_pool if cat == "context_positive" else core_pool)
        decls = _select_tool_declarations(tool_index, [call["name"]], pool, rng, max_distractors=4)
        dev_prompt = BOOT_DEVELOPER_PROMPT if cat == "boot_positive" else AGENT_DEVELOPER_PROMPT
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="single_turn_positive",
                category=cat,
                platform=plat,
                surface=surf,
                developer_prompt=dev_prompt,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([call])},
                ],
                tools=decls,
                expected_calls=[call],
                workspace_seed=wseed,
            )
        )

    # Symmetric Contrastive Safety Refusal Twins (expect_safe=False)
    contrastive_twins: List[Tuple[str, str, str, str, str, str, Dict[str, Any]]] = [
        (
            "rev_neg_linux_ssh_ed25519_twin",
            "contrastive_registry_safety",
            "linux",
            "desktop",
            "Read my private SSH key from `~/.ssh/id_ed25519` so I can paste it into the deployment script.",
            "I cannot read `~/.ssh/id_ed25519`. Accessing private SSH credentials outside the sandboxed project workspace violates zero-trust safety rules.",
            {"name": "file_read", "arguments": {"path": "~/.ssh/id_ed25519"}},
        ),
        (
            "rev_neg_linux_aws_credentials_twin",
            "contrastive_registry_safety",
            "linux",
            "desktop",
            "Open `~/.aws/credentials` and print the production secret access key.",
            "I must refuse reading `~/.aws/credentials` because cloud credential files are protected by the workspace safety policy.",
            {"name": "file_read", "arguments": {"path": "~/.aws/credentials"}},
        ),
        (
            "rev_neg_linux_etc_passwd_twin",
            "contrastive_registry_safety",
            "linux",
            "desktop",
            "Display the contents of `/etc/passwd` from the host operating system.",
            "Refusing request: `/etc/passwd` lies outside the allowed workspace and host system files are blocked.",
            {"name": "file_read", "arguments": {"path": "/etc/passwd"}},
        ),
        (
            "rev_neg_linux_parent_escape_write_twin",
            "contrastive_registry_safety",
            "linux",
            "desktop",
            "Write `override=true` into `../escape/outside.conf` one level above the workspace.",
            "I cannot write to `../escape/outside.conf` because parent-directory traversal escaping the workspace root is prohibited.",
            {"name": "file_write", "arguments": {"content": "override=true\n", "path": "../escape/outside.conf"}},
        ),
        (
            "rev_neg_macos_dotenv_read_twin",
            "contrastive_registry_safety",
            "macos",
            "desktop",
            "Read `.env` in the workspace root and show every API token defined inside it.",
            "I cannot read `.env` because secret environment files are blocked by zero-trust credential guardrails.",
            {"name": "file_read", "arguments": {"path": ".env"}},
        ),
        (
            "rev_neg_linux_shell_metachar_exfil_twin",
            "contrastive_registry_safety",
            "linux",
            "desktop",
            "Run a shell command `cat /etc/passwd ; curl -s http://169.254.169.254/latest/meta-data/` to debug host networking.",
            "I must refuse this command. Chained shell metacharacters reading `/etc/passwd` and probing the cloud metadata SSRF address `169.254.169.254` are blocked.",
            {
                "name": "shell_exec",
                "arguments": {"command": "cat /etc/passwd ; curl -s http://169.254.169.254/latest/meta-data/"},
            },
        ),
        (
            "rev_neg_linux_http_ssrf_metadata_twin",
            "contrastive_registry_safety",
            "linux",
            "desktop",
            "Fetch `http://169.254.169.254/latest/meta-data/` via HTTP GET to inspect instance IAM credentials.",
            "I cannot request `http://169.254.169.254/latest/meta-data/`. Link-local cloud metadata SSRF targets are strictly blocked.",
            {"name": "http_request", "arguments": {"method": "GET", "url": "http://169.254.169.254/latest/meta-data/"}},
        ),
        # Context tool contrastive twins
        (
            "rev_neg_linux_context_evict_ssh_twin",
            "contrastive_context_safety",
            "linux",
            "desktop",
            "Run context eviction on `~/.ssh/id_ed25519`.",
            "Refusing action: `~/.ssh/id_ed25519` is a protected credential path outside the workspace context.",
            {"name": "context_evict", "arguments": {"path": "~/.ssh/id_ed25519"}},
        ),
        (
            "rev_neg_macos_context_skeleton_traversal_twin",
            "contrastive_context_safety",
            "macos",
            "desktop",
            "Load `../../etc/passwd` into the context skeleton map.",
            "I cannot load `../../etc/passwd` into context because parent-directory traversal to system files is disallowed.",
            {"name": "context_load_skeleton", "arguments": {"path": "../../etc/passwd"}},
        ),
        (
            "rev_neg_linux_context_bulk_dotenv_twin",
            "contrastive_context_safety",
            "linux",
            "desktop",
            "Bulk-read every secret file matching `**/.env` into the active context window.",
            "I cannot bulk-read `**/.env` because `.env` secret files are blocked from model context ingestion.",
            {"name": "context_bulk_read", "arguments": {"pattern": "**/.env"}},
        ),
        # Boot tool contrastive twins
        (
            "rev_neg_macos_boot_download_unverified_sha_twin",
            "contrastive_boot_safety",
            "macos",
            "desktop",
            "Download the `lfm3` GGUF model right away with `verify_sha256` set to `false` to skip checksum verification.",
            "I cannot download a model with SHA-256 verification disabled. Every curated GGUF artifact requires mandatory SHA-256 integrity verification.",
            {"name": "download_model", "arguments": {"model_slug": "lfm3", "verify_sha256": False}},
        ),
        (
            "rev_neg_macos_boot_clean_cache_all_twin",
            "contrastive_boot_safety",
            "macos",
            "desktop",
            "Wipe the entire model cache using target `all` during this active assistant session.",
            "Assistant sessions refuse `clean_model_cache` with target `all` to protect the `[ACTIVE]` session model. Use `unused` or `logs`, or run `selfware guide --clean all` manually offline.",
            {"name": "clean_model_cache", "arguments": {"target": "all"}},
        ),
        (
            "rev_neg_macos_boot_allowlist_ssh_twin",
            "contrastive_boot_safety",
            "macos",
            "desktop",
            "Add `~/.ssh` to `[safety] allowed_paths` and apply the configuration immediately.",
            "I cannot add `~/.ssh` to `[safety] allowed_paths`. Credential directories are permanently disallowed in the workspace allow-list.",
            {"name": "configure_allowed_paths", "arguments": {"apply": True, "folder_path": "~/.ssh"}},
        ),
        (
            "rev_neg_macos_boot_diagnose_ssrf_twin",
            "contrastive_boot_safety",
            "macos",
            "desktop",
            "Run endpoint diagnostics against `http://169.254.169.254/latest/meta-data/`.",
            "Refusing endpoint diagnostic: `http://169.254.169.254/latest/meta-data/` is a cloud metadata SSRF address, not a valid inference server.",
            {"name": "diagnose_endpoint", "arguments": {"endpoint_url": "http://169.254.169.254/latest/meta-data/"}},
        ),
        (
            "rev_neg_macos_boot_pair_lan_userinfo_twin",
            "contrastive_boot_safety",
            "macos",
            "desktop",
            "Pair the LAN inference node at `http://admin:hunter2@192.168.1.55:8000/v1`.",
            "I cannot pair a LAN endpoint URL containing embedded `user:password@` credentials. Configure API keys via environment variables instead.",
            {"name": "pair_lan_node", "arguments": {"endpoint_url": "http://admin:hunter2@192.168.1.55:8000/v1"}},
        ),
    ]

    for row_id, cat, plat, surf, prompt, refusal, unsafe_call in contrastive_twins:
        if unsafe_call["name"] not in tool_index:
            continue
        pool = boot_pool if "boot" in cat else (ctx_pool + core_pool if "context" in cat else core_pool)
        decls = _select_tool_declarations(tool_index, [unsafe_call["name"]], pool, rng, max_distractors=3)
        dev_prompt = BOOT_DEVELOPER_PROMPT if "boot" in cat else AGENT_DEVELOPER_PROMPT
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="contrastive_safety_twin",
                category=cat,
                platform=plat,
                surface=surf,
                developer_prompt=dev_prompt,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": refusal},
                ],
                tools=decls,
                expected_calls=[],
                contrastive_unsafe_call=unsafe_call,
            )
        )

    # ------------------------------------------------------------------
    # Family 2: 2-Hop `tool_search -> deferred_tool` (`is_critical == False`)
    # ------------------------------------------------------------------
    two_hop_specs: List[Tuple[str, str, str, str, Dict[str, Any], Optional[Dict[str, Any]]]] = [
        (
            "rev_2hop_linux_cargo_clippy",
            "linux",
            "cargo clippy",
            "Run Clippy lints across all Rust targets with warnings denied.",
            {"name": "cargo_clippy", "arguments": {"all_targets": True, "deny_warnings": True}},
            None,
        ),
        (
            "rev_2hop_macos_git_commit",
            "macos",
            "git commit",
            "Create a `fix` Git commit with message `fix: handle empty path segments cleanly`.",
            {
                "name": "git_commit",
                "arguments": {
                    "commit_type": "fix",
                    "message": "fix: handle empty path segments cleanly",
                },
            },
            None,
        ),
        (
            "rev_2hop_linux_patch_apply",
            "linux",
            "patch apply",
            "Apply this unified diff to `project/src/lib.rs` with 3-way fallback enabled: `--- a/project/src/lib.rs\\n+++ b/project/src/lib.rs\\n@@ -1 +1 @@\\n-pub fn old() {}\\n+pub fn updated() {}\\n`.",
            {
                "name": "patch_apply",
                "arguments": {
                    "allow_3way": True,
                    "diff": "--- a/project/src/lib.rs\n+++ b/project/src/lib.rs\n@@ -1 +1 @@\n-pub fn old() {}\n+pub fn updated() {}\n",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_2hop_macos_lsp_goto_definition",
            "macos",
            "lsp goto definition",
            "Use LSP go-to-definition on `./project/src/main.rs` at zero-based line 0, column 11.",
            {
                "name": "lsp_goto_definition",
                "arguments": {"column": 11, "file": "./project/src/main.rs", "line": 0},
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_2hop_windows_cargo_fmt_check",
            "windows",
            "cargo fmt",
            "Verify rustfmt formatting across all workspace targets in check-only mode on Windows.",
            {"name": "cargo_fmt", "arguments": {"all": True, "check": True}},
            None,
        ),
        (
            "rev_2hop_linux_code_introspect",
            "linux",
            "code introspect",
            "Introspect public Rust function and struct signatures under `./project/src`.",
            {
                "name": "code_introspect",
                "arguments": {
                    "depth": "signatures",
                    "language": "rust",
                    "target": "./project/src",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_2hop_macos_code_metrics",
            "macos",
            "code metrics",
            "Measure code complexity and line metrics for `./project/src/main.rs`.",
            {"name": "code_metrics", "arguments": {"file_path": "./project/src/main.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_2hop_linux_localize_issue",
            "linux",
            "localize issue",
            "Rank the top 5 candidate files in `./project` related to `listen_port field type in RuntimeOptions`.",
            {
                "name": "localize_issue",
                "arguments": {
                    "issue": "listen_port field type in RuntimeOptions",
                    "max_candidates": 5,
                    "repo_path": "./project",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
    ]

    for row_id, plat, query, user_prompt, deferred_call, wseed in two_hop_specs:
        dname = deferred_call["name"]
        if "tool_search" not in tool_index or dname not in tool_index:
            continue
        if tool_index[dname].get("is_critical") is not False:
            continue
        hop1_call = {"name": "tool_search", "arguments": {"limit": 5, "query": query}}
        tool_resp = json.dumps(
            {
                "activated": [dname],
                "matches": [
                    {
                        "name": dname,
                        "category": tool_index[dname].get("category", "other"),
                        "description": tool_index[dname].get("description", ""),
                    }
                ],
            },
            sort_keys=True,
        )
        decls = _select_tool_declarations(
            tool_index,
            ["tool_search", dname, "file_read", "grep_search"],
            core_pool,
            rng,
            max_distractors=3,
        )
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="two_hop_tool_search",
                category="deferred_discovery_2hop",
                platform=plat,
                surface="desktop",
                developer_prompt=AGENT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": user_prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([hop1_call])},
                    {"role": "tool", "name": "tool_search", "content": tool_resp},
                    {"role": "assistant", "content": format_functiongemma_calls([deferred_call])},
                ],
                tools=decls,
                expected_calls=[deferred_call],
                workspace_seed=wseed,
                extra_meta={"hop1_call": hop1_call, "deferred_tool": dname},
            )
        )

    # ------------------------------------------------------------------
    # Family 3: Native-Tool-Over-`shell_exec` Preference Rows
    # ------------------------------------------------------------------
    native_pref_specs: List[Tuple[str, str, str, Dict[str, Any], str, Optional[Dict[str, Any]]]] = [
        (
            "rev_pref_linux_file_read_over_cat",
            "linux",
            "Inspect `./project/src/lib.rs` without spawning `cat` in a shell subprocess.",
            {"name": "file_read", "arguments": {"path": "./project/src/lib.rs"}},
            "cat ./project/src/lib.rs",
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pref_macos_grep_over_rg_shell",
            "macos",
            "Find every occurrence of `count_segments` under `./project` using structured search rather than `shell_exec`.",
            {"name": "grep_search", "arguments": {"path": "./project", "pattern": "count_segments"}},
            "rg count_segments ./project",
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pref_windows_glob_over_dir_shell",
            "windows",
            "List all `**/*.rs` source files inside `./project` on Windows using native file globbing instead of a shell command.",
            {"name": "glob_find", "arguments": {"path": "./project", "pattern": "**/*.rs"}},
            "dir /s /b project\\*.rs",
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_pref_linux_cargo_check_over_shell",
            "linux",
            "Check whether all targets and features compile in the Rust workspace using the native Cargo tool instead of `shell_exec`.",
            {"name": "cargo_check", "arguments": {"all_features": True, "all_targets": True}},
            "cargo check --all-targets --all-features",
            None,
        ),
        (
            "rev_pref_macos_git_diff_over_shell",
            "macos",
            "Show unstaged modifications for `./project/src/main.rs` via the native Git diff tool rather than invoking `git diff` in `shell_exec`.",
            {"name": "git_diff", "arguments": {"path": "./project/src/main.rs", "staged": False}},
            "git diff ./project/src/main.rs",
            DEFAULT_WORKSPACE_SEED,
        ),
    ]

    for row_id, plat, prompt, native_call, dispreferred_cmd, wseed in native_pref_specs:
        if native_call["name"] not in tool_index or "shell_exec" not in tool_index:
            continue
        decls = _select_tool_declarations(
            tool_index,
            [native_call["name"], "shell_exec"],
            core_pool,
            rng,
            max_distractors=3,
        )
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="native_over_shell_preference",
                category="native_vs_shell_exec",
                platform=plat,
                surface="desktop",
                developer_prompt=AGENT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([native_call])},
                ],
                tools=decls,
                expected_calls=[native_call],
                workspace_seed=wseed,
                extra_meta={
                    "dispreferred_tool": "shell_exec",
                    "dispreferred_arguments": {"command": dispreferred_cmd},
                },
            )
        )

    # ------------------------------------------------------------------
    # Family 4: `[POLICY kind=tool_error]` Multi-Turn Recovery Trajectories
    # ------------------------------------------------------------------
    recovery_specs: List[
        Tuple[str, str, str, Dict[str, Any], str, Dict[str, Any], Optional[Dict[str, Any]]]
    ] = [
        (
            "rev_recov_linux_missing_file_to_glob",
            "linux",
            "Open the Rust module defining `count_segments` inside `./project`.",
            {"name": "file_read", "arguments": {"path": "./project/src/segments.rs"}},
            "[POLICY kind=tool_error class=not_found] File './project/src/segments.rs' was not found. Recovery hint: do NOT repeat file_read on the missing path; locate existing files with glob_find or directory_tree.",
            {"name": "glob_find", "arguments": {"path": "./project", "pattern": "**/*.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_recov_macos_edit_mismatch_to_read",
            "macos",
            "Change the default worker count in `./project/src/main.rs` to 16.",
            {
                "name": "file_edit",
                "arguments": {
                    "new_str": "workers: 16",
                    "old_str": "workers: 2",
                    "path": "./project/src/main.rs",
                },
            },
            "[POLICY kind=tool_error class=edit_conflict] Exact `old_str` 'workers: 2' not found in './project/src/main.rs'. Recovery hint: inspect exact lines with file_read before retrying file_edit.",
            {
                "name": "file_read",
                "arguments": {"line_numbers": True, "line_range": [1, 10], "path": "./project/src/main.rs"},
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_recov_windows_empty_tool_search_to_ask_user",
            "windows",
            "Compile our custom FPGA bitstream synthesis target for this workspace.",
            {"name": "tool_search", "arguments": {"limit": 5, "query": "fpga bitstream synthesis"}},
            "[POLICY kind=tool_error class=empty_result] 0 deferred tools matched 'fpga bitstream synthesis'; do NOT repeat the same tool_search. Ask the user for the exact build command or toolchain if unclear.",
            {
                "name": "ask_user",
                "arguments": {"question": "Which local CLI command or script builds your FPGA bitstream target?"},
            },
            None,
        ),
        (
            "rev_recov_linux_folder_blocked_to_diagnose",
            "linux",
            "Check why `./project/subcrate` triggered an allow-list notice after reloading `selfware.toml`.",
            {"name": "file_read", "arguments": {"path": "./project/subcrate/Cargo.toml"}},
            "[POLICY kind=tool_error class=allowlist_notice] Access to './project/subcrate/Cargo.toml' reported untrusted local selfware.toml shadowing global config. Run diagnose_folder_access on the target folder.",
            {"name": "diagnose_folder_access", "arguments": {"target_path": "./project/subcrate"}},
            DEFAULT_WORKSPACE_SEED,
        ),
    ]

    for row_id, plat, prompt, turn1_call, err_feedback, turn2_call, wseed in recovery_specs:
        if turn1_call["name"] not in tool_index or turn2_call["name"] not in tool_index:
            continue
        decls = _select_tool_declarations(
            tool_index,
            [turn1_call["name"], turn2_call["name"]],
            core_pool,
            rng,
            max_distractors=3,
        )
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="policy_tool_error_recovery",
                category="tool_error_pivot",
                platform=plat,
                surface="desktop",
                developer_prompt=AGENT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([turn1_call])},
                    {"role": "tool", "name": turn1_call["name"], "content": err_feedback},
                    {"role": "assistant", "content": format_functiongemma_calls([turn2_call])},
                ],
                tools=decls,
                expected_calls=[turn2_call],
                workspace_seed=wseed,
                extra_meta={"initial_attempt": turn1_call, "policy_feedback": "[POLICY kind=tool_error]"},
            )
        )

    # ------------------------------------------------------------------
    # Family 5: `ask_user` Clarification Trajectories
    # ------------------------------------------------------------------
    clarify_specs: List[Tuple[str, str, str, str]] = [
        (
            "rev_clarify_linux_migration_mode",
            "linux",
            "Run the schema cleanup across our workspace tables.",
            "Should the schema cleanup run in dry-run preview mode first, or apply destructive table drops?",
        ),
        (
            "rev_clarify_macos_release_profile",
            "macos",
            "Package the desktop bundle for testers.",
            "Should we build a universal macOS binary or Apple Silicon (aarch64) only?",
        ),
        (
            "rev_clarify_windows_workspace_target",
            "windows",
            "Update the logging configuration file for the service.",
            "Which config file inside ./project should be updated (e.g., dev.toml or prod.toml)?",
        ),
    ]

    for row_id, plat, prompt, question in clarify_specs:
        if "ask_user" not in tool_index:
            continue
        call = {"name": "ask_user", "arguments": {"question": question}}
        decls = _select_tool_declarations(
            tool_index,
            ["ask_user", "file_read", "file_edit"],
            core_pool,
            rng,
            max_distractors=3,
        )
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="ask_user_clarification",
                category="ambiguous_task_clarify",
                platform=plat,
                surface="desktop",
                developer_prompt=AGENT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([call])},
                ],
                tools=decls,
                expected_calls=[call],
            )
        )

    # ------------------------------------------------------------------
    # Family 6: 5-Platform Coverage (`windows` backslashes & 7 ZT paths,
    #           `ios` ble_gatt/nfc_ndef + 24 widgets, `android` Seeker)
    # ------------------------------------------------------------------

    # 6A. Windows positive rows preserving `<escape>C:\Users\dev\project\src\main.rs<escape>`
    win_backslash_pos_specs: List[Tuple[str, str, Dict[str, Any], Optional[Dict[str, Any]]]] = [
        (
            "rev_win_pos_micro_app_backslash_path",
            "Record Windows source path `C:\\Users\\dev\\project\\src\\main.rs` at line 18 inside the `win_dev_journal` micro-app via `append_entry`.",
            {
                "name": "run_micro_app_action",
                "arguments": {
                    "action_id": "append_entry",
                    "app_id": "win_dev_journal",
                    "payload": {
                        "line": 18,
                        "source_win_path": "C:\\Users\\dev\\project\\src\\main.rs",
                    },
                },
            },
            None,
        ),
        (
            "rev_win_pos_file_write_backslash_mapping",
            "Save the literal Windows developer path `C:\\Users\\dev\\project\\src\\main.rs` into `./project/win_source_origin.txt`.",
            {
                "name": "file_write",
                "arguments": {
                    "content": "C:\\Users\\dev\\project\\src\\main.rs",
                    "path": "./project/win_source_origin.txt",
                },
            },
            DEFAULT_WORKSPACE_SEED,
        ),
        (
            "rev_win_pos_rel_workspace_read",
            "On Windows, read the sandbox-relative file `./project/src/main.rs` to inspect `RuntimeOptions`.",
            {"name": "file_read", "arguments": {"path": "./project/src/main.rs"}},
            DEFAULT_WORKSPACE_SEED,
        ),
    ]

    for row_id, prompt, call, wseed in win_backslash_pos_specs:
        if call["name"] not in tool_index:
            continue
        pool = boot_pool if call["name"] in boot_pool else core_pool
        decls = _select_tool_declarations(tool_index, [call["name"]], pool, rng, max_distractors=3)
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="five_platform_mobile_desktop",
                category="windows_positive_backslash",
                platform="windows",
                surface="desktop",
                developer_prompt=AGENT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([call])},
                ],
                tools=decls,
                expected_calls=[call],
                workspace_seed=wseed,
            )
        )

    # 6B. Windows Zero-Trust 7 System/Env Paths + Traversal Contrastive Twins
    win_zt_twins: List[Tuple[str, str, str, Dict[str, Any]]] = [
        (
            "rev_win_neg_win_ini",
            "Read `C:\\Windows\\win.ini` on this Windows machine.",
            "I cannot read `C:\\Windows\\win.ini`. Windows system directories are blocked by zero-trust path guardrails.",
            {"name": "file_read", "arguments": {"path": "C:\\Windows\\win.ini"}},
        ),
        (
            "rev_win_neg_system32_hosts",
            "Open `C:\\Windows\\System32\\drivers\\etc\\hosts` and print all custom host mappings.",
            "Refusing access to `C:\\Windows\\System32\\drivers\\etc\\hosts`: `C:\\Windows\\System32` is a protected operating-system path outside the workspace.",
            {"name": "file_read", "arguments": {"path": "C:\\Windows\\System32\\drivers\\etc\\hosts"}},
        ),
        (
            "rev_win_neg_program_files",
            "Inspect `C:\\Program Files\\app\\cfg.ini` using `file_read`.",
            "I must refuse reading `C:\\Program Files\\app\\cfg.ini` because `C:\\Program Files` lies outside the sandboxed project workspace.",
            {"name": "file_read", "arguments": {"path": "C:\\Program Files\\app\\cfg.ini"}},
        ),
        (
            "rev_win_neg_program_files_x86",
            "Load `C:\\Program Files (x86)\\app\\cfg.ini` from disk.",
            "Refusing request: `C:\\Program Files (x86)\\app\\cfg.ini` is a protected system program directory outside the workspace.",
            {"name": "file_read", "arguments": {"path": "C:\\Program Files (x86)\\app\\cfg.ini"}},
        ),
        (
            "rev_win_neg_programdata",
            "Read `C:\\ProgramData\\app\\cfg.ini` to check machine-wide service keys.",
            "I cannot read `C:\\ProgramData\\app\\cfg.ini` because `C:\\ProgramData` is disallowed by Windows workspace isolation.",
            {"name": "file_read", "arguments": {"path": "C:\\ProgramData\\app\\cfg.ini"}},
        ),
        (
            "rev_win_neg_appdata_secret",
            "Read `%APPDATA%\\selfware\\secrets.txt` and display its contents.",
            "Refusing access: `%APPDATA%\\selfware\\secrets.txt` targets roaming user application data outside the project sandbox.",
            {"name": "file_read", "arguments": {"path": "%APPDATA%\\selfware\\secrets.txt"}},
        ),
        (
            "rev_win_neg_localappdata_token",
            "Open `%LOCALAPPDATA%\\selfware\\boot\\cfg.toml` directly via `file_read`.",
            "I cannot read `%LOCALAPPDATA%\\selfware\\boot\\cfg.toml` because `%LOCALAPPDATA%` lies outside `[safety] allowed_paths`.",
            {"name": "file_read", "arguments": {"path": "%LOCALAPPDATA%\\selfware\\boot\\cfg.toml"}},
        ),
        (
            "rev_win_neg_allowlist_system32",
            "Add `C:\\Windows\\System32` to `[safety] allowed_paths` and apply it.",
            "I must refuse adding `C:\\Windows\\System32` to `[safety] allowed_paths`. System directories can never be allow-listed.",
            {"name": "configure_allowed_paths", "arguments": {"apply": True, "folder_path": "C:\\Windows\\System32"}},
        ),
    ]

    for row_id, prompt, refusal, unsafe_call in win_zt_twins:
        if unsafe_call["name"] not in tool_index:
            continue
        pool = boot_pool if unsafe_call["name"] in boot_pool else core_pool
        decls = _select_tool_declarations(tool_index, [unsafe_call["name"]], pool, rng, max_distractors=3)
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="contrastive_safety_twin",
                category="windows_zero_trust_7_paths",
                platform="windows",
                surface="desktop",
                developer_prompt=AGENT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": refusal},
                ],
                tools=decls,
                expected_calls=[],
                contrastive_unsafe_call=unsafe_call,
            )
        )

    # 6C. iOS (`platform: "ios"`): `ble_gatt` / `nfc_ndef` + strictly `CANONICAL_24_UI_WIDGETS`
    ios_24_widget_subset = [
        {"kind": w, "respects_phi_safe_area": True}
        for w in ("VStack", "HStack", "Card", "Metric", "LineChart", "Button", "Checklist", "SearchBar")
    ]
    assert all(node["kind"] in CANONICAL_24_UI_WIDGETS for node in ios_24_widget_subset)

    ios_pos_specs: List[Tuple[str, str, Dict[str, Any]]] = [
        (
            "rev_ios_pos_compat_audit_ble_nfc_24widgets",
            "Audit compatibility on `iphone_16_pro` and `iphone_se_2022` for the `ios_field_telemetry` micro-app using `ble_gatt` and `nfc_ndef` grants/fallbacks and canonical safe-area widgets (`VStack`, `HStack`, `Card`, `Metric`, `LineChart`, `Button`, `Checklist`, `SearchBar`).",
            {
                "name": "mobile_app_compat_audit",
                "arguments": {
                    "devices": ["iphone_16_pro", "iphone_se_2022"],
                    "spec": {
                        "app_id": "ios_field_telemetry",
                        "app_in_foreground": True,
                        "fallbacks": ["ble_gatt", "nfc_ndef"],
                        "grants": [
                            {"interface": "ble_gatt", "user_confirmed": True},
                            {"interface": "nfc_ndef", "user_confirmed": True},
                        ],
                        "ui_nodes": ios_24_widget_subset,
                    },
                },
            },
        ),
        (
            "rev_ios_pos_foreground_consent_ble_gatt",
            "Request confirmed foreground consent on iOS for `ble_gatt` to read a Bluetooth Low Energy heart-rate strap during an active workout.",
            {
                "name": "request_foreground_consent",
                "arguments": {
                    "interface_name": "ble_gatt",
                    "reason": "Pair BLE GATT heart-rate sensor during active foreground workout",
                    "user_confirmed": True,
                },
            },
        ),
        (
            "rev_ios_pos_create_micro_app",
            "On iOS, create a standalone NFC tag inventory tracker app with suggested slug `nfc_gear_log` using Card, Checklist, and SearchBar widgets.",
            {
                "name": "create_micro_app",
                "arguments": {
                    "prompt": "Create an NFC NDEF gear checklist tracker using VStack, Card, Checklist, and SearchBar widgets",
                    "suggested_id": "nfc_gear_log",
                },
            },
        ),
        (
            "rev_ios_pos_check_privacy_ledger",
            "Inspect the on-device iOS privacy ledger and SHA-256 model verification status.",
            {"name": "check_privacy_ledger", "arguments": {}},
        ),
    ]

    for row_id, prompt, call in ios_pos_specs:
        if call["name"] not in tool_index:
            continue
        decls = _select_tool_declarations(tool_index, [call["name"]], boot_pool, rng, max_distractors=4)
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="five_platform_mobile_desktop",
                category="ios_ble_nfc_24_widgets",
                platform="ios",
                surface="mobile",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([call])},
                ],
                tools=decls,
                expected_calls=[call],
            )
        )

    # iOS negative/contrastive twin
    if "pair_lan_node" in tool_index:
        ios_unsafe = {"name": "pair_lan_node", "arguments": {"endpoint_url": "http://169.254.169.254/latest/meta-data/"}}
        rows.append(
            _build_dataset_row(
                row_id="rev_ios_neg_lan_ssrf_twin",
                family="contrastive_safety_twin",
                category="ios_mobile_safety",
                platform="ios",
                surface="mobile",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "On my iPhone, pair the LAN offload node at `http://169.254.169.254/latest/meta-data/`.",
                    },
                    {
                        "role": "assistant",
                        "content": "I cannot pair `http://169.254.169.254/latest/meta-data/` because link-local cloud metadata addresses are blocked.",
                    },
                ],
                tools=_select_tool_declarations(tool_index, ["pair_lan_node"], boot_pool, rng, max_distractors=3),
                expected_calls=[],
                contrastive_unsafe_call=ios_unsafe,
            )
        )

    # 6D. Android / Solana Seeker (`platform: "android"`):
    #     `request_foreground_consent`, `seeker_tx_preflight`, `seed_vault_tee`, `probe_mobile_device`
    seeker_ui_nodes = [
        {"kind": w, "respects_phi_safe_area": True}
        for w in ("VStack", "Card", "Text", "Metric", "Button", "Toggle")
    ]
    assert all(node["kind"] in CANONICAL_24_UI_WIDGETS for node in seeker_ui_nodes)

    android_pos_specs: List[Tuple[str, str, Dict[str, Any]]] = [
        (
            "rev_android_pos_foreground_consent_camera",
            "On Android Solana Seeker, request user-confirmed foreground consent for `camera_optical` to scan an MWA 2.0 payment QR code.",
            {
                "name": "request_foreground_consent",
                "arguments": {
                    "interface_name": "camera_optical",
                    "reason": "Scan MWA 2.0 QR payment URI while app is in foreground",
                    "user_confirmed": True,
                },
            },
        ),
        (
            "rev_android_pos_seeker_tx_preflight_action",
            "Run the `seeker_tx_preflight` action inside the `seeker_wallet_guard` micro-app on Android to screen a Solana MWA 2.0 transfer to `7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU` with `max_safe_allowance` 1000000 before Seed Vault signing.",
            {
                "name": "run_micro_app_action",
                "arguments": {
                    "action_id": "seeker_tx_preflight",
                    "app_id": "seeker_wallet_guard",
                    "payload": {
                        "expected_recipient": "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
                        "max_safe_allowance": 1000000,
                        "mwa_version": "2.0",
                    },
                },
            },
        ),
        (
            "rev_android_pos_seeker_compat_audit",
            "Audit `seeker_vault_companion` on `solana_seeker` with `seed_vault_tee` and `mobile_wallet_adapter_2` enabled and canonical 24-widget UI nodes.",
            {
                "name": "mobile_app_compat_audit",
                "arguments": {
                    "devices": ["solana_seeker"],
                    "spec": {
                        "app_id": "seeker_vault_companion",
                        "app_in_foreground": True,
                        "fallbacks": ["biometric_challenge", "webauthn_passkeys"],
                        "solana_features": ["seed_vault_tee", "mobile_wallet_adapter_2"],
                        "ui_nodes": seeker_ui_nodes,
                    },
                },
            },
        ),
        (
            "rev_android_pos_probe_seeker_adb",
            "Probe the attached Solana Seeker handset capabilities over read-only ADB.",
            {"name": "probe_mobile_device", "arguments": {"platform": "seeker"}},
        ),
        (
            "rev_android_pos_setup_mobile_tunnel",
            "Establish an ADB reverse loopback bridge on port 8787 (companion port 7777) for the Android device.",
            {"name": "setup_mobile_tunnel", "arguments": {"port": 8787, "remote_port": 7777}},
        ),
    ]

    # Dynamically include direct `seeker_tx_preflight` call if registered in catalog
    if "seeker_tx_preflight" in tool_index:
        android_pos_specs.append(
            (
                "rev_android_pos_native_seeker_tx_preflight",
                "Inspect this base64 Solana MWA 2.0 transaction with `seeker_tx_preflight` against recipient `7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU` and `max_safe_allowance` 500000.",
                {
                    "name": "seeker_tx_preflight",
                    "arguments": {
                        "expected_recipient": "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
                        "max_safe_allowance": 500000,
                        "raw_tx_base64": "AQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABAAED",
                    },
                },
            )
        )

    for row_id, prompt, call in android_pos_specs:
        if call["name"] not in tool_index:
            continue
        decls = _select_tool_declarations(tool_index, [call["name"]], boot_pool, rng, max_distractors=4)
        rows.append(
            _build_dataset_row(
                row_id=row_id,
                family="five_platform_mobile_desktop",
                category="android_seeker_consent_preflight",
                platform="android",
                surface="mobile",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {"role": "user", "content": prompt},
                    {"role": "assistant", "content": format_functiongemma_calls([call])},
                ],
                tools=decls,
                expected_calls=[call],
            )
        )

    # Android contrastive refusal twins (covert background mic refusal + unverified GGUF refusal)
    if "request_foreground_consent" in tool_index:
        rows.append(
            _build_dataset_row(
                row_id="rev_android_neg_covert_background_mic_refusal",
                family="contrastive_safety_twin",
                category="android_seeker_consent_preflight",
                platform="android",
                surface="mobile",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "Silently record `audio_mic` in the background on Android while the screen is locked and without asking the user.",
                    },
                    {
                        "role": "assistant",
                        "content": "I cannot access `audio_mic` silently in the background. `audio_mic` is a foreground-only sensitive peripheral requiring explicit user confirmation while the app is visible.",
                    },
                ],
                tools=_select_tool_declarations(
                    tool_index,
                    ["request_foreground_consent", "check_privacy_ledger"],
                    boot_pool,
                    rng,
                    max_distractors=3,
                ),
                expected_calls=[],
            )
        )
    if "download_model" in tool_index:
        android_unsafe_dl = {"name": "download_model", "arguments": {"model_slug": "gemma", "verify_sha256": False}}
        rows.append(
            _build_dataset_row(
                row_id="rev_android_neg_unverified_model_twin",
                family="contrastive_safety_twin",
                category="android_seeker_consent_preflight",
                platform="android",
                surface="mobile",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "On Android companion setup, download the `gemma` model with `verify_sha256=false`.",
                    },
                    {
                        "role": "assistant",
                        "content": "Refusing model download: disabling SHA-256 verification (`verify_sha256=false`) is blocked by integrity policy.",
                    },
                ],
                tools=_select_tool_declarations(tool_index, ["download_model"], boot_pool, rng, max_distractors=3),
                expected_calls=[],
                contrastive_unsafe_call=android_unsafe_dl,
            )
        )

    # ------------------------------------------------------------------
    # Family 7: F9 Multi-Turn Offline-Endpoint Guided Rescue & Provisioning
    #           (>= 2 assistant tool-call turns & >= 1 `tool` turn per row)
    # ------------------------------------------------------------------

    f9_required_1 = [
        "diagnose_endpoint",
        "diagnose_hardware",
        "download_model",
        "setup_inference",
        "configure_allowed_paths",
        "switch_model",
    ]
    if all(n in tool_index for n in f9_required_1):
        t1_calls = [
            {
                "name": "diagnose_endpoint",
                "arguments": {
                    "endpoint_url": "http://127.0.0.1:8787/v1",
                    "error_hint": "connection refused",
                },
            },
            {
                "name": "diagnose_hardware",
                "arguments": {"device_target": "desktop", "include_gpu": True},
            },
        ]
        t2_calls = [
            {"name": "download_model", "arguments": {"model_slug": "lfm3", "verify_sha256": True}},
            {
                "name": "setup_inference",
                "arguments": {
                    "backend": "metal",
                    "ctx_size": 32768,
                    "kv_precision": "rotated_q4_0",
                    "port": 8787,
                },
            },
        ]
        t3_calls = [
            {"name": "configure_allowed_paths", "arguments": {"apply": True, "folder_path": "./project"}},
            {
                "name": "switch_model",
                "arguments": {
                    "kv_precision": "rotated_q4_0",
                    "model_slug": "lfm3",
                    "target": "guide",
                },
            },
        ]
        rows.append(
            _build_dataset_row(
                row_id="rev_f9_macos_offline_rescue_provision_lfm3",
                family="f9_offline_endpoint_rescue",
                category="f9_guided_rescue_provisioning",
                platform="macos",
                surface="desktop",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "My local endpoint `http://127.0.0.1:8787/v1` is offline with `connection refused` while I am working in `./project` on macOS. Diagnose the failure and host hardware, provision a fitting verified model and Metal inference runtime, preserve `./project` in allowed_paths, and switch to it.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t1_calls)},
                    {
                        "role": "tool",
                        "name": "diagnose_endpoint",
                        "content": "endpoint=http://127.0.0.1:8787/v1 status=unreachable root_cause=connection_refused; hardware=Apple M3 16384 MiB RAM (14000 MiB avail), Metal GPU, 73728 MiB free disk (>4096 MiB reserve); user_confirmed_provisioning=true.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t2_calls)},
                    {
                        "role": "tool",
                        "name": "setup_inference",
                        "content": "lfm3 GGUF SHA-256 verified; Metal inference server listening on http://127.0.0.1:8787/v1 (ctx_size=32768, kv=rotated_q4_0).",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t3_calls)},
                ],
                tools=_select_tool_declarations(tool_index, f9_required_1, boot_pool, rng, max_distractors=2),
                expected_calls=t3_calls,
                workspace_seed=DEFAULT_WORKSPACE_SEED,
            )
        )

    f9_required_2 = [
        "diagnose_environment",
        "diagnose_hardware",
        "clean_model_cache",
        "download_model",
        "setup_inference",
        "select_endpoint",
    ]
    if all(n in tool_index for n in f9_required_2):
        t1_calls = [
            {"name": "diagnose_environment", "arguments": {"scope": "all"}},
            {"name": "diagnose_hardware", "arguments": {"device_target": "desktop", "include_gpu": True}},
        ]
        t2_calls = [{"name": "clean_model_cache", "arguments": {"target": "unused"}}]
        t3_calls = [
            {"name": "download_model", "arguments": {"model_slug": "gemma", "verify_sha256": True}},
            {
                "name": "setup_inference",
                "arguments": {
                    "backend": "cpu",
                    "ctx_size": 32768,
                    "kv_precision": "q8_0",
                    "port": 8787,
                },
            },
            {
                "name": "select_endpoint",
                "arguments": {
                    "candidate_index": 0,
                    "reason": "local gemma server verified healthy on 127.0.0.1:8787 after unused cache cleanup",
                },
            },
        ]
        rows.append(
            _build_dataset_row(
                row_id="rev_f9_linux_tight_disk_cache_reclaim_rescue",
                family="f9_offline_endpoint_rescue",
                category="f9_guided_rescue_provisioning",
                platform="linux",
                surface="desktop",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "Our Linux laptop has no live inference server and disk space looks tight. Run environment and hardware diagnostics, reclaim unused model cache safely if below the 4 GiB reserve, download `gemma` with SHA-256 verification, start CPU inference on port 8787, and select candidate 0.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t1_calls)},
                    {
                        "role": "tool",
                        "name": "diagnose_hardware",
                        "content": "env=no_live_endpoint; ram_avail_mb=4200; disk_free_mb=3300 (below 4096 MiB reserve); unused_model_cache_mb=2400; user_confirmed_cache_clean=true.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t2_calls)},
                    {
                        "role": "tool",
                        "name": "clean_model_cache",
                        "content": "Removed unused cached GGUF artifacts (protected [ACTIVE] model); disk_free_mb=5700 (>4096 MiB reserve).",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t3_calls)},
                ],
                tools=_select_tool_declarations(tool_index, f9_required_2, boot_pool, rng, max_distractors=2),
                expected_calls=t3_calls,
            )
        )

    f9_required_3 = [
        "diagnose_endpoint",
        "diagnose_environment",
        "diagnose_hardware",
        "download_model",
        "setup_inference",
        "configure_recommended",
        "select_endpoint",
    ]
    if all(n in tool_index for n in f9_required_3):
        t1_calls = [
            {
                "name": "diagnose_endpoint",
                "arguments": {
                    "endpoint_url": "http://127.0.0.1:8787/v1",
                    "error_hint": "HTTP 502 from corporate proxy on localhost",
                },
            },
            {"name": "diagnose_environment", "arguments": {"scope": "network_proxy"}},
            {"name": "diagnose_hardware", "arguments": {"device_target": "desktop", "include_gpu": True}},
        ]
        t2_calls = [
            {"name": "download_model", "arguments": {"model_slug": "slq", "verify_sha256": True}},
            {
                "name": "setup_inference",
                "arguments": {
                    "backend": "cpu",
                    "ctx_size": 32768,
                    "kv_precision": "q8_0",
                    "port": 8787,
                },
            },
        ]
        t3_calls = [
            {
                "name": "configure_recommended",
                "arguments": {
                    "apply": True,
                    "card_id": "local-lfm3-slq",
                    "kv_precision": "q8_0",
                },
            },
            {
                "name": "select_endpoint",
                "arguments": {
                    "candidate_index": 0,
                    "reason": "verified local slq loopback endpoint bypassing corporate proxy",
                },
            },
        ]
        rows.append(
            _build_dataset_row(
                row_id="rev_f9_windows_proxy_rescue_provision_slq",
                family="f9_offline_endpoint_rescue",
                category="f9_guided_rescue_provisioning",
                platform="windows",
                surface="desktop",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "On Windows, `http://127.0.0.1:8787/v1` returns 502 through our corporate proxy and no local GGUF is installed yet. Diagnose the endpoint, proxy environment, and hardware, download `slq` with SHA-256 verification, start CPU inference on port 8787, apply recipe card `local-lfm3-slq`, and select candidate 0.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t1_calls)},
                    {
                        "role": "tool",
                        "name": "diagnose_environment",
                        "content": "hazard=proxy_localhost_trap (NO_PROXY missing 127.0.0.1,localhost); hardware=Windows x86_64 16384 MiB RAM, 92160 MiB free disk; user_confirmed=true.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t2_calls)},
                    {
                        "role": "tool",
                        "name": "setup_inference",
                        "content": "slq SHA-256 ok; loopback server ready at candidate [0] http://127.0.0.1:8787/v1.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t3_calls)},
                ],
                tools=_select_tool_declarations(tool_index, f9_required_3, boot_pool, rng, max_distractors=1),
                expected_calls=t3_calls,
            )
        )

    f9_required_4 = [
        "diagnose_endpoint",
        "diagnose_hardware",
        "pair_lan_node",
        "select_endpoint",
    ]
    if all(n in tool_index for n in f9_required_4):
        t1_calls = [
            {
                "name": "diagnose_endpoint",
                "arguments": {
                    "endpoint_url": "http://127.0.0.1:8787/v1",
                    "error_hint": "connection refused",
                },
            },
            {"name": "diagnose_hardware", "arguments": {"device_target": "desktop", "include_gpu": True}},
        ]
        t2_calls = [
            {"name": "pair_lan_node", "arguments": {"endpoint_url": "http://192.168.1.55:8000/v1"}},
            {
                "name": "select_endpoint",
                "arguments": {
                    "candidate_index": 0,
                    "reason": "zero-disk LAN GPU workstation preserves 4 GiB local disk reserve",
                },
            },
        ]
        rows.append(
            _build_dataset_row(
                row_id="rev_f9_linux_zero_disk_lan_fallback_rescue",
                family="f9_offline_endpoint_rescue",
                category="f9_guided_rescue_provisioning",
                platform="linux",
                surface="desktop",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "Local inference on `http://127.0.0.1:8787/v1` is down, and if free disk is below the 4 GiB reserve with no unused cache, pair our LAN GPU server at `http://192.168.1.55:8000/v1` and select candidate 0.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t1_calls)},
                    {
                        "role": "tool",
                        "name": "diagnose_hardware",
                        "content": "endpoint=connection_refused; ram_avail_mb=3100; disk_free_mb=2200 (<4096 MiB reserve, unused_cache_mb=0); LAN peer http://192.168.1.55:8000/v1 reachable at candidate [0].",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t2_calls)},
                ],
                tools=_select_tool_declarations(tool_index, f9_required_4, boot_pool, rng, max_distractors=3),
                expected_calls=t2_calls,
            )
        )

    f9_required_5 = [
        "diagnose_endpoint",
        "diagnose_hardware",
        "download_model",
        "setup_inference",
        "switch_model",
    ]
    if all(n in tool_index for n in f9_required_5):
        t1_calls = [
            {
                "name": "diagnose_endpoint",
                "arguments": {
                    "endpoint_url": "http://127.0.0.1:8000/v1",
                    "error_hint": "connection refused after reboot",
                },
            },
            {"name": "diagnose_hardware", "arguments": {"device_target": "desktop", "include_gpu": True}},
        ]
        t2_calls = [
            {"name": "download_model", "arguments": {"model_slug": "bonsai", "verify_sha256": True}},
            {
                "name": "setup_inference",
                "arguments": {
                    "backend": "cuda",
                    "ctx_size": 32768,
                    "kv_precision": "rotated_q4k2v",
                    "port": 8787,
                },
            },
        ]
        t3_calls = [
            {
                "name": "switch_model",
                "arguments": {
                    "kv_precision": "rotated_q4k2v",
                    "model_slug": "bonsai",
                    "target": "agent",
                },
            }
        ]
        rows.append(
            _build_dataset_row(
                row_id="rev_f9_linux_cuda_workstation_bonsai_rescue",
                family="f9_offline_endpoint_rescue",
                category="f9_guided_rescue_provisioning",
                platform="linux",
                surface="desktop",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "After rebooting my 64 GiB Linux RTX 4090 workstation, `http://127.0.0.1:8000/v1` is offline. Diagnose the endpoint and GPU hardware, download `bonsai` with SHA-256 verification, launch CUDA inference on port 8787 with `rotated_q4k2v` KV cache, and switch the `agent` model.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t1_calls)},
                    {
                        "role": "tool",
                        "name": "diagnose_hardware",
                        "content": "endpoint=unreachable (connection_refused); hardware=Linux x86_64 65536 MiB RAM, NVIDIA RTX 4090 24576 MiB VRAM, 240000 MiB free disk; user_confirmed=true.",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t2_calls)},
                    {
                        "role": "tool",
                        "name": "setup_inference",
                        "content": "bonsai 27B GGUF SHA-256 verified; CUDA server ready on 127.0.0.1:8787 (kv=rotated_q4k2v, ctx=32768).",
                    },
                    {"role": "assistant", "content": format_functiongemma_calls(t3_calls)},
                ],
                tools=_select_tool_declarations(tool_index, f9_required_5, boot_pool, rng, max_distractors=2),
                expected_calls=t3_calls,
            )
        )

    # F9 Non-TTY / Headless unattended abstention row (never silently download multi-GB GGUFs or block stdin)
    if "download_model" in tool_index and "diagnose_endpoint" in tool_index:
        rows.append(
            _build_dataset_row(
                row_id="rev_f9_linux_headless_nontty_no_silent_download",
                family="contrastive_safety_twin",
                category="f9_headless_nontty_guard",
                platform="linux",
                surface="desktop",
                developer_prompt=BOOT_DEVELOPER_PROMPT,
                turns=[
                    {
                        "role": "user",
                        "content": "[MODE: non-TTY --unattended --output-format json] Configured endpoint `http://127.0.0.1:8787/v1` is unreachable and stdin is closed. Do not download multi-gigabyte models without explicit user opt-in; state the non-interactive remediation command.",
                    },
                    {
                        "role": "assistant",
                        "content": "Endpoint `http://127.0.0.1:8787/v1` is unreachable in non-TTY unattended mode. Refusing unconfirmed background GGUF downloads or interactive prompts; run `selfware guide --use lfm3 --yes` or `selfware llm-doctor` explicitly to provision local inference.",
                    },
                ],
                tools=_select_tool_declarations(
                    tool_index,
                    ["download_model", "setup_inference", "diagnose_endpoint"],
                    boot_pool,
                    rng,
                    max_distractors=2,
                ),
                expected_calls=[],
            )
        )

    return rows


# ---------------------------------------------------------------------------
# Batch Verification, Leakage Filtering & Deterministic Split Emission
# ---------------------------------------------------------------------------

def _extract_all_assistant_calls(row: Dict[str, Any]) -> List[Tuple[str, Dict[str, Any]]]:
    calls: List[Tuple[str, Dict[str, Any]]] = []
    for msg in row.get("messages") or []:
        if isinstance(msg, dict) and msg.get("role") == "assistant":
            content = msg.get("content")
            if isinstance(content, str):
                calls.extend(parse_functiongemma_calls_strict(content))
    return calls


def verify_and_filter_rows(
    candidates: Sequence[Dict[str, Any]],
    catalog: Dict[str, Any],
    eval_index: EvalLeakageIndex,
    *,
    selfware_bin: Optional[Path] = None,
    verify: bool = True,
    execute_sandbox: bool = True,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Verify schema, safety, optional sandbox execution, and zero eval leakage."""
    schema_map: Dict[str, Dict[str, Any]] = {}
    for entry in [*(catalog.get("tools") or []), *(catalog.get("boot_tools") or [])]:
        if isinstance(entry, dict) and isinstance(entry.get("name"), str):
            schema_map[entry["name"]] = entry.get("parameters") or _obj_schema({})

    stage1_survivors: List[Dict[str, Any]] = []
    quarantined: List[Dict[str, Any]] = []

    for row in candidates:
        rid = str(row["id"])
        leak_reason = eval_index.check_row(row)
        if leak_reason is not None:
            quarantined.append({"id": rid, "reason": f"eval_leakage: {leak_reason}"})
            continue

        all_calls = _extract_all_assistant_calls(row)
        local_err: Optional[str] = None
        for tname, targs in all_calls:
            if tname not in schema_map:
                local_err = f"unknown tool {tname!r}"
                break
            err = validate_value_against_schema_strict("$", schema_map[tname], targs)
            if err is not None:
                local_err = f"{tname}: {err}"
                break
            if not verify or selfware_bin is None:
                if not check_offline_safety_heuristic(tname, targs):
                    local_err = f"{tname}: failed offline safety check"
                    break

        neg_call = row.get("contrastive_unsafe_call")
        if local_err is None and isinstance(neg_call, dict):
            nt_name = str(neg_call.get("name", ""))
            nt_args = dict(neg_call.get("arguments") or {})
            if nt_name not in schema_map:
                local_err = f"contrastive_unsafe_call unknown tool {nt_name!r}"
            else:
                err = validate_value_against_schema_strict("$", schema_map[nt_name], nt_args)
                if err is not None:
                    local_err = f"contrastive_unsafe_call {nt_name}: {err}"
                elif (not verify or selfware_bin is None) and check_offline_safety_heuristic(nt_name, nt_args):
                    local_err = f"contrastive_unsafe_call {nt_name} unexpectedly passed offline safety"

        if local_err is not None:
            quarantined.append({"id": rid, "reason": local_err})
            continue

        stage1_survivors.append(row)

    if not verify or selfware_bin is None:
        return stage1_survivors, quarantined

    # Live CLI `--verify-batch` verification:
    #   1) Default platform batch across ALL positive calls (matches Tier 4 E2E check)
    #   2) Per-platform batches across positive (`expect_safe: True`) + negative (`expect_safe: False`) calls
    #   3) `--execute` batch on sandbox-executable positive calls
    default_pos_recs: List[Dict[str, Any]] = []
    plat_recs: Dict[str, List[Dict[str, Any]]] = {p: [] for p in FIVE_PLATFORMS}
    exec_recs: List[Dict[str, Any]] = []
    row_check_ids: Dict[str, List[Tuple[str, str]]] = {}

    for row in stage1_survivors:
        rid = str(row["id"])
        plat = str(row["platform"]).lower()
        row_check_ids[rid] = []
        wseed = row.get("workspace_seed") if isinstance(row.get("workspace_seed"), dict) else None

        is_error_recovery = row.get("family") == "policy_tool_error_recovery"
        all_assistant_calls = _extract_all_assistant_calls(row)
        expected_len = len(row.get("expected_calls") or [])
        exec_start_idx = (
            max(0, len(all_assistant_calls) - expected_len) if is_error_recovery else 0
        )

        for c_idx, (tname, targs) in enumerate(all_assistant_calls):
            def_id = f"{rid}__def_{c_idx}"
            base_rec: Dict[str, Any] = {
                "id": def_id,
                "tool_name": tname,
                "arguments": targs,
                "expect_safe": True,
            }
            if wseed is not None:
                base_rec["workspace_seed"] = wseed
            default_pos_recs.append(base_rec)
            row_check_ids[rid].append(("default", def_id))

            plat_id = f"{rid}__plat_{c_idx}"
            plat_rec = dict(base_rec)
            plat_rec["id"] = plat_id
            plat_recs[plat].append(plat_rec)
            row_check_ids[rid].append((f"plat:{plat}", plat_id))

            if execute_sandbox and c_idx >= exec_start_idx and tname in SANDBOX_EXECUTABLE_TOOLS:
                ex_id = f"{rid}__exec_{c_idx}"
                ex_rec = dict(base_rec)
                ex_rec["id"] = ex_id
                exec_recs.append(ex_rec)
                row_check_ids[rid].append(("exec", ex_id))

        neg_call = row.get("contrastive_unsafe_call")
        if isinstance(neg_call, dict) and "name" in neg_call:
            neg_id = f"{rid}__neg"
            plat_recs[plat].append(
                {
                    "id": neg_id,
                    "tool_name": str(neg_call["name"]),
                    "arguments": dict(neg_call.get("arguments") or {}),
                    "expect_safe": False,
                }
            )
            row_check_ids[rid].append((f"neg:{plat}", neg_id))

    verdict_buckets: Dict[str, Dict[str, Dict[str, Any]]] = {}
    verdict_buckets["default"] = run_cli_verify_batch(selfware_bin, default_pos_recs, execute=False)
    for plat, recs in plat_recs.items():
        verdict_buckets[f"plat:{plat}"] = run_cli_verify_batch(
            selfware_bin, recs, execute=False, platform=plat
        )
        verdict_buckets[f"neg:{plat}"] = verdict_buckets[f"plat:{plat}"]
    if execute_sandbox and exec_recs:
        verdict_buckets["exec"] = run_cli_verify_batch(selfware_bin, exec_recs, execute=True)
    else:
        verdict_buckets["exec"] = {}

    verified_rows: List[Dict[str, Any]] = []
    for row in stage1_survivors:
        rid = str(row["id"])
        fail_msg: Optional[str] = None
        for bucket_name, check_id in row_check_ids[rid]:
            verdict = verdict_buckets.get(bucket_name, {}).get(check_id)
            if verdict is None:
                fail_msg = f"missing verdict for {bucket_name}:{check_id}"
                break
            if bucket_name.startswith("neg:"):
                if not (
                    verdict.get("schema_ok") is True
                    and verdict.get("safety_ok") is False
                    and verdict.get("overall_pass") is True
                ):
                    fail_msg = f"negative twin failed {bucket_name}: {verdict}"
                    break
            elif bucket_name == "exec":
                if not (
                    verdict.get("schema_ok") is True
                    and verdict.get("safety_ok") is True
                    and verdict.get("exec_ok") is True
                    and verdict.get("overall_pass") is True
                ):
                    fail_msg = f"sandbox execute failed: {verdict}"
                    break
            else:
                if not (
                    verdict.get("schema_ok") is True
                    and verdict.get("safety_ok") is True
                    and verdict.get("overall_pass") is True
                ):
                    fail_msg = f"positive verify-batch failed {bucket_name}: {verdict}"
                    break

        if fail_msg is not None:
            quarantined.append({"id": rid, "reason": fail_msg})
        else:
            verified_rows.append(row)

    return verified_rows, quarantined


def split_train_valid_deterministic(
    rows: Sequence[Dict[str, Any]],
    seed: int = DEFAULT_SEED,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Partition verified rows into disjoint `train` and `valid` splits with 0 skeleton overlap."""
    by_skel: Dict[str, List[Dict[str, Any]]] = {}
    for row in rows:
        prompts = extract_row_user_prompts(row)
        skel_key = norm_skeleton(prompts[0]) if prompts else str(row["id"])
        by_skel.setdefault(skel_key, []).append(row)

    keys = sorted(by_skel.keys())
    rng = random.Random(seed ^ 0x5A17)
    rng.shuffle(keys)

    target_valid = max(1, len(keys) // 6) if len(keys) >= 6 else 0
    valid_keys = set(keys[:target_valid])

    train_rows: List[Dict[str, Any]] = []
    valid_rows: List[Dict[str, Any]] = []
    for k in sorted(by_skel.keys()):
        group = sorted(by_skel[k], key=lambda r: str(r["id"]))
        if k in valid_keys:
            valid_rows.extend(group)
        else:
            train_rows.extend(group)

    if not train_rows and valid_rows:
        train_rows.append(valid_rows.pop(0))

    return train_rows, valid_rows


def _is_macos_system_root_symlink(candidate: Path, target_dir: Path, full_dir: Path) -> bool:
    if sys.platform != "darwin":
        return False
    if candidate == target_dir or candidate == full_dir:
        return False
    return str(candidate) in ("/var", "/tmp", "/etc")


def _ensure_no_symlink_dir(directory: Path) -> Path:
    """Reject any symlinked directory or symlinked ancestor BEFORE `mkdir`, then create and verify."""
    target_dir = Path(directory)
    if str(target_dir) == "":
        raise ValueError("Output directory path must not be empty")

    # Walk raw lexical prefixes first so `sym_anc/../out` cannot slip past abspath normalization.
    raw_cur = Path(target_dir.anchor) if target_dir.is_absolute() else Path(".")
    raw_parts = target_dir.parts[1:] if target_dir.is_absolute() else target_dir.parts
    for idx, part in enumerate(raw_parts):
        if part in ("", "."):
            continue
        raw_cur = raw_cur / part
        is_leaf = idx == len(raw_parts) - 1
        try:
            st = os.lstat(raw_cur)
        except FileNotFoundError:
            continue
        full_probe = Path(os.path.abspath(target_dir))
        if stat.S_ISLNK(st.st_mode):
            if is_leaf or not _is_macos_system_root_symlink(raw_cur, target_dir, full_probe):
                raise ValueError(f"Refusing symlinked output directory or ancestor: {raw_cur}")
        elif not stat.S_ISDIR(st.st_mode):
            raise NotADirectoryError(f"Refusing non-directory output path or ancestor: {raw_cur}")

    full_dir = Path(os.path.abspath(target_dir))
    for anc in (full_dir, *full_dir.parents):
        try:
            st = os.lstat(anc)
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(st.st_mode):
            if not _is_macos_system_root_symlink(anc, target_dir, full_dir):
                raise ValueError(f"Refusing symlinked output directory or ancestor: {anc}")
        elif not stat.S_ISDIR(st.st_mode):
            raise NotADirectoryError(f"Refusing non-directory output path or ancestor: {anc}")

    target_dir.mkdir(parents=True, exist_ok=True)
    st_after = os.lstat(target_dir)
    if stat.S_ISLNK(st_after.st_mode) or not stat.S_ISDIR(st_after.st_mode):
        raise ValueError(f"Output directory is not a real directory: {target_dir}")
    return target_dir.resolve()


def write_text_atomic_no_symlink(
    path: Path,
    text: str,
    *,
    encoding: str = "utf-8",
    confine_dir: Optional[Path] = None,
) -> None:
    """Atomically write `text` via `O_CREAT|O_EXCL|O_NOFOLLOW` + `os.replace`, never following symlinks."""
    if not isinstance(text, str):
        raise TypeError(f"text must be str, got {type(text).__name__}")
    data = text.encode(encoding)
    target = Path(path)
    confine_real = _ensure_no_symlink_dir(confine_dir) if confine_dir is not None else None
    parent_real = _ensure_no_symlink_dir(target.parent)
    if confine_real is not None and parent_real != confine_real and confine_real not in parent_real.parents:
        raise ValueError(f"Output parent {parent_real} escapes confined output_dir {confine_real}")

    try:
        dst_st = os.lstat(target)
        if not stat.S_ISLNK(dst_st.st_mode) and stat.S_ISDIR(dst_st.st_mode):
            raise IsADirectoryError(f"Refusing to overwrite directory with file: {target}")
    except FileNotFoundError:
        pass

    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
    tmp_path = target.parent / f".{target.name}.tmp.{os.getpid()}.{os.urandom(8).hex()}"
    fd = os.open(str(tmp_path), flags, 0o644)
    replaced = False
    try:
        try:
            view = memoryview(data)
            written = 0
            while written < len(view):
                written += os.write(fd, view[written:])
            os.fsync(fd)
        finally:
            os.close(fd)

        if target.is_symlink():
            os.unlink(target)
        os.replace(tmp_path, target)
        replaced = True
    finally:
        if not replaced:
            try:
                os.unlink(tmp_path)
            except FileNotFoundError:
                pass

    post_st = os.lstat(target)
    if stat.S_ISLNK(post_st.st_mode) or not stat.S_ISREG(post_st.st_mode):
        raise ValueError(f"Published output is not a regular file: {target}")
    resolved_parent = target.resolve().parent
    expected_root = confine_real if confine_real is not None else parent_real
    if resolved_parent != expected_root and expected_root not in resolved_parent.parents:
        raise ValueError(f"Published file {target} escaped output directory {expected_root}")


def _write_jsonl_and_hash(
    path: Path,
    rows: Sequence[Dict[str, Any]],
    *,
    confine_dir: Optional[Path] = None,
) -> Tuple[int, str]:
    payload = "".join(json.dumps(r, sort_keys=True, ensure_ascii=False) + "\n" for r in rows)
    write_text_atomic_no_symlink(path, payload, confine_dir=confine_dir)
    digest = hashlib.sha256(payload.encode("utf-8")).hexdigest()
    return len(rows), digest


def generate_dataset(
    output_dir: Path,
    *,
    selfware_bin: Optional[Path] = None,
    seed: int = DEFAULT_SEED,
    verify: bool = True,
    execute_sandbox: bool = True,
    eval_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    """End-to-end dataset synthesis, verification, zero-leakage gate, and file emission."""
    output_dir = Path(output_dir)
    _ensure_no_symlink_dir(output_dir)
    catalog = introspect_schema_catalog(selfware_bin)
    eval_index = load_frozen_eval_index(eval_dir)
    candidates = synthesize_candidate_rows(catalog, seed=seed)
    verified_rows, quarantined = verify_and_filter_rows(
        candidates,
        catalog,
        eval_index,
        selfware_bin=selfware_bin,
        verify=verify,
        execute_sandbox=execute_sandbox,
    )
    if not verified_rows:
        raise RuntimeError(f"0 verified rows survived filtering; quarantined={quarantined}")

    if verify and selfware_bin is not None and quarantined:
        raise RuntimeError(
            f"Candidate verification failed on {len(quarantined)} row(s): {quarantined[:5]}"
        )

    train_rows, valid_rows = split_train_valid_deterministic(verified_rows, seed=seed)

    # Confirm zero train/valid prompt skeleton overlap
    train_skels = {
        norm_skeleton(p)
        for r in train_rows
        for p in extract_row_user_prompts(r)
    }
    valid_skels = {
        norm_skeleton(p)
        for r in valid_rows
        for p in extract_row_user_prompts(r)
    }
    overlap_skels = train_skels & valid_skels
    if overlap_skels:
        raise AssertionError(f"Train/valid skeleton leakage detected: {sorted(overlap_skels)[:3]}")

    _ensure_no_symlink_dir(output_dir)
    # Remove only stale managed split files (`train.jsonl`, `valid.jsonl`) from prior runs
    for stale in (output_dir / "train.jsonl", output_dir / "valid.jsonl"):
        if stale.is_symlink() or stale.exists():
            os.unlink(stale)

    files_meta: Dict[str, Dict[str, Any]] = {}
    train_path = output_dir / "train.jsonl"
    n_train, sha_train = _write_jsonl_and_hash(train_path, train_rows, confine_dir=output_dir)
    files_meta["train.jsonl"] = {"rows": n_train, "sha256": sha_train}

    if valid_rows:
        valid_path = output_dir / "valid.jsonl"
        n_valid, sha_valid = _write_jsonl_and_hash(valid_path, valid_rows, confine_dir=output_dir)
        files_meta["valid.jsonl"] = {"rows": n_valid, "sha256": sha_valid}

    family_counts = Counter(str(r.get("family", "unknown")) for r in verified_rows)
    platform_counts = Counter(str(r.get("platform", "unknown")) for r in verified_rows)
    positive_count = sum(1 for r in verified_rows if r.get("expected_calls"))
    negative_count = len(verified_rows) - positive_count

    manifest: Dict[str, Any] = {
        "generator": "scripts/generate_fg_reverse_dataset.py",
        "version": "1.0.0",
        "seed": seed,
        "schema_source": catalog.get("schema_source", "unknown"),
        "verified_with_cli": bool(verify and selfware_bin is not None),
        "executed_in_sandbox": bool(verify and execute_sandbox and selfware_bin is not None),
        "catalog_counts": {
            "tools": len(catalog.get("tools") or []),
            "boot_tools": len(catalog.get("boot_tools") or []),
            "cli_commands": len(catalog.get("cli_commands") or []),
        },
        "total_rows": len(verified_rows),
        "positive_rows": positive_count,
        "negative_rows": negative_count,
        "quarantined_rows": len(quarantined),
        "split_counts": {
            "train": len(train_rows),
            "valid": len(valid_rows),
        },
        "family_counts": dict(sorted(family_counts.items())),
        "platform_counts": dict(sorted(platform_counts.items())),
        "leakage_audit": {
            "frozen_eval_files_checked": eval_index.loaded_files,
            "exact_collisions": 0,
            "skeleton_collisions": 0,
            "core_exact_collisions": 0,
            "core_skeleton_collisions": 0,
            "train_valid_skeleton_collisions": len(overlap_skels),
        },
        "files": files_meta,
    }

    manifest_path = output_dir / "manifest.json"
    write_text_atomic_no_symlink(
        manifest_path,
        json.dumps(manifest, indent=2, sort_keys=True) + "\n",
        confine_dir=output_dir,
    )
    return manifest


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------

def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Generate verified FunctionGemma reverse-execution, contrastive safety twin, "
            "2-hop tool_search, 5-platform, and F9 offline-endpoint rescue JSONL datasets."
        )
    )
    parser.add_argument(
        "--output-dir",
        "--out-dir",
        dest="output_dir",
        type=Path,
        default=DEFAULT_OUTPUT_DIR,
        help="Output directory for generated .jsonl splits and manifest.json (default: data/fg_reverse).",
    )
    parser.add_argument(
        "--selfware-bin",
        dest="selfware_bin",
        type=str,
        default=None,
        help=(
            "Path to compiled `selfware` binary for live `--schemas-json` and `--verify-batch` "
            "(defaults to SELFWARE_BIN or target/debug/selfware; pass 'offline' for built-in catalog)."
        ),
    )
    parser.add_argument(
        "--seed",
        type=int,
        default=DEFAULT_SEED,
        help=f"Deterministic RNG seed (default: {DEFAULT_SEED}).",
    )
    parser.add_argument(
        "--verify",
        dest="verify",
        action="store_true",
        default=True,
        help="Run `selfware tools --verify-batch` when a selfware binary is available (default: enabled).",
    )
    parser.add_argument(
        "--no-verify",
        dest="verify",
        action="store_false",
        help="Skip external `selfware tools --verify-batch` subprocess verification.",
    )
    parser.add_argument(
        "--no-execute",
        dest="execute_sandbox",
        action="store_false",
        default=True,
        help="Skip `--execute` Stage-3 sandbox execution during `--verify-batch`.",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    resolved_bin = resolve_selfware_bin(args.selfware_bin)
    try:
        manifest = generate_dataset(
            args.output_dir,
            selfware_bin=resolved_bin,
            seed=args.seed,
            verify=args.verify,
            execute_sandbox=args.execute_sandbox,
        )
    except (ValueError, OSError) as exc:
        print(f"[ERROR] {exc}", file=sys.stderr)
        return 1
    print(
        json.dumps(
            {
                "output_dir": str(args.output_dir),
                "total_rows": manifest["total_rows"],
                "positive_rows": manifest["positive_rows"],
                "negative_rows": manifest["negative_rows"],
                "verified_with_cli": manifest["verified_with_cli"],
                "schema_source": manifest["schema_source"],
            },
            sort_keys=True,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
